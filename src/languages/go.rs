use crate::languages;
use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, NestedWalk,
};
use crate::languages::{CommentsParser, LanguageParser, LanguageParserImpl, node_text};
use anyhow::{anyhow, bail};
use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::str::Chars;
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for Go source files, with their symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser())
        .with_symbols(CodeSymbolsParser::new(&tree_sitter_go::LANGUAGE.into(), Go))
}

/// Returns a [`LanguageParser`] for `go.sum`, `go.work` and `go.work.sum`. They have Go's
/// comments, but not its declarations, so they have no symbols.
pub(super) fn sum_and_work_parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser())
}

/// Go, whose symbols are the top-level constants, variables, types and functions, and the members
/// of each type: its constants, struct fields and interface methods. The keys of a map or struct
/// literal are symbols under its variable.
struct Go;

impl CodeLanguage for Go {
    /// The definitions under `root`, the root of a Go file's syntax tree, in document order. A
    /// constant whose type is defined in the file comes twice: at the top level, and as a member of
    /// its type. `source` is the text of the file.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
        let types = type_names(root, source);
        code_symbols::nested_definitions(root, |body, parents, walk| match body.kind() {
            "literal_value" => self.push_keys(body, parents, source, walk),
            _ => push_declarations(body, &types, source, walk),
        })
    }

    /// Decodes a Go string literal, following Go's escapes. Returns `None` for any other node.
    ///
    /// # Errors
    /// Returns an error if an escape is not one Go has, stands for no character, or makes bytes
    /// that are not UTF-8 text.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        match node.kind() {
            "interpreted_string_literal" => {
                decode_interpreted_string(node_text(node, source)).map(Some)
            }
            "raw_string_literal" => decode_raw_string(node_text(node, source)).map(Some),
            _ => Ok(None),
        }
    }

    /// The text of `name` in `source`, or the decoded text if it is a string key of a map.
    ///
    /// # Panics
    /// Panics if `name` is a string that [`Self::decode_string`] cannot decode.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        match self.decode_string(name, source) {
            Ok(Some(text)) => Cow::Owned(text),
            Ok(None) => Cow::Borrowed(node_text(name, source)),
            // `push_keys` keeps only keys that `decode_string` decoded.
            Err(error) => unreachable!("undecodable string key reached name_segment: {error:#}"),
        }
    }

    // A map key can be a string in either kind of quotes.
    const NAME_QUOTES: &'static [char] = &['"', '`'];
}

impl Go {
    /// Adds the entries of `literal`, the part in braces of a map or struct literal, to `walk`,
    /// with the literals in them. `parents` are the names of the variable and the keys that
    /// `literal` sits in. Leaves out an entry whose key is not a name, a decimal integer or a
    /// string that is text.
    fn push_keys<'tree>(
        &self,
        literal: Node<'tree>,
        parents: &[Node<'tree>],
        source: &str,
        walk: &mut NestedWalk<'tree>,
    ) {
        let mut cursor = literal.walk();
        for entry in literal.named_children(&mut cursor) {
            // A value without a key has no `key` field.
            let field = |name| {
                entry
                    .child_by_field_name(name)
                    .and_then(code_symbols::only_child)
            };
            let (Some(key), Some(value)) = (field("key"), field("value")) else {
                continue;
            };
            let has_path = match key.kind() {
                // The name of a struct field or of a constant. The syntax doesn't tell which.
                "identifier" => true,
                "int_literal" => is_plain_decimal(node_text(&key, source)),
                _ => matches!(self.decode_string(&key, source), Ok(Some(_))),
            };
            if has_path {
                walk.add_definition_with_body(
                    parents,
                    key,
                    entry.byte_range(),
                    Some(value),
                    literal_body(value),
                );
            }
        }
    }
}

/// Whether `number`, a Go integer literal, is a decimal number without separators, such as `404`.
fn is_plain_decimal(number: &str) -> bool {
    // Go reads `010` as an octal number.
    number.bytes().all(|digit| digit.is_ascii_digit())
        && (number == "0" || !number.starts_with('0'))
}

