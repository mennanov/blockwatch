use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, child, value_after,
};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, node_text, python_style_comments_parser,
    walk_tree,
};
use anyhow::{anyhow, bail};
use std::borrow::Cow;
use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for GraphQL, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(CodeSymbolsParser::new(
        &tree_sitter_graphql::LANGUAGE.into(),
        GraphQl,
    ))
}

/// GraphQL, whose files hold types, directives, operations and fragments, and whose types hold their
/// fields or enum values.
struct GraphQl;

impl CodeLanguage for GraphQl {
    /// The definitions under `root`, the root of a GraphQL file's syntax tree, and the members of
    /// the types, in document order. A type comes before its members. The members of an `extend` are
    /// members of the type it extends, and the `extend` itself is not a definition. Neither is an
    /// operation without a name.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
        let mut walk = DefinitionWalk {
            source,
            errors: code_symbols::syntax_errors(root),
            definitions: Vec::new(),
        };
        walk_tree(root, |node| {
            match node.kind() {
                "source_file"
                | "document"
                | "definition"
                | "executable_definition"
                | "type_system_definition"
                | "type_system_extension"
                | "type_definition"
                | "type_extension" => return true,
                "scalar_type_definition"
                | "object_type_definition"
                | "interface_type_definition"
                | "union_type_definition"
                | "enum_type_definition"
                | "input_object_type_definition"
                | "directive_definition"
                | "operation_definition"
                | "fragment_definition" => walk.push_definition(node),
                // An `extend` of a scalar or a union has no members.
                "object_type_extension"
                | "interface_type_extension"
                | "enum_type_extension"
                | "input_object_type_extension" => walk.push_extension(node),
                _ => {}
            }
            false
        });
        walk.definitions
    }

    /// Returns the text of a string, in `"` or `"""` quotes. Returns `None` for any other node,
    /// such as a number or a list.
    ///
    /// # Errors
    /// Returns an error if the string has no closing quotes, uses an escape that GraphQL rejects, or
    /// holds half of a character.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        if node.kind() != "string_value" {
            return Ok(None);
        }
        let literal = node_text(node, source);
        let text = if literal.starts_with(BLOCK_QUOTES) {
            let content = code_symbols::between_quotes(literal, BLOCK_QUOTES)?;
            // A block string has no other escape.
            block_text(&content.replace(r#"\""""#, BLOCK_QUOTES))
        } else {
            code_symbols::decode_utf16(code_symbols::between_quotes(literal, "\"")?, push_escape)?
        };
        Ok(Some(text))
    }

    /// The path segment of `name`. A directive has its `@`, as a type can have the same name.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        if name.kind() == "directive_definition" {
            let name = child(*name, "name").expect("a directive in the walk has a name");
            return Cow::Owned(format!("@{}", node_text(&name, source)));
        }
        Cow::Borrowed(node_text(name, source))
    }

    const NAME_PUNCTUATION: &'static [char] = &['@'];
}

/// The quotes that open and close a block string, which can hold line breaks.
const BLOCK_QUOTES: &str = "\"\"\"";

/// Reads one escape from `characters`, which start right after its backslash, and adds the UTF-16
/// code units it stands for to `units`.
///
/// # Errors
/// Returns an error if the escape is not one of GraphQL's.
fn push_escape(characters: &mut Peekable<Chars>, units: &mut Vec<u16>) -> anyhow::Result<()> {
    let escaped = code_symbols::escaped_character(characters)?;
    let character = match escaped {
        '"' | '\\' | '/' => escaped,
        'b' => '\u{8}',
        'f' => '\u{c}',
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'u' if characters.next_if_eq(&'{').is_some() => braced_escape(characters)?,
        'u' => {
            let digits: String = characters.by_ref().take(4).collect();
            let unit = code_symbols::utf16_unit(&digits)
                .ok_or_else(|| anyhow!("`\\u{digits}` is not an escape in a GraphQL string"))?;
            units.push(unit);
            return Ok(());
        }
        _ => bail!("`\\{escaped}` is not an escape in a GraphQL string"),
    };
    code_symbols::push_utf16(character, units);
    Ok(())
}

