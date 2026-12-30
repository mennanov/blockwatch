use crate::languages;
use crate::languages::code_symbols::{self, Definition, NestedWalk, Value};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, node_text, tree_sitter_parser, walk_tree,
};
use crate::position::{Position, character_column_at};
use crate::symbols::{ScalarValue, Symbols, SymbolsBuilder, SymbolsParser};
use anyhow::{Context, anyhow};
use std::borrow::Cow;
use std::ops::Range;
use tree_sitter::{Language, Node, Tree};

/// Returns a [`LanguageParser`] for C, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser())
        .with_symbols(CSymbolsParser::new(&tree_sitter_c::LANGUAGE.into()))
}

/// Finds the names of a C or C++ file: its macros, its variables, functions and types, and the
/// members of each type. The members are fields, nested types and enumerators, but not methods. An
/// enumerator of a plain `enum` outside a type is a name next to the enum too. The names in a
/// namespace sit under each part of its name, but a namespace is not a name itself.
pub(super) struct CSymbolsParser {
    parser: tree_sitter::Parser,
}

impl CSymbolsParser {
    /// A parser for files in `language`, the C or the C++ grammar.
    pub(super) fn new(language: &Language) -> Self {
        let parser = tree_sitter_parser(language);
        Self { parser }
    }
}

impl SymbolsParser for CSymbolsParser {
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        let tree = parse_without_type_macros(source, &mut self.parser)?;
        let definitions = definitions(tree.root_node(), source, &mut self.parser)?;
        Ok(code_symbols::symbols(
            SymbolsBuilder::new(),
            &tree,
            source,
            &definitions,
            &decode_string,
            None,
            &[],
        ))
    }
}

/// The syntax tree of `source`, read as if the macros next to the names of types, such as `API` in
/// `class API Foo {...};`, were not there. Every node has the same place as in `source`. `parser`
/// parses the language of `source`.
///
/// # Errors
/// Returns an error if `parser` fails to parse `source`.
fn parse_without_type_macros(
    source: &str,
    parser: &mut tree_sitter::Parser,
) -> anyhow::Result<Tree> {
    let mut text = fixed_directive_line_ends(source);
    // Without the macro, the parser can find more of them, such as one in the body of the type. Each
    // round removes at least one word, so the loop ends.
    loop {
        let tree = parser
            .parse(text.as_ref(), None)
            .context("failed to parse syntax tree")?;
        let macros = type_macros(tree.root_node(), &text);
        if macros.is_empty() {
            return Ok(tree);
        }
        let mut bytes = text.into_owned().into_bytes();
        for range in macros {
            for byte in &mut bytes[range] {
                // The parser counts the lines, so the line ends in the arguments of a macro stay.
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        text = Cow::Owned(String::from_utf8(bytes).expect("each range covers whole characters"));
    }
}

/// Where the macros next to the names of types are in `source`, each with its arguments. `root` is
/// the root of the syntax tree of `source`.
fn type_macros(root: Node<'_>, source: &str) -> Vec<Range<usize>> {
    let mut macros = Vec::new();
    walk_tree(root, |node| {
        macros.extend(text_around_type_name(node, source));
        true
    });
    macros
}

/// Whether `function` is a function, and not a type such as `class API Foo {...}`, which the grammar
/// takes for a function `Foo` that returns `class API`.
fn is_real_function(function: Node<'_>) -> bool {
    function
        .child_by_field_name("declarator")
        // In `struct ALIGN(sizeof(int)) Foo {...}`, `sizeof(int)` looks like a function.
        .filter(|declarator| declarator.kind() != "parenthesized_declarator")
        .and_then(declared_name)
        .is_some_and(|(_, is_function)| is_function)
}

/// The text before and after the name of a type that the grammar can't read because of a macro, if
/// `specifier` is the start of one. The text holds the macros with their arguments, and any comments
/// and attributes between them. `source` is the text of the file.
fn text_around_type_name(specifier: Node<'_>, source: &str) -> Vec<Range<usize>> {
    let is_specifier = matches!(
        specifier.kind(),
        "class_specifier" | "struct_specifier" | "union_specifier" | "enum_specifier"
    );
    let Some(first_name) = specifier
        .child_by_field_name("name")
        .filter(|_| is_specifier)
    else {
        return Vec::new();
    };
    let head = TypeHead::new(source, first_name.start_byte());
    match (head.words.as_slice(), head.name()) {
        ([first, .., last], Some(name)) if is_type_with_macro(specifier, &head) => {
            vec![
                first.range.start..name.range.start,
                name.range.end..last.range.end,
            ]
        }
        _ => Vec::new(),
    }
}

/// The text between the keyword of a type and its body, such as `API Foo : public Base` in
/// `class API Foo : public Base {...}`.
struct TypeHead<'source> {
    /// The name of the type and the macros around it, in document order.
    words: Vec<HeadWord<'source>>,
    /// The text after the words, such as `: public Base {`.
    rest: &'source str,
}

/// The name of a type, or a macro next to it.
struct HeadWord<'source> {
    text: &'source str,
    /// Where the word is in the file, with its arguments.
    range: Range<usize>,
    has_arguments: bool,
}

impl HeadWord<'_> {
    /// Whether the word looks like a macro: it has arguments, is in capital letters, or starts with
    /// `__`, as in `__packed`.
    fn is_macro(&self) -> bool {
        self.has_arguments || self.text.starts_with("__") || is_upper_case(self.text)
    }
}

impl<'source> TypeHead<'source> {
    /// Reads the head whose first word starts at `start` in `source`.
    fn new(source: &'source str, start: usize) -> Self {
        // No real head is longer. Without a limit, each type in a broken file could search the rest
        // of the file.
        const MAX_LEN: usize = 1024;
        let end = source.floor_char_boundary(start + MAX_LEN);
        let mut rest = source.get(start..end).unwrap_or_default();
        let mut words = Vec::new();
        loop {
            rest = skip_spaces_comments_and_attributes(rest);
            let after_word = rest.trim_start_matches(is_word_character);
            let text = rest.strip_suffix(after_word).unwrap_or_default();
            if text.is_empty() {
                return Self { words, rest };
            }
            let after_arguments = skip_arguments(after_word);
            // In `class Foo final`, `final` is a keyword.
            if text != "final" {
                words.push(HeadWord {
                    text,
                    range: end - rest.len()..end - after_arguments.len(),
                    has_arguments: after_arguments.len() < after_word.len(),
                });
            }
            rest = after_arguments;
        }
    }

    /// The name of the type. It is the last word that doesn't look like a macro. If all of them do,
    /// it is the last one without arguments, as in `class API JSON`.
    fn name(&self) -> Option<&HeadWord<'source>> {
        self.words
            .iter()
            .rfind(|word| !word.is_macro())
            .or_else(|| self.words.iter().rfind(|word| !word.has_arguments))
    }
}

/// Whether `specifier` is the start of a type, maybe with macros next to its name, and not of a
/// variable such as `struct point p;`. `head` is the text after its keyword.
fn is_type_with_macro(specifier: Node<'_>, head: &TypeHead) -> bool {
    let (Some(parent), Some(first), Some(last)) =
        (specifier.parent(), head.words.first(), head.words.last())
    else {
        return false;
    };
    match parent.kind() {
        "function_definition" => return !is_real_function(parent),
        "declaration" | "field_declaration" | "type_definition" | "ERROR" => {}
        _ => return false,
    }
    let mut cursor = specifier.walk();
    let is_class = specifier.kind() == "class_specifier";
    let is_enum = specifier.kind() == "enum_specifier";
    // `enum class` always starts a type, never a variable.
    let is_enum_class = is_enum
        && specifier
            .children(&mut cursor)
            .any(|child| matches!(child.kind(), "class" | "struct"));
    // `const struct point p{};` and `static class Foo foo;` are variables.
    let has_qualifier = parent.start_byte() != specifier.start_byte();
    match head.rest.chars().next() {
        _ if is_enum_class => true,
        // `class Foo foo(1);` is a variable.
        _ if last.has_arguments => false,
        // `Foo::origin` is a variable that a type declares.
        Some(':') if head.rest.starts_with("::") => false,
        // In `enum mode m : 3;`, the number is the width of a field.
        Some(':') if is_enum => head
            .rest
            .trim_start_matches(|character: char| {
                is_word_character(character) || character.is_whitespace() || character == ':'
            })
            .starts_with('{'),
        Some(':') => true,
        Some('{') if parent.kind() == "type_definition" || has_members(head.rest) => true,
        Some('{') if head.words.iter().any(|word| word.has_arguments) => true,
        Some('{') if has_qualifier => false,
        Some('{') if is_enum => head.words.iter().any(HeadWord::is_macro),
        // `struct RECT r{0, 0};` is a variable.
        Some('{') => is_upper_case(first.text) && is_empty_body(head.rest),
        // `struct DATE_TBL table;` and `class Widget widget;` are variables.
        Some(';') => is_class && !has_qualifier && first.is_macro(),
        _ => false,
    }
}

/// Whether the `{...}` at the start of `text` is empty.
fn is_empty_body(text: &str) -> bool {
    text.strip_prefix('{')
        .is_some_and(|body| body.trim_start().starts_with('}'))
}

/// Whether the `{...}` at the start of `text` holds a declaration, such as `{ int x; }`, and not
/// values, such as `{0, 0}`.
fn has_members(text: &str) -> bool {
    let mut depth = 0_usize;
    for character in text.chars() {
        match character {
            '{' => depth += 1,
            '}' if depth <= 1 => return false,
            '}' => depth -= 1,
            ';' => return true,
            _ => {}
        }
    }
    false
}

/// `text` without the spaces, comments and `[[...]]` attributes at its start.
fn skip_spaces_comments_and_attributes(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some((_, after)) = [("/*", "*/"), ("//", "\n"), ("[[", "]]")]
        .iter()
        .find_map(|(open, close)| rest.strip_prefix(open)?.split_once(close))
    {
        rest = after.trim_start();
    }
    rest
}

/// `text` without the `(...)` at its start and the spaces before it. Returns `text` as it is when it
/// has none, or when the `)` is missing.
fn skip_arguments(text: &str) -> &str {
    let arguments = text.trim_start();
    if !arguments.starts_with('(') {
        return text;
    }
    let mut depth = 0_usize;
    let mut in_string = false;
    for (index, character) in arguments.char_indices() {
        match character {
            '"' => in_string = !in_string,
            _ if in_string => {}
            '(' => depth += 1,
            ')' if depth == 1 => return arguments.get(index + 1..).unwrap_or_default(),
            ')' => depth -= 1,
            _ => {}
        }
    }
    text
}

/// Whether `character` can be part of a name.
fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// Whether `name` is in capital letters, such as `API_2`. A single letter isn't enough, as it is
/// often the name of a type.
fn is_upper_case(name: &str) -> bool {
    name.chars().nth(1).is_some()
        && name.contains(char::is_uppercase)
        && !name.contains(char::is_lowercase)
}