/// The part in braces of `value` if it is a map or struct literal, or a pointer to one, such as
/// `&Config{Port: 1}`. Returns `None` for any other value, and for a slice or an array.
fn literal_body(value: Node<'_>) -> Option<Node<'_>> {
    let literal = match value.kind() {
        "unary_expression" => value.child_by_field_name("operand")?,
        _ => value,
    };
    match literal.kind() {
        // A literal inside another one can leave out its type.
        "literal_value" => Some(literal),
        "composite_literal" => match literal.child_by_field_name("type")?.kind() {
            "slice_type" | "array_type" | "implicit_length_array_type" => None,
            _ => literal.child_by_field_name("body"),
        },
        _ => None,
    }
}

/// Adds the definitions of the declarations under `root`, the root of a file, to `walk`. `types`
/// are the names of the types that the file defines.
fn push_declarations<'tree>(
    root: Node<'tree>,
    types: &HashSet<&str>,
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        match node.kind() {
            "const_declaration" => push_constants(node, types, source, walk),
            "var_declaration" => {
                for (spec, range) in declaration_specs(node) {
                    push_names(spec, &[], &range, source, walk);
                }
            }
            "type_declaration" => {
                for (spec, range) in declaration_specs(node) {
                    push_names(spec, &[], &range, source, walk);
                    push_members(spec, source, walk);
                }
            }
            "function_declaration" => push_function(node, source, walk),
            // Methods are left out. They would mix into a comparison of the type's fields, and
            // the ones in other files would be missing.
            _ => {}
        }
    }
}

/// The names of the types that the file under `root` defines at the top level.
fn type_names<'s>(root: Node<'_>, source: &'s str) -> HashSet<&'s str> {
    let mut cursor = root.walk();
    root.named_children(&mut cursor)
        .filter(|node| node.kind() == "type_declaration")
        .flat_map(declaration_specs)
        .filter_map(|(spec, _)| spec.child_by_field_name("name"))
        .map(|name| node_text(&name, source))
        .collect()
}

/// Adds a definition for each name in `declaration`, a `const` declaration, to `walk`. A constant
/// whose type is one of `types` gets a second one, as a member of that type.
fn push_constants<'tree>(
    declaration: Node<'tree>,
    types: &HashSet<&str>,
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut constant_type = None;
    for (spec, range) in declaration_specs(declaration) {
        // A line without a value, such as those after `A Mode = iota`, repeats the type and the
        // value of the line above it.
        if spec.child_by_field_name("value").is_some() {
            constant_type = spec
                .child_by_field_name("type")
                .filter(|name| types.contains(node_text(name, source)));
        }
        push_names(spec, &[], &range, source, walk);
        if let Some(name) = constant_type {
            // The parser may have skipped another constant of the type. The error is outside the
            // type's own text, so the members carry it, and none of them can be read.
            let member_range = if declaration.has_error() {
                declaration.byte_range()
            } else {
                range
            };
            push_names(spec, &[name], &member_range, source, walk);
        }
    }
}

/// Adds the fields or methods in the body of `spec`, one type of a `type` declaration, to `walk`.
/// Adds nothing unless the type is a struct or an interface with a name other than `_`.
fn push_members<'tree>(spec: Node<'tree>, source: &str, walk: &mut NestedWalk<'tree>) {
    // Code can't refer to a type called `_`, nor to its members.
    let type_name = spec
        .child_by_field_name("name")
        .filter(|name| node_text(name, source) != "_");
    let (Some(type_name), Some(definition)) = (type_name, spec.child_by_field_name("type")) else {
        return;
    };
    let body = match definition.kind() {
        "struct_type" => code_symbols::child(definition, "field_declaration_list"),
        "interface_type" => Some(definition),
        _ => None,
    };
    let Some(body) = body else {
        return;
    };
    let mut cursor = body.walk();
    // A comment, an embedded interface or a type union has no name, so it gives nothing.
    for member in body.named_children(&mut cursor) {
        let range = member.byte_range();
        match embedded_name(member) {
            Some(name) => walk.add_definition(&[type_name], name, range, None),
            None => push_names(member, &[type_name], &range, source, walk),
        }
    }
}