/// The character of a `\u{...}` escape, read from `characters`, which start right after its `{`.
///
/// # Errors
/// Returns an error if the braces don't hold only hex digits, if there is no `}`, or if the digits
/// stand for no character.
fn braced_escape(characters: &mut Peekable<Chars>) -> anyhow::Result<char> {
    let mut escape = String::from("\\u{");
    while let Some(character) = characters.next_if(|&character| character != '}') {
        escape.push(character);
    }
    // The `}`, or nothing if the string ends before it.
    escape.extend(characters.next());

    let digits = escape
        .strip_prefix("\\u{")
        .and_then(|rest| rest.strip_suffix('}'))
        .filter(|digits| {
            !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
        })
        .ok_or_else(|| anyhow!("`{escape}` is not an escape in a GraphQL string"))?;
    code_symbols::char_from_digits(&escape, digits, 16)
}

/// The text of a block string. `content` is what the string holds between its quotes. Each line
/// after the first loses the indentation that those lines share, and the blank lines at the start
/// and the end are left out. The lines are joined by line feeds.
fn block_text(content: &str) -> String {
    let content = code_symbols::with_line_feeds(content);
    let mut lines: Vec<&str> = content.split('\n').collect();
    let has_text = |line: &&str| indent_width(line) < line.len();

    // The first line starts right after the quotes, so its white space is not indentation.
    let shared_indent = lines
        .iter()
        .skip(1)
        .copied()
        .filter(has_text)
        .map(indent_width)
        .min()
        .unwrap_or(0);
    for line in lines.iter_mut().skip(1) {
        // Only a blank line can be shorter than the indentation.
        *line = line.get(shared_indent..).unwrap_or("");
    }

    let first = lines.iter().position(has_text);
    let last = lines.iter().rposition(has_text);
    match (first, last) {
        (Some(first), Some(last)) => lines[first..=last].join("\n"),
        _ => String::new(),
    }
}