/// `source` with the end of each line of a preprocessor directive changed, where the grammar
/// would read on into the next line. A `/` at the end, other than the `/` of a `*/`, becomes
/// `_`. The spaces and tabs before the line end move after it. Every other byte keeps its place.
fn fixed_directive_line_ends(source: &str) -> Cow<'_, str> {
    // The grammar reads a `/` and the line end after it as part of a macro's body, so
    // `#define A 1 // https://a.b/` would take in the next line, and the macro on it. A space
    // after an empty macro, as in `#define GUARD_H `, does the same.
    let mut text = Cow::Borrowed(source);
    let mut in_directive = false;
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let code = content.trim_end_matches([' ', '\t']);
        in_directive = in_directive || code.trim_start().starts_with('#');
        if in_directive && code.ends_with('/') && !code.ends_with("*/") {
            let slash = start + code.len() - 1;
            text.to_mut().replace_range(slash..=slash, "_");
        }
        let spaces = content.strip_prefix(code).unwrap_or_default();
        let line_end = line.strip_prefix(content).unwrap_or_default();
        if in_directive && !spaces.is_empty() {
            let spaces_start = start + code.len();
            text.to_mut().replace_range(
                spaces_start..start + line.len(),
                &format!("{line_end}{spaces}"),
            );
        }
        // A backslash at the end of a line continues the directive on the next one.
        in_directive = in_directive && code.ends_with('\\');
        start += line.len();
    }
    text
}

/// The definitions in `root`, the root of a C or C++ file's syntax tree. The macros come last.
/// `source` is the text of the file, and `parser` parses its language.
///
/// # Errors
/// Returns an error if `parser` fails to parse the body of a macro.
fn definitions<'tree>(
    root: Node<'tree>,
    source: &str,
    parser: &mut tree_sitter::Parser,
) -> anyhow::Result<Vec<Definition<'tree>>> {
    let mut definitions = code_symbols::nested_definitions(root, |body, parents, walk| {
        push_members(body, parents, source, walk);
    });
    // The preprocessor keeps a macro until the end of the file, wherever it is defined. So a macro
    // inside a type or a function is a top-level name too.
    let mut macros = Vec::new();
    walk_tree(root, |node| {
        let is_macro = matches!(node.kind(), "preproc_def" | "preproc_function_def");
        if is_macro {
            macros.push(node);
        }
        !is_macro
    });
    for node in macros {
        definitions.extend(macro_definition(node, source, parser)?);
    }
    Ok(definitions)
}

/// Adds to `walk` the definitions in `body`, which is the root of a file or the body of a namespace
/// or a type, and each body in it. `parents` are the names of the namespaces and types that `body`
/// sits in, outermost first, and `source` is the text of the file.
fn push_members<'tree>(
    body: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    for (member, start) in members(body) {
        match member.kind() {
            "namespace_definition" => push_namespace(member, parents, walk),
            "enumerator" => push_enumerator(member, parents, walk),
            "field_declaration" => push_fields(member, parents, source, walk),
            "declaration" => push_declaration(member, start, parents, source, walk),
            "type_definition" => push_typedef(member, start, parents, source, walk),
            "function_definition" => push_function(member, start, parents, walk),
            "struct_specifier" | "union_specifier" | "class_specifier" | "enum_specifier" => {
                push_type(member, start, parents, walk);
                push_unnamed_type(member, parents, walk);
            }
            "alias_declaration" => push_alias(member, start, parents, source, walk),
            _ => {}
        }
    }
}

/// The nodes directly in `body`, in any order, each with the byte where its definition starts. The
/// nodes in a `template <...>`, an `extern "C"` or a branch of an `#if` count as directly in `body`.
fn members(body: Node<'_>) -> impl Iterator<Item = (Node<'_>, usize)> {
    let mut cursor = body.walk();
    // Each node comes with the start of the `template <...>` or `extern "C"` it is in, if any, as
    // its definition starts there.
    let mut pending: Vec<(Node, Option<usize>)> = body
        .children(&mut cursor)
        .map(|node| (node, None))
        .collect();
    std::iter::from_fn(move || {
        while let Some((node, wrapper_start)) = pending.pop() {
            let start = wrapper_start.unwrap_or_else(|| node.start_byte());
            let children_start = match node.kind() {
                "template_declaration" | "linkage_specification" => Some(start),
                "declaration_list" | "preproc_if" | "preproc_ifdef" | "preproc_else"
                | "preproc_elif" | "preproc_elifdef" => None,
                _ => return Some((node, start)),
            };
            pending.extend(
                node.children(&mut cursor)
                    .map(|child| (child, children_start)),
            );
        }
        None
    })
}

/// Adds to `walk` the body of `namespace`, which sits inside `parents`. Each part of a name such as
/// `a::b` is a parent of the names in the body. A namespace without a name adds no parent, as code
/// uses the names in it without a prefix.
fn push_namespace<'tree>(
    namespace: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    let Some(body) = namespace.child_by_field_name("body") else {
        return;
    };
    let mut parents = parents.to_vec();
    if let Some(name) = namespace.child_by_field_name("name") {
        walk_tree(name, |node| {
            if node.kind() == "namespace_identifier" {
                parents.push(node);
            }
            true
        });
    }
    push_namespace_error(namespace, &parents, walk);
    walk.add_body(body, parents);
}

/// Adds to `walk` an unreadable name inside `parents`, the parents of the names in `namespace`, when
/// the name or the `}` of `namespace` is not complete.
fn push_namespace_error<'tree>(
    namespace: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    // Without its `}`, the namespace takes in the names after it. With an error in its name, the
    // names in it get a wrong path. A namespace has no definition that could hold the error, so an
    // unreadable name stands for it. It is the keyword, as nothing in the file can have that name.
    let mut cursor = namespace.walk();
    let keyword = namespace
        .children(&mut cursor)
        .find(|child| child.kind() == "namespace");
    let bad_name = namespace
        .child_by_field_name("name")
        .filter(Node::has_error);
    let error = bad_name.or_else(|| {
        let body = namespace.child_by_field_name("body")?;
        let mut cursor = body.walk();
        body.children(&mut cursor).find(Node::is_missing)
    });
    if let (Some(error), Some(keyword)) = (error, keyword) {
        walk.add_definition(parents, keyword, error.byte_range(), None);
    }
}

/// Adds to `walk` the definition of `enumerator`, such as `GREEN = 2`, inside `parents`.
fn push_enumerator<'tree>(
    enumerator: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    // The grammar has no `#define` in an enum. In an `#if`, it can skip the `#define` of
    // `#define N 3` and read `N` as an enumerator. So an error right before an enumerator is part
    // of it.
    let start = enumerator
        .prev_sibling()
        .filter(Node::is_error)
        .unwrap_or(enumerator)
        .start_byte();
    if let Some(name) = enumerator.child_by_field_name("name") {
        let value = enumerator.child_by_field_name("value");
        walk.add_definition(parents, name, start..enumerator.end_byte(), value);
    }
}

/// Adds to `walk` the definition of `alias`, such as `using Alias = int;`, which starts at `start`
/// inside `parents`, and the body of the type in it. `source` is the text of the file.
fn push_alias<'tree>(
    alias: Node<'tree>,
    start: usize,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let (Some(name), Some(aliased)) = (
        alias.child_by_field_name("name"),
        alias.child_by_field_name("type"),
    ) else {
        return;
    };
    // In `using Ptr = struct {...} *;`, `Ptr` is a pointer, so it has no members.
    let is_type = aliased.child_by_field_name("declarator").is_none();
    push_type_names(
        aliased.child_by_field_name("type"),
        &[(name, is_type)],
        start..alias.end_byte(),
        parents,
        source,
        walk,
    );
}

/// Adds to `walk` the definitions of `declaration`, such as `int x = 0, y;` in the type that
/// `parents` lead to: the type it defines, if any, and each field. A method gives none. `source` is
/// the text of the file.
fn push_fields<'tree>(
    declaration: Node<'tree>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let fields = fields(declaration);
    if fields.is_empty()
        && let Some(specifier) = declaration.child_by_field_name("type")
    {
        push_unnamed_type(specifier, parents, walk);
    }
    let variables = fields
        .into_iter()
        .filter_map(|field| match declared_name(field.declarator)? {
            (name, false) => Some(Definition::new(
                parents.to_vec(),
                name,
                field.range,
                field.value,
            )),
            (_, true) => None,
        })
        .collect();
    push_variables(declaration, variables, parents, source, walk);
}

/// One part of a declaration in a type, such as `y = 1` in `int x, y = 1;`.
struct Field<'tree> {
    /// The name with what surrounds it, such as `*next`. It can declare a method too.
    declarator: Node<'tree>,
    /// The default value, if any.
    value: Option<Node<'tree>>,
    /// Where the definition is. A field that is the only one covers the whole declaration.
    range: Range<usize>,
}

/// The fields and methods that `declaration` declares, in document order. A declaration of only a
/// type, such as `struct S {...};`, gives none.
fn fields(declaration: Node<'_>) -> Vec<Field<'_>> {
    let mut fields: Vec<Field> = Vec::new();
    let mut cursor = declaration.walk();
    for (index, child) in (0..).zip(declaration.children(&mut cursor)) {
        let role = declaration.field_name_for_child(index);
        if role == Some("declarator") {
            fields.push(Field {
                declarator: child,
                value: None,
                range: child.byte_range(),
            });
        } else if let Some(field) = fields.last_mut() {
            // The value and the bit width of a field are not in its declarator, but right after it.
            if role == Some("default_value") {
                field.value = Some(child);
                field.range.end = child.end_byte();
            } else if child.kind() == "bitfield_clause" {
                field.range.end = child.end_byte();
            }
        }
    }
    if let [only] = fields.as_mut_slice() {
        only.range = declaration.byte_range();
    }
    fields
}

/// Adds to `walk` the definitions of `declaration`, such as `static const int E = 7;`, which starts
/// at `start` inside `parents`: the type it defines, if any, and each name it declares. `source` is
/// the text of the file.
fn push_declaration<'tree>(
    declaration: Node<'tree>,
    start: usize,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut variables = Vec::new();
    let mut cursor = declaration.walk();
    let is_extern = declaration.children(&mut cursor).any(|child| {
        child.kind() == "storage_class_specifier"
            && child
                .child(0)
                .is_some_and(|keyword| keyword.kind() == "extern")
    });
    let declarators: Vec<Node> = declaration
        .children_by_field_name("declarator", &mut cursor)
        .collect();
    for (declarator, range) in code_symbols::part_ranges(start..declaration.end_byte(), declarators)
    {
        let Some((name, is_function)) = declared_name(declarator) else {
            continue;
        };
        let value = match declarator.kind() {
            "init_declarator" => declarator.child_by_field_name("value"),
            _ => None,
        };
        // Without a value, a function or an `extern` variable is defined elsewhere.
        if value.is_none() && (is_function || is_extern) {
            continue;
        }
        variables.push(Definition::new(parents.to_vec(), name, range, value));
    }
    push_variables(declaration, variables, parents, source, walk);
}

