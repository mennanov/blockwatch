use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, NestedWalk, child,
};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, SLASH_MARKERS, c_style_comments_parser,
    node_text,
};
use std::borrow::Cow;
use std::ops::Range;
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for Rust, with its symbols.
pub(crate) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(CodeSymbolsParser::new(
        &tree_sitter_rust_orchard::LANGUAGE.into(),
        Rust,
    ))
}

/// Rust, whose files and modules hold constants, statics, functions, types, traits, macros and
/// modules, and whose types and traits hold their members.
struct Rust;

impl CodeLanguage for Rust {
    /// The items under `root`, the root of a Rust file's syntax tree, with the variants of enums,
    /// the named fields of structs and unions, the items of traits, and the constants that a type
    /// has in its own `impl` blocks, in document order. The items of an inline module are members
    /// of the module. `source` is the text of the file.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
        code_symbols::nested_definitions(root, |body, parents, walk| {
            push_members(body, parents, walk, source);
        })
    }

    /// Decodes a Rust string literal. Returns `None` for any other node, and for a byte string or a
    /// C string.
    ///
    /// # Errors
    /// Returns an error if an escape stands for no character.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        match node.kind() {
            // A byte string or a C string starts with its prefix, such as `br"` or `c"`.
            "string_literal" | "raw_string_literal"
                if !node_text(node, source).starts_with(['b', 'c']) =>
            {
                string_content(node, source).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// The text of `name` in `source` without the `r#` of a raw identifier, such as `r#type`.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        let text = node_text(name, source);
        Cow::Borrowed(text.strip_prefix("r#").unwrap_or(text))
    }
}

/// Adds the definitions of the members of `body`, the root of a file or the body of a type, a
/// trait or a module, to `walk`. `parents` are the names of the definitions that `body` belongs
/// to. Adds the body of each type, trait and module in `body` to `walk`, with its own parents.
/// `source` is the text of the file.
fn push_members<'tree>(
    body: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
    source: &str,
) {
    // The grammar puts the attributes of a field in front of it, not inside it.
    let mut field_attributes = None;
    let mut cursor = body.walk();
    for member in body.named_children(&mut cursor) {
        let field = |name| member.child_by_field_name(name);
        let (value, body) = match member.kind() {
            "attributes" => {
                field_attributes = Some(member);
                continue;
            }
            "impl_item" => {
                push_impl_constants(member, parents, walk);
                continue;
            }
            // A variant ends its path, so the paths under an enum are always its variants, even
            // when some have fields.
            "const_item" | "static_item" | "enum_variant" => (field("value"), None),
            "enum_item" | "struct_item" | "union_item" | "trait_item" => (None, field("body")),
            "type_item"
            | "function_item"
            | "function_signature_item"
            | "field_declaration"
            | "macro_definition" => (None, None),
            // `mod file;` only says which file holds the module.
            "mod_item" if field("body").is_some() => (None, field("body")),
            _ => continue,
        };
        // `const _` runs a check at compile time, and code can't refer to it.
        if let Some(name) = field("name").filter(|name| node_text(name, source) != "_") {
            let attributes = field_attributes
                .take()
                .or_else(|| child(member, "attributes"));
            let range = member_range(member, attributes);
            walk.add_definition_with_body(parents, name, range, value, body);
        }
    }
}

/// Adds the constants of `block`, an `impl` block, to `walk` as members of the type it is for.
/// `parents` are the names of the definitions that `block` belongs to. Adds nothing for the `impl`
/// of a trait, or for a type that is not a plain name, such as `fmt::Error` or `dyn Named`.
fn push_impl_constants<'tree>(
    block: Node<'tree>,
    parents: &[Node<'tree>],
    walk: &mut NestedWalk<'tree>,
) {
    // Two traits can have items with the same name, so their paths would be ambiguous.
    if block.child_by_field_name("trait").is_some() {
        return;
    }
    let type_name = block
        .child_by_field_name("type")
        .and_then(|implemented| match implemented.kind() {
            "generic_type" => implemented.child_by_field_name("type"),
            _ => Some(implemented),
        })
        .filter(|name| name.kind() == "type_identifier");
    let (Some(type_name), Some(body)) = (type_name, block.child_by_field_name("body")) else {
        return;
    };
    let parents = [parents, &[type_name]].concat();
    let mut cursor = body.walk();
    // The parser may have skipped a constant of the type. The error is outside the type's own text,
    // so an unreadable member stands for the constant. Without it, a comparison of the type would
    // pass. The type's name is only there for the message. An error inside a function hides no
    // constant.
    if let Some(error) = body.children(&mut cursor).find(Node::is_error) {
        walk.add_definition(&parents, type_name, error.byte_range(), None);
    }
    // Functions are left out. They would mix into a comparison of the type's fields or variants,
    // and a getter with the name of its field would make the path ambiguous.
    for constant in body
        .named_children(&mut cursor)
        .filter(|item| item.kind() == "const_item")
    {
        if let Some(name) = constant.child_by_field_name("name") {
            let range = member_range(constant, child(constant, "attributes"));
            let value = constant.child_by_field_name("value");
            walk.add_definition(&parents, name, range, value);
        }
    }
}

