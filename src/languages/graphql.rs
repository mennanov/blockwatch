use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, child, value_after,
};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, node_text, python_style_comments_parser,
    walk_tree,
};
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for GraphQL, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(CodeSymbolsParser::new(
        &tree_sitter_graphql::LANGUAGE.into(),
        GraphQl,
    ))
}

/// GraphQL, whose files hold types, and whose types hold their fields or enum values.
struct GraphQl;

impl CodeLanguage for GraphQl {
    /// The types under `root`, the root of a GraphQL file's syntax tree, and their members, in
    /// document order. A type comes before its members. The members of an `extend` are members of
    /// the type it extends, and the `extend` itself is not a definition.
    fn definitions<'tree>(&self, root: Node<'tree>, _source: &str) -> Vec<Definition<'tree>> {
        let mut definitions = Vec::new();
        walk_tree(root, |node| {
            let is_extension = match node.kind() {
                "source_file"
                | "document"
                | "definition"
                | "type_system_definition"
                | "type_system_extension"
                | "type_definition"
                | "type_extension" => return true,
                "scalar_type_definition"
                | "object_type_definition"
                | "interface_type_definition"
                | "union_type_definition"
                | "enum_type_definition"
                | "input_object_type_definition" => false,
                // An `extend` of a scalar or a union has no members.
                "object_type_extension"
                | "interface_type_extension"
                | "enum_type_extension"
                | "input_object_type_extension" => true,
                _ => return false,
            };
            if let Some(name) = child(node, "name") {
                if !is_extension {
                    definitions.push(definition(node, Vec::new(), name));
                }
                push_members(node, name, &mut definitions);
            }
            false
        });
        definitions
    }

    /// Returns the text of a string, in `"` or `"""` quotes. Returns `None` for any other node,
    /// such as a number or a list.
    ///
    /// # Errors
    /// Returns an error if the string has no closing quotes.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        if node.kind() != "string_value" {
            return Ok(None);
        }
        let literal = node_text(node, source);
        let text = if literal.starts_with(BLOCK_QUOTES) {
            block_text(code_symbols::between_quotes(literal, BLOCK_QUOTES)?)
        } else {
            // The grammar reads no string with a backslash, so there is no escape to decode.
            code_symbols::between_quotes(literal, "\"")?.to_string()
        };
        Ok(Some(text))
    }
}

/// The quotes that open and close a block string, which can hold line breaks.
const BLOCK_QUOTES: &str = "\"\"\"";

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

/// Adds the fields or enum values of `node`, a type or an `extend`, to `definitions`, as members of
/// the type called `type_name`.
fn push_members<'tree>(
    node: Node<'tree>,
    type_name: Node<'tree>,
    definitions: &mut Vec<Definition<'tree>>,
) {
    let body = child(node, "fields_definition")
        .or_else(|| child(node, "input_fields_definition"))
        .or_else(|| child(node, "enum_values_definition"));
    let Some(body) = body else {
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
            definitions.push(definition(member, vec![type_name], name));
        }
    }
}

/// The definition of `name` at `node`, a type or a member of the type whose name is in `parents`.
/// It leaves out the description. Its value is the default, which only an input field can have.
fn definition<'tree>(
    node: Node<'tree>,
    parents: Vec<Node<'tree>>,
    name: Node<'tree>,
) -> Definition<'tree> {
    let mut cursor = node.walk();
    // A comment can follow the description.
    let start = node
        .children(&mut cursor)
        .find(|part| part.kind() != "description" && !part.is_extra())
        .expect("a definition holds at least its name")
        .start_byte();
    // The grammar puts every value in a `value` node.
    let default = child(node, "default_value")
        .and_then(|default| value_after(default, "="))
        .and_then(|value| value.named_child(0));
    Definition::new(parents, name, start..node.end_byte(), default)
}

fn comments_parser() -> impl CommentsParser {
    let graphql_language = tree_sitter_graphql::LANGUAGE.into();
    python_style_comments_parser(&graphql_language, "comment", &["#"])
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        symbol, symbols, syntax_error, text_of, unresolved, value, values,
    };
    use crate::symbols::{Symbols, SymbolsParser};

    /// The symbols of `source`, a GraphQL file.
    fn graphql(source: &str) -> anyhow::Result<Symbols> {
        CodeSymbolsParser::new(&tree_sitter_graphql::LANGUAGE.into(), GraphQl).parse(source)
    }

    #[test]
    fn file_with_every_type_parse_symbols_returns_types_and_members_in_order() -> anyhow::Result<()>
    {
        // Each type is a symbol, with its fields or enum values under it. Arguments, the members of
        // a union and the operation types of a schema are not.
        let source = r#"schema {
  query: Query
}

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
"#;

        // <block affects="docs/symbols.md#/Symbols/GraphQL">
        assert_eq!(
            symbols(&graphql(source)?, source),
            vec![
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
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn extensions_parse_symbols_returns_their_members_under_the_type() -> anyhow::Result<()> {
        // An `extend` adds its members to the type, defined in the file or not. It is not a symbol
        // itself, so one without members gives nothing.
        let source = r#"type User {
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
        // start and the end are dropped.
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
    fn names_that_are_keywords_parse_symbols_returns_them() -> anyhow::Result<()> {
        // GraphQL has no reserved names, except a few for enum values.
        let source = r"type query { type: Int on: Int input(enum: Int): Int }
enum input { type extend query }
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
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_error_parse_symbols_makes_the_definitions_that_hold_it_unreadable()
    -> anyhow::Result<()> {
        // The grammar reads no string with an escape, so the second type has an error too.
        let source = r#"type Broken {
  id: ID!
  name String
}

type Escaped {
  id: ID!
  old: Int @deprecated(reason: "Use \"id\"")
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
            unresolved(&parsed, source, "/Escaped")?,
            syntax_error(8, 32, "Escaped")
        );
        assert_eq!(
            unresolved(&parsed, source, "/Escaped/old")?,
            syntax_error(8, 32, "old")
        );
        assert_eq!(
            symbols(&parsed, source),
            vec![
                symbol("/Broken/id", "id: ID!", None),
                symbol("/Escaped/id", "id: ID!", None),
                symbol("/After", "type After {\n  id: ID!\n}", None),
                symbol("/After/id", "id: ID!", None),
            ]
        );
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
}
"##;
        assert_eq!(comment_sources(&mut parser(), contents)?, ["# real"]);
        Ok(())
    }
}