/// The name of `member` if it is an embedded field, which is the name of its type, such as `Mutex`
/// for `*sync.Mutex`. Returns `None` for a member that writes its own name.
fn embedded_name(member: Node<'_>) -> Option<Node<'_>> {
    if member.child_by_field_name("name").is_some() {
        return None;
    }
    let mut name = member.child_by_field_name("type")?;
    if name.kind() == "generic_type" {
        name = name.child_by_field_name("type")?;
    }
    // Not `else if`, as a type can need both steps: `pkg.Box[int]` is a generic type that holds the
    // qualified type `pkg.Box`.
    if name.kind() == "qualified_type" {
        name = name.child_by_field_name("name")?;
    }
    Some(name)
}

/// The lines of `declaration`, a `const`, `var` or `type` declaration, that declare names, each
/// with the byte range of its definitions.
fn declaration_specs(declaration: Node<'_>) -> Vec<(Node<'_>, Range<usize>)> {
    let mut cursor = declaration.walk();
    let children: Vec<Node> = declaration.children(&mut cursor).collect();
    // A `var` group keeps its lines in a node of their own.
    let list = children
        .iter()
        .copied()
        .find(|child| child.kind() == "var_spec_list");
    // In a group, such as `const ( ... )`, each line declares its own names. So a change to one
    // line does not touch the names on the others.
    let grouped = list.is_some() || children.iter().any(|child| child.kind() == "(");
    let specs = match list {
        Some(list) => list.named_children(&mut cursor).collect(),
        None => children,
    };
    specs
        .into_iter()
        .filter(|spec| {
            matches!(
                spec.kind(),
                "const_spec" | "var_spec" | "type_spec" | "type_alias"
            )
        })
        .map(|spec| {
            let range = if grouped {
                spec.byte_range()
            } else {
                declaration.byte_range()
            };
            (spec, range)
        })
        .collect()
}

/// Adds a definition for each name in `spec`, a line that declares names, to `walk`, with the map or
/// struct literal in its value. Each is at `range`, inside the definitions whose names are
/// `parents`.
fn push_names<'tree>(
    spec: Node<'tree>,
    parents: &[Node<'tree>],
    range: &Range<usize>,
    source: &str,
    walk: &mut NestedWalk<'tree>,
) {
    let mut cursor = spec.walk();
    // The field also holds the commas between the names.
    let names: Vec<Node> = spec
        .children_by_field_name("name", &mut cursor)
        .filter(tree_sitter::Node::is_named)
        .collect();
    let values: Vec<Node> = match spec.child_by_field_name("value") {
        Some(list) => {
            let mut cursor = list.walk();
            list.named_children(&mut cursor)
                .filter(|value| !value.is_extra())
                .collect()
        }
        None => Vec::new(),
    };
    // Values pair with names by position. In `var x, y = f()`, one call gives both names, so
    // neither has a value of its own.
    let paired = values.len() == names.len();
    for (index, name) in names.into_iter().enumerate() {
        // `_` declares nothing that code can refer to.
        if node_text(&name, source) != "_" {
            let value = paired.then(|| values[index]);
            let body = value.and_then(literal_body);
            walk.add_definition_with_body(parents, name, range.clone(), value, body);
        }
    }
}

/// Adds the definition of `function` to `walk`, unless no code can refer to it by name, as with
/// `init` and `_`.
fn push_function<'tree>(function: Node<'tree>, source: &str, walk: &mut NestedWalk<'tree>) {
    if let Some(name) = function
        .child_by_field_name("name")
        .filter(|name| !matches!(node_text(name, source), "init" | "_"))
    {
        walk.add_definition(&[], name, function.byte_range(), None);
    }
}

/// Decodes `raw`, a double-quoted Go string literal, following Go's escape rules.
///
/// # Errors
/// Returns an error if `raw` doesn't start and end with `"`, holds an unescaped `"`, uses an
/// escape that Go doesn't have, writes a number that stands for no character, or makes bytes that
/// are not UTF-8 text.
pub(super) fn decode_interpreted_string(raw: &str) -> anyhow::Result<String> {
    let content = code_symbols::between_quotes(raw, "\"")?;
    // Two escapes can make one character together: `\xc3\xa9` is `é`. So the text is built as
    // bytes.
    let mut bytes = Vec::with_capacity(content.len());
    let mut chars = content.chars();
    while let Some(character) = chars.next() {
        match character {
            '\\' => push_escape(&mut chars, &mut bytes)?,
            '"' => bail!("unexpected `\"` in a Go string"),
            _ => bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    #[expect(
        clippy::map_err_ignore,
        reason = "the cause gives an index into the decoded bytes, which doesn't point into the source"
    )]
    String::from_utf8(bytes).map_err(|_| anyhow!("its bytes are not UTF-8 text"))
}