/// The byte range of `member`, from the first of its `attributes` if it has one, to its end.
fn member_range(member: Node<'_>, attributes: Option<Node<'_>>) -> Range<usize> {
    // The doc comments above the member are part of `attributes`, but don't belong to it, even
    // with attributes between them.
    let first_attribute = attributes.and_then(|attributes| child(attributes, "attribute_item"));
    let mut cursor = member.walk();
    let start = first_attribute
        .or_else(|| {
            member
                .children(&mut cursor)
                .find(|node| node.kind() != "attributes" && !node.is_extra())
        })
        .expect("a member has a keyword or a name after its attributes")
        .start_byte();
    start..member.end_byte()
}

/// The text that `literal`, a string or raw string literal, stands for, with its escapes
/// decoded.
///
/// # Errors
/// Returns an error if an escape stands for no character.
fn string_content(literal: &Node, source: &str) -> anyhow::Result<String> {
    let mut text = String::new();
    // After a backslash at the end of a line, Rust skips the white space that starts the next
    // lines.
    let mut joined = false;
    let mut cursor = literal.walk();
    // A raw string has no escapes, only its content.
    for part in literal.named_children(&mut cursor) {
        let written = node_text(&part, source);
        match part.kind() {
            "escape_sequence" if matches!(written, "\\\n" | "\\\r") => joined = true,
            "escape_sequence" => {
                joined = false;
                text.push(escaped_character(written)?);
            }
            _ => {
                let written = if joined {
                    written.trim_start_matches([' ', '\t', '\n', '\r'])
                } else {
                    written
                };
                // Rust reads a CRLF line end in a file as a line feed.
                text.push_str(&written.replace("\r\n", "\n"));
            }
        }
    }
    Ok(text)
}

/// The character that `escape`, such as `\n` or `\u{e9}`, stands for.
///
/// # Errors
/// Returns an error if `escape` is not a Rust escape, or its code is not a character.
fn escaped_character(escape: &str) -> anyhow::Result<char> {
    match escape {
        r"\n" => Ok('\n'),
        r"\r" => Ok('\r'),
        r"\t" => Ok('\t'),
        r"\0" => Ok('\0'),
        r"\\" => Ok('\\'),
        r"\'" => Ok('\''),
        r#"\""# => Ok('"'),
        _ => {
            // An escape that Rust doesn't have, such as `\d`, has no digits, so it stands for no
            // character.
            let digits = escape
                .strip_prefix(r"\x")
                .or_else(|| escape.strip_prefix(r"\u{")?.strip_suffix('}'))
                .unwrap_or_default();
            code_symbols::char_from_digits(escape, digits, 16)
        }
    }
}