/// Adds to `walk` the definitions `variables`, the names that `declaration` declares inside
/// `parents`, and the type that it defines, if any. In `struct foo {...} foo;`, the type and the
/// variable make one definition. `source` is the text of the file.
fn push_variables<'tree>(
    declaration: Node<'tree>,
    mut variables: Vec<Definition<'tree>>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    if let Some(specifier) = declaration.child_by_field_name("type") {
        let type_name = defined_type_name(specifier);
        let type_text = type_name.map(|name| node_text(&name, source));
        let same_name = variables.iter_mut().find(|variable| {
            variable
                .names
                .iter()
                .any(|name| Some(node_text(name, source)) == type_text)
        });
        match same_name {
            Some(variable) => {
                variable.range.start = variable.range.start.min(specifier.start_byte());
                push_type_body(specifier, type_name.as_slice(), parents, walk);
            }
            None => push_type(specifier, specifier.start_byte(), parents, walk),
        }
    }
    walk.definitions.extend(variables);
}

/// Adds to `walk` the definition of `typedef`, which starts at `start` inside `parents`, and the
/// body of the type in it. Its names, such as `foo` and `foo_t` in
/// `typedef struct foo {...} foo_t;`, make one definition. `source` is the text of the file.
fn push_typedef<'tree>(
    typedef: Node<'tree>,
    start: usize,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut cursor = typedef.walk();
    let aliases: Vec<(Node, bool)> = typedef
        .children_by_field_name("declarator", &mut cursor)
        .filter_map(|declarator| {
            let (name, _) = declared_name(declarator)?;
            // In `typedef enum {...} mode, *mode_ptr;`, `mode_ptr` is a pointer, so it has no
            // members. An attribute, as in `mode [[deprecated]]`, leaves `mode` a name of the type.
            let is_type = matches!(
                declarator.kind(),
                "type_identifier" | "attributed_declarator"
            );
            Some((name, is_type))
        })
        .collect();
    push_type_names(
        typedef.child_by_field_name("type"),
        &aliases,
        start..typedef.end_byte(),
        parents,
        source,
        walk,
    );
}

/// Adds to `walk` one definition at `range` inside `parents`, with the name of the type that
/// `specifier` defines, if any, and the names in `aliases`. Also adds the body of the type, inside
/// its name and inside each alias that comes with `true`, which stands for the type itself and not
/// for a pointer to it. `source` is the text of the file.
fn push_type_names<'tree>(
    specifier: Option<Node<'tree>>,
    aliases: &[(Node<'tree>, bool)],
    range: Range<usize>,
    parents: &[Node<'tree>],
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut type_names: Vec<Node> = specifier.and_then(defined_type_name).into_iter().collect();
    let mut names = type_names.clone();
    for &(name, is_type) in aliases {
        // `typedef struct foo {...} foo;` writes one name twice, for one type.
        let text = node_text(&name, source);
        if names.iter().any(|other| node_text(other, source) == text) {
            continue;
        }
        names.push(name);
        if is_type {
            type_names.push(name);
        }
    }
    if !names.is_empty() {
        walk.definitions.push(Definition {
            parents: parents.to_vec(),
            names,
            range,
            value: None,
        });
    }
    if let Some(specifier) = specifier {
        push_type_body(specifier, &type_names, parents, walk);
    }
}

/// Adds to `walk` the definition of `function`, which starts at `start` inside `parents`, unless
/// it is a method, or its name is not an identifier, such as `Foo::bar` or `operator==`. The grammar
/// also reads `TEST(Suite, Case) {...}`, a call of a macro, as a function without a return type.
fn push_function<'tree>(
    function: Node<'tree>,
    start: usize,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    if !is_type(parents)
        && function.child_by_field_name("type").is_some()
        && let Some((name, _)) = function
            .child_by_field_name("declarator")
            .and_then(declared_name)
    {
        walk.add_definition(parents, name, start..function.end_byte(), None);
    }
}

/// Adds to `walk` the definition of `specifier`, a type that starts at `start` inside `parents`,
/// and its body. A type without a body, such as `struct foo` in `struct foo *p;`, adds nothing.
fn push_type<'tree>(
    specifier: Node<'tree>,
    start: usize,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    let name = defined_type_name(specifier);
    if let Some(name) = name {
        walk.add_definition(parents, name, start..specifier.end_byte(), None);
    }
    push_type_body(specifier, name.as_slice(), parents, walk);
}

/// Adds to `walk` the body of `specifier` inside `parents`, when it is a struct, union or class
/// without a name. No variable has this type, so code reads the `a` in
/// `struct S { union { int a; }; }` as `s.a`.
fn push_unnamed_type<'tree>(
    specifier: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    if specifier.kind() != "enum_specifier"
        && specifier.child_by_field_name("name").is_none()
        && let Some(body) = specifier.child_by_field_name("body")
    {
        walk.add_body(body, parents.to_vec());
    }
}

/// Whether the innermost of `parents` is a type.
fn is_type(parents: &[Node]) -> bool {
    parents
        .last()
        .is_some_and(|name| name.kind() == "type_identifier")
}

/// Adds to `walk` the body of the type `specifier`, if it has one, inside each of `type_names`, the
/// names of that type. The type sits inside `parents`. The body of a plain `enum` is added inside
/// `parents` too, unless the enum has a name and sits in another type.
fn push_type_body<'tree>(
    specifier: Node<'tree>,
    type_names: &[Node<'tree>],
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    let Some(body) = specifier.child_by_field_name("body") else {
        return;
    };
    for name in type_names {
        walk.add_body(body, [parents, &[*name]].concat());
    }
    // C++ keeps the enumerators of an `enum class` or `enum struct` inside the type, as `Mode::A`.
    let mut cursor = specifier.walk();
    let is_plain_enum = specifier.kind() == "enum_specifier"
        && !specifier
            .children(&mut cursor)
            .any(|child| matches!(child.kind(), "class" | "struct"));
    // Inside another type, the enumerators of a named enum would mix with the fields of that type.
    if is_plain_enum && (type_names.is_empty() || !is_type(parents)) {
        walk.add_body(body, parents.to_vec());
    }
}

/// The name of the type that `specifier` defines, or `None` when it has no body, such as
/// `struct foo` in `struct foo *p;`, or no plain name.
fn defined_type_name(specifier: Node<'_>) -> Option<Node<'_>> {
    specifier.child_by_field_name("body")?;
    specifier
        .child_by_field_name("name")
        .filter(|name| name.kind() == "type_identifier")
}

/// The identifier that `declarator` declares, such as `p` in `*p = 0`, and whether it declares a
/// function. Returns `None` for a name that is not an identifier, such as `Foo::bar`.
fn declared_name(mut declarator: Node<'_>) -> Option<(Node<'_>, bool)> {
    let mut is_function = false;
    loop {
        match declarator.kind() {
            "identifier" | "type_identifier" | "field_identifier" => {
                return Some((declarator, is_function));
            }
            "function_declarator" => is_function = true,
            // In `(*f)(int)`, the parentheses make `f` a pointer to a function. In
            // `f [[noreturn]] (void)`, the attribute leaves `f` a function.
            "parenthesized_declarator" | "attributed_declarator" => {}
            "init_declarator"
            | "pointer_declarator"
            | "array_declarator"
            | "reference_declarator" => is_function = false,
            _ => return None,
        }
        declarator = match declarator.child_by_field_name("declarator") {
            Some(inner) => inner,
            // `(*f)`, `&r` and `x [[maybe_unused]]` don't give their inner declarator a field. It
            // is their first child, or comes after the `__stdcall` in `(__stdcall *f)`.
            None => {
                let mut cursor = declarator.walk();
                declarator
                    .named_children(&mut cursor)
                    .find(|child| !child.is_extra() && child.kind() != "ms_call_modifier")?
            }
        };
    }
}

/// The definition of `node`, a `#define`, or `None` when the grammar found no name. `parser`
/// parses the language of `source`.
///
/// # Errors
/// Returns an error if `parser` fails to parse the macro's body.
fn macro_definition<'tree>(
    node: Node<'tree>,
    source: &str,
    parser: &mut tree_sitter::Parser,
) -> anyhow::Result<Option<Definition<'tree>>> {
    let Some(name) = node.child_by_field_name("name") else {
        return Ok(None);
    };
    let value = match node.kind() {
        // A macro with parameters is code, not a value.
        "preproc_function_def" => None,
        _ => Some(macro_value(node, name, source, parser)?),
    };
    // The node holds the line end after the macro.
    let end = node.start_byte() + node_text(&node, source).trim_end().len();
    Ok(Some(Definition {
        parents: Vec::new(),
        names: vec![name],
        range: node.start_byte()..end,
        value,
    }))
}

/// What a macro's body is parsed after, so that it parses as the value of a variable.
const MACRO_PREFIX: &str = "int x = ";

/// The value of `node`, a `#define` of `name` without parameters, in `source`: its body, read as
/// the value of a variable. `parser` parses the language of `source`.
///
/// # Errors
/// Returns an error if `parser` fails to parse the body.
fn macro_value<'tree>(
    node: Node<'tree>,
    name: Node<'tree>,
    source: &str,
    parser: &mut tree_sitter::Parser,
) -> anyhow::Result<Value<'tree>> {
    let Some(body) = node.child_by_field_name("value") else {
        return Ok(Value::Read(ScalarValue {
            text: String::new(),
            byte_range: name.end_byte()..name.end_byte(),
        }));
    };
    // The grammar keeps the body as one token. As the value of a variable, its strings,
    // parentheses and comments parse as they do in code.
    let body_text = node_text(&body, source);
    let text = format!("{MACRO_PREFIX}{body_text}\n;");
    let tree = parser
        .parse(&text, None)
        .context("failed to parse syntax tree")?;
    let root = tree.root_node();
    let written = written_body(body_text, root);
    // A body that is not one value, such as `static inline`, or that the grammar can't read,
    // such as an unclosed string, is kept as written.
    let initializer = root
        .child(0)
        .and_then(|declaration| declaration.child_by_field_name("declarator"))
        .and_then(|declarator| declarator.child_by_field_name("value"))
        .filter(|value| {
            !root.has_error() && value.end_byte() == MACRO_PREFIX.len() + written.len()
        });
    Ok(match initializer {
        Some(initializer) => initializer_value(initializer, &text, body, source),
        None => Value::Read(ScalarValue {
            text: written.to_string(),
            byte_range: body.start_byte()..body.start_byte() + written.len(),
        }),
    })
}

