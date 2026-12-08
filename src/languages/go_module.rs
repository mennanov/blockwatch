use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, Value, child,
};
use crate::languages::{self, CommentsParser, LanguageParser, LanguageParserImpl, node_text};
use crate::symbols::{Symbols, SymbolsParser};
use anyhow::anyhow;
use tree_sitter::Node;

/// Why a quoted token with a `\` can't be read. Go reads escapes in a quoted token, but the
/// grammar keeps them as plain text.
const ESCAPE_ERROR: &str =
    "blockwatch doesn't decode escapes in go.mod; write the token without `\\`";

/// Returns a [`LanguageParser`] for `go.mod`, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(GoModSymbolsParser::new())
}

/// `go.mod`, whose `module`, `go`, `toolchain` and `require` directives are its symbols.
struct GoMod;

impl CodeLanguage for GoMod {
    /// The `module`, `go` and `toolchain` directives under `root`, the root of a `go.mod` file's
    /// syntax tree, and each requirement under its `require` keyword, in document order.
    fn definitions<'tree>(&self, root: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
        let mut cursor = root.walk();
        root.named_children(&mut cursor)
            .flat_map(|directive| match directive.kind() {
                "module_directive" => vec![directive_definition(directive, "module_path")],
                "go_directive" => vec![directive_definition(directive, "go_version")],
                "toolchain_directive" => vec![directive_definition(directive, "toolchain_name")],
                "require_directive_single" | "require_directive_multi" => {
                    requirement_definitions(directive, source)
                }
                _ => Vec::new(),
            })
            .collect()
    }

    /// The text of a quoted token without its quotes. Returns `None` for a token without them.
    ///
    /// # Errors
    /// Returns an error if the token holds an escape.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        let text = node_text(node, source);
        let Some(content) = text
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
        else {
            return Ok(None);
        };
        if content.contains('\\') {
            return Err(anyhow!(ESCAPE_ERROR));
        }
        Ok(Some(content.to_string()))
    }

    const NAME_QUOTES: &'static [char] = &['"'];

    const NAME_PUNCTUATION: &'static [char] = &['.', '/', '-', '~'];
}

/// The definition of `directive`, named by its keyword, with the value of the child of the
/// `value_kind`.
///
/// # Panics
/// Panics if `directive` lacks its keyword or a child of the `value_kind`, which the grammar
/// requires.
fn directive_definition<'tree>(directive: Node<'tree>, value_kind: &str) -> Definition<'tree> {
    let keyword = directive
        .child(0)
        .expect("the grammar starts a directive with its keyword");
    let value = child(directive, value_kind).expect("the grammar requires a directive's value");
    // The node runs to the line break, past a comment after the value.
    let range = directive.start_byte()..value.end_byte();
    Definition::new(Vec::new(), keyword, range, Some(value))
}

/// The definitions of the requirements in `directive`, a `require` directive in `source`, under
/// its keyword. In a group, such as `require ( ... )`, each covers only its own line. A module path
/// with a `\` has an undecodable value, as the path can't be read.
///
/// # Panics
/// Panics if `directive` lacks its keyword, or a requirement lacks its path or version, which the
/// grammar requires.
fn requirement_definitions<'tree>(directive: Node<'tree>, source: &str) -> Vec<Definition<'tree>> {
    let keyword = directive
        .child(0)
        .expect("the grammar starts a directive with its keyword");
    // In a group, each line requires its own module. So a change to one line does not touch the
    // others.
    let grouped = directive.kind() == "require_directive_multi";
    let mut cursor = directive.walk();
    directive
        .named_children(&mut cursor)
        .filter(|spec| spec.kind() == "require_spec")
        .map(|spec| {
            let path = spec
                .child_by_field_name("path")
                .expect("the grammar requires a requirement's path");
            let version = spec
                .child_by_field_name("version")
                .expect("the grammar requires a requirement's version");
            let start = if grouped {
                spec.start_byte()
            } else {
                directive.start_byte()
            };
            let value = if node_text(&path, source).contains('\\') {
                Value::Undecodable(code_symbols::position(&path, source), anyhow!(ESCAPE_ERROR))
            } else {
                Value::Initializer(version)
            };
            Definition {
                parents: vec![keyword],
                names: vec![path],
                range: start..version.end_byte(),
                value: Some(value),
            }
        })
        .collect()
}

/// Finds the symbols of a `go.mod` file.
struct GoModSymbolsParser(CodeSymbolsParser<GoMod>);

impl GoModSymbolsParser {
    fn new() -> Self {
        Self(CodeSymbolsParser::new(
            &tree_sitter_gomod_orchard::LANGUAGE.into(),
            GoMod,
        ))
    }
}

impl SymbolsParser for GoModSymbolsParser {
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        // The grammar needs a line break after the last line, but Go doesn't. One added at the end
        // moves no position.
        if source.ends_with('\n') {
            self.0.parse(source)
        } else {
            self.0.parse(&format!("{source}\n"))
        }
    }
}

