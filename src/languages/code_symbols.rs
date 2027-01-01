//! Turns the top-level definitions of a code file into symbols, with the rules every programming
//! language shares: what a value is, and which names a syntax error makes unreadable.

use super::{node_text, tree_sitter_parser, walk_tree};
use crate::position::{Position, character_column_at};
use crate::symbols::{NodeId, ScalarValue, Symbol, Symbols, SymbolsBuilder, SymbolsParser};
use anyhow::{Context, anyhow};
use std::borrow::Cow;
use std::collections::HashMap;
use std::iter::{self, Peekable};
use std::ops::Range;
use std::str::Chars;
use tree_sitter::{Language, Node, Tree};

/// A definition that a language's walk found in a syntax tree.
pub(crate) struct Definition<'tree> {
    /// The names of the definitions it sits in, outermost first. For a field of the class `Inner`
    /// inside the class `Outer`, they are `Outer` and `Inner`. Empty at the top level.
    pub(crate) parents: Vec<Node<'tree>>,
    /// The name nodes it defines, usually one identifier or string key. Python's `A = B = 5`
    /// defines two.
    pub(crate) names: Vec<Node<'tree>>,
    /// The byte range of the whole definition, with its keywords, attributes and decorators, but
    /// without the comments above it.
    pub(crate) range: Range<usize>,
    /// The value, or `None` when the definition has none, such as a function or a class.
    pub(crate) value: Option<Value<'tree>>,
}

impl<'tree> Definition<'tree> {
    /// The definition of `name` inside the definitions whose names are `parents`. It covers
    /// `range` and has the initializer `value`, if any.
    pub(crate) fn new(
        parents: Vec<Node<'tree>>,
        name: Node<'tree>,
        range: Range<usize>,
        value: Option<Node<'tree>>,
    ) -> Self {
        Self {
            parents,
            names: vec![name],
            range,
            value: value.map(Value::Initializer),
        }
    }
}

/// The value of a [`Definition`].
pub(crate) enum Value<'tree> {
    /// An initializer in the syntax tree, such as `20 * 1024` or `"text"`.
    Initializer(Node<'tree>),
    /// A value that the walk read from the text itself, because the grammar doesn't parse it,
    /// such as the body of a C macro.
    Read(ScalarValue),
    /// A value that the walk could not read from the text, with the position of the problem and
    /// the error.
    Undecodable(Position, anyhow::Error),
}

/// Turns a string literal into its text, as [`CodeLanguage::decode_string`] does.
type StringDecoder<'a> = &'a dyn Fn(&Node, &str) -> anyhow::Result<Option<String>>;

/// Turns a definition's name node into its path segment, as [`CodeLanguage::name_segment`] does.
type NameSegmenter<'a> = &'a dyn for<'s> Fn(&Node, &'s str) -> Cow<'s, str>;

/// A programming language whose top-level definitions are its symbols.
pub(crate) trait CodeLanguage: Send + Sync {
    /// The top-level definitions under `root`, the root of a file's syntax tree, in document
    /// order. `source` is the text of the file.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>>;

    /// Turns a string literal into its text, following the language's own quoting and escaping
    /// rules. Returns `None` for a node that is not a string literal, and for a string that is
    /// not text, such as bytes. Their value is kept as written.
    ///
    /// # Errors
    /// Returns an error if the string uses an escape that blockwatch can't decode. The error
    /// shows the escape.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>>;

    /// The path segment of `name`, a name node from [`Self::definitions`]. By default, what
    /// [`default_segment`] gives.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        default_segment(self, name, source)
    }

    /// Whether `key`, the key of an entry in a map literal, is a string that is text. Only such a
    /// string can be a name in [`Self::definitions`].
    fn is_text_key(&self, key: &Node, source: &str) -> bool {
        matches!(self.decode_string(key, source), Ok(Some(_)))
    }

    /// The characters that the language can put around a name, such as the backticks of Kotlin's
    /// `` `is` `` or the quotes of Python's dict keys. A name loses one around it, and text
    /// between two of the same character in a skipped syntax error counts as a skipped name.
    const NAME_QUOTES: &'static [char] = &[];

    /// The characters other than letters, digits and `_` that can be inside a name, such as the
    /// `-` of HCL's `my-key`.
    const NAME_PUNCTUATION: &'static [char] = &[];

    /// The other path segments that a word in a skipped syntax error can stand for, besides the
    /// word itself. Each pair is the text before and after the word: in Ruby, `("self.", "?")`
    /// makes `self.valid?` from `valid`.
    const NAME_FORMS: &'static [(&'static str, &'static str)] = &[];
}

/// The path segment of `name`, a name node from [`CodeLanguage::definitions`] of `language`: the
/// decoded text of a string, or else its text in `source` without any of
/// [`CodeLanguage::NAME_QUOTES`] around it.
///
/// # Panics
/// Panics if `name` is a string that [`CodeLanguage::decode_string`] cannot decode.
pub(crate) fn default_segment<'s, L: CodeLanguage + ?Sized>(
    language: &L,
    name: &Node,
    source: &'s str,
) -> Cow<'s, str> {
    match language.decode_string(name, source) {
        Ok(Some(text)) => Cow::Owned(text),
        Ok(None) => Cow::Borrowed(segment(node_text(name, source), L::NAME_QUOTES)),
        // `is_text_key` leaves out such a key.
        Err(error) => unreachable!("undecodable string key is a name: {error:#}"),
    }
}

/// Finds the symbols of a file in `language`.
pub(crate) struct CodeSymbolsParser<L> {
    parser: tree_sitter::Parser,
    language: L,
}

impl<L: CodeLanguage> CodeSymbolsParser<L> {
    /// A parser for files written in `grammar`, a tree-sitter grammar of `language`.
    pub(crate) fn new(grammar: &Language, language: L) -> Self {
        Self {
            parser: tree_sitter_parser(grammar),
            language,
        }
    }
}

impl<L: CodeLanguage> SymbolsParser for CodeSymbolsParser<L> {
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        let tree = self
            .parser
            .parse(source, None)
            .context("failed to parse syntax tree")?;
        let definitions = self.language.definitions(tree.root_node(), source);
        let errors = syntax_errors(tree.root_node());
        let mut builder = SymbolsBuilder::new();
        add_definitions(
            &mut builder,
            source,
            &definitions,
            &errors,
            &|node, source| self.language.decode_string(node, source),
            &|name, source| self.language.name_segment(name, source),
        );
        builder.set_skipped(skipped_names(
            &errors,
            source,
            L::NAME_QUOTES,
            L::NAME_PUNCTUATION,
            L::NAME_FORMS,
        ));
        Ok(builder.build())
    }
}