fn comments_parser() -> impl CommentsParser {
    let rust_language = tree_sitter_rust_orchard::LANGUAGE.into();
    c_style_comments_parser(
        &rust_language,
        &[
            "line_comment",
            "block_comment",
            "line_outer_doc_comment",
            "block_outer_doc_comment",
        ],
        SLASH_MARKERS,
    )
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, unresolved, value, values,
    };
    use crate::symbols::{LeafPathsError, SymbolPath, SymbolRoot, Symbols, SymbolsParser};

    /// The symbols of `source`, a Rust file.
    fn rust(source: &str) -> anyhow::Result<Symbols> {
        CodeSymbolsParser::new(&tree_sitter_rust_orchard::LANGUAGE.into(), Rust).parse(source)
    }

    #[test]
    fn file_with_every_shape_parse_symbols_returns_every_symbol_in_order() -> anyhow::Result<()> {
        let source = r#"//! Doc.
#![allow(dead_code)]

/// Doc.
pub(crate) const KEY: &str = "L$x";
const MAX_MESSAGE_SIZE: usize = 20 * 1024 * 1024;
static NAMES: [&str; 2] = ["a", "b"];
static mut COUNTER: u32 = 0;
const WRAPPED: u8 = (32);
const _: () = ();

/// Doc.
#[cfg(unix)]
/// Doc.
#[cfg_attr(test, allow(dead_code))]
const PLATFORM: &str = "unix";
#[cfg(windows)]
const PLATFORM: &str = "windows";

use std::fmt;
extern crate alloc;

#[derive(Debug)]
pub enum LogLevel {
    Error = 1,
    #[default]
    Warning,
    Custom(u8),
    Remote { port: u16 },
}
struct Unit;
struct Pair<T>(T, T);
struct Config {
    #[serde(default)]
    // Note.
    pub name: String,
    r#type: u8,
}
union Bits {
    a: u8,
}
type Alias<T> = Vec<T>;
trait Named {
    const LIMIT: u8 = 3;
    type Item;
    fn label(&self) -> String;
}
fn run() {}
pub async unsafe fn fetch() {}
const fn size() -> usize {
    1
}
macro_rules! square {
    ($x:expr) => {
        $x * $x
    };
}
#[cfg(test)]
mod tests {
    const INNER: u8 = 1;
    mod nested {
        impl Config {
            const DEPTH: u8 = 3;
        }
    }
}
mod file;
impl Unit {
    /// Doc.
    #[deprecated]
    pub const LIMIT: u8 = 1;
    fn new() {}
}
impl<T> Elsewhere<T> {
    const SIZE: usize = 2;
}
impl Named for Unit {
    const LIMIT: u8 = 4;
    type Item = u8;
    fn label(&self) -> String {}
}
impl fmt::Error {
    const CODE: u8 = 5;
}
impl dyn Named {
    const KIND: u8 = 6;
}
extern "C" {
    fn external();
    static EXTERNAL: u8;
}
lazy_static! {
    static ref LAZY: u8 = 1;
}
"#;

        // <block affects="docs/symbols.md#/Symbols/Rust">
        assert_eq!(
            symbols(&rust(source)?, source),
            vec![
                symbol(
                    "/KEY",
                    r#"pub(crate) const KEY: &str = "L$x";"#,
                    Some("L$x")
                ),
                symbol(
                    "/MAX_MESSAGE_SIZE",
                    "const MAX_MESSAGE_SIZE: usize = 20 * 1024 * 1024;",
                    Some("20 * 1024 * 1024")
                ),
                symbol(
                    "/NAMES",
                    r#"static NAMES: [&str; 2] = ["a", "b"];"#,
                    Some(r#"["a", "b"]"#)
                ),
                symbol("/COUNTER", "static mut COUNTER: u32 = 0;", Some("0")),
                symbol("/WRAPPED", "const WRAPPED: u8 = (32);", Some("32")),
                symbol(
                    "/PLATFORM",
                    "#[cfg(unix)]\n/// Doc.\n#[cfg_attr(test, allow(dead_code))]\nconst PLATFORM: &str = \"unix\";",
                    Some("unix")
                ),
                symbol(
                    "/PLATFORM",
                    "#[cfg(windows)]\nconst PLATFORM: &str = \"windows\";",
                    Some("windows")
                ),
                symbol(
                    "/LogLevel",
                    "#[derive(Debug)]\npub enum LogLevel {\n    Error = 1,\n    #[default]\n    Warning,\n    Custom(u8),\n    Remote { port: u16 },\n}",
                    None
                ),
                symbol("/LogLevel/Error", "Error = 1", Some("1")),
                symbol("/LogLevel/Warning", "#[default]\n    Warning", None),
                symbol("/LogLevel/Custom", "Custom(u8)", None),
                symbol("/LogLevel/Remote", "Remote { port: u16 }", None),
                symbol("/Unit", "struct Unit;", None),
                symbol("/Pair", "struct Pair<T>(T, T);", None),
                symbol(
                    "/Config",
                    "struct Config {\n    #[serde(default)]\n    // Note.\n    pub name: String,\n    r#type: u8,\n}",
                    None
                ),
                symbol(
                    "/Config/name",
                    "#[serde(default)]\n    // Note.\n    pub name: String",
                    None
                ),
                symbol("/Config/type", "r#type: u8", None),
                symbol("/Bits", "union Bits {\n    a: u8,\n}", None),
                symbol("/Bits/a", "a: u8", None),
                symbol("/Alias", "type Alias<T> = Vec<T>;", None),
                symbol(
                    "/Named",
                    "trait Named {\n    const LIMIT: u8 = 3;\n    type Item;\n    fn label(&self) -> String;\n}",
                    None
                ),
                symbol("/Named/LIMIT", "const LIMIT: u8 = 3;", Some("3")),
                symbol("/Named/Item", "type Item;", None),
                symbol("/Named/label", "fn label(&self) -> String;", None),
                symbol("/run", "fn run() {}", None),
                symbol("/fetch", "pub async unsafe fn fetch() {}", None),
                symbol("/size", "const fn size() -> usize {\n    1\n}", None),
                symbol(
                    "/square",
                    "macro_rules! square {\n    ($x:expr) => {\n        $x * $x\n    };\n}",
                    None
                ),
                symbol(
                    "/tests",
                    "#[cfg(test)]\nmod tests {\n    const INNER: u8 = 1;\n    mod nested {\n        impl Config {\n            const DEPTH: u8 = 3;\n        }\n    }\n}",
                    None
                ),
                symbol("/tests/INNER", "const INNER: u8 = 1;", Some("1")),
                symbol(
                    "/tests/nested",
                    "mod nested {\n        impl Config {\n            const DEPTH: u8 = 3;\n        }\n    }",
                    None
                ),
                symbol(
                    "/tests/nested/Config/DEPTH",
                    "const DEPTH: u8 = 3;",
                    Some("3")
                ),
                symbol(
                    "/Unit/LIMIT",
                    "#[deprecated]\n    pub const LIMIT: u8 = 1;",
                    Some("1")
                ),
                symbol("/Elsewhere/SIZE", "const SIZE: usize = 2;", Some("2")),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn comments_above_item_parse_symbols_leaves_them_out_of_its_range() -> anyhow::Result<()> {
        let source = r"/// Doc.
// Note.
const KEY: u8 = 1;
struct Config {
    /// Doc.
    // Note.
    size: u8,
}
";

        assert_eq!(
            symbols(&rust(source)?, source),
            [
                symbol("/KEY", "const KEY: u8 = 1;", Some("1")),
                symbol(
                    "/Config",
                    "struct Config {\n    /// Doc.\n    // Note.\n    size: u8,\n}",
                    None
                ),
                symbol("/Config/size", "size: u8", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn tuple_with_one_value_parse_symbols_keeps_its_parentheses() -> anyhow::Result<()> {
        // The comma makes `(32,)` a tuple, not a value in parentheses.
        let source = "const SINGLE: (u8,) = (32,);\n";

        assert_eq!(values(&rust(source)?, source), [value("/SINGLE", "(32,)")]);
        Ok(())
    }

    #[test]
    fn string_kinds_parse_symbols_returns_decoded_values() -> anyhow::Result<()> {
        let source = r##"const ESCAPES: &str = "a\n\r\t\\\0\'\"\x41\u{e9}\u{1F600}";
const SPLIT: &str = "a\
    b";
const SPLIT_BLANK: &str = "a\

	  b";
const SPLIT_ESCAPE: &str = "a\
    \t  b";
const RAW: &str = r"a\n";
const RAW_HASH: &str = r#"a "b" \n"#;
const BYTES: &[u8] = b"a\n";
const RAW_BYTES: &[u8] = br"a";
const BYTE: u8 = b'a';
const C_STRING: &CStr = c"a";
const RAW_C_STRING: &CStr = cr"a";
const CHAR: char = 'a';
const CONCAT: &str = concat!("a", "b");
"##;

        assert_eq!(
            values(&rust(source)?, source),
            vec![
                value("/ESCAPES", "a\n\r\t\\\0'\"Aé😀"),
                // A backslash at the end of a line skips the white space after it, line ends too.
                value("/SPLIT", "ab"),
                value("/SPLIT_BLANK", "ab"),
                // An escape ends the white space to skip.
                value("/SPLIT_ESCAPE", "a\t  b"),
                value("/RAW", r"a\n"),
                value("/RAW_HASH", r#"a "b" \n"#),
                value("/BYTES", r#"b"a\n""#),
                value("/RAW_BYTES", r#"br"a""#),
                value("/BYTE", "b'a'"),
                value("/C_STRING", r#"c"a""#),
                value("/RAW_C_STRING", r#"cr"a""#),
                value("/CHAR", "'a'"),
                value("/CONCAT", r#"concat!("a", "b")"#),
            ]
        );
        Ok(())
    }

    #[test]
    fn crlf_line_endings_parse_symbols_reads_line_feeds() -> anyhow::Result<()> {
        // Rust reads every line end in a file as a line feed.
        let source = "const TEXT: &str = \"a\r\nb\";\r\nconst RAW: &str = r\"a\r\nb\";\r\nconst SPLIT: &str = \"a\\\r\n\r\n  b\";\r\n";

        assert_eq!(
            values(&rust(source)?, source),
            vec![
                value("/TEXT", "a\nb"),
                value("/RAW", "a\nb"),
                value("/SPLIT", "ab"),
            ]
        );
        Ok(())
    }

    #[test]
    fn escape_that_is_not_text_parse_symbols_makes_the_name_unreadable() -> anyhow::Result<()> {
        let source = r#"const UNKNOWN: &str = "\d";
const SURROGATE: &str = "\u{D800}";
const TOO_BIG: &str = "\u{110000}";
const FINE: &str = "ok";
"#;

        assert_eq!(
            symbols(&rust(source)?, source),
            vec![symbol("/FINE", r#"const FINE: &str = "ok";"#, Some("ok"))]
        );
        assert_eq!(
            unresolved(&rust(source)?, source, "/UNKNOWN")?,
            decode_error(1, 23, r"`\d` stands for no character")
        );
        assert_eq!(
            unresolved(&rust(source)?, source, "/SURROGATE")?,
            decode_error(2, 25, r"`\u{D800}` stands for no character")
        );
        assert_eq!(
            unresolved(&rust(source)?, source, "/TOO_BIG")?,
            decode_error(3, 23, r"`\u{110000}` stands for no character")
        );
        Ok(())
    }

    #[test]
    fn syntax_errors_parse_symbols_makes_the_names_near_them_unreadable() -> anyhow::Result<()> {
        let source = r"const PORTS: u8 = 8;
fn helper( {
    1
}
const BROKEN: u8 = = 1;
const AFTER: u8 = 3;
struct Config;
impl Config {
    const MAX: u8 = 4;
    @@ Skipped
}
impl Config {
    const MIN: u8 = 5;
    fn new() { let a = = 1; }
}
struct Server;
impl Server {
    const PORT = 6;
}
struct Client;
impl Client {
    fn new() { let a = = 1; }
}
";

        assert_eq!(
            symbols(&rust(source)?, source),
            vec![
                symbol("/PORTS", "const PORTS: u8 = 8;", Some("8")),
                symbol("/AFTER", "const AFTER: u8 = 3;", Some("3")),
                symbol("/Config", "struct Config;", None),
                symbol("/Config/MAX", "const MAX: u8 = 4;", Some("4")),
                symbol("/Config/MIN", "const MIN: u8 = 5;", Some("5")),
                symbol("/Server", "struct Server;", None),
                symbol("/Client", "struct Client;", None),
            ]
        );
        // The parser skipped a constant of `Config` and the only one of `Server`. A comparison of
        // either type would pass without it. The error in `Client` is inside a function.
        let symbols = rust(source)?;
        let comparable = |path: &str| -> anyhow::Result<bool> {
            match symbols.leaf_paths(SymbolRoot::Symbol(&SymbolPath::parse(path)?)) {
                Ok(_) => Ok(true),
                Err(LeafPathsError::Unreadable(_)) => Ok(false),
                Err(error) => anyhow::bail!("{error:?}"),
            }
        };
        assert!(!comparable("/Config")?);
        assert!(!comparable("/Server")?);
        assert!(comparable("/Client")?);
        // A reference to the type itself reads only its own text.
        assert!(symbols.resolve(&SymbolPath::parse("/Server")?).is_ok());
        assert_eq!(
            unresolved(&rust(source)?, source, "/helper")?,
            syntax_error(2, 11, "helper")
        );
        assert_eq!(
            unresolved(&rust(source)?, source, "/BROKEN")?,
            syntax_error(5, 20, "BROKEN")
        );
        Ok(())
    }

    #[test]
    fn span_that_swallows_definitions_parse_symbols_makes_their_names_unreadable()
    -> anyhow::Result<()> {
        // The unclosed `[` makes the parser read the lines after it as part of the array,
        // `AFTER` included.
        let source = r"const PORTS: u8 = 8;
const CONFIG: [u8; 1] = [
    1,

const AFTER: u8 = 3;
";

        assert_eq!(
            symbols(&rust(source)?, source),
            vec![symbol("/PORTS", "const PORTS: u8 = 8;", Some("8"))]
        );
        for name in ["CONFIG", "AFTER"] {
            assert_eq!(
                unresolved(&rust(source)?, source, &format!("/{name}"))?,
                syntax_error(5, 1, name)
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{languages::Comment, position::Position};

    #[test]
    fn character_whose_low_byte_is_star_before_slash_parse_keeps_the_block_comment_open() {
        // `Ԫ` is U+052A, and 0x2A is the code of `*`.
        let source = r"/* Ԫ/ is not an end. */
fn main() {}
";

        let comments: Vec<Comment> = comments_parser().parse(source).collect();

        assert_eq!(
            comments
                .iter()
                .map(|comment| comment.comment_text.as_str())
                .collect::<Vec<_>>(),
            vec!["   Ԫ/ is not an end.   "]
        );
    }

    #[test]
    fn character_whose_low_byte_is_slash_before_star_parse_opens_no_nested_comment() {
        // `是` is U+662F, and 0x2F is the code of `/`.
        let source = r"/* 是* is not a start. */
fn main() {}
";

        let comments: Vec<Comment> = comments_parser().parse(source).collect();

        assert_eq!(
            comments
                .iter()
                .map(|comment| comment.comment_text.as_str())
                .collect::<Vec<_>>(),
            vec!["   是* is not a start.   "]
        );
    }

    #[test]
    fn parses_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r#"
        //! This is a crate-level documentation comment.
        //! It provides an overview of the module or library.
        
        /// This function adds two numbers.
        ///
        /// Returns the sum of `a` and `b`.
        fn add(a: i32, b: i32) -> i32 {
            a + b
        }
        
        fn main() {
            // This is a single-line comment.
            println!("Hello, Rust!");
        
            /* 
               This is a block comment.
               It can span multiple lines. */
            
            let x = 10;
            let y = 20;
            
            println!("{} + {} = {}", x, y, add(x, y)); // Using the add function.
        }
//// Four slashes make a plain comment, not a doc comment.
/** A block doc comment. */
struct Last;
        "#,
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(2, 9)..Position::new(3, 1),
                    source_range: 9..58,
                    comment_text: "    This is a crate-level documentation comment.\n".to_string()
                },
                Comment {
                    position_range: Position::new(3, 9)..Position::new(4, 1),
                    source_range: 66..120,
                    comment_text: "    It provides an overview of the module or library.\n".to_string()
                },
                Comment {
                    position_range: Position::new(5, 9)..Position::new(6, 1),
                    source_range: 137..173, // TODO: incorrect?
                    comment_text: "    This function adds two numbers.\n".to_string()
                },
                Comment {
                    position_range: Position::new(6, 9)..Position::new(7, 1),
                    source_range: 181..185,
                    comment_text: "   \n".to_string()
                },
                Comment {
                    position_range: Position::new(7, 9)..Position::new(8, 1),
                    source_range: 193..229,
                    comment_text: "    Returns the sum of `a` and `b`.\n".to_string()
                },
                Comment {
                    position_range: Position::new(13, 13)..Position::new(13, 46),
                    source_range: 338..371,
                    comment_text: "   This is a single-line comment.".to_string()
                },
                Comment {
                    position_range: Position::new(16, 13)..Position::new(18, 46),
                    source_range: 431..520,
                    comment_text: "   \n               This is a block comment.\n               It can span multiple lines.   "
                        .to_string()
                },
                Comment {
                    position_range: Position::new(23, 56)..Position::new(23, 82),
                    source_range: 650..676,
                    comment_text: "   Using the add function.".to_string()
                },
                Comment {
                    position_range: Position::new(25, 1)..Position::new(25, 59),
                    source_range: 687..745,
                    comment_text: "     Four slashes make a plain comment, not a doc comment.".to_string()
                },
                Comment {
                    position_range: Position::new(26, 1)..Position::new(26, 28),
                    source_range: 746..773,
                    comment_text: "    A block doc comment.   ".to_string()
                },
            ]
        );
    }
}
