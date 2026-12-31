use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, NestedWalk, Value,
};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, TreeSitterCommentsParser,
    blank_line_marker, comment_visitor, node_text, walk_tree,
};
use anyhow::{anyhow, bail};
use std::borrow::Cow;
use std::iter::{self, Peekable};
use std::str::Chars;
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for Ruby, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(CodeSymbolsParser::new(
        &tree_sitter_ruby::LANGUAGE.into(),
        Ruby,
    ))
}

/// Ruby, whose files, modules and classes hold constants, variables, methods, modules and classes,
/// and whose hashes hold their entries.
struct Ruby;

impl CodeLanguage for Ruby {
    /// The definitions under `root`, the root of a Ruby file's syntax tree, with the members of its
    /// modules and classes and the keys of its hashes, in document order. A module, class or hash
    /// comes before what it holds.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
        code_symbols::nested_definitions(root, |body, parents, walk| {
            push_members(body, parents, source, walk);
        })
    }

    /// Decodes a Ruby string, or several written one after the other, which Ruby joins. A symbol
    /// gives its name, such as `admin` for `:admin`. Returns `None` for any other node, and for a
    /// string with an interpolation, such as `"hi #{name}"`.
    ///
    /// # Errors
    /// Returns an error if an escape stands for no character or for a control character, such as
    /// `\cA`, or if the bytes of the string are not UTF-8 text.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        match node.kind() {
            "simple_symbol" => Ok(node_text(node, source)
                .strip_prefix(':')
                .map(str::to_string)),
            "string" | "delimited_symbol" => decode_quoted(node, source),
            "chained_string" => code_symbols::decode_concatenated(node, source, &|part, source| {
                self.decode_string(part, source)
            }),
            _ => Ok(None),
        }
    }

    /// The name as written, with `self.` before the name of a class method. A hash key that is a
    /// string or a symbol is decoded.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        if is_class_method(name) {
            Cow::Owned(format!("self.{}", node_text(name, source)))
        } else {
            code_symbols::default_segment(self, name, source)
        }
    }

    // Hash keys can be single- or double-quoted, so skipped syntax errors check both.
    const NAME_QUOTES: &'static [char] = &['"', '\''];

    const NAME_FORMS: &'static [(&'static str, &'static str)] = &[
        ("", "?"),
        ("", "!"),
        ("", "="),
        ("self.", ""),
        ("self.", "?"),
        ("self.", "!"),
        ("self.", "="),
        ("$", ""),
        ("@", ""),
        ("@@", ""),
    ];
}

/// Adds the definitions in `body` to `walk`: the root of a file, the body of a module or class, a
/// statement with branches, such as an `if`, or a hash. `parents` are the names of the modules,
/// classes and hashes that `body` sits in. Adds each body in `body` to `walk`, with its own parents.
fn push_members<'tree>(
    body: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    // The condition of an `if` and the value of a `case` can be an assignment, as in
    // `if user = find(id)`. It sets a name for the branches, and defines nothing.
    let tested = ["condition", "value"].map(|field| body.child_by_field_name(field));
    let mut cursor = body.walk();
    for statement in body
        .named_children(&mut cursor)
        .filter(|child| !tested.contains(&Some(*child)))
    {
        let member = inner_statement(statement);
        match member.kind() {
            "assignment" | "operator_assignment" => {
                let (names, value) = assigned(member, source);
                push_definition(statement, parents, names, value, source, walk);
            }
            "pair" => push_pair(member, parents, source, walk),
            "method" | "singleton_method" => {
                push_method(statement, member, parents, source, walk);
            }
            "module" | "class" => push_class(statement, member, parents, source, walk),
            "singleton_class" => push_singleton_class(member, parents, walk),
            // A loop can run its body many times or never, so its definitions are not symbols.
            "if" | "unless" | "elsif" | "else" | "then" | "case" | "when" | "case_match"
            | "in_clause" | "begin" | "rescue" | "ensure" => {
                walk.add_body(member, parents.to_vec());
            }
            _ => {}
        }
    }
}

/// Adds the definition of `names`, which `statement` gives `value`, if any, to `walk`. `parents` are
/// the names it sits in. When the value is a hash, adds the hash to `walk` under each name.
fn push_definition<'tree>(
    statement: Node<'tree>,
    parents: &[Node<'tree>],
    names: Vec<Node<'tree>>,
    value: Option<Node<'tree>>,
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let definition = Definition {
        parents: parents.to_vec(),
        names,
        range: statement.byte_range(),
        value: heredoc_problem(statement, source).or_else(|| value.map(Value::Initializer)),
    };
    walk.add(definition, value.filter(|value| value.kind() == "hash"));
}

/// Adds the definition of `pair`, an entry of a hash, to `walk`, unless its key has no path.
fn push_pair<'tree>(
    pair: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    if let Some(key) = hash_key(pair, source) {
        let value = pair
            .child_by_field_name("value")
            .map(|value| without_freeze(value, source));
        push_definition(pair, parents, vec![key], value, source, walk);
    }
}

/// Adds the definition of `method`, which `statement` holds, to `walk`, unless it belongs to an
/// object other than the class it sits in, or its name is a symbol, as in `def :name`.
fn push_method<'tree>(
    statement: Node<'tree>,
    method: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    if is_method_of_class(method, parents, source)
        && let Some(name) = method.child_by_field_name("name")
        // The grammar reads such a name, but Ruby rejects it.
        && !matches!(name.kind(), "simple_symbol" | "delimited_symbol")
    {
        push_definition(statement, parents, vec![name], None, source, walk);
    }
}

/// Adds the definition of `class`, a module or a class, which `statement` holds, to `walk`, with
/// its body.
fn push_class<'tree>(
    statement: Node<'tree>,
    class: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let path = class_path(class, parents, source);
    if let Some((name, parents)) = path.split_last() {
        push_definition(statement, parents, vec![*name], None, source, walk);
        if let Some(body) = class.child_by_field_name("body") {
            walk.add_body(body, path);
        }
    }
}