/// The symbols of `source`, a code file parsed into `tree`, built from the `definitions` that a
/// language's walk found in it.
///
/// Each name of a definition gives a symbol, in the order of `definitions`. Its path is the
/// definition's parents and then the name, such as `/Outer/Inner/name`. A segment of the path
/// loses the `name_quote` around it, if any. A value read by the walk
/// is the symbol's value. An initializer loses the parentheses around it, and then the symbol's
/// value is the text that `decode_string` gives, or else the initializer as written.
///
/// A path is unreadable, with a reason that shows where the problem is, when:
/// - its definition holds a syntax error, such as a span the parser skipped or a token it
///   assumed was missing;
/// - one of its segments appears as a whole word, or between two `name_quote`s, in a span the
///   parser skipped anywhere in the file. A word can hold the `name_punctuation` too;
/// - the walk or `decode_string` can't read its value.
///
/// A definition with a problem of its own gives no symbol. Another definition at the same path
/// keeps its symbol, and so does a clean definition whose name a skipped span holds.
///
/// `builder` holds the symbols that `definitions` don't give, such as the stages of a Dockerfile.
// <block name="code-symbol-rules" affects="docs/symbols.md#/Symbols/Programming languages">
pub(crate) fn symbols(
    mut builder: SymbolsBuilder,
    tree: &Tree,
    source: &str,
    definitions: &[Definition],
    decode_string: StringDecoder<'_>,
    name_quote: Option<char>,
    name_punctuation: &[char],
) -> Symbols {
    let quotes = name_quote.as_slice();
    let errors = syntax_errors(tree.root_node());
    add_definitions(
        &mut builder,
        source,
        definitions,
        &errors,
        decode_string,
        &|name, source| Cow::Borrowed(segment(node_text(name, source), quotes)),
    );
    builder.set_skipped(skipped_names(
        &errors,
        source,
        quotes,
        name_punctuation,
        &[],
    ));
    builder.build()
}

/// Adds to `builder` a symbol for each name of `definitions`, the definitions of `source`,
/// turning each name node into a segment with `name_segment`. `errors` are the syntax errors of
/// the file. A name whose definition has a problem is unreadable instead.
fn add_definitions(
    builder: &mut SymbolsBuilder,
    source: &str,
    definitions: &[Definition],
    errors: &[Node],
    decode_string: StringDecoder<'_>,
    name_segment: NameSegmenter<'_>,
) {
    // The node of each name node under each parent, by the parent and the name's id in the syntax
    // tree. One name node can sit under several parents, as the keys of the dict in Python's
    // `A = B = {...}` do. A name that only scopes other names, such as an HCL label or the type of
    // a Swift extension, gets a node without a symbol.
    let mut nodes: HashMap<(NodeId, usize), NodeId> = HashMap::new();
    for definition in definitions {
        let parent = definition
            .parents
            .iter()
            .fold(NodeId::ROOT, |parent, name| {
                *nodes
                    .entry((parent, name.id()))
                    .or_insert_with(|| builder.add_scope(parent, name_segment(name, source)))
            });
        let value = read_value(definition, source, errors, decode_string);
        for name in &definition.names {
            let segment = name_segment(name, source);
            let id = match &value {
                Ok(value) => builder.add_symbol(
                    parent,
                    segment,
                    Symbol::new(definition.range.clone(), value.clone()),
                ),
                // The members of a definition with a problem can still be read, so they go under
                // its node.
                Err(problem) => {
                    let reason = problem.reason(&segment, source);
                    builder.add_unreadable(parent, segment, reason)
                }
            };
            nodes.insert((parent, name.id()), id);
        }
    }
}

/// Each path segment that the spans the parser skipped could define, with the reason to report for
/// it. `errors` are the syntax errors of `source`. Each of the [`words_in`] a span is a segment, and
/// each pair of `name_forms` makes another one: the text before the word, and the text after it.
/// Each text between two of the `name_quotes` is a segment too, but only as it is written.
fn skipped_names(
    errors: &[Node],
    source: &str,
    name_quotes: &[char],
    name_punctuation: &[char],
    name_forms: &[(&str, &str)],
) -> HashMap<String, String> {
    // A skipped span can hold a definition that the walk never saw, so every name in it is
    // unreadable, defined or not.
    let mut skipped = HashMap::new();
    for error in errors.iter().filter(|error| error.is_error()) {
        let text = node_text(error, source);
        // Finding the column reads the line from its start, so it happens once for each span.
        let position = position(error, source);
        let words = words_in(text, name_punctuation).map(|word| (word, name_forms));
        let quoted = quoted_in(text, name_quotes).map(|quoted| (quoted, &[][..]));
        for (name, forms) in words.chain(quoted) {
            // Most words in a span are repeats, such as `end`. Their other forms are in here too.
            if skipped.contains_key(name) {
                continue;
            }
            let other_forms = forms
                .iter()
                .map(|(before, after)| format!("{before}{name}{after}"));
            for segment in iter::once(name.to_string()).chain(other_forms) {
                skipped
                    .entry(segment)
                    .or_insert_with_key(|segment| syntax_error_reason(position, segment));
            }
        }
    }
    skipped
}

/// The path segment of `name`, a name as the file writes it, without any of `quotes` around it.
pub(crate) fn segment<'a>(name: &'a str, quotes: &[char]) -> &'a str {
    quotes
        .iter()
        .find_map(|&quote| name.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(name)
}

/// Why the names of a definition are unreadable.
enum Problem<'tree> {
    /// The syntax error at this node.
    SyntaxError(Node<'tree>),
    /// The string at this position, which blockwatch can't decode for this reason.
    Undecodable(Position, String),
}

impl Problem<'_> {
    /// The reason to report for `name`, which shows where in `source` the problem is.
    fn reason(&self, name: &str, source: &str) -> String {
        match self {
            Problem::SyntaxError(node) => syntax_error_reason(position(node, source), name),
            Problem::Undecodable(position, why) => undecodable_reason(*position, why),
        }
    }
}