/// `body_text`, the body of a macro, without the `//` comment at its end and the backslashes that
/// continue it onto the next lines. `root` is the root of the body parsed after
/// [`MACRO_PREFIX`].
fn written_body<'a>(body_text: &'a str, root: Node) -> &'a str {
    let mut written = body_text.trim_end();
    if let Some(comment) = root
        .descendant_for_byte_range(
            MACRO_PREFIX.len() + written.len() - 1,
            MACRO_PREFIX.len() + written.len(),
        )
        .filter(|last| last.kind() == "comment")
    {
        #[expect(
            clippy::string_slice,
            reason = "tree-sitter nodes start on whole characters"
        )]
        let before = body_text[..comment.start_byte() - MACRO_PREFIX.len()].trim_end();
        written = before;
    }
    // A backslash can continue the body onto a line that holds only a comment.
    while let Some(continued) = written.strip_suffix('\\') {
        written = continued.trim_end();
    }
    written
}

/// The value of `initializer`, the value in `text`, which is the macro body `body` parsed after
/// [`MACRO_PREFIX`]. Its positions are where the body is in `source`.
fn initializer_value<'tree>(
    initializer: Node,
    text: &str,
    body: Node<'tree>,
    source: &str,
) -> Value<'tree> {
    let in_file = |at: usize| body.start_byte() + at - MACRO_PREFIX.len();
    match code_symbols::node_value(initializer, text, &decode_string) {
        Ok(value) => Value::Read(ScalarValue {
            text: value.text,
            byte_range: in_file(value.byte_range.start)..in_file(value.byte_range.end),
        }),
        Err((string, error)) => {
            // The body starts on the macro's line, so the rows of `text` count from there.
            let line = body.start_position().row + string.start_position().row + 1;
            let at = in_file(string.start_byte());
            Value::Undecodable(Position::new(line, character_column_at(source, at)), error)
        }
    }
}