/// Adds the body of `class`, a `class << self`, to `walk`, as a part of the class around it. Adds
/// nothing for another object, as in `class << other`.
fn push_singleton_class<'tree>(
    class: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    if class
        .child_by_field_name("value")
        .is_some_and(|value| value.kind() == "self")
        && let Some(body) = class.child_by_field_name("body")
    {
        walk.add_body(body, parents.to_vec());
    }
}

/// The statement inside `statement`: without a condition after it, as in `X = 1 unless DEBUG`,
/// without what runs when it gives nothing, as in `X = find or abort`, and without the method calls
/// that take a `def`, as in `private def name`.
fn inner_statement(mut statement: Node<'_>) -> Node<'_> {
    loop {
        let inner = match statement.kind() {
            "if_modifier" | "unless_modifier" => statement.child_by_field_name("body"),
            "binary" => statement.child_by_field_name("left"),
            "call" => statement
                .child_by_field_name("arguments")
                .and_then(|arguments| {
                    let mut cursor = arguments.walk();
                    arguments.named_children(&mut cursor).find(|argument| {
                        matches!(argument.kind(), "method" | "singleton_method" | "call")
                    })
                }),
            _ => None,
        };
        match inner {
            Some(inner) => statement = inner,
            None => return statement,
        }
    }
}

/// The names that `assignment` defines, and the value it gives them. `A = B = 5` defines two names.
/// There are no names when it changes a name that is defined elsewhere, as `x += 1` and
/// `user.name = 1` do.
fn assigned<'tree>(
    assignment: Node<'tree>,
    source: &str,
) -> (Vec<Node<'tree>>, Option<Node<'tree>>) {
    if assignment
        .child_by_field_name("operator")
        .is_some_and(|operator| node_text(&operator, source) != "||=")
    {
        return (Vec::new(), None);
    }
    let (mut names, value) = code_symbols::chained_assignment(assignment);
    names.retain(|name| {
        matches!(
            name.kind(),
            "constant" | "identifier" | "global_variable" | "instance_variable" | "class_variable"
        )
    });
    (names, value.map(|value| without_freeze(value, source)))
}

/// The key of `pair`, an entry of a hash, without a `.freeze` call. `None` when it is not text, such
/// as `1` or `"a#{b}"`, and when blockwatch can't decode it.
fn hash_key<'tree>(pair: Node<'tree>, source: &str) -> Option<Node<'tree>> {
    let key = without_freeze(pair.child_by_field_name("key")?, source);
    let is_text = key.kind() == "hash_key_symbol" || Ruby.is_text_key(&key, source);
    is_text.then_some(key)
}

/// `value` without the parentheses and the `.freeze` calls around it.
fn without_freeze<'tree>(mut value: Node<'tree>, source: &str) -> Node<'tree> {
    loop {
        value = code_symbols::without_parentheses(value);
        let is_freeze = value
            .child_by_field_name("method")
            .is_some_and(|method| node_text(&method, source) == "freeze");
        match value.child_by_field_name("receiver").filter(|_| is_freeze) {
            Some(receiver) => value = receiver,
            None => return value,
        }
    }
}

/// The names of the modules and classes around `definition`, a module or a class, and then its own,
/// outermost first: `Billing` and `Invoice` for `class Billing::Invoice`. `parents` are the names
/// of the ones that `definition` is written in. Empty when the name starts with a value that is not
/// a constant, as in `class self::Invoice`.
fn class_path<'tree>(
    definition: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
) -> Vec<Node<'tree>> {
    let mut names = Vec::new();
    let mut scope = definition.child_by_field_name("name");
    while let Some(name) = scope {
        match name.kind() {
            "constant" => {
                // Ruby looks up `Billing` in `class Billing::Invoice` from the inside out, so
                // inside `module Billing` it finds that module. The name in `class Billing` is
                // always a new one.
                let outer = parents
                    .iter()
                    .rposition(|parent| node_text(parent, source) == node_text(&name, source))
                    .filter(|_| !names.is_empty())
                    .unwrap_or(parents.len());
                names.push(name);
                names.extend(parents.iter().take(outer).rev());
                break;
            }
            // `::Invoice` has no scope, and starts at the top.
            "scope_resolution" => {
                names.extend(name.child_by_field_name("name"));
                scope = name.child_by_field_name("scope");
            }
            _ => return Vec::new(),
        }
    }
    names.reverse();
    names
}

/// Whether `method` belongs to the class whose name is the last of `parents`, or to the file when
/// `parents` is empty. A `def` does, unless it gives another object, as in `def other.find`.
fn is_method_of_class(method: Node, parents: &[Node], source: &str) -> bool {
    method.child_by_field_name("object").is_none_or(|object| {
        object.kind() == "self"
            || parents
                .last()
                .is_some_and(|class| node_text(class, source) == node_text(&object, source))
    })
}

/// Whether `name`, a name node of a definition, is the name of a class method: `def self.find`, or
/// a `def` inside `class << self`.
fn is_class_method(name: &Node) -> bool {
    let Some(definition) = name.parent() else {
        return false;
    };
    match definition.kind() {
        "singleton_method" => true,
        "method" => iter::successors(definition.parent(), Node::parent)
            .find(|node| matches!(node.kind(), "singleton_class" | "class" | "module"))
            .is_some_and(|node| node.kind() == "singleton_class"),
        _ => false,
    }
}