/// The reason to report for a path affected by a syntax error at `position` near `name`.
pub(crate) fn syntax_error_reason(Position { line, character }: Position, name: &str) -> String {
    format!(
        "file has a syntax error at line {line}, column {character} near {name}, and the path could resolve to the wrong value"
    )
}

/// The reason to report for a path whose string at `position` blockwatch can't decode, because
/// of `why`.
pub(crate) fn undecodable_reason(Position { line, character }: Position, why: &str) -> String {
    format!("blockwatch can't decode the string at line {line}, column {character}: {why}")
}

/// Where `node` starts in `source`.
pub(crate) fn position(node: &Node, source: &str) -> Position {
    // tree-sitter counts the rows, so only the column needs the text, and only of one line.
    Position::new(
        node.start_position().row + 1,
        character_column_at(source, node.start_byte()),
    )
}

/// The value of `definition` in `source`, or `None` when it has none. `errors` are the syntax
/// errors of the file.
///
/// # Errors
/// Returns the problem when one of `errors` belongs to the definition, or when its value could
/// not be read or decoded.
fn read_value<'tree>(
    definition: &Definition<'tree>,
    source: &str,
    errors: &[Node<'tree>],
    decode_string: StringDecoder<'_>,
) -> Result<Option<ScalarValue>, Problem<'tree>> {
    // The parser may have read the definition wrongly around the error, so its value could be
    // another definition's.
    if let Some(error) = errors
        .iter()
        .find(|error| error_in(&definition.range, &error.byte_range()))
    {
        return Err(Problem::SyntaxError(*error));
    }
    match &definition.value {
        Some(Value::Initializer(value)) => node_value(*value, source, decode_string)
            .map(Some)
            .map_err(|(string, error)| {
                Problem::Undecodable(position(&string, source), format!("{error:#}"))
            }),
        Some(Value::Read(value)) => Ok(Some(value.clone())),
        Some(Value::Undecodable(position, error)) => {
            Err(Problem::Undecodable(*position, format!("{error:#}")))
        }
        None => Ok(None),
    }
}

/// The value of `node`, an initializer in `source`, without the parentheses around it: the text
/// that `decode_string` gives, or else the initializer as written.
///
/// # Errors
/// Returns the string that `decode_string` can't decode, with the reason.
pub(crate) fn node_value<'tree>(
    node: Node<'tree>,
    source: &str,
    decode_string: StringDecoder<'_>,
) -> Result<ScalarValue, (Node<'tree>, anyhow::Error)> {
    let value = without_parentheses(node);
    let text = match decode_string(&value, source) {
        Ok(Some(text)) => text,
        Ok(None) => node_text(&value, source).to_string(),
        Err(error) => return Err((value, error)),
    };
    Ok(ScalarValue {
        text,
        byte_range: value.byte_range(),
    })
}

