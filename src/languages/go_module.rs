use super::go;
use crate::languages::code_symbols::{
    self, CodeLanguage, CodeSymbolsParser, Definition, Value, child,
};
use crate::languages::{self, CommentsParser, LanguageParser, LanguageParserImpl, node_text};
use crate::symbols::{Symbols, SymbolsParser};
use std::borrow::Cow;
use tree_sitter::Node;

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
        let mut definitions = Vec::new();
        let mut cursor = root.walk();
        for directive in root.named_children(&mut cursor) {
            let value_kind = match directive.kind() {
                "module_directive" => "module_path",
                "go_directive" => "go_version",
                "toolchain_directive" => "toolchain_name",
                "require_directive_single" | "require_directive_multi" => {
                    push_requirements(directive, source, &mut definitions);
                    continue;
                }
                _ => continue,
            };
            definitions.extend(directive_definition(directive, value_kind));
        }
        definitions
    }

    /// Decodes a quoted or raw Go string token inside `node`, following Go's escape rules. Returns
    /// `None` for an unquoted token.
    ///
    /// # Errors
    /// Returns an error if a double-quoted token uses an escape that Go doesn't have, writes a
    /// number that stands for no character, or makes bytes that are not UTF-8 text.
    fn decode_string(&self, node: &Node, source: &str) -> anyhow::Result<Option<String>> {
        let text = node_text(node, source);
        if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
            // The grammar's unquoted token rule matches `"..."` without spaces before its string
            // rule, so double-quoted tokens are recognized from their quotes.
            return go::decode_interpreted_string(text).map(Some);
        }
        if node
            .named_child(0)
            .is_some_and(|child| child.kind() == "raw_string_literal")
        {
            return go::decode_raw_string(text).map(Some);
        }
        Ok(None)
    }

    /// Decodes a quoted or raw module path into its path segment, and keeps unquoted names as
    /// written. Falls back to stripping double quotes when the string has an invalid escape so the
    /// path still carries its decode error.
    fn name_segment<'s>(&self, name: &Node, source: &'s str) -> Cow<'s, str> {
        match self.decode_string(name, source) {
            Ok(Some(text)) => Cow::Owned(text),
            Ok(None) => Cow::Borrowed(node_text(name, source)),
            Err(_) => {
                let text = node_text(name, source);
                Cow::Borrowed(
                    text.strip_prefix('"')
                        .and_then(|text| text.strip_suffix('"'))
                        .unwrap_or(text),
                )
            }
        }
    }

    const NAME_QUOTES: &'static [char] = &['"', '`'];

    const NAME_PUNCTUATION: &'static [char] = &['.', '/', '-', '~'];
}

/// The definition of `directive`, named by its keyword, with the value of the child of the
/// `value_kind`, or `None` if either is missing.
fn directive_definition<'tree>(
    directive: Node<'tree>,
    value_kind: &str,
) -> Option<Definition<'tree>> {
    let keyword = directive.child(0)?;
    let value = child(directive, value_kind)?;
    let range = directive.start_byte()..end_before_trailing_trivia(directive);
    Some(Definition::new(Vec::new(), keyword, range, Some(value)))
}

/// Adds the definitions of the requirements in `directive`, a `require` directive in `source`,
/// under its keyword. In a group, such as `require ( ... )`, each covers only its own line. A
/// module path whose string literal can't be decoded gets an undecodable value.
fn push_requirements<'tree>(
    directive: Node<'tree>,
    source: &str,
    definitions: &mut Vec<Definition<'tree>>,
) {
    let Some(keyword) = directive.child(0) else {
        return;
    };
    // In a group, each line requires its own module. So a change to one line does not touch the
    // others.
    let grouped = directive.kind() == "require_directive_multi";
    let mut cursor = directive.walk();
    for spec in directive
        .named_children(&mut cursor)
        .filter(|spec| spec.kind() == "require_spec")
    {
        let (Some(path), Some(version)) = (
            spec.child_by_field_name("path"),
            spec.child_by_field_name("version"),
        ) else {
            continue;
        };
        let start = if grouped {
            spec.start_byte()
        } else {
            directive.start_byte()
        };
        let value = match GoMod.decode_string(&path, source) {
            Ok(_) => Value::Initializer(version),
            Err(error) => Value::Undecodable(code_symbols::position(&path, source), error),
        };
        definitions.push(Definition {
            parents: vec![keyword],
            names: vec![path],
            range: start..end_before_trailing_trivia(spec),
            value: Some(value),
        });
    }
}