/// The problem with reading `statement` when it holds only the start or only the text of a heredoc.
/// The text starts on the line after the start. So it comes after a statement that ends on the
/// first line, and inside the next statement on that line, if that one goes on.
fn heredoc_problem<'tree>(statement: Node<'tree>, source: &str) -> Option<Value<'tree>> {
    let mut starts = Vec::new();
    let mut other_text = None;
    walk_tree(statement, |node| {
        match node.kind() {
            "heredoc_beginning" => starts.push(node),
            "heredoc_body" if starts.pop().is_none() => {
                other_text = other_text.or(Some(node));
            }
            _ => {}
        }
        true
    });
    other_text
        .or_else(|| starts.first().copied())
        .map(|heredoc| {
            Value::Undecodable(
                code_symbols::position(&heredoc, source),
                anyhow!("heredocs are not supported"),
            )
        })
}

/// Decodes `literal`, a quoted string or symbol. Returns `None` when it has an interpolation.
///
/// # Errors
/// Returns an error if [`push_escape`] can't decode an escape, or if the bytes of the string are
/// not UTF-8 text.
///
/// # Panics
/// Panics if `literal` has no quotes, which only a syntax error can leave out.
fn decode_quoted(literal: &Node, source: &str) -> anyhow::Result<Option<String>> {
    let mut cursor = literal.walk();
    if literal
        .named_children(&mut cursor)
        .any(|part| part.kind() == "interpolation")
    {
        return Ok(None);
    }
    let quote = |index| literal.child(index).expect("a string has two quotes");
    let (opening, closing) = (quote(0), quote(literal.child_count() - 1));
    #[expect(
        clippy::string_slice,
        reason = "tree-sitter nodes start and end on whole characters"
    )]
    let content = &source[opening.end_byte()..closing.start_byte()];
    // Ruby reads a CRLF line end in a file as a line feed.
    let content = content.replace("\r\n", "\n");
    let opening = node_text(&opening, source);
    let is_raw = ["'", ":'", "%q", "%s"]
        .iter()
        .any(|start| opening.starts_with(start));
    // In a raw string, a backslash escapes only itself and the quotes. The opening quote is the
    // last character of `%q(`.
    let quotes = [
        opening.chars().next_back(),
        node_text(&closing, source).chars().next(),
    ];
    let mut bytes = Vec::with_capacity(content.len());
    let mut characters = content.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\\' && !is_raw {
            push_escape(&mut characters, &mut bytes)?;
        } else if character == '\\'
            && let Some(escaped) =
                characters.next_if(|&next| next == '\\' || quotes.contains(&Some(next)))
        {
            push_character(escaped, &mut bytes);
        } else {
            push_character(character, &mut bytes);
        }
    }
    code_symbols::string_from_utf8(bytes).map(Some)
}

/// Adds the bytes that an escape stands for to `bytes`. `characters` start right after its
/// backslash. Several escapes can make one character together: `\xc3\xa9` is `é`.
///
/// # Errors
/// Returns an error if the escape stands for no character, or for a control character, such as
/// `\cA`.
fn push_escape(characters: &mut Peekable<Chars>, bytes: &mut Vec<u8>) -> anyhow::Result<()> {
    match code_symbols::escaped_character(characters)? {
        'a' => bytes.push(0x07),
        'b' => bytes.push(0x08),
        't' => bytes.push(b'\t'),
        'n' => bytes.push(b'\n'),
        'v' => bytes.push(0x0b),
        'f' => bytes.push(0x0c),
        'r' => bytes.push(b'\r'),
        'e' => bytes.push(0x1b),
        's' => bytes.push(b' '),
        // A backslash at the end of a line joins the next line to it.
        '\n' => {}
        first @ '0'..='7' => {
            let digits = format!("{first}{}", take_digits(characters, 8, 2));
            bytes.push(low_byte(&digits, 8)?);
        }
        'x' => bytes.push(low_byte(&take_digits(characters, 16, 2), 16)?),
        'u' if characters.next_if_eq(&'{').is_some() => {
            let codes: String = characters.take_while(|&next| next != '}').collect();
            let escape = format!("\\u{{{codes}}}");
            for digits in codes.split_whitespace() {
                push_character(code_symbols::char_from_digits(&escape, digits, 16)?, bytes);
            }
        }
        'u' => {
            let digits = take_digits(characters, 16, 4);
            let escape = format!("\\u{digits}");
            push_character(code_symbols::char_from_digits(&escape, &digits, 16)?, bytes);
        }
        escaped @ ('c' | 'C' | 'M') => bail!("`\\{escaped}` escapes are not supported"),
        escaped => push_character(escaped, bytes),
    }
    Ok(())
}

/// Takes up to `max` digits in `radix` from the start of `characters`.
fn take_digits(characters: &mut Peekable<Chars>, radix: u32, max: usize) -> String {
    iter::from_fn(|| characters.next_if(|next| next.is_digit(radix)))
        .take(max)
        .collect()
}

/// The last 8 bits of the number that `digits` write in `radix`, which is what Ruby keeps of
/// `\400`.
///
/// # Errors
/// Returns an error if `digits` are not a number in `radix`.
fn low_byte(digits: &str, radix: u32) -> anyhow::Result<u8> {
    let [low, ..] = u32::from_str_radix(digits, radix)?.to_le_bytes();
    Ok(low)
}

/// Adds the UTF-8 bytes of `character` to `bytes`.
fn push_character(character: char, bytes: &mut Vec<u8>) {
    bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
}

fn comments_parser() -> impl CommentsParser {
    let ruby_language = tree_sitter_ruby::LANGUAGE.into();
    TreeSitterCommentsParser::new(
        &ruby_language,
        comment_visitor(|node, source_code| {
            if node.kind() != "comment" {
                return None;
            }
            let comment = node_text(node, source_code);
            Some(
                blank_line_marker(comment, &["#"])
                    .unwrap_or_else(|| multiline_comment_processor(comment)),
            )
        }),
    )
}