/// The syntax errors under `root`, the root of a syntax tree, in document order: each span the
/// parser skipped, and each token it assumed was missing. An error inside a skipped span is part of
/// that span. A missing token that the grammar hides from the tree gives the node that lacks it,
/// unless the node ends the file.
pub(crate) fn syntax_errors(root: Node<'_>) -> Vec<Node<'_>> {
    // A token that the parser skipped is an error node that doesn't hold an error.
    let holds_error = |node: &Node| node.is_error() || node.has_error();
    let mut errors = Vec::new();
    let mut cursor = root.walk();
    // The walk enters only the nodes that hold an error.
    walk_tree(root, |node| {
        if node.is_error() || node.is_missing() {
            errors.push(node);
            return false;
        }
        if !holds_error(&node) {
            return false;
        }
        // Such as the line end of a C macro that a `/* */` comment cut short. At the end of the
        // file, the hidden token is the last line end, which a file may leave out.
        if node.end_byte() < root.end_byte() && !node.children(&mut cursor).any(|c| holds_error(&c))
        {
            errors.push(node);
        }
        true
    });
    errors
}

/// Whether a syntax error at `error` belongs to the definition at `definition`. Both are byte
/// ranges.
pub(crate) fn error_in(definition: &Range<usize>, error: &Range<usize>) -> bool {
    if error.is_empty() {
        // A missing token takes no space. It can sit right at the end of the definition it
        // belongs to, as a `}` missing at the end of a file does.
        definition.start <= error.start && error.start <= definition.end
    } else {
        error.start < definition.end && definition.start < error.end
    }
}

/// `node` without the parentheses around it, however many there are. In `(1) + (2)`, the
/// parentheses are not around the whole value, so they stay.
pub(crate) fn without_parentheses(mut node: Node<'_>) -> Node<'_> {
    let mut cursor = node.walk();
    // Every grammar with code symbols gives parentheses one of these node kinds. Swift's grammar
    // reads `(1)` as a tuple with one value. A real tuple with one value, Rust's `(1,)`, has a
    // comma. HCL's grammar puts every value in an `expression`, and writes `(3)` as an
    // `expression` that holds `(`, an `expression` and `)`.
    while matches!(
        node.kind(),
        "parenthesized_expression" | "parenthesized_statements" | "tuple_expression" | "expression"
    ) {
        if node.children(&mut cursor).any(|child| child.kind() == ",") {
            break;
        }
        // A comment inside the parentheses is a child too, but not part of the value. The label of
        // a tuple, such as Swift's `(a: 1)`, is a second child, so the tuple stays.
        match only_child(node) {
            Some(only) => node = only,
            None => break,
        }
    }
    node
}

/// The words in `text` that could be names: runs of letters, digits and `_` that don't start
/// with a digit, and the same runs with the `punctuation` in them too.
fn words_in<'a>(text: &'a str, punctuation: &'a [char]) -> impl Iterator<Item = &'a str> {
    // Punctuation is part of a name only in some places. HCL reads `a-b` as one name, but
    // `1 -c` as a minus and the name `c`. So the runs without it count too.
    [&[][..], punctuation]
        .into_iter()
        .flat_map(move |punctuation| {
            text.split(move |c: char| {
                !(c.is_alphanumeric() || c == '_' || punctuation.contains(&c))
            })
            .filter(|word| word.chars().next().is_some_and(|first| !first.is_numeric()))
        })
}

/// The text after each of `quotes` in `text`, up to the next one. Empty texts are left out.
fn quoted_in<'a>(text: &'a str, quotes: &'a [char]) -> impl Iterator<Item = &'a str> {
    // A quoted name can hold spaces, so its words alone don't make it unreadable. A quote inside a
    // string in `text` would pair the quotes wrongly, so every non-empty slice between quotes
    // counts. Skipping empty slices avoids poisoning empty-string keys when an error span holds
    // adjacent quotes, such as `"""a"""` or `'a''b'`, or ends on a quote.
    quotes
        .iter()
        .flat_map(|&quote| text.split(quote).skip(1))
        .filter(|part| !part.is_empty())
}
// </block>

/// What a walk of nested bodies has found so far, and the bodies it has yet to read.
pub(crate) struct NestedWalk<'tree> {
    /// The definitions found so far, in any order.
    pub(crate) definitions: Vec<Definition<'tree>>,
    /// The bodies to read, each with the names of the definitions it sits in, outermost first.
    /// The walk reads the last one first.
    bodies: Vec<(Node<'tree>, Vec<Node<'tree>>)>,
}

impl<'tree> NestedWalk<'tree> {
    /// Adds the definition of `name` inside the definitions whose names are `parents`. It covers
    /// `range` and has the initializer `value`, if any.
    pub(crate) fn add_definition(
        &mut self,
        parents: &[Node<'tree>],
        name: Node<'tree>,
        range: Range<usize>,
        value: Option<Node<'tree>>,
    ) {
        self.definitions
            .push(Definition::new(parents.to_vec(), name, range, value));
    }

    /// Adds the definition of `name`, as [`Self::add_definition`] does, and reads `body`, if any,
    /// later, as a body inside `name`.
    pub(crate) fn add_definition_with_body(
        &mut self,
        parents: &[Node<'tree>],
        name: Node<'tree>,
        range: Range<usize>,
        value: Option<Node<'tree>>,
        body: Option<Node<'tree>>,
    ) {
        self.add(Definition::new(parents.to_vec(), name, range, value), body);
    }

    /// Adds `definition`, and reads `body`, if any, later, as a body inside each of its names. Adds
    /// nothing when it has no names, as for `x.y = 1`, which only changes a value.
    pub(crate) fn add(&mut self, definition: Definition<'tree>, body: Option<Node<'tree>>) {
        if definition.names.is_empty() {
            return;
        }
        if let Some(body) = body {
            // The walk reads the last body first, so this keeps the order of the names.
            for name in definition.names.iter().rev() {
                self.add_body(body, [&definition.parents[..], &[*name]].concat());
            }
        }
        self.definitions.push(definition);
    }

    /// Reads `body` later, as a body inside the definitions whose names are `parents`.
    pub(crate) fn add_body(&mut self, body: Node<'tree>, parents: Vec<Node<'tree>>) {
        self.bodies.push((body, parents));
    }
}

/// The definitions under `root`, the root of a file's syntax tree, in document order, for a
/// language whose types hold other definitions. `push_members` takes a body and the names of the
/// types it sits in. It adds to the walk the definitions in the body, and each body in it with its
/// own parents. It gets `root` first, with no parents.
pub(crate) fn nested_definitions<'tree>(
    root: Node<'tree>,
    mut push_members: impl FnMut(Node<'tree>, &[Node<'tree>], &mut NestedWalk<'tree>),
) -> Vec<Definition<'tree>> {
    // The walk keeps its own stack, as deeply nested types could overflow the call stack.
    let mut walk = NestedWalk {
        definitions: Vec::new(),
        bodies: vec![(root, Vec::new())],
    };
    while let Some((body, parents)) = walk.bodies.pop() {
        push_members(body, &parents, &mut walk);
    }
    // The walk reads all of a body before the bodies in it.
    walk.definitions
        .sort_by_key(|definition| definition.range.start);
    walk.definitions
}

/// The nodes that `assignment` assigns to, and the value it gives them. `A = B = 5` assigns to two.
/// There is no value in `X: int`, which only declares a name.
pub(crate) fn chained_assignment(mut assignment: Node<'_>) -> (Vec<Node<'_>>, Option<Node<'_>>) {
    let mut targets = Vec::new();
    loop {
        targets.extend(assignment.child_by_field_name("left"));
        match assignment.child_by_field_name("right") {
            Some(right) if right.kind() == "assignment" => assignment = right,
            value => return (targets, value),
        }
    }
}

/// The first named child of `node` of the `kind`, for the nodes the grammar gives no field name.
pub(crate) fn child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| child.kind() == kind)
}

/// The only named child of `node` that is not a comment, or `None` when it has none or several.
pub(crate) fn only_child(node: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = node.walk();
    let mut children = node
        .named_children(&mut cursor)
        .filter(|child| !child.is_extra());
    match (children.next(), children.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// Each of `parts` with the byte range of its definition. `parts` are the parts of one
/// declaration at `whole`, each declaring one name, such as `a = 1` and `b = 2` in
/// `int a = 1, b = 2;`. A part that is the only one covers the whole declaration.
pub(crate) fn part_ranges(
    whole: Range<usize>,
    parts: Vec<Node<'_>>,
) -> impl Iterator<Item = (Node<'_>, Range<usize>)> {
    // With several parts, each covers only itself, so a change to one does not touch the others.
    let alone = parts.len() == 1;
    parts.into_iter().map(move |part| {
        let range = if alone {
            whole.clone()
        } else {
            part.byte_range()
        };
        (part, range)
    })
}

/// The value that follows the `token` in `node`, such as the `5` after the `=` in `x = 5`.
/// Returns `None` when `node` has no `token`.
pub(crate) fn value_after<'tree>(node: Node<'tree>, token: &str) -> Option<Node<'tree>> {
    // Grammars often give the value no field name. A comment after the token is not the value.
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .skip_while(|child| child.kind() != token)
        .find(|child| child.is_named() && !child.is_extra())
}

/// The text of `literal` between its opening and its closing `quotes`, such as `abc` for `"abc"`.
///
/// # Errors
/// Returns an error if `literal` doesn't start and end with `quotes`.
pub(crate) fn between_quotes<'a>(literal: &'a str, quotes: &str) -> anyhow::Result<&'a str> {
    literal
        .strip_prefix(quotes)
        .and_then(|content| content.strip_suffix(quotes))
        .ok_or_else(|| anyhow!("the string doesn't start and end with `{quotes}`"))
}