/// How many spaces and tabs `line` starts with.
fn indent_width(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// Collects the definitions of a GraphQL file and the members of its types.
struct DefinitionWalk<'a, 'tree> {
    /// The text of the file.
    source: &'a str,
    /// The syntax errors of the file, in document order.
    errors: Vec<Node<'tree>>,
    /// The definitions found so far.
    definitions: Vec<Definition<'tree>>,
}

impl<'tree> DefinitionWalk<'_, 'tree> {
    /// Adds the definition at `node`, and its members if it is a type. Without a name, it adds
    /// nothing.
    fn push_definition(&mut self, node: Node<'tree>) {
        let name = match node.kind() {
            // The name of a directive needs its `@`, which is a sibling of the name node. Finding
            // that from the name node would search the file from its root.
            "directive_definition" => child(node, "name").map(|_| node),
            "fragment_definition" => child(node, "fragment_name"),
            _ => child(node, "name"),
        };
        let Some(name) = name else {
            return;
        };
        let range = self.definition_range(node);
        self.definitions
            .push(Definition::new(Vec::new(), name, range, None));
        self.push_members(node, name);
    }

    /// Adds the members in the `extend` at `node`, as members of the type it extends.
    fn push_extension(&mut self, node: Node<'tree>) {
        let Some(name) = child(node, "name") else {
            return;
        };
        let range = self.definition_range(node);
        // The parser may have skipped a member of the type. The error is outside the type's own
        // text, so an unreadable member stands for the skipped one. Without it, a comparison of the
        // type would pass. The type's name is only there for the message.
        if let Some(error) = self
            .errors
            .iter()
            .find(|error| code_symbols::error_in(&range, &error.byte_range()))
        {
            self.definitions
                .push(Definition::new(vec![name], name, error.byte_range(), None));
        }
        self.push_members(node, name);
    }

    /// Adds the fields or enum values of `node`, a type or an `extend`, as members of the type
    /// called `type_name`.
    fn push_members(&mut self, node: Node<'tree>, type_name: Node<'tree>) {
        let Some(body) = body(node) else {
            return;
        };
        let mut cursor = body.walk();
        for member in body.named_children(&mut cursor) {
            let name = match member.kind() {
                "field_definition" | "input_value_definition" => child(member, "name"),
                "enum_value_definition" => child(member, "enum_value"),
                _ => None,
            };
            if let Some(name) = name {
                let range = self.member_range(member);
                self.definitions.push(Definition::new(
                    vec![type_name],
                    name,
                    range,
                    default_value(member),
                ));
            }
        }
    }

    /// The byte range of `node`, a definition or an `extend`, with the text that the parser skipped
    /// at its end.
    fn definition_range(&self, node: Node<'tree>) -> Range<usize> {
        let range = range(node);
        // The `}` ends the definition, so no part of it can come after.
        if body(node).is_some() || child(node, "selection_set").is_some() {
            return range;
        }
        let end = self
            .skipped_after(node)
            .filter(|skipped| !starts_definition(node_text(skipped, self.source)))
            .map_or(range.end, |skipped| skipped.end_byte());
        range.start..end
    }

    /// The byte range of `member`, a field or an enum value, with the text that the parser skipped
    /// at its end.
    fn member_range(&self, member: Node<'tree>) -> Range<usize> {
        // Text that starts with a name or a description belongs to the next member, unless it touches
        // this one. Then it can be the rest of an unclosed `"""` string, read as `""` and `"...`.
        let starts_member = |text: &str| {
            text.starts_with(|first: char| first.is_alphabetic() || matches!(first, '_' | '"'))
        };
        let range = range(member);
        let end = self
            .skipped_after(member)
            .filter(|skipped| {
                skipped.start_byte() == range.end || !starts_member(node_text(skipped, self.source))
            })
            .map_or(range.end, |skipped| skipped.end_byte());
        range.start..end
    }

    /// The text that the parser skipped right after `definition`, if any. The parser can end a
    /// definition before text it can't read, and skip the rest, so the text can belong to the
    /// definition.
    fn skipped_after(&self, definition: Node<'tree>) -> Option<Node<'tree>> {
        let end = definition.end_byte();
        let next = self
            .errors
            .partition_point(|error| error.start_byte() < end);
        self.errors.get(next).copied().filter(|error| {
            // The other errors are tokens that the parser missed, and hold no text.
            error.is_error()
                && self
                    .source
                    .get(end..error.start_byte())
                    .is_some_and(is_ignored)
        })
    }
}

/// The node with the members of `node`, a type or an `extend`. Returns `None` when it has none, as
/// in `type Marker`, and for any other definition.
fn body(node: Node<'_>) -> Option<Node<'_>> {
    child(node, "fields_definition")
        .or_else(|| child(node, "input_fields_definition"))
        .or_else(|| child(node, "enum_values_definition"))
}

/// The default of `member`. Returns `None` when it has none. Only an input field can have one.
fn default_value(member: Node<'_>) -> Option<Node<'_>> {
    // The grammar puts every value in a `value` node.
    value_after(child(member, "default_value")?, "=")?.named_child(0)
}

/// The byte range of `definition`, which can also be an `extend` or a member, without its
/// description.
fn range(definition: Node<'_>) -> Range<usize> {
    let mut cursor = definition.walk();
    // A comment can follow the description.
    let start = definition
        .children(&mut cursor)
        .find(|part| part.kind() != "description" && !part.is_extra())
        .expect("a definition holds at least its name")
        .start_byte();
    start..definition.end_byte()
}

/// Whether `text` starts a definition or an `extend`, with a description or a keyword.
fn starts_definition(text: &str) -> bool {
    let keywords = [
        "directive",
        "enum",
        "extend",
        "fragment",
        "input",
        "interface",
        "mutation",
        "query",
        "scalar",
        "schema",
        "subscription",
        "type",
        "union",
    ];
    text.starts_with('"')
        || text
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next()
            .is_some_and(|word| keywords.contains(&word))
}

/// Whether GraphQL ignores all of `text`: white space, commas, byte order marks and comments.
fn is_ignored(text: &str) -> bool {
    // GraphQL ends a line at a lone `\r` too, which `lines` doesn't.
    text.split(['\n', '\r']).all(|line| {
        let content = line.trim_start_matches([' ', '\t', ',', '\u{feff}']);
        content.is_empty() || content.starts_with('#')
    })
}

fn comments_parser() -> impl CommentsParser {
    let graphql_language = tree_sitter_graphql::LANGUAGE.into();
    python_style_comments_parser(&graphql_language, "comment", &["#"])
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, text_of, unresolved, value, values,
    };
    use crate::symbols::{LeafPathsError, SymbolPath, SymbolRoot, Symbols, SymbolsParser};

    /// The symbols of `source`, a GraphQL file.
    fn graphql(source: &str) -> anyhow::Result<Symbols> {
        CodeSymbolsParser::new(&tree_sitter_graphql::LANGUAGE.into(), GraphQl).parse(source)
    }

    #[test]
    fn file_with_every_definition_parse_symbols_returns_definitions_and_members_in_order()
    -> anyhow::Result<()> {
        // Each type is a symbol, with its fields or enum values under it. So is each directive, with
        // its `@`, as a type can have the same name. So is each operation and fragment that has a
        // name. Arguments, the members of a union, the operation types of a schema, variables and
        // selected fields are not.
        let source = r#"schema {
  query: Query
}

directive @key(fields: String = "id") repeatable on OBJECT | INTERFACE

directive @User on OBJECT

type User implements Node & Named @key(fields: "id") {
  id: ID!
  email: String! @deprecated(reason: "Use contact")
  avatar(size: Int = 80, format: Format): String
}

type Marker

interface Node {
  id: ID!
}

input Page {
  size: Int = 20 @constraint(max: 100)
  after: ID
}

enum Role {
  ADMIN
  GUEST @deprecated
}

union SearchResult = User | Post

scalar DateTime @specifiedBy(url: "https://example.com")

query GetUser($id: ID! = 5) @cached {
  person: user(id: $id) {
    id
    ...UserFields
  }
}

mutation AddUser {
  addUser
}

subscription OnUser {
  user
}

fragment UserFields on User {
  email
}

query {
  users
}

{
  roles
}
"#;

        // <block affects="docs/symbols.md#/Symbols/GraphQL">
        assert_eq!(
            symbols(&graphql(source)?, source),
            vec![
                symbol(
                    "/@key",
                    r#"directive @key(fields: String = "id") repeatable on OBJECT | INTERFACE"#,
                    None
                ),
                symbol("/@User", "directive @User on OBJECT", None),
                symbol("/User", text_of(source, "type User", "\n}")?, None),
                symbol("/User/id", "id: ID!", None),
                symbol(
                    "/User/email",
                    r#"email: String! @deprecated(reason: "Use contact")"#,
                    None
                ),
                symbol(
                    "/User/avatar",
                    "avatar(size: Int = 80, format: Format): String",
                    None
                ),
                symbol("/Marker", "type Marker", None),
                symbol("/Node", "interface Node {\n  id: ID!\n}", None),
                symbol("/Node/id", "id: ID!", None),
                symbol("/Page", text_of(source, "input Page", "\n}")?, None),
                symbol(
                    "/Page/size",
                    "size: Int = 20 @constraint(max: 100)",
                    Some("20")
                ),
                symbol("/Page/after", "after: ID", None),
                symbol("/Role", text_of(source, "enum Role", "\n}")?, None),
                symbol("/Role/ADMIN", "ADMIN", None),
                symbol("/Role/GUEST", "GUEST @deprecated", None),
                symbol("/SearchResult", "union SearchResult = User | Post", None),
                symbol(
                    "/DateTime",
                    r#"scalar DateTime @specifiedBy(url: "https://example.com")"#,
                    None
                ),
                symbol("/GetUser", text_of(source, "query GetUser", "\n}")?, None),
                symbol("/AddUser", "mutation AddUser {\n  addUser\n}", None),
                symbol("/OnUser", "subscription OnUser {\n  user\n}", None),
                symbol(
                    "/UserFields",
                    "fragment UserFields on User {\n  email\n}",
                    None
                ),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn extensions_parse_symbols_returns_their_members_under_the_type() -> anyhow::Result<()> {
        // An `extend` adds its members to the type, defined in the file or not. It is not a symbol
        // itself, so one without members gives nothing. Neither does an `extend schema`.
        let source = r#"extend schema {
  query: Query
  mutation: Mutation
}

extend schema @link(url: "https://example.com", import: ["@key"])

type User {
  id: ID!
}

extend type User {
  name: String
}

extend type Query {
  user(id: ID!): User
}

extend interface Node {
  key: String
}

extend input Page {
  size: Int = 20
}

extend enum Role {
  GUEST
}

extend type Post @key(fields: "id")
extend union SearchResult = User
extend scalar DateTime @specifiedBy(url: "https://example.com")
"#;

        assert_eq!(
            symbols(&graphql(source)?, source),
            vec![
                symbol("/User", "type User {\n  id: ID!\n}", None),
                symbol("/User/id", "id: ID!", None),
                symbol("/User/name", "name: String", None),
                symbol("/Query/user", "user(id: ID!): User", None),
                symbol("/Node/key", "key: String", None),
                symbol("/Page/size", "size: Int = 20", Some("20")),
                symbol("/Role/GUEST", "GUEST", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn descriptions_parse_symbols_leaves_them_out_of_what_they_describe() -> anyhow::Result<()> {
        // A description is a doc comment: a symbol starts after its own, and after a comment that
        // follows it. A type still holds the descriptions of its members.
        let source = r#""""
A person.
"""
type User {
  "Shown in lists."
  # Not unique.
  name: String
}

"A page."
# Counted from 0.
input Page {
  "How many." size: Int = 20, "Where to start." after: ID
}

"What a user can do."
enum Role {
  """Everything."""
  ADMIN
}

"Has an id."
interface Node {
  "Unique." id: ID!
}

"What a search finds."
union SearchResult = User

"In UTC."
scalar DateTime

"Marks a key."
# On any type.
directive @key on OBJECT
"#;

        assert_eq!(
            symbols(&graphql(source)?, source),
            vec![
                symbol("/User", text_of(source, "type User", "\n}")?, None),
                symbol("/User/name", "name: String", None),
                symbol("/Page", text_of(source, "input Page", "\n}")?, None),
                symbol("/Page/size", "size: Int = 20", Some("20")),
                symbol("/Page/after", "after: ID", None),
                symbol("/Role", text_of(source, "enum Role", "\n}")?, None),
                symbol("/Role/ADMIN", "ADMIN", None),
                symbol("/Node", text_of(source, "interface Node", "\n}")?, None),
                symbol("/Node/id", "id: ID!", None),
                symbol("/SearchResult", "union SearchResult = User", None),
                symbol("/DateTime", "scalar DateTime", None),
                symbol("/@key", "directive @key on OBJECT", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn input_field_defaults_parse_symbols_returns_them_as_values() -> anyhow::Result<()> {
        // The value of an input field is its default. A string loses its quotes, and any other
        // default stays as written.
        let source = r#"input Page {
  size: Int = -20
  ratio: Float = 1.5e3
  strict: Boolean = true
  after: ID = null
  role: Role = ADMIN
  tags: [String] = ["a", "b"]
  order: Order = { by: "name" }
  label: String = "first # page"
  empty: String = ""
  required: String!
}
"#;

        assert_eq!(
            values(&graphql(source)?, source)[1..],
            [
                value("/Page/size", "-20"),
                value("/Page/ratio", "1.5e3"),
                value("/Page/strict", "true"),
                value("/Page/after", "null"),
                value("/Page/role", "ADMIN"),
                value("/Page/tags", r#"["a", "b"]"#),
                value("/Page/order", r#"{ by: "name" }"#),
                value("/Page/label", "first # page"),
                value("/Page/empty", ""),
                ("/Page/required".to_string(), None),
            ]
        );
        Ok(())
    }

    #[test]
    fn block_string_defaults_parse_symbols_removes_the_indentation_their_lines_share()
    -> anyhow::Result<()> {
        // The lines after the first one lose the indentation they share, and blank lines at the
        // start and the end are dropped. The only escape is the one for three quotes.
        let source = concat!(
            r#"input Texts {
  one_line: String = """say "hi" """
  indented: String = """

    a
      b

    c

  """
  text_on_first_line: String = """  a
      b
        c"""
  backslash: String = """a\nb"""
  quotes: String = """\""" and \\""""""
  blank: String = """

  """
"#,
            "  tabs: String = \"\"\"\n\t\ta\n\t\t\tb\n\t\"\"\"\n",
            "}\n",
        );

        let expected = [
            value("/Texts/one_line", r#"say "hi" "#),
            value("/Texts/indented", "a\n  b\n\nc"),
            value("/Texts/text_on_first_line", "  a\nb\n  c"),
            value("/Texts/backslash", r"a\nb"),
            value("/Texts/quotes", r#"""" and \""""#),
            value("/Texts/blank", ""),
            value("/Texts/tabs", "a\n\tb"),
        ];
        assert_eq!(values(&graphql(source)?, source)[1..], expected);
        // A file with other line ends gives the same text.
        let source = source.replace('\n', "\r\n");
        assert_eq!(values(&graphql(&source)?, &source)[1..], expected);
        Ok(())
    }

    #[test]
    fn string_defaults_with_escapes_parse_symbols_decodes_them() -> anyhow::Result<()> {
        // The value of a string is the text its escapes stand for.
        let source = r#"input Texts {
  characters: String = "a\"b\\c\/d\be\ff\ng\rh\ti"
  escaped_backslash: String = "\\n"
  four_digits: String = "caf\u00e9"
  braces: String = "caf\u{e9} \u{0000e9} \u{1F600} \u{10FFFF}"
  two_halves: String = "\uD83D\uDE00"
}
"#;

        assert_eq!(
            values(&graphql(source)?, source)[1..],
            [
                value("/Texts/characters", "a\"b\\c/d\u{8}e\u{c}f\ng\rh\ti"),
                value("/Texts/escaped_backslash", r"\n"),
                value("/Texts/four_digits", "café"),
                value("/Texts/braces", "café é 😀 \u{10FFFF}"),
                value("/Texts/two_halves", "😀"),
            ]
        );
        Ok(())
    }

    #[test]
    fn string_default_with_invalid_escape_parse_symbols_is_unreadable() -> anyhow::Result<()> {
        // GraphQL rejects these strings, so they have no value to compare.
        let cases = [
            (r"\q", r"`\q` is not an escape in a GraphQL string"),
            (r"\x41", r"`\x` is not an escape in a GraphQL string"),
            (r"\u12", r"`\u12` is not an escape in a GraphQL string"),
            (r"\u{}", r"`\u{}` is not an escape in a GraphQL string"),
            (
                r"\u{+41}",
                r"`\u{+41}` is not an escape in a GraphQL string",
            ),
            (r"\u{41", r"`\u{41` is not an escape in a GraphQL string"),
            (r"\u{110000}", r"`\u{110000}` stands for no character"),
            // Only escapes without braces can be the two halves of one character.
            (r"\u{D83D}\u{DE00}", r"`\u{D83D}` stands for no character"),
            (
                r"\uD83D",
                "the string holds U+D83D, which is only half of a character",
            ),
        ];

        for (content, problem) in cases {
            let source = format!("input Page {{ label: String = \"{content}\" }}\n");
            assert_eq!(
                unresolved(&graphql(&source)?, &source, "/Page/label")?,
                decode_error(1, 30, problem),
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn strings_with_escapes_parse_symbols_hides_no_definition() -> anyhow::Result<()> {
        // A quote after a backslash doesn't end the string. What comes after the string is read as
        // usual, and a definition inside the string is only text.
        let source = r#"query Search {
  users(match: "a\nb")
}

query Docs {
  page(text: """a \""" query Fake { id } """)
}

"Say \"hi\"."
type User {
  old: Int @deprecated(reason: "Use \"id\"")
}

scalar Date @specifiedBy(url: "a\\")
"#;

        assert_eq!(
            symbols(&graphql(source)?, source),
            vec![
                symbol("/Search", text_of(source, "query Search", "\n}")?, None),
                symbol("/Docs", text_of(source, "query Docs", "\n}")?, None),
                symbol("/User", text_of(source, "type User", "\n}")?, None),
                symbol(
                    "/User/old",
                    r#"old: Int @deprecated(reason: "Use \"id\"")"#,
                    None
                ),
                symbol("/Date", r#"scalar Date @specifiedBy(url: "a\\")"#, None),
            ]
        );
        Ok(())
    }

    #[test]
    fn names_that_are_keywords_parse_symbols_returns_them() -> anyhow::Result<()> {
        // GraphQL has no reserved names, except a few for enum values.
        let source = r"type query { type: Int on: Int input(enum: Int): Int }
enum input { type extend query }
directive @on on OBJECT
query mutation { id }
fragment type on User { id }
";

        assert_eq!(
            values(&graphql(source)?, source)
                .into_iter()
                .map(|(path, _)| path)
                .collect::<Vec<_>>(),
            [
                "/query",
                "/query/type",
                "/query/on",
                "/query/input",
                "/input",
                "/input/type",
                "/input/extend",
                "/input/query",
                "/@on",
                "/mutation",
                "/type",
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_error_parse_symbols_makes_the_definitions_that_hold_it_unreadable()
    -> anyhow::Result<()> {
        // Each type holds one error: a field without a colon, and an argument without one.
        let source = r#"type Broken {
  id: ID!
  name String
}

type Outdated {
  id: ID!
  old: Int @deprecated(reason "Use id")
}

type After {
  id: ID!
}
"#;
        let parsed = graphql(source)?;

        assert_eq!(
            unresolved(&parsed, source, "/Broken")?,
            syntax_error(3, 3, "Broken")
        );
        assert_eq!(
            unresolved(&parsed, source, "/Outdated")?,
            syntax_error(8, 23, "Outdated")
        );
        assert_eq!(
            unresolved(&parsed, source, "/Outdated/old")?,
            syntax_error(8, 23, "old")
        );
        assert_eq!(
            symbols(&parsed, source),
            vec![
                symbol("/Broken/id", "id: ID!", None),
                symbol("/Outdated/id", "id: ID!", None),
                symbol("/After", "type After {\n  id: ID!\n}", None),
                symbol("/After/id", "id: ID!", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn directive_in_skipped_text_parse_symbols_is_unreadable() -> anyhow::Result<()> {
        // The file defines the directive, so "not found" would be wrong. The path has its `@`, as
        // it does when the parser reads the definition.
        let source = "type User { id: ID! }\ndirective @key OBJECT\n";

        assert_eq!(
            unresolved(&graphql(source)?, source, "/@key")?,
            syntax_error(2, 1, "@key")
        );
        Ok(())
    }

    #[test]
    fn text_skipped_after_a_definition_parse_symbols_makes_it_unreadable() -> anyhow::Result<()> {
        // The parser can end a definition before text that is not valid, such as an unclosed string or
        // an argument without a colon, and skip the rest. The definition would look complete without
        // its end.
        let cases = [
            (
                "type User {\n  id: ID!\n  split(by: String = \"a): Int\n}\n",
                "/User",
                syntax_error(1, 11, "User"),
            ),
            (
                "scalar Date @specifiedBy(url \"a\")\n",
                "/Date",
                syntax_error(1, 25, "Date"),
            ),
            (
                "enum Role {\n  ADMIN @label(text \"a\")\n}\n",
                "/Role/ADMIN",
                syntax_error(2, 15, "ADMIN"),
            ),
            // The last quotes are escaped, so the string has no end. Its first two quotes look like an
            // empty string.
            (
                "input Page {\n  label: String = \"\"\"C:\\temp\\\"\"\"\n  size: Int = 5\n}\n",
                "/Page/label",
                syntax_error(2, 21, "label"),
            ),
            // A comma, a comment, a tab and a byte order mark can come before the skipped text.
            (
                "scalar Date @on, # A comment.\n\t\u{feff}(url \"a\")\n",
                "/Date",
                syntax_error(2, 3, "Date"),
            ),
            // Each kind of line end can come before the skipped text.
            (
                "scalar Date @on\r(url \"a\")\n",
                "/Date",
                syntax_error(1, 17, "Date"),
            ),
            (
                "enum Role {\r\n  ADMIN @label\r\n(text \"a\")\r\n}\r\n",
                "/Role/ADMIN",
                syntax_error(3, 1, "ADMIN"),
            ),
            // The parser doesn't know this location.
            (
                "directive @key on OBJECT | TYPE\n",
                "/@key",
                syntax_error(1, 26, "@key"),
            ),
        ];

        for (source, path, expected) in cases {
            assert_eq!(
                unresolved(&graphql(source)?, source, path)?,
                expected,
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn text_skipped_elsewhere_parse_symbols_keeps_the_definition() -> anyhow::Result<()> {
        let cases = [
            // The `}` ends the type, so the skipped text is not a part of it.
            (
                "type User {\n  id: ID!\n}\n}\n",
                "/User",
                "type User {\n  id: ID!\n}",
            ),
            (
                "query GetUser { id }\n}\n",
                "/GetUser",
                "query GetUser { id }",
            ),
            // A description starts the next definition, so it can't continue this one.
            (
                "directive @key on OBJECT\n\"Finds users.\" query Search { id }\n",
                "/@key",
                "directive @key on OBJECT",
            ),
            // So does a keyword.
            (
                "directive @key on OBJECT\ndirective @bad OBJECT\n",
                "/@key",
                "directive @key on OBJECT",
            ),
            (
                "scalar Date\nextend Post { id: ID! }\n",
                "/Date",
                "scalar Date",
            ),
            // The parser skips nothing here. It only misses the `}` after the comment.
            (
                "type User {\n  id: ID!\n  # The end.\n",
                "/User/id",
                "id: ID!",
            ),
            // The skipped text starts the next field, with its name or its description.
            ("type User { id: ID! _old Int }\n", "/User/id", "id: ID!"),
            (
                "type User { id: ID! \"By name.\" }\n",
                "/User/id",
                "id: ID!",
            ),
            // Another definition comes before the skipped text.
            (
                "type Marker\nscalar Date @specifiedBy(url \"a\")\n",
                "/Marker",
                "type Marker",
            ),
        ];

        for (source, path, expected) in cases {
            let kept = symbols(&graphql(source)?, source);
            assert!(
                kept.contains(&symbol(path, expected, None)),
                "{source}: {kept:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn syntax_error_in_an_extend_leaf_paths_stops_a_comparison_of_the_type() -> anyhow::Result<()> {
        // The parser may have skipped a member of the type, so a comparison could miss it.
        let extensions = [
            // In the body, and after an `extend` that lost its body.
            "extend type User { phone String }",
            "extend type User { split(by String): Int }",
            // The file ends too early.
            "extend type User @key(fields: \"id\"",
            "extend type User implements Node &",
            "extend type User { age: Int # The end.",
        ];

        for extension in extensions {
            let source = format!("type User {{ id: ID! }}\n{extension}\n");
            let symbols = graphql(&source)?;
            let user = SymbolPath::parse("/User")?;
            assert!(
                matches!(
                    symbols.leaf_paths(SymbolRoot::Symbol(&user)),
                    Err(LeafPathsError::Unreadable(_))
                ),
                "{extension}"
            );
            // The type's own text is complete.
            assert!(symbols.resolve(&user).is_ok(), "{extension}");
        }
        // An error in another definition hides no member of this one.
        for other in [
            "extend type User { age: Int }\ntype Post { phone String }",
            "extend type User @key(fields: \"id\")\nextend Post { id: ID! }",
        ] {
            let symbols = graphql(&format!("type User {{ id: ID! }}\n{other}\n"))?;
            assert!(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&SymbolPath::parse("/User")?))
                    .is_ok(),
                "{other}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::test_utils::comment_sources;
    use crate::{languages::Comment, position::Position};

    #[test]
    fn parses_comments_correctly() {
        let mut comments_parser = comments_parser();

        let comments: Vec<Comment> = comments_parser
            .parse(
                r"
# This is a line comment
type Query {
  # Indented comment
  hello: String # inline comment
}
## A section heading repeats the marker.
",
            )
            .collect();

        assert_eq!(
            comments,
            vec![
                Comment {
                    position_range: Position::new(2, 1)..Position::new(2, 25),
                    source_range: 1..25,
                    comment_text: "  This is a line comment".to_string()
                },
                Comment {
                    position_range: Position::new(4, 3)..Position::new(4, 21),
                    source_range: 41..59,
                    comment_text: "  Indented comment".to_string()
                },
                Comment {
                    position_range: Position::new(5, 17)..Position::new(5, 33),
                    source_range: 76..92,
                    comment_text: "  inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(7, 1)..Position::new(7, 41),
                    source_range: 95..135,
                    comment_text: "   A section heading repeats the marker.".to_string()
                },
            ]
        );
    }

    #[test]
    fn hash_in_strings_is_not_a_comment() -> anyhow::Result<()> {
        let contents = r##"# real
"""
# in a block string
"""
type Other {
  field(message: "# in a string"): String
  quotes(message: "\"# after an escape"): String
  block(message: """\"""# after an escape"""): String
}
"##;
        assert_eq!(comment_sources(&mut parser(), contents)?, ["# real"]);
        Ok(())
    }
}