/// Replaces the `=begin` and `=end` markers of a Ruby multiline comment with the corresponding
/// number of whitespaces, preserving the comment's length.
fn multiline_comment_processor(comment: &str) -> String {
    let mut result = String::with_capacity(comment.len());
    // Replace the leading "=begin" with spaces; any text after it on the same line is content.
    result.push_str("      ");
    // The closing "=end" always starts the comment's last line.
    let last_line_idx = comment
        .rfind('\n')
        .expect("expected '\\n' in a multiline comment")
        + 1;
    #[expect(
        clippy::string_slice,
        reason = "`=begin` is ASCII, and `last_line_idx` follows a `\\n`"
    )]
    result.push_str(&comment[6..last_line_idx]);
    // Replace "=end" with spaces.
    result.push_str("    ");
    #[expect(clippy::string_slice, reason = "`=end` is ASCII")]
    result.push_str(&comment[last_line_idx + 4..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{languages::Comment, position::Position};

    #[test]
    fn parses_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r#"
def main
    # This is a single line comment
    puts "Hello, # this is not a comment"  # This is an inline comment

# This is a multi-line
# comment that spans
# several lines

value = 42  # Comment after code
## RDoc reads this marker as the doc of a method that metaprogramming defines.
"#,
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(3, 5)..Position::new(3, 36),
                    source_range: 14..45,
                    comment_text: "  This is a single line comment".to_string()
                },
                Comment {
                    position_range: Position::new(4, 44)..Position::new(4, 71),
                    source_range: 89..116,
                    comment_text: "  This is an inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(6, 1)..Position::new(6, 23),
                    source_range: 118..140,
                    comment_text: "  This is a multi-line".to_string()
                },
                Comment {
                    position_range: Position::new(7, 1)..Position::new(7, 21),
                    source_range: 141..161,
                    comment_text: "  comment that spans".to_string()
                },
                Comment {
                    position_range: Position::new(8, 1)..Position::new(8, 16),
                    source_range: 162..177,
                    comment_text: "  several lines".to_string()
                },
                Comment {
                    position_range: Position::new(10, 13)..Position::new(10, 33),
                    source_range: 191..211,
                    comment_text: "  Comment after code".to_string()
                },
                Comment {
                    position_range: Position::new(11, 1)..Position::new(11, 79),
                    source_range: 212..290,
                    comment_text: "   RDoc reads this marker as the doc of a method that metaprogramming defines.".to_string()
                },
            ]
        );
    }

    #[test]
    fn preserves_content_of_multiline_comments() {
        let mut comments_parser = comments_parser();

        // The `=begin`/`=end` markers are blanked; everything else — including a `#` and the
        // text after `=begin` — is content and must be preserved.
        let blocks: Vec<Comment> = comments_parser
            .parse(
                r"
=begin rdoc
This mentions # a hash and
pattern ^# stays intact
=end
value = 1
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![Comment {
                position_range: Position::new(2, 1)..Position::new(5, 5),
                source_range: 1..68,
                comment_text:
                    "       rdoc\nThis mentions # a hash and\npattern ^# stays intact\n    "
                        .to_string()
            }]
        );
    }
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, text_of, unresolved, value, values,
    };
    use crate::symbols::{Symbols, SymbolsParser};

    /// The symbols of `source`, a Ruby file.
    fn ruby(source: &str) -> anyhow::Result<Symbols> {
        CodeSymbolsParser::new(&tree_sitter_ruby::LANGUAGE.into(), Ruby).parse(source)
    }

    /// The path of each symbol of `source`, a Ruby file, in document order.
    fn paths(source: &str) -> anyhow::Result<Vec<String>> {
        Ok(values(&ruby(source)?, source)
            .into_iter()
            .map(|(path, _)| path)
            .collect())
    }

    // Modules, classes, methods, constants, variables and the keys of a hash are symbols, at the
    // path of what is around them.
    #[test]
    fn file_with_every_shape_parse_symbols_returns_every_symbol_in_order() -> anyhow::Result<()> {
        let source = r"# frozen_string_literal: true
require 'json'

# Doc.
RETRIES = 3
timeout = 30
$debug = false

def helper(name)
  local = 1
  def inner; end
end

# Doc.
module Billing
  VERSION = [2, 4]
  @cache = {}

  class Invoice < Base
    include Comparable

    MAX_ITEMS = 20 * 1024
    @@limit = (10)
    LABELS = { open: 'Open' }

    def self.find(id) = store[id]

    def find(line)
      @line = line
    end

    class Line; end
  end
end

class Billing::Invoice::Total
  ZERO = 0
end

__END__
AFTER = 1
";

        // <block affects="docs/symbols.md#/Symbols/Ruby">
        assert_eq!(
            symbols(&ruby(source)?, source),
            vec![
                symbol("/RETRIES", "RETRIES = 3", Some("3")),
                symbol("/timeout", "timeout = 30", Some("30")),
                symbol("/$debug", "$debug = false", Some("false")),
                symbol("/helper", text_of(source, "def helper", "\nend")?, None),
                symbol(
                    "/Billing",
                    text_of(source, "module Billing", "\nend")?,
                    None
                ),
                symbol("/Billing/VERSION", "VERSION = [2, 4]", Some("[2, 4]")),
                symbol("/Billing/@cache", "@cache = {}", Some("{}")),
                symbol(
                    "/Billing/Invoice",
                    text_of(source, "class Invoice", "\n  end")?,
                    None
                ),
                symbol(
                    "/Billing/Invoice/MAX_ITEMS",
                    "MAX_ITEMS = 20 * 1024",
                    Some("20 * 1024")
                ),
                symbol("/Billing/Invoice/@@limit", "@@limit = (10)", Some("10")),
                symbol(
                    "/Billing/Invoice/LABELS",
                    "LABELS = { open: 'Open' }",
                    Some("{ open: 'Open' }")
                ),
                symbol("/Billing/Invoice/LABELS/open", "open: 'Open'", Some("Open")),
                symbol(
                    "/Billing/Invoice/self.find",
                    "def self.find(id) = store[id]",
                    None
                ),
                symbol(
                    "/Billing/Invoice/find",
                    text_of(source, "def find(line)", "\n    end")?,
                    None
                ),
                symbol("/Billing/Invoice/Line", "class Line; end", None),
                symbol(
                    "/Billing/Invoice/Total",
                    text_of(source, "class Billing::Invoice::Total", "\nend")?,
                    None
                ),
                symbol("/Billing/Invoice/Total/ZERO", "ZERO = 0", Some("0")),
            ]
        );
        // </block>
        Ok(())
    }

    // `self.` in a path tells a class method from an instance method with the same name.
    #[test]
    fn class_methods_parse_symbols_have_self_in_their_paths() -> anyhow::Result<()> {
        let source = r"
def self.main; end

class User
  def find; end
  def self.find; end
  def User.create; end
  def Other.lost; end

  class << self
    def build; end
    private def check; end

    if RUBY_VERSION > '3'
      def modern; end
    end

    class Error
      def message; end
    end

    module Helpers
      def format; end
    end
  end

  class << other
    def lost; end
  end
end

class Billing::Invoice
  def Invoice.find; end
end
";

        assert_eq!(
            paths(source)?,
            [
                "/self.main",
                "/User",
                "/User/find",
                "/User/self.find",
                "/User/self.create",
                "/User/self.build",
                "/User/self.check",
                "/User/self.modern",
                "/User/Error",
                "/User/Error/message",
                "/User/Helpers",
                "/User/Helpers/format",
                "/Billing/Invoice",
                "/Billing/Invoice/self.find",
            ]
        );
        Ok(())
    }

    // A class whose name has `::` gets the path where Ruby puts the class, which can be outside the
    // module around it.
    #[test]
    fn class_names_with_colons_parse_symbols_have_the_path_that_ruby_gives_them()
    -> anyhow::Result<()> {
        let source = r"
module Billing
  class Tax::Rate; end
  class ::Hash
    A = 1
  end
  class ::Store::Item; end

  module Report
    class Billing::Invoice
      B = 2
      class Line; end
    end
    class Billing
      class Billing::Fee; end
    end
  end

  class self::Lost
    C = 3
  end
end
";

        assert_eq!(
            paths(source)?,
            [
                "/Billing",
                "/Billing/Tax/Rate",
                "/Hash",
                "/Hash/A",
                "/Store/Item",
                "/Billing/Report",
                "/Billing/Invoice",
                "/Billing/Invoice/B",
                "/Billing/Invoice/Line",
                "/Billing/Report/Billing",
                "/Billing/Report/Billing/Fee",
            ]
        );
        Ok(())
    }

    // A method's path has its whole name, with `?`, `!` or `=`. An operator is a name too. Ruby
    // rejects a symbol as the name, so it defines nothing.
    #[test]
    fn method_names_parse_symbols_are_kept_whole() -> anyhow::Result<()> {
        let source = r#"
class Vector
  def empty?; end
  def clear!; end
  def size=(value); end
  def +(other); end
  def /(other); end
  def [](index); end
  def Integer(value); end
  def self.zero?; end
  def :lost; end
  def :"\xff"; end
end
"#;

        assert_eq!(
            paths(source)?,
            [
                "/Vector",
                "/Vector/empty?",
                "/Vector/clear!",
                "/Vector/size=",
                "/Vector/+",
                "/Vector/~1",
                "/Vector/[]",
                "/Vector/Integer",
                "/Vector/self.zero?",
            ]
        );
        Ok(())
    }

    // An assignment defines a name when it gives the name its first value.
    #[test]
    fn assignments_parse_symbols_returns_the_names_they_define() -> anyhow::Result<()> {
        let source = r"
A = B = 5
C ||= 1
@d ||= 2
E = f ||= 3
G = 1, 2
H, I = 1, 2
j += 1
k &&= 1
User::LIMIT = 1
config.size = 1
items['key'] = 1
";

        assert_eq!(
            symbols(&ruby(source)?, source),
            [
                symbol("/A", "A = B = 5", Some("5")),
                symbol("/B", "A = B = 5", Some("5")),
                symbol("/C", "C ||= 1", Some("1")),
                symbol("/@d", "@d ||= 2", Some("2")),
                symbol("/E", "E = f ||= 3", Some("f ||= 3")),
                symbol("/G", "G = 1, 2", Some("1, 2")),
            ]
        );
        Ok(())
    }

    // The keys of a hash are symbols when they are text, however Ruby lets you write them. So are
    // the keys of a hash inside it.
    #[test]
    fn hash_keys_parse_symbols_returns_text_keys_at_any_depth() -> anyhow::Result<()> {
        let source = r#"
STATUSES = {
  # Doc.
  active: 0,
  valid?: 1,
  "past_due": 'Past due',
  :closed => :shut,
  :"on\x2dhold" => 2,
  'a/b' => 3,
  'c'.freeze => 4,
  '' => 5,
  port:,
  nested: {
    deep: ({ er: 6 }.freeze)
  },
}.freeze
"#;

        assert_eq!(
            symbols(&ruby(source)?, source),
            [
                symbol(
                    "/STATUSES",
                    text_of(source, "STATUSES", "\n}.freeze")?,
                    Some(text_of(source, "{\n  # Doc.", "\n}")?)
                ),
                symbol("/STATUSES/active", "active: 0", Some("0")),
                symbol("/STATUSES/valid?", "valid?: 1", Some("1")),
                symbol(
                    "/STATUSES/past_due",
                    r#""past_due": 'Past due'"#,
                    Some("Past due")
                ),
                symbol("/STATUSES/closed", ":closed => :shut", Some("shut")),
                symbol("/STATUSES/on-hold", r#":"on\x2dhold" => 2"#, Some("2")),
                symbol("/STATUSES/a~1b", "'a/b' => 3", Some("3")),
                symbol("/STATUSES/c", "'c'.freeze => 4", Some("4")),
                symbol("/STATUSES/", "'' => 5", Some("5")),
                symbol("/STATUSES/port", "port:", None),
                symbol(
                    "/STATUSES/nested",
                    text_of(source, "nested:", "\n  }")?,
                    Some(text_of(source, "{\n    deep", "\n  }")?)
                ),
                symbol(
                    "/STATUSES/nested/deep",
                    "deep: ({ er: 6 }.freeze)",
                    Some("{ er: 6 }")
                ),
                symbol("/STATUSES/nested/deep/er", "er: 6", Some("6")),
            ]
        );
        Ok(())
    }

    // A key that is not text has no path, and neither does anything under it. The same goes for a
    // hash inside an array or a method call.
    #[test]
    fn other_hash_keys_parse_symbols_are_skipped() -> anyhow::Result<()> {
        let source = r#"
CODES = {
  1 => 'one',
  nil => 2,
  Integer => { lost: 3 },
  "a#{b}" => 4,
  "c#{d}": { lost: 5 },
  "\xff" => { lost: 6 },
  **OTHER,
  list: [{ lost: 7 }],
  made: Report.new({ lost: 8 }),
}
"#;

        assert_eq!(paths(source)?, ["/CODES", "/CODES/list", "/CODES/made"]);
        Ok(())
    }

    // Each name that an assignment gives to a hash has the keys.
    #[test]
    fn hash_with_two_names_parse_symbols_returns_its_keys_under_both() -> anyhow::Result<()> {
        assert_eq!(
            paths("A = @b = { key: 1 } unless DEBUG\n")?,
            ["/A", "/@b", "/A/key", "/@b/key"]
        );
        Ok(())
    }

    // Ruby keeps `:a` and `'a'` as two keys of one hash. They have the same path, so it is
    // ambiguous.
    #[test]
    fn symbol_and_string_key_with_the_same_text_parse_symbols_are_ambiguous() -> anyhow::Result<()>
    {
        let source = "X = { a: 1, 'a' => 2 }\n";

        assert_eq!(
            unresolved(&ruby(source)?, source, "/X/a")?,
            "ambiguous symbol, defined at 1:7, 1:13"
        );
        Ok(())
    }

    // A method call defines nothing, even when it adds a method. Neither does the code in a block.
    #[test]
    fn method_calls_parse_symbols_returns_nothing() -> anyhow::Result<()> {
        let source = r"
Gem::Specification.new do |spec|
  spec.version = '1.0'
  LOST = 1
end

class Report
  attr_accessor :total
  enum :status, { draft: 0 }
  define_method(:name) { 1 }
  alias title name

  class_methods do
    def lost; end
  end

  Point = Struct.new(:x) do
    def lost; end
  end
end
";

        assert_eq!(paths(source)?, ["/Report", "/Report/Point"]);
        Ok(())
    }

    // A definition covers its whole statement: from `private`, and up to the end of a trailing
    // condition. The comment and the `sig` on the lines above it are left out.
    #[test]
    fn definitions_in_a_longer_statement_parse_symbols_cover_all_of_it() -> anyhow::Result<()> {
        let source = r"
class User
  # Doc.
  sig { returns(Integer) }
  private def age; end

  private_class_method def self.load; end

  private memoize def name = 1

  LIMIT = 5 unless defined?(LIMIT)
  TOKEN = ENV['TOKEN'] or abort 'No token'

  def to_s; end if DEBUG
end

class Late
  X = 1
end unless defined?(Late)
";

        assert_eq!(
            symbols(&ruby(source)?, source),
            [
                symbol("/User", text_of(source, "class User", "\nend")?, None),
                symbol("/User/age", "private def age; end", None),
                symbol(
                    "/User/self.load",
                    "private_class_method def self.load; end",
                    None
                ),
                symbol("/User/name", "private memoize def name = 1", None),
                symbol("/User/LIMIT", "LIMIT = 5 unless defined?(LIMIT)", Some("5")),
                symbol(
                    "/User/TOKEN",
                    "TOKEN = ENV['TOKEN'] or abort 'No token'",
                    Some("ENV['TOKEN']")
                ),
                symbol("/User/to_s", "def to_s; end if DEBUG", None),
                symbol(
                    "/Late",
                    text_of(source, "class Late", "defined?(Late)")?,
                    None
                ),
                symbol("/Late/X", "X = 1", Some("1")),
            ]
        );
        Ok(())
    }

    // The branches of `if`, `unless`, `case` and `begin` count, but their conditions don't.
    #[test]
    fn branches_parse_symbols_returns_their_definitions() -> anyhow::Result<()> {
        let source = r"
if (lost = 1)
  IN_IF = 1
elsif lost = 2
  IN_ELSIF = 1
else
  IN_ELSE = 1
end
if DEBUG then IN_THEN = 1 end
unless DEBUG
  IN_UNLESS = 1
end
case lost = 3
when 1
  IN_WHEN = 1
else
  IN_CASE_ELSE = 1
end
case 1
in Integer if (lost = 4)
  IN_IN = 1
end
begin
  IN_BEGIN = 1
rescue Error => lost
  IN_RESCUE = 1
else
  IN_BEGIN_ELSE = 1
ensure
  IN_ENSURE = 1
end
begin
  IN_BEGIN_UNLESS = 1
end unless DEBUG
class User
  if DEBUG
    if VERBOSE
      def log; end
    end
  end
end
";

        assert_eq!(
            paths(source)?,
            [
                "/IN_IF",
                "/IN_ELSIF",
                "/IN_ELSE",
                "/IN_THEN",
                "/IN_UNLESS",
                "/IN_WHEN",
                "/IN_CASE_ELSE",
                "/IN_IN",
                "/IN_BEGIN",
                "/IN_RESCUE",
                "/IN_BEGIN_ELSE",
                "/IN_ENSURE",
                "/IN_BEGIN_UNLESS",
                "/User",
                "/User/log",
            ]
        );
        Ok(())
    }

    // A loop can run its body many times or never, so its definitions don't count.
    #[test]
    fn loops_parse_symbols_skips_their_definitions() -> anyhow::Result<()> {
        let source = r"
while true
  lost = 1
end
until false do
  lost = 1
end
for item in items
  lost = 1
end
loop { lost = 1 }
lost = 1 while true
begin
  lost = 1
end until false
";

        assert_eq!(paths(source)?, Vec::<String>::new());
        Ok(())
    }

    // A class that is opened twice is ambiguous, but its members still resolve.
    #[test]
    fn class_opened_twice_parse_symbols_returns_each_part_and_its_members() -> anyhow::Result<()> {
        let source = r"
class User
  A = 1
end

class User
  B = 2
end
";

        assert_eq!(
            values(&ruby(source)?, source),
            [
                ("/User".to_string(), None),
                value("/User/A", "1"),
                ("/User".to_string(), None),
                value("/User/B", "2"),
            ]
        );
        Ok(())
    }

    /// The value of `X` in `X = <written>`, the only definition of a Ruby file.
    ///
    /// # Panics
    /// Panics if the file gives anything but one symbol with a value.
    fn value_of(written: &str) -> anyhow::Result<String> {
        let source = format!("X = {written}\n");
        let values = values(&ruby(&source)?, &source);
        let [(path, Some(value))] = values.as_slice() else {
            panic!("`{written}` gives {values:?}");
        };
        assert_eq!(path, "/X");
        Ok(value.clone())
    }

    // A string loses its quotes and escapes.
    #[test]
    fn strings_parse_symbols_returns_decoded_values() -> anyhow::Result<()> {
        for (written, expected) in [
            // Only the backslash itself and the quotes can be escaped here.
            (r#"'it\'s \\ a\d \n \"'"#, r#"it's \ a\d \n \""#),
            (r"%q(x\)y (z) \n \()", r"x)y (z) \n ("),
            (r"%q(100\% \q)", r"100\% \q"),
            (r"%q<a\>\)>", r"a>\)"),
            (r"%q|a\|b|", "a|b"),
            ("''", ""),
            (
                r#""\a\b\t\n\v\f\r\e\s\0""#,
                "\u{7}\u{8}\t\n\u{b}\u{c}\r\u{1b} \0",
            ),
            (r#""\q\"\\\#{x}""#, r#"q"\#{x}"#),
            // An octal escape takes up to 3 digits, and only its last 8 bits count.
            (r#""\1018\1011\77\400""#, "A8A1?\0"),
            (r#""\x4g\x41""#, "\u{4}gA"),
            // Two escapes can make one character together.
            (r#""\xc3\xa9""#, "é"),
            (r#""\u00e99\u{1F600 41}\u{ 42  43 }""#, "é9😀ABC"),
            (r#""a#b # {c}""#, "a#b # {c}"),
            (r#"%(a "b" (c) \x41)"#, r#"a "b" (c) A"#),
            (r"%Q[a\]b]", "a]b"),
            // A backslash at the end of a line joins the next line to it.
            ("\"a\\\nb\"", "ab"),
            ("\"a\\\r\nb\"", "ab"),
            // Ruby reads a CRLF line end as a line feed.
            ("'a\r\nb'", "a\nb"),
            ("\"a\r\nb\"", "a\nb"),
            // Ruby joins strings written one after the other.
            ("\"a\" 'b\\n' \\\n  \"c\"", "ab\\nc"),
            (r#"("a")"#, "a"),
        ] {
            assert_eq!(value_of(written)?, expected, "{written}");
        }
        Ok(())
    }

    // A symbol reads like a string, without its colon.
    #[test]
    fn ruby_symbols_parse_symbols_returns_their_names() -> anyhow::Result<()> {
        for (written, expected) in [
            (":admin", "admin"),
            (":valid?", "valid?"),
            (":[]=", "[]="),
            (r#":"past\x2ddue""#, "past-due"),
            (r":'a\n\:'", r"a\n\:"),
            (r"%s(a b\n\s)", r"a b\n\s"),
        ] {
            assert_eq!(value_of(written)?, expected, "{written}");
        }
        Ok(())
    }

    // `.freeze` is not part of a value.
    #[test]
    fn frozen_values_parse_symbols_leaves_out_freeze() -> anyhow::Result<()> {
        for (written, expected) in [
            ("'paid'.freeze", "paid"),
            ("%w[a b].freeze", "%w[a b]"),
            ("('a' \\\n  'b').freeze", "ab"),
            ("('a'.freeze)", "a"),
            ("5.minutes.freeze", "5.minutes"),
            // Only the last call is left out.
            ("'a'.freeze.size", "'a'.freeze.size"),
            ("'a'.dup", "'a'.dup"),
            ("freeze", "freeze"),
        ] {
            assert_eq!(value_of(written)?, expected, "{written}");
        }
        Ok(())
    }

    // Any other value is kept as written.
    #[test]
    fn other_values_parse_symbols_are_kept_as_written() -> anyhow::Result<()> {
        for written in [
            "-1_000",
            "nil",
            "1..5",
            "['a', :b]",
            "[a: 1]",
            "%w[a b]",
            r"/a\d/i",
            "`ls`",
            "?a",
            "'a' + 'b'",
            "(1; 2)",
            "T.let('a', String)",
            "Struct.new(:x)",
            // A value that Ruby works out when it runs the file.
            r#""a#{b}""#,
            r#""a#$b""#,
            r##"'a' "#{b}""##,
            r#":"a#{b}""#,
        ] {
            assert_eq!(value_of(written)?, written);
        }
        Ok(())
    }

    // A string that blockwatch can't decode stops its own path.
    #[test]
    fn undecodable_strings_parse_symbols_makes_their_paths_unreadable() -> anyhow::Result<()> {
        for (written, problem) in [
            (r#""\xff""#, "its bytes are not UTF-8 text"),
            (r#""\ud800""#, r"`\ud800` stands for no character"),
            (
                r#""\u{41 110000}""#,
                r"`\u{41 110000}` stands for no character",
            ),
            (r#""\cA""#, r"`\c` escapes are not supported"),
            (r#""\C-a""#, r"`\C` escapes are not supported"),
            (r#""\M-a""#, r"`\M` escapes are not supported"),
        ] {
            let source = format!("X = {written}\nKEEP = 1\n");
            let symbols = ruby(&source)?;

            assert_eq!(
                unresolved(&symbols, &source, "/X")?,
                decode_error(1, 5, problem),
                "{written}"
            );
            assert_eq!(values(&symbols, &source), [value("/KEEP", "1")]);
        }
        Ok(())
    }

    // A heredoc's text starts on the next line, after the end of the statement. So a definition
    // that ends on the line of a heredoc's start is unreadable. So is one that goes on after the
    // text of a heredoc in front of it.
    #[test]
    fn heredocs_parse_symbols_makes_the_statements_they_follow_unreadable() -> anyhow::Result<()> {
        let source = r"
class Report
  QUERY = <<~SQL
    SELECT 1
  SQL
  FROZEN = <<~SQL.freeze unless DEBUG
    SELECT 2
  SQL
  TYPED = T.let(<<~SQL, String)
    SELECT 3
  SQL
  def query = <<~SQL
    SELECT 4
  SQL
  def run
    db.run(<<~SQL)
      SELECT 5
    SQL
  end
  QUERIES = [<<~SQL, <<~SQL]
    SELECT 6
  SQL
    SELECT 7
  SQL
  NESTED = {
    a: <<~SQL,
      SELECT 8
    SQL
  }
  LINES = { a: [<<~SQL, <<~SQL], b: [
    SELECT 9
  SQL
    SELECT 10
  SQL
    1
  ] }
end
";
        let report = ruby(source)?;

        assert_eq!(
            symbols(&report, source),
            [
                symbol("/Report", text_of(source, "class", "\nend")?, None),
                symbol("/Report/run", text_of(source, "def run", "\n  end")?, None),
                symbol(
                    "/Report/NESTED",
                    text_of(source, "NESTED", "\n  }")?,
                    Some(text_of(source, "{\n    a:", "\n  }")?)
                ),
                symbol(
                    "/Report/LINES",
                    text_of(source, "LINES", "] }")?,
                    Some(text_of(source, "{ a:", "] }")?)
                ),
            ]
        );
        for (name, line, column) in [
            ("QUERY", 3, 11),
            ("FROZEN", 6, 12),
            ("TYPED", 9, 17),
            ("query", 12, 15),
            ("QUERIES", 20, 14),
            ("NESTED/a", 26, 8),
            ("LINES/a", 30, 17),
            ("LINES/b", 30, 38),
        ] {
            assert_eq!(
                unresolved(&report, source, &format!("/Report/{name}"))?,
                decode_error(line, column, "heredocs are not supported"),
                "{name}"
            );
        }
        Ok(())
    }

    // A syntax error stops the paths of the definitions that hold it. The others resolve.
    #[test]
    fn syntax_error_parse_symbols_makes_the_definitions_that_hold_it_unreadable()
    -> anyhow::Result<()> {
        let source = r"
class User
  LIMIT = = 5
  SIZE = 6
end
AFTER = 7
";
        let user = ruby(source)?;

        assert_eq!(
            values(&user, source),
            [value("/User/SIZE", "6"), value("/AFTER", "7")]
        );
        for (path, name) in [("/User", "User"), ("/User/LIMIT", "LIMIT")] {
            assert_eq!(
                unresolved(&user, source, path)?,
                syntax_error(3, 11, name),
                "{path}"
            );
        }
        Ok(())
    }

    // Text that the parser skipped stops each path that it could define.
    #[test]
    fn names_in_skipped_text_parse_symbols_makes_their_paths_unreadable() -> anyhow::Result<()> {
        // The parser skips all of `class << self`, as it has one `end` too many.
        let source = r"
class << self
  def find; end
  def valid?; end
  def clear!; end
  def total=(value); end
  @cache = 1
  @@limit = 1
  $debug = 2 end end
KEEP = 1
";
        let symbols = ruby(source)?;

        assert_eq!(values(&symbols, source), [value("/KEEP", "1")]);
        for name in [
            "find",
            "self.find",
            "valid?",
            "self.valid?",
            "clear!",
            "self.clear!",
            "total=",
            "self.total=",
            "@cache",
            "@@limit",
            "$debug",
        ] {
            assert_eq!(
                unresolved(&symbols, source, &format!("/{name}"))?,
                syntax_error(2, 1, name),
                "{name}"
            );
        }
        Ok(())
    }

    // A skipped key in quotes can have spaces in it.
    #[test]
    fn quoted_key_in_skipped_text_parse_symbols_makes_its_path_unreadable() -> anyhow::Result<()> {
        for quoted in ["'on hold'", r#""on hold""#] {
            let source = format!("X = {{ 'a' => , {quoted} = 2 }}\nKEEP = 1\n");
            let symbols = ruby(&source)?;

            assert_eq!(values(&symbols, &source), [value("/KEEP", "1")]);
            assert_eq!(
                unresolved(&symbols, &source, "/X/on hold")?,
                syntax_error(1, 14, "on hold"),
                "{quoted}"
            );
        }
        Ok(())
    }
}
