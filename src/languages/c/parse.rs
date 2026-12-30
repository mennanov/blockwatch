use crate::languages::walk_tree;
use anyhow::Context;
use std::borrow::Cow;
use std::ops::Range;
use tree_sitter::{Node, Tree};

/// The syntax tree of `source`, read as if the macros next to the names of types, such as `API` in
/// `class API Foo {...};`, were not there. Every node has the same place as in `source`. `parser`
/// parses the language of `source`.
///
/// # Errors
/// Returns an error if `parser` fails to parse `source`.
pub(super) fn parse_without_type_macros(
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
            // `const` can't stand before the name of a type. `struct point const p{};` is a variable.
            if text.is_empty() || matches!(text, "const" | "volatile") {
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
        // The grammar takes `class API Foo {...}` for a function `Foo` that returns `class API`, but
        // without the `(...)` of a function. In `struct foo API *list() {...}`, `API` is a macro
        // too, although `list` is a function.
        "function_definition" => {
            return parent
                .child_by_field_name("declarator")
                .is_some_and(|declarator| declarator.kind() != "function_declarator");
        }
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
        // The members of a type are a syntax error in the value of a variable. A variable whose value
        // holds a `;`, such as `struct Url u{"a;b"};`, has no error.
        Some('{') if parent.has_error() => true,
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
    let mut characters = arguments.char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            // In `"\""`, the second `"` doesn't end the string.
            '\\' => {
                characters.next();
            }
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

#[cfg(test)]
mod tests {
    use crate::languages::c::symbols_tests::{c, cpp};
    use crate::languages::code_symbols::test_utils::{symbol, symbols, syntax_error, unresolved};
    use crate::symbols::SymbolRoot;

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
class DEPRECATED("a \" (") Older { int r; };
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
                symbol(
                    "/Older",
                    r#"class DEPRECATED("a \" (") Older { int r; }"#,
                    None
                ),
                symbol("/Older/r", "int r;", None),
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
    const struct API Fixed { int f; } fixed;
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
                symbol(
                    "/Outer/fixed",
                    "const struct API Fixed { int f; } fixed;",
                    None
                ),
                symbol("/Outer/Fixed", "struct API Fixed { int f; }", None),
                symbol("/Outer/Fixed/f", "int f;", None),
                symbol("/Outer/last", "int last;", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn variable_of_a_struct_or_enum_type_parse_symbols_stays_a_variable() -> anyhow::Result<()> {
        // These look like a type with a macro before its name.
        let source = r#"struct point p{1, 2};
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
struct Url link{"a;b"};
const struct Url fixed_link{"a;b"};
struct Mark mark{';'};
struct Handler handler{[] { return; }};
struct Config config{1 /* ; */};
class WIDGET const frozen;
struct RECT const empty{};
struct RECT volatile shared{};
"#;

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
                symbol("/link", r#"struct Url link{"a;b"};"#, Some(r#"{"a;b"}"#)),
                symbol(
                    "/fixed_link",
                    r#"const struct Url fixed_link{"a;b"};"#,
                    Some(r#"{"a;b"}"#)
                ),
                symbol("/mark", "struct Mark mark{';'};", Some("{';'}")),
                symbol(
                    "/handler",
                    "struct Handler handler{[] { return; }};",
                    Some("{[] { return; }}")
                ),
                symbol(
                    "/config",
                    "struct Config config{1 /* ; */};",
                    Some("{1 /* ; */}")
                ),
                symbol("/frozen", "class WIDGET const frozen;", None),
                symbol("/empty", "struct RECT const empty{};", Some("{}")),
                symbol("/shared", "struct RECT volatile shared{};", Some("{}")),
            ]
        );
        Ok(())
    }

    #[test]
    fn function_that_uses_a_struct_or_enum_keyword_parse_symbols_returns_it() -> anyhow::Result<()>
    {
        let source = r"int run() { struct STAT s{}; return 0; }
int &get() { struct STAT s{}; return x; }
struct S { operator int() const { struct STAT s{}; return 0; } };
auto fn = [] { struct STAT s{}; };
int each() { for (struct foo f : items) {} return 0; }
struct foo API *list() { return 0; }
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
                symbol("/list", "struct foo API *list() { return 0; }", None),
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
}