/// Joins the text of the parts of `node`, several strings written one after the other.
/// `decode_string` decodes each part, and a comment between the parts is not a part. Returns
/// `None` if `decode_string` gives `None` for a part, such as the macro in C's `"%" PRIu64`.
///
/// # Errors
/// Returns the first error that `decode_string` gives for a part.
pub(crate) fn decode_concatenated(
    node: &Node,
    source: &str,
    decode_string: StringDecoder<'_>,
) -> anyhow::Result<Option<String>> {
    let mut joined = String::new();
    let mut cursor = node.walk();
    for part in node.named_children(&mut cursor) {
        if part.is_extra() {
            continue;
        }
        match decode_string(&part, source)? {
            Some(text) => joined.push_str(&text),
            None => return Ok(None),
        }
    }
    Ok(Some(joined))
}

/// Decodes `literal`, a string whose parts are text and `escape_sequence` nodes, where an escape
/// can give a byte that is only part of a character. `push_escape` adds the bytes of an escape.
///
/// # Errors
/// Returns the error of `push_escape`, or an error if the bytes are not UTF-8 text.
pub(crate) fn decode_bytes(
    literal: &Node,
    source: &str,
    push_escape: fn(&str, &mut Vec<u8>) -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    // Two escapes can make one character together: `\xc3\xa9` is `é`. So the text is built as
    // bytes.
    let mut bytes = Vec::new();
    let mut cursor = literal.walk();
    for part in literal.named_children(&mut cursor) {
        let text = node_text(&part, source);
        match part.kind() {
            "escape_sequence" => push_escape(text, &mut bytes)?,
            _ => bytes.extend_from_slice(text.as_bytes()),
        }
    }
    string_from_utf8(bytes)
}

/// The text of `bytes`, the decoded bytes of a string.
///
/// # Errors
/// Returns an error if `bytes` are not UTF-8 text.
pub(crate) fn string_from_utf8(bytes: Vec<u8>) -> anyhow::Result<String> {
    #[expect(
        clippy::map_err_ignore,
        reason = "the cause gives an index into the decoded bytes, which doesn't point into the source"
    )]
    String::from_utf8(bytes).map_err(|_| anyhow!("its bytes are not UTF-8 text"))
}

/// Decodes `content`, the text between the quotes of a UTF-16 string, where an escape can give a
/// code unit that is only half of a character. `push_escape` reads one escape from the characters
/// right after its backslash, and adds its code units.
///
/// # Errors
/// Returns the error of `push_escape`, or an error if the text holds half of a character.
pub(crate) fn decode_utf16(
    content: &str,
    push_escape: fn(&mut Peekable<Chars>, &mut Vec<u16>) -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    // Two `\u` escapes can make one character together, such as the two halves of `😀`. So the
    // text is built as code units.
    let mut units = Vec::with_capacity(content.len());
    let mut characters = content.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' {
            push_escape(&mut characters, &mut units)?;
        } else {
            push_utf16(character, &mut units);
        }
    }
    string_from_utf16(units)
}

/// Takes the character after a backslash from `characters`.
///
/// # Errors
/// Returns an error if `characters` has no more characters.
pub(crate) fn escaped_character(
    characters: &mut impl Iterator<Item = char>,
) -> anyhow::Result<char> {
    // Grammars put a character after every backslash in a string, but the decoders don't rely on
    // that.
    characters
        .next()
        .ok_or_else(|| anyhow!("the string ends with a `\\` that escapes nothing"))
}

/// Adds the UTF-16 code units of `character` to `units`.
pub(crate) fn push_utf16(character: char, units: &mut Vec<u16>) {
    units.extend(character.encode_utf16(&mut [0; 2]).iter());
}

/// `text` with each line end, CR LF or a CR alone, turned into a line feed.
pub(crate) fn with_line_feeds(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Takes up to `max` digits in `radix` from the start of `characters`.
pub(crate) fn take_digits(characters: &mut Peekable<Chars>, radix: u32, max: usize) -> String {
    iter::from_fn(|| characters.next_if(|next| next.is_digit(radix)))
        .take(max)
        .collect()
}

/// The character whose code is `digits`, a number in `radix`, which `escape` writes. For
/// example, `é` writes `00e9` in base 16, which is `é`.
///
/// # Errors
/// Returns an error that shows `escape` if `digits` is not a number in `radix`, or the number is
/// not a character.
pub(crate) fn char_from_digits(escape: &str, digits: &str, radix: u32) -> anyhow::Result<char> {
    u32::from_str_radix(digits, radix)
        .ok()
        .and_then(char::from_u32)
        .ok_or_else(|| anyhow!("`{escape}` stands for no character"))
}

/// The UTF-16 code unit that `digits` write in base 16, such as the `00e9` of `\u00e9`. Returns
/// `None` unless `digits` are exactly 4 hex digits.
pub(crate) fn utf16_unit(digits: &str) -> Option<u16> {
    // `u16::from_str_radix` also takes a sign, as in `+041`.
    if digits.len() != 4 || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(digits, 16).ok()
}

/// The text of `units`, the UTF-16 code units of a string. Two units can make one character
/// together.
///
/// # Errors
/// Returns an error that shows the unit if a unit is half of a character without its other half.
pub(crate) fn string_from_utf16(units: Vec<u16>) -> anyhow::Result<String> {
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|error| {
            anyhow!(
                "the string holds U+{:04X}, which is only half of a character",
                error.unpaired_surrogate()
            )
        })
}

/// Helpers for the tests of each language's symbols, which check the same things: the symbols a
/// file gives, and why a path does not resolve.
#[cfg(test)]
pub(crate) mod test_utils {
    use crate::position::LineIndex;
    use crate::symbols::SymbolPath;
    use crate::symbols::Symbols;
    use anyhow::Context;