/// End byte of `node` without trailing comments or line breaks, so a comment on the same line is
/// not part of a symbol while a closing `)` or syntax error inside `node` still is.
fn end_before_trailing_trivia(node: Node<'_>) -> usize {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .filter(|child| !child.is_extra() && child.kind() != "\n")
        .last()
        .map_or_else(|| node.end_byte(), |child| child.end_byte())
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
        if source.is_empty() || source.ends_with('\n') {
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

        // <block affects="docs/symbols.md#/Symbols/Go modules">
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
	x.org/empty ""
)
"#;

        assert_eq!(
            values(&go_mod(source)?, source),
            vec![
                value("/module", "example.com/app"),
                value("/require/github.com~1pkg~1errors", "v0.9.1"),
                value("/require/golang.org~1x~1mod", "v0.21.0"),
                value("/require/x.org~1empty", ""),
            ]
        );
        Ok(())
    }

    #[test]
    fn raw_string_tokens_parse_symbols_reads_them_without_backticks_or_carriage_returns()
    -> anyhow::Result<()> {
        let source = "module `example.com/app`

go `1.27`

toolchain `go1.27.4`

require (
	`github.com/pkg/errors` `v0.9.1`
	`a.org/b\\c` `v1.\r0.0`
)
";

        assert_eq!(
            values(&go_mod(source)?, source),
            vec![
                value("/module", "example.com/app"),
                value("/go", "1.27"),
                value("/toolchain", "go1.27.4"),
                value("/require/github.com~1pkg~1errors", "v0.9.1"),
                value(r"/require/a.org~1b\c", "v1.0.0"),
            ]
        );
        Ok(())
    }

    #[test]
    fn escaped_quoted_tokens_parse_symbols_decodes_go_escapes() -> anyhow::Result<()> {
        // `\x62a` must decode `\x62` as `b` and keep the trailing `a`, not treat all three hex
        // digits as one escape.
        let source = r#"module "example.com/\x61pp"

require "a.org/\x62a" "v1.\x30.0"

require "c.org/\u0064" "\1661.0.0"
"#;

        assert_eq!(
            values(&go_mod(source)?, source),
            vec![
                value("/module", "example.com/app"),
                value("/require/a.org~1ba", "v1.0.0"),
                value("/require/c.org~1d", "v1.0.0"),
            ]
        );
        Ok(())
    }

    #[test]
    fn escaped_and_plain_require_for_same_path_parse_symbols_reports_ambiguity()
    -> anyhow::Result<()> {
        let source = r#"module m1

require "a.org/\x62" v1.0.0
require a.org/b v1.1.0
"#;

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/a.org~1b")?,
            "ambiguous symbol, defined at 3:1, 4:1"
        );
        Ok(())
    }

    #[test]
    fn invalid_escape_in_quoted_token_parse_symbols_makes_the_path_unreadable() -> anyhow::Result<()>
    {
        let source = r#"module "\xff"

require x.org/y "v1.\q.0"

require "a.org/\q" v1.0.0

require x.org/hex "\x3"
require x.org/sign "\x+1"
require x.org/uni "\u12"
"#;

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/module")?,
            decode_error(1, 8, "its bytes are not UTF-8 text")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1y")?,
            decode_error(3, 17, r"`\q` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, r"/require/a.org~1\q")?,
            decode_error(5, 9, r"`\q` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1hex")?,
            decode_error(7, 19, r"`\x3` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1sign")?,
            decode_error(8, 20, r"`\x+1` is not an escape in a Go string")
        );
        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/x.org~1uni")?,
            decode_error(9, 19, r"`\u12` is not an escape in a Go string")
        );
        Ok(())
    }

    #[test]
    fn unescaped_inner_quote_parse_symbols_makes_the_path_unreadable() -> anyhow::Result<()> {
        let source = r#"module "a"b"
"#;

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/module")?,
            decode_error(1, 8, r#"unexpected `"` in a Go string"#)
        );
        Ok(())
    }

    #[test]
    fn unquoted_token_with_backslash_parse_symbols_keeps_it_literal() -> anyhow::Result<()> {
        let source = r"module a.org/b\c

require a.org/b\c v1.0.0
";

        assert_eq!(
            values(&go_mod(source)?, source),
            vec![
                value("/module", r"a.org/b\c"),
                value(r"/require/a.org~1b\c", "v1.0.0"),
            ]
        );
        Ok(())
    }

    #[test]
    fn parenthesized_module_directive_parse_symbols_covers_closing_paren() -> anyhow::Result<()> {
        let source = "module (
	example.com/app // note
)
";

        assert_eq!(
            symbols(&go_mod(source)?, source),
            vec![symbol(
                "/module",
                "module (
	example.com/app // note
)",
                Some("example.com/app")
            )]
        );
        Ok(())
    }

    #[test]
    fn unclosed_parenthesized_module_directive_parse_symbols_makes_module_unreadable()
    -> anyhow::Result<()> {
        let source = "module (
	example.com/app
";

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/module")?,
            syntax_error(3, 1, "module")
        );
        Ok(())
    }

    #[test]
    fn parenthesized_module_directive_with_extra_token_parse_symbols_makes_module_unreadable()
    -> anyhow::Result<()> {
        let source = "module (
	example.com/app
	extra
)
";

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/module")?,
            syntax_error(3, 2, "module")
        );
        Ok(())
    }

    #[test]
    fn syntax_error_near_backtick_path_parse_symbols_makes_the_path_unreadable()
    -> anyhow::Result<()> {
        // Starts with a digit inside a skipped error span, so only backticks in `NAME_QUOTES`
        // find it as a skipped name.
        let source = "module m1

require (
	x.org/a
	`9fans.net/go` v1.0.0
)
";

        assert_eq!(
            unresolved(&go_mod(source)?, source, "/require/9fans.net~1go")?,
            syntax_error(5, 2, "9fans.net/go")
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
            .parse(
                "module example.com/m

/* note */
go 1.21
",
            )
            .collect();

        assert_eq!(blocks, Vec::new());
    }

    #[test]
    fn comment_on_last_line_without_line_break_parse_comments_returns_it() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                "// start
module example.com/m
// end",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(1, 1)..Position::new(1, 9),
                    source_range: 0..8,
                    comment_text: "   start".to_string(),
                },
                Comment {
                    position_range: Position::new(3, 1)..Position::new(3, 7),
                    source_range: 30..36,
                    comment_text: "   end".to_string(),
                },
            ]
        );
    }
}