fn comments_parser() -> impl CommentsParser {
    let grammar = tree_sitter_gomod_orchard::LANGUAGE.into();
    languages::c_style_comments_parser(&grammar, &["comment"], languages::SLASH_MARKERS)
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        decode_error, symbol, symbols, syntax_error, unresolved, value, values,
    };

    /// The symbols of `source`, a `go.mod` file.
    fn go_mod(source: &str) -> anyhow::Result<Symbols> {
        GoModSymbolsParser::new().parse(source)
    }

    #[test]
    fn file_with_every_directive_parse_symbols_returns_module_go_toolchain_and_requirements()
    -> anyhow::Result<()> {
        let source = r"// The app.
module example.com/app

go 1.27 // minimum

toolchain go1.27.4

godebug default=go1.21

require golang.org/x/sync v0.8.0

require (
	github.com/pkg/errors v0.9.1 // indirect
	golang.org/x/mod v0.21.0
)

exclude golang.org/x/net v0.1.0

replace golang.org/x/net => golang.org/x/net v0.23.0

retract v1.0.0 // published by mistake

tool golang.org/x/tools/cmd/stringer

ignore ./node_modules
";

        // <block affects="docs/symbols.md:go-module-paths">
        assert_eq!(
            symbols(&go_mod(source)?, source),
            vec![
                symbol("/module", "module example.com/app", Some("example.com/app")),
                symbol("/go", "go 1.27", Some("1.27")),
                symbol("/toolchain", "toolchain go1.27.4", Some("go1.27.4")),
                symbol(
                    "/require/golang.org~1x~1sync",
                    "require golang.org/x/sync v0.8.0",
                    Some("v0.8.0")
                ),
                symbol(
                    "/require/github.com~1pkg~1errors",
                    "github.com/pkg/errors v0.9.1",
                    Some("v0.9.1")
                ),
                symbol(
                    "/require/golang.org~1x~1mod",
                    "golang.org/x/mod v0.21.0",
                    Some("v0.21.0")
                ),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn quoted_tokens_parse_symbols_reads_them_without_quotes() -> anyhow::Result<()> {
        let source = r#"module "example.com/app"

require (
	"github.com/pkg/errors" "v0.9.1"
	golang.org/x/mod "v0.21.0"
)
"#;

        assert_eq!(
            values(&go_mod(source)?, source),
            vec![
                value("/module", "example.com/app"),
                value("/require/github.com~1pkg~1errors", "v0.9.1"),
                value("/require/golang.org~1x~1mod", "v0.21.0"),
            ]
        );
        Ok(())
    }

    #[test]
    fn quoted_token_with_escape_parse_symbols_makes_the_path_unreadable() -> anyhow::Result<()> {
        let source = r#"module m1

require x.org/y "v1.\x30.0"

require "a.org/\x62" v1.0.0
"#;
        let reason = r"blockwatch doesn't decode escapes in go.mod; write the token without `\`";

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1y")?,
            decode_error(3, 17, reason)
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, r"/require/a.org~1\x62")?,
            decode_error(5, 9, reason)
        );
        Ok(())
    }

    #[test]
    fn path_written_twice_parse_symbols_reports_both_places() -> anyhow::Result<()> {
        let source = "module m1

require x.org/y v1.0.0

require (
	x.org/y v1.1.0
)
";

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1y")?,
            "ambiguous symbol, defined at 3:1, 6:2"
        );
        Ok(())
    }

    #[test]
    fn file_without_final_line_break_parse_symbols_reads_the_last_line() -> anyhow::Result<()> {
        let source = "module m1\n\ngo 1.27";

        assert_eq!(
            symbols(&go_mod(source)?, source),
            vec![
                symbol("/module", "module m1", Some("m1")),
                symbol("/go", "go 1.27", Some("1.27")),
            ]
        );
        Ok(())
    }

    #[test]
    fn crlf_line_endings_parse_symbols_leaves_carriage_returns_out() -> anyhow::Result<()> {
        let source = "module m1\r\n\r\nrequire (\r\n\tx.org/y v1.0.0\r\n)\r\n";

        assert_eq!(
            symbols(&go_mod(source)?, source),
            vec![
                symbol("/module", "module m1", Some("m1")),
                symbol("/require/x.org~1y", "x.org/y v1.0.0", Some("v1.0.0")),
            ]
        );
        Ok(())
    }

    #[test]
    fn syntax_errors_parse_symbols_makes_the_names_near_them_unreadable() -> anyhow::Result<()> {
        // `x.org/a` has no version, so the parser takes the version on the next line and skips
        // `x.org/b-c~d`.
        let source = "module m1

require (
	x.org/a
	x.org/b-c~d v1.0.0
	x.org/c v1.2.0
)

go
";

        assert_eq!(
            symbols(&go_mod(source)?, source),
            vec![
                symbol("/module", "module m1", Some("m1")),
                symbol("/require/x.org~1c", "x.org/c v1.2.0", Some("v1.2.0")),
            ]
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1a")?,
            syntax_error(5, 2, "x.org/a")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1b-c~0d")?,
            syntax_error(5, 2, "x.org/b-c~d")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/go")?,
            syntax_error(9, 1, "go")
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{languages::Comment, position::Position};

    #[test]
    fn line_comments_in_go_mod_parse_comments_returns_each() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r"
module example.com/my/module

go 1.21

// This is a comment in go.mod
require (
    github.com/some/dependency v1.2.3 // Inline comment
)

// Another comment
exclude github.com/bad/dependency v0.0.0
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(6, 1)..Position::new(6, 31),
                    source_range: 40..70,
                    comment_text: "   This is a comment in go.mod".to_string()
                },
                Comment {
                    position_range: Position::new(8, 39)..Position::new(8, 56),
                    source_range: 119..136,
                    comment_text: "   Inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(11, 1)..Position::new(11, 19),
                    source_range: 140..158,
                    comment_text: "   Another comment".to_string()
                },
            ]
        );
    }

    #[test]
    fn block_comment_in_go_mod_parse_comments_returns_nothing() {
        // Go refuses `/* */` in go.mod, so a tag in one would never be read by Go's tools either.
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse("module example.com/m\n\n/* note */\ngo 1.21\n")
            .collect();

        assert_eq!(blocks, Vec::new());
    }
}