    /// The text of `source` from the first `start` up to the first `end` after it, `end`
    /// included. For example, the text of a class from its first line to its closing brace.
    ///
    /// # Errors
    /// Returns an error if `source` holds no `start`, or no `end` after it.
    pub(crate) fn text_of<'a>(source: &'a str, start: &str, end: &str) -> anyhow::Result<&'a str> {
        let start = source.find(start).context("no start")?;
        let end = start + source[start..].find(end).context("no end")? + end.len();
        Ok(&source[start..end])
    }

    /// Each of `symbols`, the symbols of `source`, as [`symbol`] writes it.
    ///
    /// # Panics
    /// Panics if a symbol is written in several places, which no code symbol is.
    pub(crate) fn symbols(
        symbols: &Symbols,
        source: &str,
    ) -> Vec<(String, String, Option<String>)> {
        symbols
            .entries()
            .into_iter()
            .map(|(path, symbol)| {
                let [range] = symbol.def_byte_ranges.as_slice() else {
                    panic!("a code symbol is written in one place");
                };
                (
                    path.to_string(),
                    source[range.clone()].to_string(),
                    symbol.value.as_ref().map(|value| value.text.clone()),
                )
            })
            .collect()
    }

    /// A symbol with its path, the text of its definition, and its value.
    pub(crate) fn symbol(
        path: &str,
        definition: &str,
        value: Option<&str>,
    ) -> (String, String, Option<String>) {
        (
            path.to_string(),
            definition.to_string(),
            value.map(str::to_string),
        )
    }

    /// The path of each of `symbols`, the symbols of `source`, with the text of `source` where its
    /// value is written. A symbol without a value has `None`.
    pub(crate) fn values_as_written<'a>(
        symbols: &Symbols,
        source: &'a str,
    ) -> Vec<(String, Option<&'a str>)> {
        symbols
            .entries()
            .into_iter()
            .map(|(path, symbol)| {
                let written = symbol
                    .value
                    .as_ref()
                    .map(|value| &source[value.byte_range.clone()]);
                (path.to_string(), written)
            })
            .collect()
    }

    /// The path and value of each of `symbols`, the symbols of `source`, for a test that only
    /// checks values. A symbol without a value has `None`.
    pub(crate) fn values(symbols: &Symbols, source: &str) -> Vec<(String, Option<String>)> {
        self::symbols(symbols, source)
            .into_iter()
            .map(|(path, _, value)| (path, value))
            .collect()
    }

    /// A symbol with its path and its value, as [`values`] lists it.
    pub(crate) fn value(path: &str, value: &str) -> (String, Option<String>) {
        (path.to_string(), Some(value.to_string()))
    }

    /// Why a reference to `path` does not resolve among `symbols`, the symbols of `source`.
    ///
    /// # Errors
    /// Returns an error if `path` is not a valid path.
    ///
    /// # Panics
    /// Panics if `path` resolves.
    pub(crate) fn unresolved(
        symbols: &Symbols,
        source: &str,
        path: &str,
    ) -> anyhow::Result<String> {
        let error = symbols
            .resolve(&SymbolPath::parse(path)?)
            .expect_err("the path does not resolve");
        Ok(error.reason(&LineIndex::new(source)))
    }

    /// The reason a name near a syntax error at `line` and `column` is unreadable.
    pub(crate) fn syntax_error(line: usize, column: usize, name: &str) -> String {
        format!(
            "file has a syntax error at line {line}, column {column} near {name}, and the path could resolve to the wrong value"
        )
    }

    /// The reason a name is unreadable when its string at `line` and `column` can't be decoded,
    /// because of `problem`.
    pub(crate) fn decode_error(line: usize, column: usize, problem: &str) -> String {
        format!("blockwatch can't decode the string at line {line}, column {column}: {problem}")
    }
}

#[cfg(test)]
mod tests {
    // `symbols` reads a real syntax tree, with the spans the parser skipped and the tokens it
    // assumed were missing, and only a grammar can make one. Python stands in for any language:
    // its top-level assignments are the shortest walk, and it has parenthesized values. The walk
    // and the decoder here are only as complete as these tests need.
    use super::test_utils::{self, decode_error, symbol, syntax_error};
    use super::*;
    use crate::languages::tree_sitter_parser;
    use crate::symbols::SymbolPath;
    use anyhow::{Context, bail};
    use std::collections::HashMap;

    /// The symbols of `source`, a Python file, with the definitions of [`python_definitions`].
    fn symbols_of(source: &str) -> anyhow::Result<Symbols> {
        let tree = tree_sitter_parser(&tree_sitter_python::LANGUAGE.into())
            .parse(source, None)
            .context("failed to parse syntax tree")?;
        let definitions = python_definitions(&tree);
        Ok(symbols(
            SymbolsBuilder::new(),
            &tree,
            source,
            &definitions,
            &decode_plain_string,
            None,
            &[],
        ))
    }