/// Decodes `raw`, a backtick-quoted Go raw string literal, dropping carriage returns as Go does.
///
/// # Errors
/// Returns an error if `raw` doesn't start and end with `` ` ``.
pub(super) fn decode_raw_string(raw: &str) -> anyhow::Result<String> {
    let content = code_symbols::between_quotes(raw, "`")?;
    // Go drops each carriage return in a raw string, so a file saved with CRLF line endings gives
    // the same value.
    Ok(content.replace('\r', ""))
}

/// Reads one Go escape after its backslash from `chars` and adds its bytes to `bytes`.
///
/// # Errors
/// Returns an error if `chars` ends after the backslash, the escape is not one Go has, or a
/// `\u`/`\U` escape stands for no character.
fn push_escape(chars: &mut Chars<'_>, bytes: &mut Vec<u8>) -> anyhow::Result<()> {
    let kind = code_symbols::escaped_character(chars)?;
    let byte = match kind {
        'a' => 0x07,
        'b' => 0x08,
        'f' => 0x0c,
        'n' => b'\n',
        'r' => b'\r',
        't' => b'\t',
        'v' => 0x0b,
        '\\' => b'\\',
        '"' => b'"',
        '0'..='7' => octal_byte(kind, chars)?,
        'x' => {
            let digits = take_hex_digits(chars, 'x', 2)?;
            u8::from_str_radix(&digits, 16).expect("two ASCII hex digits fit in u8")
        }
        'u' | 'U' => {
            let character = unicode_escape(kind, chars)?;
            bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
            return Ok(());
        }
        _ => bail!("`\\{kind}` is not an escape in a Go string"),
    };
    bytes.push(byte);
    Ok(())
}

/// Reads a 3-digit octal byte escape whose first digit is `first`, taking two more characters
/// from `chars`.
///
/// # Errors
/// Returns an error if fewer than three digits remain, any digit is not octal, or the value
/// exceeds `255`.
fn octal_byte(first: char, chars: &mut Chars<'_>) -> anyhow::Result<u8> {
    let rest: String = chars.by_ref().take(2).collect();
    let digits = format!("{first}{rest}");
    if digits.len() != 3 {
        bail!("`\\{digits}` is not an escape in a Go string");
    }
    #[expect(
        clippy::map_err_ignore,
        reason = "a non-octal digit or an octal above 377 is not a Go escape"
    )]
    u8::from_str_radix(&digits, 8)
        .map_err(|_| anyhow!("`\\{digits}` is not an escape in a Go string"))
}

/// Reads a `\u` (4-digit) or `\U` (8-digit) Unicode escape from `chars`.
///
/// # Errors
/// Returns an error if the digits are missing or not hex, or if the code point stands for no
/// character.
fn unicode_escape(kind: char, chars: &mut Chars<'_>) -> anyhow::Result<char> {
    let count = if kind == 'u' { 4 } else { 8 };
    let digits = take_hex_digits(chars, kind, count)?;
    code_symbols::char_from_digits(&format!("\\{kind}{digits}"), &digits, 16)
}

/// Takes `count` ASCII hex digits from `chars` for a `\x`, `\u`, or `\U` escape of `kind`.
///
/// # Errors
/// Returns an error if fewer than `count` characters remain or any is not an ASCII hex digit.
fn take_hex_digits(chars: &mut Chars<'_>, kind: char, count: usize) -> anyhow::Result<String> {
    let digits: String = chars.by_ref().take(count).collect();
    if digits.len() != count || !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        bail!("`\\{kind}{digits}` is not an escape in a Go string");
    }
    Ok(digits)
}