/// Decodes a C or C++ string literal, or several written one after the other, which C joins.
/// Returns `None` for any other node, and for strings that are not narrow text, such as `L"w"`.
///
/// # Errors
/// Returns an error if an escape is not one C has, stands for no character, doesn't fit in a
/// byte, or makes bytes that are not UTF-8 text.
fn decode_string(node: &Node, source: &str) -> anyhow::Result<Option<String>> {
    match node.kind() {
        "concatenated_string" => code_symbols::decode_concatenated(node, source, &decode_string),
        // The prefix and the opening quote make one token, such as `u8"`.
        "string_literal" => match node.child(0).map(|open| open.kind()) {
            Some("\"" | "u8\"") => code_symbols::decode_bytes(node, source, push_escape).map(Some),
            _ => Ok(None),
        },
        "raw_string_literal" => match node.child(0).map(|open| open.kind()) {
            // C++ reads a `\r\n` line end as `\n`, in a raw string too. A lone `\r` stays.
            Some("R\"" | "u8R\"") => Ok(code_symbols::child(*node, "raw_string_content")
                .map(|content| node_text(&content, source).replace("\r\n", "\n"))),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Adds the bytes that `escape`, such as `\n` or `\x41`, stands for to `bytes`. The grammar
/// gives `\x` one to four hex digits, `\u` four and `\U` eight.
///
/// # Errors
/// Returns an error if `escape` is not one C has, stands for no character, or doesn't fit in a
/// byte.
fn push_escape(escape: &str, bytes: &mut Vec<u8>) -> anyhow::Result<()> {
    let not_an_escape = || anyhow!("`{escape}` is not an escape in a C string");
    let byte = |digits: &str, radix: u32| {
        u32::from_str_radix(digits, radix)
            .ok()
            .and_then(|number| u8::try_from(number).ok())
            .ok_or_else(|| anyhow!("`{escape}` doesn't fit in a byte"))
    };
    let rest = escape.strip_prefix('\\').ok_or_else(not_an_escape)?;
    let mut characters = rest.chars();
    let first = characters.next().ok_or_else(not_an_escape)?;
    let digits = characters.as_str();
    match first {
        // The grammar also reads `\8` and `\9` as escapes.
        '0'..='9' if rest.chars().all(|c| matches!(c, '0'..='7')) => bytes.push(byte(rest, 8)?),
        'x' => bytes.push(byte(digits, 16)?),
        'u' | 'U' => {
            let character = code_symbols::char_from_digits(escape, digits, 16)?;
            bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
        }
        // A backslash at the end of a line joins the next line to it.
        '\n' => {}
        _ => bytes.push(match first {
            'a' => 0x07,
            'b' => 0x08,
            'f' => 0x0c,
            'n' => b'\n',
            'r' => b'\r',
            't' => b'\t',
            'v' => 0x0b,
            '\\' => b'\\',
            '\'' => b'\'',
            '"' => b'"',
            '?' => b'?',
            _ => return Err(not_an_escape()),
        }),
    }
    Ok(())
}

fn comments_parser() -> impl CommentsParser {
    let cpp_language = tree_sitter_c::LANGUAGE.into();
    languages::c_style_comments_parser(&cpp_language, &["comment"], languages::DOXYGEN_MARKERS)
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, unresolved, value, values,
    };
    use crate::position::LineIndex;
    use crate::symbols::{ResolveError, SymbolPath, SymbolRoot};

    /// The symbols of `source`, a C file.
    fn c(source: &str) -> anyhow::Result<Symbols> {
        CSymbolsParser::new(&tree_sitter_c::LANGUAGE.into()).parse(source)
    }

    /// The symbols of `source`, a C++ file.
    fn cpp(source: &str) -> anyhow::Result<Symbols> {
        CSymbolsParser::new(&tree_sitter_cpp::LANGUAGE.into()).parse(source)
    }

    #[test]
    fn file_with_every_c_shape_parse_symbols_returns_every_symbol_in_order() -> anyhow::Result<()> {
        let source = r#"#include <stdio.h>

// Doc.
#define DNS_PORTS_MAX 8
#define SIZE 32 // with \0
#define FLAGS (1u << 4) /* bits */
#define NAME "ab" "cd"
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define NOTHING(x)
#define FOO_H
#define LONG 1 + \
  2
#define CONTINUED 1 // a \
still the comment
static const int E = 7;
int a = 1, b = 2;
const char *P = "p";
int arr[] = {1, 2};
int (*fp)(int) = 0;
int (*fp2)(int);
int z;
extern int h;
int g(void);
int (g2)(void);
typedef enum throttle_mode { T_A, T_B = 2 } throttle_mode_t;
typedef struct foo { int x; } foo;
typedef struct { int p; } pair, *pair_ptr;
typedef struct fwd fwd_t;
typedef int (*cb_t)(int);
enum { ANON = 5, NEXT };
typedef enum { M_A } mode, *mode_ptr;
enum Cond {
  C_A,
#if X
  C_B = 1,
#elif Y
  C_B = 2,
#elifdef Z
  C_D,
#else
  C_C,
#endif
};
struct S { int y; };
union U { int u; };
static struct S2 { int y; } s2 = {1};
struct T {
#define IN_T 1
  int t;
} t1, t2;
int f(void) { return 0; }
static char *pf(void) {
#define INNER 1
  return 0;
}
#ifdef X
#define Y 1
int cond = 1;
#else
#define Y 2
#endif
"#;

        // <block affects="docs/symbols.md#/Symbols/C and C++">
        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/DNS_PORTS_MAX", "#define DNS_PORTS_MAX 8", Some("8")),
                symbol("/SIZE", r"#define SIZE 32 // with \0", Some("32")),
                symbol(
                    "/FLAGS",
                    "#define FLAGS (1u << 4) /* bits */",
                    Some("1u << 4")
                ),
                symbol("/NAME", r#"#define NAME "ab" "cd""#, Some("abcd")),
                symbol("/MAX", "#define MAX(a, b) ((a) > (b) ? (a) : (b))", None),
                symbol("/NOTHING", "#define NOTHING(x)", None),
                symbol("/FOO_H", "#define FOO_H", Some("")),
                symbol("/LONG", "#define LONG 1 + \\\n  2", Some("1 + \\\n  2")),
                symbol(
                    "/CONTINUED",
                    "#define CONTINUED 1 // a \\\nstill the comment",
                    Some("1")
                ),
                symbol("/E", "static const int E = 7;", Some("7")),
                symbol("/a", "a = 1", Some("1")),
                symbol("/b", "b = 2", Some("2")),
                symbol("/P", r#"const char *P = "p";"#, Some("p")),
                symbol("/arr", "int arr[] = {1, 2};", Some("{1, 2}")),
                symbol("/fp", "int (*fp)(int) = 0;", Some("0")),
                symbol("/fp2", "int (*fp2)(int);", None),
                symbol("/z", "int z;", None),
                symbol(
                    "/throttle_mode",
                    "typedef enum throttle_mode { T_A, T_B = 2 } throttle_mode_t;",
                    None
                ),
                symbol(
                    "/throttle_mode_t",
                    "typedef enum throttle_mode { T_A, T_B = 2 } throttle_mode_t;",
                    None
                ),
                symbol("/throttle_mode/T_A", "T_A", None),
                symbol("/throttle_mode_t/T_A", "T_A", None),
                symbol("/T_A", "T_A", None),
                symbol("/throttle_mode/T_B", "T_B = 2", Some("2")),
                symbol("/throttle_mode_t/T_B", "T_B = 2", Some("2")),
                symbol("/T_B", "T_B = 2", Some("2")),
                symbol("/foo", "typedef struct foo { int x; } foo;", None),
                symbol("/foo/x", "int x;", None),
                symbol("/pair", "typedef struct { int p; } pair, *pair_ptr;", None),
                symbol(
                    "/pair_ptr",
                    "typedef struct { int p; } pair, *pair_ptr;",
                    None
                ),
                symbol("/pair/p", "int p;", None),
                symbol("/fwd_t", "typedef struct fwd fwd_t;", None),
                symbol("/cb_t", "typedef int (*cb_t)(int);", None),
                symbol("/ANON", "ANON = 5", Some("5")),
                symbol("/NEXT", "NEXT", None),
                symbol("/mode", "typedef enum { M_A } mode, *mode_ptr;", None),
                // A pointer to the type has none of its constants.
                symbol("/mode_ptr", "typedef enum { M_A } mode, *mode_ptr;", None),
                symbol("/mode/M_A", "M_A", None),
                symbol("/M_A", "M_A", None),
                symbol(
                    "/Cond",
                    "enum Cond {\n  C_A,\n#if X\n  C_B = 1,\n#elif Y\n  C_B = 2,\n#elifdef Z\n  C_D,\n#else\n  C_C,\n#endif\n}",
                    None
                ),
                symbol("/Cond/C_A", "C_A", None),
                symbol("/C_A", "C_A", None),
                symbol("/Cond/C_B", "C_B = 1", Some("1")),
                symbol("/C_B", "C_B = 1", Some("1")),
                symbol("/Cond/C_B", "C_B = 2", Some("2")),
                symbol("/C_B", "C_B = 2", Some("2")),
                symbol("/Cond/C_D", "C_D", None),
                symbol("/C_D", "C_D", None),
                symbol("/Cond/C_C", "C_C", None),
                symbol("/C_C", "C_C", None),
                symbol("/S", "struct S { int y; }", None),
                symbol("/S/y", "int y;", None),
                symbol("/U", "union U { int u; }", None),
                symbol("/U/u", "int u;", None),
                symbol("/s2", "static struct S2 { int y; } s2 = {1};", Some("{1}")),
                symbol("/S2", "struct S2 { int y; }", None),
                symbol("/S2/y", "int y;", None),
                symbol("/T", "struct T {\n#define IN_T 1\n  int t;\n}", None),
                symbol("/IN_T", "#define IN_T 1", Some("1")),
                symbol("/T/t", "int t;", None),
                symbol("/t1", "t1", None),
                symbol("/t2", "t2", None),
                symbol("/f", "int f(void) { return 0; }", None),
                symbol(
                    "/pf",
                    "static char *pf(void) {\n#define INNER 1\n  return 0;\n}",
                    None
                ),
                symbol("/INNER", "#define INNER 1", Some("1")),
                symbol("/Y", "#define Y 1", Some("1")),
                symbol("/cond", "int cond = 1;", Some("1")),
                symbol("/Y", "#define Y 2", Some("2")),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn file_with_every_cpp_shape_parse_symbols_returns_every_symbol_in_order() -> anyhow::Result<()>
    {
        let source = r#"#include <string>

namespace ns {
int inner = 1;
#define NS_MACRO 1
}
enum class Mode { A, B };
enum struct Level : int { LOW = 1 };
enum class Declared : int;
typedef enum { OLD_A } Old [[deprecated]], *OldPtr [[deprecated]];
enum Color { RED, GREEN = 2 };
class Widget { int m; };
struct Point { int x; };
using Alias = int;
template <class T> using Ptr = T *;
template <class T> constexpr T pi = T(3);
template <class T> T id(T x) { return x; }
template <class T> class Box { T v; };
extern "C" {
int k = 3;
}
extern "C" int c_fn(void) { return 0; }
constexpr auto F = 7;
int &ref = k;
std::string Str{"s"};
int Widget::count = 0;
void Widget::run() {}
bool operator==(Point a, Point b) { return true; }
[[nodiscard]] int attr(void) { return 0; }
int unused [[maybe_unused]] = 1;
void stop [[noreturn]] (void);
TEST(Suite, Case) { run(); }
"#;

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/ns/inner", "int inner = 1;", Some("1")),
                symbol("/NS_MACRO", "#define NS_MACRO 1", Some("1")),
                symbol("/Mode", "enum class Mode { A, B }", None),
                symbol("/Mode/A", "A", None),
                symbol("/Mode/B", "B", None),
                symbol("/Level", "enum struct Level : int { LOW = 1 }", None),
                symbol("/Level/LOW", "LOW = 1", Some("1")),
                symbol(
                    "/Old",
                    "typedef enum { OLD_A } Old [[deprecated]], *OldPtr [[deprecated]];",
                    None
                ),
                symbol(
                    "/OldPtr",
                    "typedef enum { OLD_A } Old [[deprecated]], *OldPtr [[deprecated]];",
                    None
                ),
                symbol("/Old/OLD_A", "OLD_A", None),
                symbol("/OLD_A", "OLD_A", None),
                symbol("/Color", "enum Color { RED, GREEN = 2 }", None),
                symbol("/Color/RED", "RED", None),
                symbol("/RED", "RED", None),
                symbol("/Color/GREEN", "GREEN = 2", Some("2")),
                symbol("/GREEN", "GREEN = 2", Some("2")),
                symbol("/Widget", "class Widget { int m; }", None),
                symbol("/Widget/m", "int m;", None),
                symbol("/Point", "struct Point { int x; }", None),
                symbol("/Point/x", "int x;", None),
                symbol("/Alias", "using Alias = int;", None),
                symbol("/Ptr", "template <class T> using Ptr = T *;", None),
                symbol(
                    "/pi",
                    "template <class T> constexpr T pi = T(3);",
                    Some("T(3)")
                ),
                symbol("/id", "template <class T> T id(T x) { return x; }", None),
                symbol("/Box", "template <class T> class Box { T v; }", None),
                symbol("/Box/v", "T v;", None),
                symbol("/k", "int k = 3;", Some("3")),
                symbol("/c_fn", r#"extern "C" int c_fn(void) { return 0; }"#, None),
                symbol("/F", "constexpr auto F = 7;", Some("7")),
                symbol("/ref", "int &ref = k;", Some("k")),
                symbol("/Str", r#"std::string Str{"s"};"#, Some(r#"{"s"}"#)),
                symbol("/attr", "[[nodiscard]] int attr(void) { return 0; }", None),
                symbol("/unused", "int unused [[maybe_unused]] = 1;", Some("1")),
            ]
        );
        Ok(())
    }

    #[test]
    fn struct_parse_symbols_returns_its_fields_and_types() -> anyhow::Result<()> {
        // A struct or union without a name adds its fields to the type around it, as code reads
        // `node.a`. With a field name, it is one field.
        let source = r"struct node {
  int size;
  struct node *next, *last;
  unsigned low : 3, high : 4;
  int (*callback)(int);
  int (__stdcall *close)(void);
  int items[2];
  union { int a; struct { float b; }; };
  struct { int hidden; } pos;
  const struct part { int p; } first;
  enum kind { K_A } kind_of;
  enum { K_B = 1 };
#ifdef X
  int cond;
#else
  long cond;
#endif
};
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/node", source.trim_end().trim_end_matches(';'), None),
                symbol("/node/size", "int size;", None),
                symbol("/node/next", "*next", None),
                symbol("/node/last", "*last", None),
                symbol("/node/low", "low : 3", None),
                symbol("/node/high", "high : 4", None),
                symbol("/node/callback", "int (*callback)(int);", None),
                symbol("/node/close", "int (__stdcall *close)(void);", None),
                symbol("/node/items", "int items[2];", None),
                symbol("/node/a", "int a;", None),
                symbol("/node/b", "float b;", None),
                symbol("/node/pos", "struct { int hidden; } pos;", None),
                symbol("/node/first", "const struct part { int p; } first;", None),
                symbol("/node/part", "struct part { int p; }", None),
                symbol("/node/part/p", "int p;", None),
                symbol("/node/kind", "enum kind { K_A }", None),
                symbol("/node/kind_of", "enum kind { K_A } kind_of;", None),
                symbol("/node/kind/K_A", "K_A", None),
                symbol("/node/K_B", "K_B = 1", Some("1")),
                symbol("/node/cond", "int cond;", None),
                symbol("/node/cond", "long cond;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn type_and_variable_with_one_name_parse_symbols_returns_one_symbol() -> anyhow::Result<()> {
        // C keeps the names of types apart from other names, but a path can't tell them apart.
        let source = r"const struct addr { int port; } addr;
struct conn {
  enum state { IDLE } state;
  struct peer { int id; } *next, peer, *last;
};
extern struct list { int size; } list;
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/addr", "const struct addr { int port; } addr;", None),
                symbol("/addr/port", "int port;", None),
                symbol(
                    "/conn",
                    "struct conn {\n  enum state { IDLE } state;\n  struct peer { int id; } *next, peer, *last;\n}",
                    None
                ),
                symbol("/conn/state", "enum state { IDLE } state;", None),
                symbol("/conn/state/IDLE", "IDLE", None),
                symbol("/conn/peer", "struct peer { int id; } *next, peer", None),
                symbol("/conn/peer/id", "int id;", None),
                symbol("/conn/next", "*next", None),
                symbol("/conn/last", "*last", None),
                symbol("/list", "struct list { int size; }", None),
                symbol("/list/size", "int size;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn class_parse_symbols_returns_its_fields_and_types_without_its_methods() -> anyhow::Result<()>
    {
        // A comparison of a class checks its data, so adding a method can't break it.
        let source = r#"class Widget : public Base {
public:
  Widget(int port);
  Widget() {}
  ~Widget();
  static constexpr int kMax = 5;
  enum class Mode { A };
  enum State { IDLE };
  using Ptr = Widget *;
  typedef int Id;
  struct Part { int size = 1; };
  template <class T> struct Slot { T value; };
  template <class T> static constexpr bool kIs = true;
  int x = 0, y{1} /* the default */;
  std::string name = "web";
  int flag [[maybe_unused]] = 2;

  void run();
  virtual int stop() = 0;
  int get() const { return x; }
  int *raw();
  template <class T> void visit(T t) {}
  bool operator==(const Widget &other) const;
  friend class Other;
  using Base::close;

private:
  std::function<void(int)> callback;
};
"#;

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/Widget", source.trim_end().trim_end_matches(';'), None),
                symbol("/Widget/kMax", "static constexpr int kMax = 5;", Some("5")),
                symbol("/Widget/Mode", "enum class Mode { A }", None),
                symbol("/Widget/Mode/A", "A", None),
                symbol("/Widget/State", "enum State { IDLE }", None),
                symbol("/Widget/State/IDLE", "IDLE", None),
                symbol("/Widget/Ptr", "using Ptr = Widget *;", None),
                symbol("/Widget/Id", "typedef int Id;", None),
                symbol("/Widget/Part", "struct Part { int size = 1; }", None),
                symbol("/Widget/Part/size", "int size = 1;", Some("1")),
                symbol(
                    "/Widget/Slot",
                    "template <class T> struct Slot { T value; }",
                    None
                ),
                symbol("/Widget/Slot/value", "T value;", None),
                symbol(
                    "/Widget/kIs",
                    "template <class T> static constexpr bool kIs = true;",
                    Some("true")
                ),
                symbol("/Widget/x", "x = 0", Some("0")),
                symbol("/Widget/y", "y{1}", Some("{1}")),
                symbol("/Widget/name", r#"std::string name = "web";"#, Some("web")),
                symbol("/Widget/flag", "int flag [[maybe_unused]] = 2;", Some("2")),
                symbol(
                    "/Widget/callback",
                    "std::function<void(int)> callback;",
                    None
                ),
            ]
        );
        Ok(())
    }

    #[test]
    fn namespaces_parse_symbols_returns_each_part_of_their_names_as_a_segment() -> anyhow::Result<()>
    {
        // A file can open a namespace many times. So a namespace is not a symbol itself, as its
        // path would be ambiguous.
        let source = r"namespace app {
enum Level { LOW };
struct Point { int x; };
void run() {}
#define LIMIT 9
}
namespace app { int again = 1; }
namespace app::net::v4 { int port = 2; }
namespace app { namespace net { int host = 3; } }
inline namespace v1 { int y = 4; }
namespace app::inline v2 { int z = 5; }
namespace [[deprecated]] old { int o = 6; }
#ifdef X
namespace cond { int c = 7; }
#endif
namespace fs = std::filesystem;
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/app/Level", "enum Level { LOW }", None),
                symbol("/app/Level/LOW", "LOW", None),
                symbol("/app/LOW", "LOW", None),
                symbol("/app/Point", "struct Point { int x; }", None),
                symbol("/app/Point/x", "int x;", None),
                symbol("/app/run", "void run() {}", None),
                symbol("/LIMIT", "#define LIMIT 9", Some("9")),
                symbol("/app/again", "int again = 1;", Some("1")),
                symbol("/app/net/v4/port", "int port = 2;", Some("2")),
                symbol("/app/net/host", "int host = 3;", Some("3")),
                symbol("/v1/y", "int y = 4;", Some("4")),
                symbol("/app/v2/z", "int z = 5;", Some("5")),
                symbol("/old/o", "int o = 6;", Some("6")),
                symbol("/cond/c", "int c = 7;", Some("7")),
            ]
        );
        Ok(())
    }

    #[test]
    fn unnamed_namespace_parse_symbols_adds_its_names_to_the_level_around_it() -> anyhow::Result<()>
    {
        // Code in the file uses these names without a prefix.
        let source = r"namespace { int hidden = 1; union { int low; }; }
namespace app { namespace { enum Mode { DEV }; } }
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/hidden", "int hidden = 1;", Some("1")),
                symbol("/low", "int low;", None),
                symbol("/app/Mode", "enum Mode { DEV }", None),
                symbol("/app/Mode/DEV", "DEV", None),
                symbol("/app/DEV", "DEV", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn incomplete_namespace_parse_symbols_stops_a_comparison_of_the_file() -> anyhow::Result<()> {
        // Without its `}`, a namespace takes in the names after it. With an error in its name, its
        // names get a wrong path.
        for (source, line, column) in [
            ("namespace app {\nnamespace net { int x; }\n", 2, 25),
            ("namespace {\nnamespace net { int x; }\n", 2, 25),
            ("namespace app:: { int x = 1; }\n", 1, 16),
        ] {
            let symbols = cpp(source)?;
            let lines = LineIndex::new(source);
            let paths = symbols
                .leaf_paths(SymbolRoot::File)
                .map_err(|error| error.reason(&lines));
            assert_eq!(
                paths,
                Err(syntax_error(line, column, "namespace")),
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn type_with_an_export_macro_parse_symbols_returns_it_and_its_members() -> anyhow::Result<()> {
        // A library marks the types it exports with a macro. `class API Later;` and `enum class API
        // Soon;` declare types that are defined elsewhere.
        let source = r"class API Widget { int a; void run(); };
struct API Point : public A, public B { int x; };
union API CELL { int i; };
enum class API Mode : int { DEV };
enum API Level : std::int8_t { LOW };
template <class T> class API Box { T v; };
struct API Empty {};
enum class api Hidden { ON };
class API Later;
enum class API Mode : int;
enum class API Soon;
namespace app { class API Server { int port; }; }
struct Outer { struct API Inner { int i; }; enum API Kind { ONE }; int last; };
typedef struct API tag { int t; } tag_t;
typedef enum API speed { FAST } speed_t;
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/Widget", "class API Widget { int a; void run(); }", None),
                symbol("/Widget/a", "int a;", None),
                symbol(
                    "/Point",
                    "struct API Point : public A, public B { int x; }",
                    None
                ),
                symbol("/Point/x", "int x;", None),
                symbol("/CELL", "union API CELL { int i; }", None),
                symbol("/CELL/i", "int i;", None),
                symbol("/Mode", "enum class API Mode : int { DEV }", None),
                symbol("/Mode/DEV", "DEV", None),
                symbol("/Level", "enum API Level : std::int8_t { LOW }", None),
                symbol("/Level/LOW", "LOW", None),
                symbol("/LOW", "LOW", None),
                symbol("/Box", "template <class T> class API Box { T v; }", None),
                symbol("/Box/v", "T v;", None),
                symbol("/Empty", "struct API Empty {}", None),
                symbol("/Hidden", "enum class api Hidden { ON }", None),
                symbol("/Hidden/ON", "ON", None),
                symbol("/app/Server", "class API Server { int port; }", None),
                symbol("/app/Server/port", "int port;", None),
                symbol(
                    "/Outer",
                    "struct Outer { struct API Inner { int i; }; enum API Kind { ONE }; int last; }",
                    None
                ),
                symbol("/Outer/Inner", "struct API Inner { int i; }", None),
                symbol("/Outer/Inner/i", "int i;", None),
                symbol("/Outer/Kind", "enum API Kind { ONE }", None),
                symbol("/Outer/Kind/ONE", "ONE", None),
                symbol("/Outer/last", "int last;", None),
                symbol("/tag", "typedef struct API tag { int t; } tag_t;", None),
                symbol("/tag_t", "typedef struct API tag { int t; } tag_t;", None),
                symbol("/tag/t", "int t;", None),
                symbol("/tag_t/t", "int t;", None),
                symbol("/speed", "typedef enum API speed { FAST } speed_t;", None),
                symbol("/speed_t", "typedef enum API speed { FAST } speed_t;", None),
                symbol("/speed/FAST", "FAST", None),
                symbol("/speed_t/FAST", "FAST", None),
                symbol("/FAST", "FAST", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn type_with_other_macros_next_to_its_name_parse_symbols_returns_it_and_its_members()
    -> anyhow::Result<()> {
        // Several macros, macros with arguments, and a macro after the name. A word in capital
        // letters, or one that starts with `__`, is the macro.
        let source = r#"class API UNUSED Twice final : public Base { int t; };
struct ALIGN(16) Vec { float f; };
class ÉTÉ Season { int s; };
struct aligned(sizeof(int)) PAIR { int p; };
struct aligned(8) Nothing {};
class API [[nodiscard]] Marked { int m; };
enum API [[nodiscard]] Color { RED };
class API [[nodiscard]] Later;
enum API ALIGN(16) Size { BIG };
class API /* exported */ Noted { int n; };
class API // exported
    Lined { int e; };
class DEPRECATED("see :)") Old { int o; };
struct __packed GUID { int g; };
struct Plain __packed { int l; };
struct Table FINAL_CLASS : private Base { int id; };
enum Offset UNDERLYING_TYPE { START = 4 };
class CAPABILITY("mutex") Mutex { int x; };
"#;

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol(
                    "/Twice",
                    "class API UNUSED Twice final : public Base { int t; }",
                    None
                ),
                symbol("/Twice/t", "int t;", None),
                symbol("/Vec", "struct ALIGN(16) Vec { float f; }", None),
                symbol("/Vec/f", "float f;", None),
                symbol("/Season", "class ÉTÉ Season { int s; }", None),
                symbol("/Season/s", "int s;", None),
                symbol("/PAIR", "struct aligned(sizeof(int)) PAIR { int p; }", None),
                symbol("/PAIR/p", "int p;", None),
                symbol("/Nothing", "struct aligned(8) Nothing {}", None),
                symbol("/Marked", "class API [[nodiscard]] Marked { int m; }", None),
                symbol("/Marked/m", "int m;", None),
                symbol("/Color", "enum API [[nodiscard]] Color { RED }", None),
                symbol("/Color/RED", "RED", None),
                symbol("/RED", "RED", None),
                symbol("/Size", "enum API ALIGN(16) Size { BIG }", None),
                symbol("/Size/BIG", "BIG", None),
                symbol("/BIG", "BIG", None),
                symbol("/Noted", "class API /* exported */ Noted { int n; }", None),
                symbol("/Noted/n", "int n;", None),
                symbol(
                    "/Lined",
                    "class API // exported\n    Lined { int e; }",
                    None
                ),
                symbol("/Lined/e", "int e;", None),
                symbol("/Old", r#"class DEPRECATED("see :)") Old { int o; }"#, None),
                symbol("/Old/o", "int o;", None),
                symbol("/GUID", "struct __packed GUID { int g; }", None),
                symbol("/GUID/g", "int g;", None),
                symbol("/Plain", "struct Plain __packed { int l; }", None),
                symbol("/Plain/l", "int l;", None),
                symbol(
                    "/Table",
                    "struct Table FINAL_CLASS : private Base { int id; }",
                    None
                ),
                symbol("/Table/id", "int id;", None),
                symbol("/Offset", "enum Offset UNDERLYING_TYPE { START = 4 }", None),
                symbol("/Offset/START", "START = 4", Some("4")),
                symbol("/START", "START = 4", Some("4")),
                symbol(
                    "/Mutex",
                    r#"class CAPABILITY("mutex") Mutex { int x; }"#,
                    None
                ),
                symbol("/Mutex/x", "int x;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn type_with_an_export_macro_in_a_c_type_parse_symbols_returns_it_and_its_members()
    -> anyhow::Result<()> {
        // A struct in C holds no functions, so the parser reads these types in another way than in
        // C++.
        let source = r"struct Outer {
    struct API Inner { enum { ON } state; int i; };
    union API Cell { int c; } cell;
    enum API Kind { ONE };
    int last;
};
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/Outer", source.trim_end().trim_end_matches(';'), None),
                symbol(
                    "/Outer/Inner",
                    "struct API Inner { enum { ON } state; int i; }",
                    None
                ),
                symbol("/Outer/Inner/state", "enum { ON } state;", None),
                symbol("/Outer/Inner/ON", "ON", None),
                symbol("/Outer/Inner/i", "int i;", None),
                symbol("/Outer/Cell", "union API Cell { int c; }", None),
                symbol("/Outer/cell", "union API Cell { int c; } cell;", None),
                symbol("/Outer/Cell/c", "int c;", None),
                symbol("/Outer/Kind", "enum API Kind { ONE }", None),
                symbol("/Outer/Kind/ONE", "ONE", None),
                symbol("/Outer/last", "int last;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn variable_of_a_struct_or_enum_type_parse_symbols_stays_a_variable() -> anyhow::Result<()> {
        // These look like a type with a macro before its name.
        let source = r"struct point p{1, 2};
enum mode m{DEV};
struct DATE_TBL table;
struct API *next = 0;
struct API make() { return x; }
const struct DATE_TBL date{};
static class WIDGET widget;
struct S { enum MODE mode : 3, other : WIDTH(2); };
struct RECT rect{0, 0};
class Point corner;
class Point center{};
struct __timespec now{};
struct 点数 dot{};
struct É letter{};
struct T single{1};
struct point ORIGIN{0, 0};
class RECT corner_of(1);
struct DATE_TBL first = {1};
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/p", "struct point p{1, 2};", Some("{1, 2}")),
                symbol("/m", "enum mode m{DEV};", Some("{DEV}")),
                symbol("/table", "struct DATE_TBL table;", None),
                symbol("/next", "struct API *next = 0;", Some("0")),
                symbol("/make", "struct API make() { return x; }", None),
                symbol("/date", "const struct DATE_TBL date{};", Some("{}")),
                symbol("/widget", "static class WIDGET widget;", None),
                symbol(
                    "/S",
                    "struct S { enum MODE mode : 3, other : WIDTH(2); }",
                    None
                ),
                symbol("/S/mode", "mode : 3", None),
                symbol("/S/other", "other : WIDTH(2)", None),
                symbol("/rect", "struct RECT rect{0, 0};", Some("{0, 0}")),
                symbol("/corner", "class Point corner;", None),
                symbol("/center", "class Point center{};", Some("{}")),
                symbol("/now", "struct __timespec now{};", Some("{}")),
                symbol("/dot", "struct 点数 dot{};", Some("{}")),
                symbol("/letter", "struct É letter{};", Some("{}")),
                symbol("/single", "struct T single{1};", Some("{1}")),
                symbol("/ORIGIN", "struct point ORIGIN{0, 0};", Some("{0, 0}")),
                symbol("/corner_of", "class RECT corner_of(1);", Some("(1)")),
                symbol("/first", "struct DATE_TBL first = {1};", Some("{1}")),
            ]
        );
        Ok(())
    }

    #[test]
    fn variable_with_the_keyword_of_its_type_in_a_function_parse_symbols_keeps_the_function()
    -> anyhow::Result<()> {
        let source = r"int run() { struct STAT s{}; return 0; }
int &get() { struct STAT s{}; return x; }
struct S { operator int() const { struct STAT s{}; return 0; } };
auto fn = [] { struct STAT s{}; };
int each() { for (struct foo f : items) {} return 0; }
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/run", "int run() { struct STAT s{}; return 0; }", None),
                symbol("/get", "int &get() { struct STAT s{}; return x; }", None),
                symbol(
                    "/S",
                    "struct S { operator int() const { struct STAT s{}; return 0; } }",
                    None
                ),
                symbol(
                    "/fn",
                    "auto fn = [] { struct STAT s{}; };",
                    Some("[] { struct STAT s{}; }")
                ),
                symbol(
                    "/each",
                    "int each() { for (struct foo f : items) {} return 0; }",
                    None
                ),
            ]
        );
        Ok(())
    }

    #[test]
    fn variable_that_a_type_declares_leaf_paths_returns_no_error() -> anyhow::Result<()> {
        // `Clock::epoch` has no path, but it is not a syntax error either.
        let source = "struct tm Clock::epoch = {0};";

        assert!(cpp(source)?.leaf_paths(SymbolRoot::File).is_ok());
        Ok(())
    }

    #[test]
    fn class_without_a_macro_next_to_its_name_parse_symbols_keeps_its_name() -> anyhow::Result<()> {
        // `Object` and `Last` look like macros here, but no other name comes next to them. The
        // grammar can't read `BASE(x)`, so `Last` has no path. Its members must not become
        // top-level names.
        let source = r"template <class T, class B = class Object>
class Object : public Base { int o; };
class Last final : public Base, BASE(x) { int l; };
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol(
                    "/Object",
                    "template <class T, class B = class Object>\nclass Object : public Base { int o; }",
                    None
                ),
                symbol("/Object/o", "int o;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn class_with_a_made_up_empty_name_parse_symbols_ends() -> anyhow::Result<()> {
        // The parser adds an empty name after `class`, right before the `[[`.
        let source = "enum , class [[ final , } ) < friend int API union { ";

        assert_eq!(symbols(&cpp(source)?, source), vec![]);
        Ok(())
    }

    #[test]
    fn syntax_error_after_a_macro_with_arguments_on_two_lines_resolve_reports_its_line()
    -> anyhow::Result<()> {
        let source = r"struct ALIGN(16,
    8) Vec { float f; };
int broken = = 1;
";

        assert_eq!(
            unresolved(&cpp(source)?, source, "/broken")?,
            syntax_error(3, 14, "broken")
        );
        Ok(())
    }

    #[test]
    fn using_alias_of_a_type_parse_symbols_returns_the_members_of_the_type() -> anyhow::Result<()> {
        // As in a `typedef`, a pointer to the type has no members.
        let source = r"using Point = struct { int x; };
using Pair = struct pair { int a; };
using Mode = enum { DEV };
using Ptr = struct node { int size; } *;
";

        assert_eq!(
            symbols(&cpp(source)?, source),
            vec![
                symbol("/Point", "using Point = struct { int x; };", None),
                symbol("/Point/x", "int x;", None),
                symbol("/pair", "using Pair = struct pair { int a; };", None),
                symbol("/Pair", "using Pair = struct pair { int a; };", None),
                symbol("/pair/a", "int a;", None),
                symbol("/Pair/a", "int a;", None),
                symbol("/Mode", "using Mode = enum { DEV };", None),
                symbol("/Mode/DEV", "DEV", None),
                symbol("/DEV", "DEV", None),
                symbol("/node", "using Ptr = struct node { int size; } *;", None),
                symbol("/Ptr", "using Ptr = struct node { int size; } *;", None),
                symbol("/node/size", "int size;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn macro_values_parse_symbols_keeps_their_place_when_written_as_is() -> anyhow::Result<()> {
        let source = r#"#define PLAIN 8
#define COMMENTED 32 // c
#define WRAPPED ((1u << 4)) /* c */
#define SPLIT 1 + \
  2
#define STRING "a" \
  "b"
#define EMPTY
#define ONLY_COMMENT // c
#define EMPTY_PARENS ()
#define SPLIT_PARENS (1) + (2)
#define SEPARATED (1'000)
#define KEYWORDS static inline // c
#define UNCLOSED "abc
#define PAIR 1, y
#define SPLIT_COMMENT ("a") \
  // c
#define SPLIT_BLOCK (1u << 4) \
  /* c */
"#;

        // Each value with the text of the source where it is written. The two differ only when
        // the value is not written as is.
        let symbols = c(source)?;
        let values: Vec<(String, String, &str)> = symbols
            .entries()
            .into_iter()
            .map(|(path, symbol)| {
                let value = symbol
                    .value
                    .as_ref()
                    .expect("a macro without parameters has a value");
                (
                    path.to_string(),
                    value.text.clone(),
                    &source[value.byte_range.clone()],
                )
            })
            .collect();
        let value = |path: &str, text: &str, written: &'static str| {
            (path.to_string(), text.to_string(), written)
        };
        assert_eq!(
            values,
            vec![
                value("/PLAIN", "8", "8"),
                value("/COMMENTED", "32", "32"),
                value("/WRAPPED", "1u << 4", "1u << 4"),
                value("/SPLIT", "1 + \\\n  2", "1 + \\\n  2"),
                value("/STRING", "ab", "\"a\" \\\n  \"b\""),
                value("/EMPTY", "", ""),
                value("/ONLY_COMMENT", "", ""),
                value("/EMPTY_PARENS", "()", "()"),
                value("/SPLIT_PARENS", "(1) + (2)", "(1) + (2)"),
                value("/SEPARATED", "1'000", "1'000"),
                // A body that is not one value is kept as written.
                value("/KEYWORDS", "static inline", "static inline"),
                value("/UNCLOSED", "\"abc", "\"abc"),
                value("/PAIR", "1, y", "1, y"),
                value("/SPLIT_COMMENT", "a", "\"a\""),
                value("/SPLIT_BLOCK", "1u << 4", "1u << 4"),
            ]
        );
        Ok(())
    }

    #[test]
    fn string_kinds_parse_symbols_returns_decoded_values() -> anyhow::Result<()> {
        let source = r#"const char *Escapes = "a\a\b\f\n\r\t\v\\\'\"\?\101\7\x41\u00e9e\U0001F600\xc3\xa9\1234";
const char *Joined = "ab" /* c */ "cd";
const char *Split = "a\
b";
const char *Lines = "a"
    "b";
const char *Utf8 = u8"é" "x";
const char *Wide = L"w";
const char *Mixed = "a" L"b";
const char *WithMacro = "a" FMT;
char C = 'c';
#define MACRO_STRING ("x" "y") // z
#define MACRO_QUOTE "a // b" // c
#define MACRO_WIDE L"w"
#define MACRO_CHAR '"'
"#;

        assert_eq!(
            values(&c(source)?, source),
            vec![
                value(
                    "/Escapes",
                    "a\u{7}\u{8}\u{c}\n\r\t\u{b}\\'\"?A\u{7}Aée😀éS4"
                ),
                value("/Joined", "abcd"),
                value("/Split", "ab"),
                value("/Lines", "ab"),
                value("/Utf8", "éx"),
                value("/Wide", r#"L"w""#),
                value("/Mixed", r#""a" L"b""#),
                value("/WithMacro", r#""a" FMT"#),
                value("/C", "'c'"),
                value("/MACRO_STRING", "xy"),
                value("/MACRO_QUOTE", "a // b"),
                value("/MACRO_WIDE", r#"L"w""#),
                value("/MACRO_CHAR", r#"'"'"#),
            ]
        );
        Ok(())
    }

    #[test]
    fn raw_strings_parse_symbols_returns_the_text_of_narrow_ones() -> anyhow::Result<()> {
        // A Rust raw string can't hold a carriage return, so the lines with `\r` are escaped.
        let source = concat!(
            r#"const char *Raw = R"d(a"b)d";
const char *Utf8Raw = u8R"(é)";
const char *WideRaw = LR"(w)";
const char *Lines = R"(a
b)";
const char *Empty = R"()";
#define MACRO_RAW R"(x")"
"#,
            "const char *CrlfLines = R\"(a\r\nb)\";\n",
            "const char *CrLines = R\"(a\rb)\";\n"
        );

        assert_eq!(
            values(&cpp(source)?, source),
            vec![
                value("/Raw", r#"a"b"#),
                value("/Utf8Raw", "é"),
                value("/WideRaw", r#"LR"(w)""#),
                value("/Lines", "a\nb"),
                value("/Empty", ""),
                value("/MACRO_RAW", r#"x""#),
                // C++ reads a `\r\n` line end as `\n`, in a raw string too. A lone `\r` stays.
                value("/CrlfLines", "a\nb"),
                value("/CrLines", "a\rb"),
            ]
        );
        Ok(())
    }

    #[test]
    fn crlf_line_endings_parse_symbols_reads_each_macro_to_its_end() -> anyhow::Result<()> {
        let source = "#define SPLIT 1 + \\\r\n  2\r\n#define COMMENTED \"x\" // c\r\n";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol(
                    "/SPLIT",
                    "#define SPLIT 1 + \\\r\n  2",
                    Some("1 + \\\r\n  2")
                ),
                symbol("/COMMENTED", "#define COMMENTED \"x\" // c", Some("x")),
            ]
        );
        Ok(())
    }

    #[test]
    fn escape_that_is_not_text_parse_symbols_makes_the_name_unreadable() -> anyhow::Result<()> {
        let source = r#"const char *Unknown = "\q";
const char *NotText = "\xff";
const char *TooBig = "\x100";
const char *BigOctal = "\777";
const char *Eight = "\8";
const char *Surrogate = "\ud800";
#define MACRO_UNKNOWN "\q"
#define MULTI "a" \
  "\q"
#define WRAPPED ( \
  "\q")
const char *Fine = "ok";
"#;

        assert_eq!(
            symbols(&c(source)?, source),
            vec![symbol("/Fine", r#"const char *Fine = "ok";"#, Some("ok"))]
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/Unknown")?,
            decode_error(1, 23, r"`\q` is not an escape in a C string")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/NotText")?,
            decode_error(2, 23, "its bytes are not UTF-8 text")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/TooBig")?,
            decode_error(3, 22, r"`\x100` doesn't fit in a byte")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/BigOctal")?,
            decode_error(4, 24, r"`\777` doesn't fit in a byte")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/Eight")?,
            decode_error(5, 21, r"`\8` is not an escape in a C string")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/Surrogate")?,
            decode_error(6, 25, r"`\ud800` stands for no character")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/MACRO_UNKNOWN")?,
            decode_error(7, 23, r"`\q` is not an escape in a C string")
        );
        // The error shows where the joined strings start.
        assert_eq!(
            unresolved(&c(source)?, source, "/MULTI")?,
            decode_error(8, 15, r"`\q` is not an escape in a C string")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/WRAPPED")?,
            decode_error(11, 3, r"`\q` is not an escape in a C string")
        );
        Ok(())
    }

    #[test]
    fn comment_inside_a_macro_parse_symbols_makes_its_name_unreadable() -> anyhow::Result<()> {
        // The grammar ends the macro at the comment, and reads `+ 2` as code. So the macro would
        // read `1`.
        let source = r"#define INSIDE 1 /* c */ + 2
#define AFTER 3
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![symbol("/AFTER", "#define AFTER 3", Some("3"))]
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/INSIDE")?,
            syntax_error(1, 1, "INSIDE")
        );
        Ok(())
    }

    #[test]
    fn macro_inside_an_enum_parse_symbols_makes_its_name_unreadable() -> anyhow::Result<()> {
        // The grammar has no `#define` in an enum. It skips the word `#define`, and reads `N` as an
        // enumerator without a value.
        let source = r"enum color {
  RED,
#ifndef N
#define N 3
#endif
};
";

        let symbols = c(source)?;

        assert!(symbols.resolve(&SymbolPath::parse("/color/RED")?).is_ok());
        for path in ["/N", "/color/N"] {
            assert_eq!(
                unresolved(&c(source)?, source, path)?,
                syntax_error(4, 1, "N")
            );
        }
        Ok(())
    }

    #[test]
    fn macro_without_a_line_end_at_the_end_of_the_file_parse_symbols_reads_it() -> anyhow::Result<()>
    {
        let source = "#define END 1";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![symbol("/END", "#define END 1", Some("1"))]
        );
        Ok(())
    }

    #[test]
    fn line_end_that_the_grammar_misreads_parse_symbols_ends_the_macro_there() -> anyhow::Result<()>
    {
        // The grammar would read the line end after the `/` as part of the macro.
        let source = r"#define URL 1 // https://example.com/
#define ROOT /
#define NEXT 2
#define SPLIT 3 + \
  4 // https://example.com/
#define CLOSED 5 /* c */
#define LAST 6
int ratio = 8 /
  2;
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/URL", "#define URL 1 // https://example.com/", Some("1")),
                symbol("/ROOT", "#define ROOT /", Some("/")),
                symbol("/NEXT", "#define NEXT 2", Some("2")),
                symbol(
                    "/SPLIT",
                    "#define SPLIT 3 + \\\n  4 // https://example.com/",
                    Some("3 + \\\n  4")
                ),
                symbol("/CLOSED", "#define CLOSED 5 /* c */", Some("5")),
                symbol("/LAST", "#define LAST 6", Some("6")),
                symbol("/ratio", "int ratio = 8 /\n  2;", Some("8 /\n  2")),
            ]
        );
        // A space or tab after an empty macro would do the same. A space after a backslash
        // still continues the macro, as it does for a compiler.
        let source = "#define GUARD_H \n#define NEXT 2\n#define EMPTY(x)\t\n#define AFTER 3\n#define SPACED 1 + \\ \n  2 // https://example.com/\n#define LAST 4\n";
        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/GUARD_H", "#define GUARD_H", Some("")),
                symbol("/NEXT", "#define NEXT 2", Some("2")),
                symbol("/EMPTY", "#define EMPTY(x)", None),
                symbol("/AFTER", "#define AFTER 3", Some("3")),
                symbol(
                    "/SPACED",
                    "#define SPACED 1 + \\ \n  2 // https://example.com/",
                    Some("1 + \\ \n  2")
                ),
                symbol("/LAST", "#define LAST 4", Some("4")),
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_errors_parse_symbols_makes_the_names_near_them_unreadable() -> anyhow::Result<()> {
        // The grammar can't expand the macros of an eBPF program, such as `__uint` and
        // `__always_inline`. The constants around them still parse.
        let source = r#"#define DNS_PORTS_MAX 8

struct {
    __uint(type, BPF_MAP_TYPE_HASH);
    __uint(max_entries, DNS_PORTS_MAX);
} conn_map SEC(".maps");

static __always_inline int helper(int x) { return x; }

int after = 3;
"#;

        assert_eq!(
            symbols(&c(source)?, source),
            vec![
                symbol("/DNS_PORTS_MAX", "#define DNS_PORTS_MAX 8", Some("8")),
                symbol("/after", "int after = 3;", Some("3")),
            ]
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/conn_map")?,
            syntax_error(4, 12, "conn_map")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/max_entries")?,
            syntax_error(5, 12, "max_entries")
        );
        assert_eq!(
            unresolved(&c(source)?, source, "/helper")?,
            syntax_error(8, 24, "helper")
        );
        Ok(())
    }

    #[test]
    fn span_that_swallows_definitions_parse_symbols_makes_their_names_unreadable()
    -> anyhow::Result<()> {
        // The unclosed `{` makes the parser skip everything after it, `y` and `b` included.
        let source = r"int a = 1;
struct S { int m;
int y = 2;

int b = 3;
";

        assert_eq!(
            symbols(&c(source)?, source),
            vec![symbol("/a", "int a = 1;", Some("1"))]
        );
        for name in ["S", "y", "b"] {
            assert_eq!(
                unresolved(&c(source)?, source, &format!("/{name}"))?,
                syntax_error(2, 1, name)
            );
        }
        Ok(())
    }

    #[test]
    fn unclosed_function_parse_symbols_finds_no_definition_inside_it() -> anyhow::Result<()> {
        // The parser assumes a `}` at the end of the file, so `y` and `b` are local variables of
        // `f`, and no skipped span holds their names.
        let source = r"int a = 1;
int f(void) {
int y = 2;

int b = 3;
";

        let symbols = c(source)?;

        assert!(matches!(
            symbols.resolve(&SymbolPath::parse("/b")?),
            Err(ResolveError::NotFound { .. })
        ));
        assert_eq!(
            unresolved(&c(source)?, source, "/f")?,
            syntax_error(5, 11, "f")
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{languages::Comment, position::Position};

    #[test]
    fn parses_c_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r#"
            // This is a single-line comment in C.
            #include <stdio.h>

            /*
             * This is a multi-line comment.
             * It spans multiple lines in C.
             */

            int main() {
                printf("Hello, C!\n"); // Prints a message to the console.

                /* Another comment
                 * split into
                 * multiple lines.
                 */

                return 0;
            }
/// Triple slash comment.
//! Doxygen reads this marker as a doc comment, in the Qt style.
//// A banner line repeats the marker.
int a; ///< Doxygen documents the member before this comment.
int b; //!< Doxygen documents the member before this comment, in the Qt style.
//!Doxygen reads this marker with no space after it too.
int c; ///<
//<block name="x"> A tag right after the marker keeps its first character.
/**
 ** A comment that starts each line with two stars.
 **/
            "#,
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(2, 13)..Position::new(2, 51),
                    source_range: 13..51,
                    comment_text: "   This is a single-line comment in C.".to_string()
                },
                Comment {
                    position_range: Position::new(5, 13)..Position::new(8, 16),
                    source_range: 96..204,
                    comment_text:
                        "  \n               This is a multi-line comment.\n               It spans multiple lines in C.\n               "
                            .to_string()
                },
                Comment {
                    position_range: Position::new(11, 40)..Position::new(11, 75),
                    source_range: 270..305,
                    comment_text: "   Prints a message to the console.".to_string()
                },
                Comment {
                    position_range: Position::new(13, 17)..Position::new(16, 20),
                    source_range: 323..426,
                    comment_text: "   Another comment\n                   split into\n                   multiple lines.\n                   ".to_string()
                },
                Comment {
                    position_range: Position::new(20, 1)..Position::new(20, 26),
                    source_range: 468..493,
                    comment_text: "    Triple slash comment.".to_string()
                },
                Comment {
                    position_range: Position::new(21, 1)..Position::new(21, 65),
                    source_range: 494..558,
                    comment_text: "    Doxygen reads this marker as a doc comment, in the Qt style.".to_string()
                },
                Comment {
                    position_range: Position::new(22, 1)..Position::new(22, 39),
                    source_range: 559..597,
                    comment_text: "     A banner line repeats the marker.".to_string()
                },
                Comment {
                    position_range: Position::new(23, 8)..Position::new(23, 62),
                    source_range: 605..659,
                    comment_text: "     Doxygen documents the member before this comment.".to_string()
                },
                Comment {
                    position_range: Position::new(24, 8)..Position::new(24, 79),
                    source_range: 667..738,
                    comment_text: "     Doxygen documents the member before this comment, in the Qt style.".to_string()
                },
                Comment {
                    position_range: Position::new(25, 1)..Position::new(25, 57),
                    source_range: 739..795,
                    comment_text: "   Doxygen reads this marker with no space after it too.".to_string()
                },
                Comment {
                    position_range: Position::new(26, 8)..Position::new(26, 12),
                    source_range: 803..807,
                    comment_text: "    ".to_string()
                },
                Comment {
                    position_range: Position::new(27, 1)..Position::new(27, 75),
                    source_range: 808..882,
                    comment_text: r#"  <block name="x"> A tag right after the marker keeps its first character."#
                        .to_string()
                },
                Comment {
                    position_range: Position::new(28, 1)..Position::new(30, 5),
                    source_range: 883..943,
                    comment_text: "   \n    A comment that starts each line with two stars.\n    "
                        .to_string()
                },
            ]
        );
    }
}