    /// The smallest node of `tree`, the syntax tree of `source`, that holds the first `text` in
    /// `source`.
    ///
    /// # Errors
    /// Returns an error if `source` holds no `text`.
    fn node_of<'tree>(tree: &'tree Tree, source: &str, text: &str) -> anyhow::Result<Node<'tree>> {
        let start = source.find(text).context("the text is in the source")?;
        tree.root_node()
            .descendant_for_byte_range(start, start + text.len())
            .context("the text has a node")
    }

    /// The definitions of a Python file that the tests use: assignments to names, chained ones
    /// included, functions and classes, at the top level and in class bodies.
    fn python_definitions(tree: &Tree) -> Vec<Definition<'_>> {
        let mut definitions = Vec::new();
        push_definitions(tree.root_node(), &[], &mut definitions);
        definitions
    }

    /// Adds the definitions in `block`, a module or a class body, to `definitions`. `parents` are
    /// the names of the classes that `block` sits in.
    fn push_definitions<'tree>(
        block: Node<'tree>,
        parents: &[Node<'tree>],
        definitions: &mut Vec<Definition<'tree>>,
    ) {
        let mut cursor = block.walk();
        for statement in block.named_children(&mut cursor) {
            match statement.kind() {
                "expression_statement" => definitions.extend(assignment(statement, parents)),
                "function_definition" | "class_definition" => {
                    let Some(name) = statement.child_by_field_name("name") else {
                        continue;
                    };
                    definitions.push(Definition {
                        parents: parents.to_vec(),
                        names: vec![name],
                        range: statement.byte_range(),
                        value: None,
                    });
                    if let Some(body) = statement
                        .child_by_field_name("body")
                        .filter(|_| statement.kind() == "class_definition")
                    {
                        push_definitions(body, &[parents, &[name]].concat(), definitions);
                    }
                }
                _ => {}
            }
        }
    }

    /// The definition that `statement` makes when it assigns to names, such as `A = B = 5`.
    /// `parents` are the names of the classes it sits in.
    fn assignment<'tree>(
        statement: Node<'tree>,
        parents: &[Node<'tree>],
    ) -> Option<Definition<'tree>> {
        let mut names = Vec::new();
        let mut value = statement.named_child(0);
        while let Some(assignment) = value.filter(|node| node.kind() == "assignment") {
            names.push(assignment.child_by_field_name("left")?);
            value = assignment.child_by_field_name("right");
        }
        (!names.is_empty()).then(|| Definition {
            parents: parents.to_vec(),
            names,
            range: statement.byte_range(),
            value: value.map(Value::Initializer),
        })
    }

    /// Decodes a string by removing its quotes, and refuses `\N{...}`, an escape that a decoder
    /// can't read.
    fn decode_plain_string(node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        if node.kind() != "string" {
            return Ok(None);
        }
        let text = &source[node.byte_range()];
        if text.contains(r"\N{") {
            bail!(r"`\N{{...}}` needs the Unicode name table");
        }
        Ok(Some(text[1..text.len() - 1].to_string()))
    }

    /// The words the parser skipped, with their reasons.
    fn skipped(entries: &[(&str, String)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(word, reason)| (word.to_string(), reason.clone()))
            .collect()
    }

    #[test]
    fn values_of_every_kind_symbols_returns_them_as_written_or_decoded() -> anyhow::Result<()> {
        let source = r#"NUMBER = 0x1F
TEXT = "plain"
EXPRESSION = 20 * 1024 * 1024
WRAPPED = ((32))
SPLIT = (1) + (2)
COMMENTED = (  # note
    5
)
ANNOTATED: int
def function():
    pass
"#;

        let symbols = symbols_of(source)?;

        // Each value with the text of the source where it is written.
        let values: Vec<(String, Option<(String, &str)>)> = symbols
            .entries()
            .into_iter()
            .map(|(path, symbol)| {
                let value = symbol
                    .value
                    .as_ref()
                    .map(|value| (value.text.clone(), &source[value.byte_range.clone()]));
                (path.to_string(), value)
            })
            .collect();
        let value = |text: &str, written: &'static str| Some((text.to_string(), written));
        assert_eq!(
            values,
            vec![
                ("/NUMBER".to_string(), value("0x1F", "0x1F")),
                ("/TEXT".to_string(), value("plain", r#""plain""#)),
                (
                    "/EXPRESSION".to_string(),
                    value("20 * 1024 * 1024", "20 * 1024 * 1024")
                ),
                ("/WRAPPED".to_string(), value("32", "32")),
                ("/SPLIT".to_string(), value("(1) + (2)", "(1) + (2)")),
                ("/COMMENTED".to_string(), value("5", "5")),
                ("/ANNOTATED".to_string(), None),
                ("/function".to_string(), None),
            ]
        );
        Ok(())
    }

    #[test]
    fn chained_assignment_symbols_returns_each_name_with_its_range_and_value() -> anyhow::Result<()>
    {
        let source = "A = B = 5\n";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![
                symbol("/A", "A = B = 5", Some("5")),
                symbol("/B", "A = B = 5", Some("5")),
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_error_in_a_definition_symbols_makes_its_name_and_the_words_it_skipped_unreadable()
    -> anyhow::Result<()> {
        // The parser skips `= (1` and `B`, then reads `X = 2`. So `X` would read the value of
        // `B`, and `B` would not be found.
        let source = r"A = 1
X = (1
B = 2
C = 3
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![
                symbol("/A", "A = 1", Some("1")),
                symbol("/C", "C = 3", Some("3")),
            ]
        );
        assert_eq!(
            test_utils::unresolved(&symbols, source, "/X")?,
            syntax_error(2, 3, "X")
        );
        assert_eq!(symbols.skipped, skipped(&[("B", syntax_error(2, 3, "B"))]));
        Ok(())
    }

    #[test]
    fn missing_token_in_a_definition_symbols_makes_its_name_unreadable() -> anyhow::Result<()> {
        // The parser assumes a `)` right after the `(`, and skips nothing.
        let source = r"def f(:
    pass
Y = 2
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![symbol("/Y", "Y = 2", Some("2"))]
        );
        assert_eq!(
            test_utils::unresolved(&symbols, source, "/f")?,
            syntax_error(1, 7, "f")
        );
        assert_eq!(symbols.skipped, skipped(&[]));
        Ok(())
    }

    #[test]
    fn several_errors_near_a_name_symbols_reports_the_first_in_its_definition() -> anyhow::Result<()>
    {
        // The parser skips the `N` on line 1, and each `for` on line 2.
        let source = r"print(M N)
N = [1, for, 2, for]
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::unresolved(&symbols, source, "/N")?,
            syntax_error(2, 9, "N")
        );
        Ok(())
    }

    #[test]
    fn skipped_words_symbols_makes_only_whole_words_unreadable() -> anyhow::Result<()> {
        // The parser skips `AB A_1 Aé A1 1A`. A word that starts with a digit can't be a name.
        let source = r"A = 1
print(AB A_1 Aé A1 1A x)
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![symbol("/A", "A = 1", Some("1"))]
        );
        let mut names: Vec<&str> = symbols.skipped.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, vec!["A1", "AB", "A_1", "Aé"]);
        assert!(symbols.resolve(&SymbolPath::parse("/A")?).is_ok());
        Ok(())
    }

    #[test]
    fn skipped_text_skipped_names_adds_other_forms_of_words_only() -> anyhow::Result<()> {
        // The parser skips `A 'on hold'`. Text between quotes is a name only as it is written.
        let source = "print(A 'on hold' B)\n";
        let tree = tree_sitter_parser(&tree_sitter_python::LANGUAGE.into())
            .parse(source, None)
            .context("failed to parse syntax tree")?;

        let skipped = skipped_names(
            &syntax_errors(tree.root_node()),
            source,
            &['\''],
            &[],
            &[("self.", "?")],
        );

        let mut names: Vec<_> = skipped.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "A",
                "hold",
                "on",
                "on hold",
                "self.A?",
                "self.hold?",
                "self.on?"
            ]
        );
        assert_eq!(skipped["self.A?"], syntax_error(1, 7, "self.A?"));
        Ok(())
    }

    #[test]
    fn undecodable_string_symbols_makes_its_name_unreadable() -> anyhow::Result<()> {
        let source = r#"A = "\N{DASH}"
B = "plain"
"#;

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![symbol("/B", r#"B = "plain""#, Some("plain"))]
        );
        assert_eq!(
            test_utils::unresolved(&symbols, source, "/A")?,
            decode_error(1, 5, r"`\N{...}` needs the Unicode name table")
        );
        Ok(())
    }

    #[test]
    fn nested_definitions_symbols_returns_each_path_under_its_parents() -> anyhow::Result<()> {
        let source = r"class Outer:
    class Inner:
        X = 1
    Y = 2
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![
                symbol("/Outer", source.trim_end(), None),
                symbol("/Outer/Inner", "class Inner:\n        X = 1", None),
                symbol("/Outer/Inner/X", "X = 1", Some("1")),
                symbol("/Outer/Y", "Y = 2", Some("2")),
            ]
        );
        Ok(())
    }

    #[test]
    fn name_under_two_parents_symbols_returns_a_copy_of_it_and_its_members_under_each()
    -> anyhow::Result<()> {
        // A walk can read one body under several names, as Python does for the dict in
        // `A = B = {...}`. So the same name nodes come in the definitions under each name. The
        // definitions here are made by hand, so no language's walk decides the result.
        let source = "red\nblue\nitems\nname\n";
        let tree = tree_sitter_parser(&tree_sitter_python::LANGUAGE.into())
            .parse(source, None)
            .context("failed to parse syntax tree")?;
        let [red, blue, items, name] =
            ["red", "blue", "items", "name"].map(|text| node_of(&tree, source, text));
        let (red, blue, items, name) = (red?, blue?, items?, name?);
        let definitions = [
            Definition::new(vec![], red, red.byte_range(), None),
            Definition::new(vec![], blue, blue.byte_range(), None),
            Definition::new(vec![red], items, items.byte_range(), None),
            Definition::new(vec![blue], items, items.byte_range(), None),
            Definition::new(vec![red, items], name, name.byte_range(), None),
            Definition::new(vec![blue, items], name, name.byte_range(), None),
        ];

        let symbols = symbols(
            SymbolsBuilder::new(),
            &tree,
            source,
            &definitions,
            &decode_plain_string,
            None,
            &[],
        );

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![
                symbol("/red", "red", None),
                symbol("/blue", "blue", None),
                symbol("/red/items", "items", None),
                symbol("/blue/items", "items", None),
                symbol("/red/items/name", "name", None),
                symbol("/blue/items/name", "name", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn body_of_several_names_nested_definitions_returns_its_members_in_the_order_of_the_names()
    -> anyhow::Result<()> {
        // The walk here keeps only identifiers as names, so `a.b = 1` defines nothing.
        let source = "a.b = 1\nA = B = {'k': 1}\n";
        let tree = tree_sitter_parser(&tree_sitter_python::LANGUAGE.into())
            .parse(source, None)
            .context("failed to parse syntax tree")?;

        let definitions = nested_definitions(tree.root_node(), |body, parents, walk| {
            let mut cursor = body.walk();
            for member in body.named_children(&mut cursor) {
                if let Some(key) = member.child_by_field_name("key") {
                    walk.add_definition(parents, key, member.byte_range(), None);
                } else if let Some(assignment) = member.named_child(0) {
                    let (mut names, value) = chained_assignment(assignment);
                    names.retain(|name| name.kind() == "identifier");
                    let definition = Definition {
                        parents: parents.to_vec(),
                        names,
                        range: member.byte_range(),
                        value: None,
                    };
                    walk.add(definition, value);
                }
            }
        });

        let text = |nodes: &[Node]| -> Vec<_> {
            nodes
                .iter()
                .map(|node| &source[node.byte_range()])
                .collect()
        };
        let found: Vec<_> = definitions
            .iter()
            .map(|definition| (text(&definition.parents), text(&definition.names)))
            .collect();
        assert_eq!(
            found,
            [
                (vec![], vec!["A", "B"]),
                (vec!["A"], vec!["'k'"]),
                (vec!["B"], vec!["'k'"]),
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_error_in_a_member_symbols_makes_only_the_definitions_that_hold_it_unreadable()
    -> anyhow::Result<()> {
        // The parser skips the `for`. `A` holds it too, but not `Y` next to it, nor the `X` of
        // `B`.
        let source = r"class A:
    X = [1, for]
    Y = 2
class B:
    X = 3
";

        let symbols = symbols_of(source)?;

        assert_eq!(
            test_utils::symbols(&symbols, source),
            vec![
                symbol("/A/Y", "Y = 2", Some("2")),
                symbol("/B", "class B:\n    X = 3", None),
                symbol("/B/X", "X = 3", Some("3")),
            ]
        );
        assert_eq!(
            test_utils::unresolved(&symbols, source, "/A")?,
            syntax_error(2, 13, "A")
        );
        assert_eq!(
            test_utils::unresolved(&symbols, source, "/A/X")?,
            syntax_error(2, 13, "X")
        );
        Ok(())
    }

    #[test]
    fn error_at_the_edge_of_a_definition_error_in_counts_it_only_when_it_is_empty() {
        let definition = 10..20;

        assert!(error_in(&definition, &(20..20)), "missing at the end");
        assert!(error_in(&definition, &(10..10)), "missing at the start");
        assert!(error_in(&definition, &(5..11)), "skipped across the start");
        assert!(!error_in(&definition, &(5..10)), "skipped up to the start");
        assert!(!error_in(&definition, &(20..25)), "skipped from the end");
        assert!(!error_in(&definition, &(21..21)), "missing after the end");
    }

    #[test]
    fn digits_other_than_4_hex_utf16_unit_returns_none() {
        assert_eq!(utf16_unit("00e9"), Some(0xe9));
        assert_eq!(utf16_unit("0e9"), None, "3 digits");
        assert_eq!(utf16_unit("000e9"), None, "5 digits");
        assert_eq!(utf16_unit("+0e9"), None, "a sign");
    }

    #[test]
    fn digits_take_digits_stops_at_the_limit_and_at_other_characters() {
        let mut octal = "1018".chars().peekable();
        assert_eq!(take_digits(&mut octal, 8, 2), "10");
        assert_eq!(take_digits(&mut octal, 8, 2), "1");
        assert_eq!(octal.next(), Some('8'));
    }

    #[test]
    fn nothing_after_backslash_escaped_character_returns_error() -> anyhow::Result<()> {
        let error = escaped_character(&mut "".chars())
            .expect_err("a backslash with nothing after it is not an escape");

        assert_eq!(
            error.to_string(),
            "the string ends with a `\\` that escapes nothing"
        );
        assert_eq!(escaped_character(&mut "n".chars())?, 'n');
        Ok(())
    }
}