fn comments_parser() -> impl CommentsParser {
    let go_language = tree_sitter_go::LANGUAGE.into();
    languages::c_style_comments_parser(&go_language, &["comment"], languages::SLASH_MARKERS)
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, text_of, unresolved, value, values,
    };
    use crate::symbols::{Symbols, SymbolsParser};

    /// The symbols of `source`, a Go file.
    fn go(source: &str) -> anyhow::Result<Symbols> {
        CodeSymbolsParser::new(&tree_sitter_go::LANGUAGE.into(), Go).parse(source)
    }

    #[test]
    fn file_with_every_go_shape_parse_symbols_returns_every_symbol_in_order() -> anyhow::Result<()>
    {
        let source = r#"package p

import "fmt"

// Doc.
const ExprStatusBits = 4

const (
	DNSPortsMax = 8
	A, B = 1, "x"
	C, D Mode = 1, /* note */ 2
	Mode0 Mode = iota
	Mode1
)

const (
	_ Level = iota
	Low
)

type Mode int
type Level = int

const X Mode = 3
var x, y = f()
var Raw = `a
b`
var R = 'r'
var Z int
var (
	V1 = (20 * 1024)
)
var _ = 1
type Server struct {
	*sync.Mutex
	Base `json:",inline"`
	*pkg.Box[int]
	Name string `json:"name"` // The name to show.
	X, Y int
	TLS  struct{ Cert string }
	_    int
}
type Store interface {
	io.Closer
	Get(key string) error
	~int | string
}
type Alias = Server
type Point = struct{ Left int }
type List[T any] []T
type Pair[T any] struct{ First T }
type _ struct{ Hidden int }
type (
	T1 int
	T2 struct{ a int }
)
func Helper() {}
func (s *Server) Start() {}
func init() {}
func _() {}
"#;

        // <block affects="docs/symbols.md#/Symbols/Go">
        assert_eq!(
            symbols(&go(source)?, source),
            vec![
                symbol("/ExprStatusBits", "const ExprStatusBits = 4", Some("4")),
                symbol("/DNSPortsMax", "DNSPortsMax = 8", Some("8")),
                symbol("/A", r#"A, B = 1, "x""#, Some("1")),
                symbol("/B", r#"A, B = 1, "x""#, Some("x")),
                symbol("/C", "C, D Mode = 1, /* note */ 2", Some("1")),
                symbol("/D", "C, D Mode = 1, /* note */ 2", Some("2")),
                symbol("/Mode/C", "C, D Mode = 1, /* note */ 2", Some("1")),
                symbol("/Mode/D", "C, D Mode = 1, /* note */ 2", Some("2")),
                symbol("/Mode0", "Mode0 Mode = iota", Some("iota")),
                symbol("/Mode/Mode0", "Mode0 Mode = iota", Some("iota")),
                symbol("/Mode1", "Mode1", None),
                symbol("/Mode/Mode1", "Mode1", None),
                symbol("/Low", "Low", None),
                symbol("/Level/Low", "Low", None),
                symbol("/Mode", "type Mode int", None),
                symbol("/Level", "type Level = int", None),
                symbol("/Mode/X", "const X Mode = 3", Some("3")),
                symbol("/X", "const X Mode = 3", Some("3")),
                symbol("/x", "var x, y = f()", None),
                symbol("/y", "var x, y = f()", None),
                symbol("/Raw", "var Raw = `a\nb`", Some("a\nb")),
                symbol("/R", "var R = 'r'", Some("'r'")),
                symbol("/Z", "var Z int", None),
                symbol("/V1", "V1 = (20 * 1024)", Some("20 * 1024")),
                symbol("/Server", text_of(source, "type Server", "\n}")?, None),
                symbol("/Server/Mutex", "*sync.Mutex", None),
                symbol("/Server/Base", r#"Base `json:",inline"`"#, None),
                symbol("/Server/Box", "*pkg.Box[int]", None),
                symbol("/Server/Name", r#"Name string `json:"name"`"#, None),
                symbol("/Server/X", "X, Y int", None),
                symbol("/Server/Y", "X, Y int", None),
                symbol("/Server/TLS", "TLS  struct{ Cert string }", None),
                symbol("/Store", text_of(source, "type Store", "\n}")?, None),
                symbol("/Store/Get", "Get(key string) error", None),
                symbol("/Alias", "type Alias = Server", None),
                symbol("/Point", "type Point = struct{ Left int }", None),
                symbol("/Point/Left", "Left int", None),
                symbol("/List", "type List[T any] []T", None),
                symbol("/Pair", "type Pair[T any] struct{ First T }", None),
                symbol("/Pair/First", "First T", None),
                symbol("/T1", "T1 int", None),
                symbol("/T2", "T2 struct{ a int }", None),
                symbol("/T2/a", "a int", None),
                symbol("/Helper", "func Helper() {}", None),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn constant_without_a_written_type_of_the_file_parse_symbols_returns_only_its_top_level_path()
    -> anyhow::Result<()> {
        // A constant is a member of a type only when its line, or the line it repeats, writes the
        // name of a type that the file defines.
        let source = r#"package p

type Mode string

const (
	Red   Mode = "red"
	Blue       = Mode("blue")
	Repeated
	Size  int       = 1
	Other pkg.Mode  = "other"
	Kind  OtherFile = "kind"
)

var Current Mode = "current"
"#;

        let paths: Vec<String> = symbols(&go(source)?, source)
            .into_iter()
            .map(|(path, _, _)| path)
            .collect();
        assert_eq!(
            paths,
            [
                "/Mode",
                "/Mode/Red",
                "/Red",
                "/Blue",
                "/Repeated",
                "/Size",
                "/Other",
                "/Kind",
                "/Current",
            ]
        );
        Ok(())
    }

    #[test]
    fn map_and_struct_literals_parse_symbols_returns_their_keys_at_any_depth() -> anyhow::Result<()>
    {
        // A key of a map or struct literal in a variable is a symbol under that variable.
        let source = r#"package p

var Limits = map[string]int{
	"slug": 40, // The longest slug.
	"branch/name": (100),
	`raw`: 1,
}
var (
	Default, Codes = &Config{Port: 8080, TLS: TLS{Cert: "a\tb"}}, map[int]string{404: "not found", 0: "none"}
	Labels = map[Mode]*Label{Red: {Text: "red"}, Blue: &Label{Text: "blue"}}
	Anonymous = struct{ Left int }{Left: 1}
	_ = Config{Port: 1}
)
"#;

        assert_eq!(
            values(&go(source)?, source),
            vec![
                value("/Limits", text_of(source, "map[string]int{", "\n}")?),
                value("/Limits/slug", "40"),
                value("/Limits/branch~1name", "100"),
                value("/Limits/raw", "1"),
                value("/Default", r#"&Config{Port: 8080, TLS: TLS{Cert: "a\tb"}}"#),
                value("/Codes", r#"map[int]string{404: "not found", 0: "none"}"#),
                value("/Default/Port", "8080"),
                value("/Default/TLS", r#"TLS{Cert: "a\tb"}"#),
                value("/Default/TLS/Cert", "a\tb"),
                value("/Codes/404", "not found"),
                value("/Codes/0", "none"),
                value(
                    "/Labels",
                    r#"map[Mode]*Label{Red: {Text: "red"}, Blue: &Label{Text: "blue"}}"#
                ),
                value("/Labels/Red", r#"{Text: "red"}"#),
                value("/Labels/Red/Text", "red"),
                value("/Labels/Blue", r#"&Label{Text: "blue"}"#),
                value("/Labels/Blue/Text", "blue"),
                value("/Anonymous", "struct{ Left int }{Left: 1}"),
                value("/Anonymous/Left", "1"),
            ]
        );
        Ok(())
    }

    #[test]
    fn literal_without_plain_keys_parse_symbols_returns_only_its_variable() -> anyhow::Result<()> {
        // Only a string, a decimal integer and a name are keys with a path. A slice, an array, the
        // argument of a call and a literal in parentheses have none.
        let source = r#"package p

var Keys = map[any]string{
	http.StatusOK: "constant of a package",
	0x10: "hexadecimal",
	010: "octal",
	1_000: "with a separator",
	-1: "negative",
	1.5: "fraction",
	'a': "rune",
	f(): "call",
	[1]int{2}: "array",
	"\xff": "not text",
	("a"): "in parentheses",
}
var Slice = []Label{0: {Text: "red"}}
var Array = [2]int{0: 1}
var Counted = [...]int{1: 1}
var Nested = map[string][]Label{"a": {{Text: "red"}}, "b": []Label{{Text: "red"}}}
var Call = f(Label{Text: "red"})
var Parentheses = (Label{Text: "red"})

func Local() { var x = Label{Text: "red"} }
"#;

        let paths: Vec<String> = symbols(&go(source)?, source)
            .into_iter()
            .map(|(path, _, _)| path)
            .collect();
        assert_eq!(
            paths,
            [
                "/Keys",
                "/Slice",
                "/Array",
                "/Counted",
                "/Nested",
                "/Nested/a",
                "/Nested/b",
                "/Call",
                "/Parentheses",
                "/Local",
            ]
        );
        Ok(())
    }

    #[test]
    fn string_kinds_parse_symbols_returns_decoded_values() -> anyhow::Result<()> {
        let source = r#"package p

var Escapes = "a\a\b\f\n\r\t\v\\\"\101\x41\u00e9\U0001F600\xc3\xa9"
var Raw = `a\n`
"#;

        assert_eq!(
            values(&go(source)?, source),
            vec![
                value("/Escapes", "a\u{7}\u{8}\u{c}\n\r\t\u{b}\\\"AAé😀é"),
                value("/Raw", r"a\n"),
            ]
        );
        Ok(())
    }

    #[test]
    fn raw_string_with_carriage_returns_parse_symbols_removes_them() -> anyhow::Result<()> {
        let source = "package p\nvar Raw = `a\r\nb`\n";

        assert_eq!(
            symbols(&go(source)?, source),
            vec![symbol("/Raw", "var Raw = `a\r\nb`", Some("a\nb"))]
        );
        Ok(())
    }

    #[test]
    fn escape_that_is_not_text_parse_symbols_makes_the_name_unreadable() -> anyhow::Result<()> {
        let source = r#"package p

var NotText = "\xff"
var NoEscape = "\'"
var Surrogate = "\ud800"
var ShortOctal = "\07"
var BadOctal = "\078"
var BigOctal = "\400"
var Fine = "ok"
"#;

        assert_eq!(
            symbols(&go(source)?, source),
            vec![symbol("/Fine", r#"var Fine = "ok""#, Some("ok"))]
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/NotText")?,
            decode_error(3, 15, "its bytes are not UTF-8 text")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/NoEscape")?,
            decode_error(4, 16, r"`\'` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/Surrogate")?,
            decode_error(5, 17, r"`\ud800` stands for no character")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/ShortOctal")?,
            decode_error(6, 18, r"`\07` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/BadOctal")?,
            decode_error(7, 16, r"`\078` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/BigOctal")?,
            decode_error(8, 16, r"`\400` is not an escape in a Go string")
        );
        Ok(())
    }

    #[test]
    fn syntax_errors_parse_symbols_makes_the_names_near_them_unreadable() -> anyhow::Result<()> {
        // The parser skips the `+` in `F`, and the `B =` after `X =`. So `X` would read the value
        // of `B`.
        let source = r"package p

const A = 1

func F() int { return 1 + }

const (
	C = 3
	X =
	B = 2
)

type Mode int

const (
	Red Mode = 4
	Blue @@
)

const Green Mode = 5

var Ports = map[string]int{
	`web-ui`: 1,
	`my-api` `other`: 2,
}
";

        assert_eq!(
            symbols(&go(source)?, source),
            vec![
                symbol("/A", "const A = 1", Some("1")),
                symbol("/C", "C = 3", Some("3")),
                symbol("/Mode", "type Mode int", None),
                symbol("/Red", "Red Mode = 4", Some("4")),
                symbol("/Mode/Green", "const Green Mode = 5", Some("5")),
                symbol("/Green", "const Green Mode = 5", Some("5")),
                symbol("/Ports/web-ui", "`web-ui`: 1", Some("1")),
                symbol("/Ports/other", "`other`: 2", Some("2")),
            ]
        );
        for (path, name) in [("/Ports", "Ports"), ("/Ports/my-api", "my-api")] {
            assert_eq!(
                unresolved(&go(source)?, source, path)?,
                syntax_error(24, 2, name)
            );
        }
        // `Blue` could be a constant of `Mode` too. So no constant of its group is readable under
        // `Mode`, or a comparison of `Mode` would pass without `Blue`.
        assert_eq!(
            unresolved(&go(source)?, source, "/Mode/Red")?,
            syntax_error(17, 2, "Red")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/F")?,
            syntax_error(5, 25, "F")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/X")?,
            syntax_error(10, 2, "X")
        );
        assert_eq!(
            unresolved(&go(source)?, source, "/B")?,
            syntax_error(10, 2, "B")
        );
        Ok(())
    }

    #[test]
    fn span_that_swallows_definitions_parse_symbols_makes_their_names_unreadable()
    -> anyhow::Result<()> {
        // The unclosed `{` makes the parser skip everything after it, `Y` and `B` included.
        let source = r"package p

const A = 1

var X = []int{1, 2
const Y = 2

const B = 3
";

        assert_eq!(
            symbols(&go(source)?, source),
            vec![symbol("/A", "const A = 1", Some("1"))]
        );
        for name in ["X", "Y", "B"] {
            assert_eq!(
                unresolved(&go(source)?, source, &format!("/{name}"))?,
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
    fn parses_go_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r#"
// This is a single line comment in Go
package main

/*
This is a multi-line comment
spanning several lines
*/

import "fmt"

func main() {
    fmt.Println("Hello, World!") // Inline comment
    // Another single line comment
}
/// Triple slash comment.
//! Rust and Doxygen read this marker as a doc comment.
//// A banner line repeats the marker.
"#,
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(2, 1)..Position::new(2, 39),
                    source_range: 1..39,
                    comment_text: "   This is a single line comment in Go".to_string()
                },
                Comment {
                    position_range: Position::new(5, 1)..Position::new(8, 3),
                    source_range: 54..111,
                    comment_text: "  \nThis is a multi-line comment\nspanning several lines\n  "
                        .to_string()
                },
                Comment {
                    position_range: Position::new(13, 34)..Position::new(13, 51),
                    source_range: 174..191,
                    comment_text: "   Inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(14, 5)..Position::new(14, 35),
                    source_range: 196..226,
                    comment_text: "   Another single line comment".to_string()
                },
                Comment {
                    position_range: Position::new(16, 1)..Position::new(16, 26),
                    source_range: 229..254,
                    comment_text: "    Triple slash comment.".to_string()
                },
                Comment {
                    position_range: Position::new(17, 1)..Position::new(17, 56),
                    source_range: 255..310,
                    comment_text: "    Rust and Doxygen read this marker as a doc comment."
                        .to_string()
                },
                Comment {
                    position_range: Position::new(18, 1)..Position::new(18, 39),
                    source_range: 311..349,
                    comment_text: "     A banner line repeats the marker.".to_string()
                },
            ]
        );
    }

    #[test]
    fn parses_go_work_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r"
go 1.21

// This is a comment in go.work
use (
    ./module1
    ./module2 // Inline comment
)

/*
Multi-line
workspace comment
*/
// Another comment
use ./module3
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(4, 1)..Position::new(4, 32),
                    source_range: 10..41,
                    comment_text: "   This is a comment in go.work".to_string()
                },
                Comment {
                    position_range: Position::new(7, 15)..Position::new(7, 32),
                    source_range: 76..93,
                    comment_text: "   Inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(10, 1)..Position::new(13, 3),
                    source_range: 97..131,
                    comment_text: "  \nMulti-line\nworkspace comment\n  ".to_string()
                },
                Comment {
                    position_range: Position::new(14, 1)..Position::new(14, 19),
                    source_range: 132..150,
                    comment_text: "   Another comment".to_string()
                },
            ]
        );
    }

    #[test]
    fn parses_go_sum_comments_correctly() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r"
// This is a comment in go.sum
github.com/example/pkg v1.0.0 h1:abc123
github.com/example/pkg v1.0.0/go.mod h1:def456 // Hash comment

/*
Multi-line comment
in go.sum
*/
// Final comment
github.com/another/pkg v2.0.0 h1:xyz789
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(2, 1)..Position::new(2, 31),
                    source_range: 1..31,
                    comment_text: "   This is a comment in go.sum".to_string()
                },
                Comment {
                    position_range: Position::new(4, 48)..Position::new(4, 63),
                    source_range: 119..134,
                    comment_text: "   Hash comment".to_string()
                },
                Comment {
                    position_range: Position::new(6, 1)..Position::new(9, 3),
                    source_range: 136..170,
                    comment_text: "  \nMulti-line comment\nin go.sum\n  ".to_string()
                },
                Comment {
                    position_range: Position::new(10, 1)..Position::new(10, 17),
                    source_range: 171..187,
                    comment_text: "   Final comment".to_string()
                },
            ]
        );
    }
}
