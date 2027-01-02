//! Finds the comments in SQL files with tree-sitter, and the symbols with its own tokenizer.
//! `tree-sitter-sequel` 0.3 has a syntax error in many valid files, such as one with SQLite's
//! `AUTOINCREMENT` or SQL Server's `[name]`. Each database has its own syntax, but names, quotes
//! and brackets are nearly the same in all of them, and that is enough to find what a `CREATE`
//! defines.

mod definition;
mod members;
mod tokens;

use crate::languages::code_symbols::syntax_error_reason;
use crate::languages::sql::definition::{
    Definition, Kind, definition, is_last_statement, is_one_statement, statement_len,
    unreadable_len, without_schema,
};
use crate::languages::sql::members::{Member, members};
use crate::languages::sql::tokens::{SqlToken, range, tokens, trim_end};
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, c_style_comments_parser,
};
use crate::position::{LineIndex, Position};
use crate::symbols::{NodeId, Symbol, Symbols, SymbolsBuilder, SymbolsParser};
use std::collections::HashMap;

/// Returns a [`LanguageParser`] for SQL, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(SqlSymbolsParser)
}

fn comments_parser() -> impl CommentsParser {
    c_style_comments_parser(
        &tree_sitter_sequel::LANGUAGE.into(),
        &["comment", "marginalia"],
        &["--"],
    )
}

/// A [`SymbolsParser`] for SQL. Each table, type, domain, view, function and procedure that a
/// `CREATE` statement defines is a symbol. So is each column of a table, each field of a type and
/// each label of an enum, such as `/users/email` and `/mood/sad`. The value of a label is its text.
/// Nothing else has a value. The schema is not part of the path.
///
/// A `CREATE` in a string, in a comment or in the body of a procedure doesn't count. A temporary one,
/// such as a `CREATE TEMP TABLE`, gives no symbol.
struct SqlSymbolsParser;

impl SymbolsParser for SqlSymbolsParser {
    /// # Errors
    /// Returns an error if a quote or a comment in `source` never closes.
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        let tokens = tokens(source)?;
        let mut walk = Walk {
            lines: LineIndex::new(source),
            builder: SymbolsBuilder::new(),
            skipped: HashMap::new(),
        };
        for batch in tokens.split_inclusive(SqlToken::ends_batch) {
            let mut rest = batch;
            while let Some(start) = rest.iter().position(SqlToken::starts_create) {
                rest = &rest[start..];
                rest = &rest[walk.add_definition(rest)..];
            }
        }
        walk.builder.set_skipped(walk.skipped);
        Ok(walk.builder.build())
    }
}

/// What a walk of an SQL file has found so far.
struct Walk<'s> {
    lines: LineIndex<'s>,
    builder: SymbolsBuilder,
    /// Each name in the text that the walk can't read, with the reason to report for it.
    skipped: HashMap<String, String>,
}

impl Walk<'_> {
    /// Adds what the `CREATE` statement at the start of `tokens` defines, and its members. `tokens` go
    /// on to the end of the batch. Returns the number of tokens that it has read, which is at least 1.
    ///
    /// # Panics
    /// Panics if `tokens` is empty.
    fn add_definition(&mut self, tokens: &[SqlToken]) -> usize {
        let (length, is_closed) = statement_len(tokens);
        let statement = &tokens[..length];
        let Some(Definition {
            kind,
            is_temporary,
            name,
            rest,
        }) = definition(statement)
        else {
            return 1;
        };
        let end = if is_one_statement(kind, rest) {
            Some(length)
        } else {
            is_last_statement(tokens).then_some(tokens.len())
        };
        if !is_closed {
            // The next statement could be in the open bracket.
            self.skip(statement);
            return end.unwrap_or(length);
        }
        if is_temporary || kind == Kind::Trigger {
            return end.unwrap_or(1);
        }
        let Some(name) = name else {
            self.skip(&tokens[..length - rest.len() + unreadable_len(kind, rest)]);
            return end.unwrap_or(length);
        };
        let Some(end) = end else {
            self.add_without_end(name, statement);
            return 1;
        };
        match members(kind, rest) {
            Some(members) => self.add_symbols(name, &tokens[..end], members),
            None => self.skip(statement),
        }
        end
    }

    /// Adds the symbol `name`, which `definition` defines, and its `members`. A member that can't be
    /// read makes the symbol unreadable.
    ///
    /// # Panics
    /// Panics if `definition` is empty.
    fn add_symbols(&mut self, name: &str, definition: &[SqlToken], members: Vec<Member>) {
        let parent = match members.iter().find(|member| member.name.is_none()) {
            Some(member) => {
                let reason = syntax_error_reason(self.position(member.tokens), name);
                self.builder.add_unreadable(NodeId::ROOT, name, reason)
            }
            None => {
                let symbol = Symbol::new(range(trim_end(definition)), None);
                self.builder.add_symbol(NodeId::ROOT, name, symbol)
            }
        };
        for member in members {
            match member.name {
                Some(name) => {
                    let symbol = Symbol::new(range(member.tokens), member.value);
                    self.builder.add_symbol(parent, name, symbol);
                }
                None => self.skip(member.tokens),
            }
        }
    }

    /// Makes `name` unreadable, because nothing shows where its `statement` ends.
    ///
    /// # Panics
    /// Panics if `statement` is empty.
    fn add_without_end(&mut self, name: &str, statement: &[SqlToken]) {
        let Position { line, character } = self.position(statement);
        let reason = format!(
            "blockwatch can't tell where the statement at line {line}, column {character} ends. End it with a line `GO` or `/`, put MySQL's `DELIMITER` around it, or move it to its own file"
        );
        self.builder.add_unreadable(NodeId::ROOT, name, reason);
    }

    /// Makes each name in `tokens`, a part of the file that the walk can't read, unreadable.
    ///
    /// # Panics
    /// Panics if `tokens` is empty.
    fn skip(&mut self, tokens: &[SqlToken]) {
        let position = self.position(tokens);
        for name in tokens.iter().filter_map(SqlToken::name) {
            self.skipped
                .entry(without_schema(name).to_string())
                .or_insert_with_key(|name| syntax_error_reason(position, name));
        }
    }

    /// Where `tokens` start in the file.
    ///
    /// # Panics
    /// Panics if `tokens` is empty.
    fn position(&self, tokens: &[SqlToken]) -> Position {
        self.lines.position(range(tokens).start)
    }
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
                r"
SELECT * FROM users
-- This is a single line comment
WHERE id = 1;  -- This is an inline comment

-- This is a multi-line
-- comment that spans
-- several lines

/* This is a block comment 
that spans multiple lines
*/

SELECT COUNT(*) FROM orders; /* Inline block comment */
--- A separator line repeats the marker.
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(3, 1)..Position::new(3, 33),
                    source_range: 21..53,
                    comment_text: "   This is a single line comment".to_string()
                },
                Comment {
                    position_range: Position::new(4, 16)..Position::new(4, 44),
                    source_range: 69..97,
                    comment_text: "   This is an inline comment".to_string()
                },
                Comment {
                    position_range: Position::new(6, 1)..Position::new(6, 24),
                    source_range: 99..122,
                    comment_text: "   This is a multi-line".to_string()
                },
                Comment {
                    position_range: Position::new(7, 1)..Position::new(7, 22),
                    source_range: 123..144,
                    comment_text: "   comment that spans".to_string()
                },
                Comment {
                    position_range: Position::new(8, 1)..Position::new(8, 17),
                    source_range: 145..161,
                    comment_text: "   several lines".to_string()
                },
                Comment {
                    position_range: Position::new(10, 1)..Position::new(12, 3),
                    source_range: 163..219,
                    comment_text: "   This is a block comment \nthat spans multiple lines\n  "
                        .to_string()
                },
                Comment {
                    position_range: Position::new(14, 30)..Position::new(14, 56),
                    source_range: 250..276,
                    comment_text: "   Inline block comment   ".to_string()
                },
                Comment {
                    position_range: Position::new(15, 1)..Position::new(15, 41),
                    source_range: 277..317,
                    comment_text: "    A separator line repeats the marker.".to_string()
                },
            ]
        );
    }
}

#[cfg(test)]
mod symbols_tests {
    use super::*;
    use crate::languages::code_symbols::test_utils::{
        symbol, symbols, syntax_error, text_of, unresolved,
    };
    use crate::symbols::SymbolPath;

    /// The symbols of `source`, an SQL file.
    pub(super) fn sql(source: &str) -> anyhow::Result<Symbols> {
        SqlSymbolsParser.parse(source)
    }

    /// The path of each symbol of `source`, an SQL file.
    pub(super) fn paths(source: &str) -> anyhow::Result<Vec<String>> {
        Ok(sql(source)?
            .entries()
            .into_iter()
            .map(|(path, _)| path.to_string())
            .collect())
    }

    #[test]
    fn schema_file_parse_symbols_returns_each_symbol_in_order() -> anyhow::Result<()> {
        let source = r#"-- Keep in sync with user.ts.
CREATE TABLE IF NOT EXISTS public.users (
  id BIGINT PRIMARY KEY, -- never reused
  "Email" TEXT NOT NULL DEFAULT 'x',
  status TEXT CHECK (status IN ('on', 'off')),
  CONSTRAINT users_email_key UNIQUE ("Email")
);

CREATE INDEX users_status ON users (status);

CREATE TYPE mood AS ENUM ('sad', 'it''s ok');
CREATE TYPE city AS (name text, zip text);
CREATE DOMAIN year AS integer CHECK (VALUE >= 1901);
CREATE VIEW active_users AS SELECT * FROM users WHERE status = 'on';
CREATE FUNCTION touch(id bigint) RETURNS void AS $$
  UPDATE users SET seen = now() WHERE users.id = touch.id;
$$ LANGUAGE sql;

create table logs (message text)
"#;

        // <block affects="docs/symbols.md#/Symbols/SQL">
        assert_eq!(
            symbols(&sql(source)?, source),
            vec![
                symbol("/users", text_of(source, "CREATE TABLE", "\n)")?, None),
                symbol("/users/id", "id BIGINT PRIMARY KEY", None),
                symbol("/users/Email", r#""Email" TEXT NOT NULL DEFAULT 'x'"#, None),
                symbol(
                    "/users/status",
                    "status TEXT CHECK (status IN ('on', 'off'))",
                    None
                ),
                symbol(
                    "/mood",
                    "CREATE TYPE mood AS ENUM ('sad', 'it''s ok')",
                    None
                ),
                symbol("/mood/sad", "'sad'", Some("sad")),
                symbol("/mood/it%27s ok", "'it''s ok'", Some("it's ok")),
                symbol("/city", "CREATE TYPE city AS (name text, zip text)", None),
                symbol("/city/name", "name text", None),
                symbol("/city/zip", "zip text", None),
                symbol(
                    "/year",
                    "CREATE DOMAIN year AS integer CHECK (VALUE >= 1901)",
                    None
                ),
                symbol(
                    "/active_users",
                    "CREATE VIEW active_users AS SELECT * FROM users WHERE status = 'on'",
                    None
                ),
                symbol(
                    "/touch",
                    text_of(source, "CREATE FUNCTION", "LANGUAGE sql")?,
                    None
                ),
                symbol("/logs", "create table logs (message text)", None),
                symbol("/logs/message", "message text", None),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn name_in_another_letter_case_resolve_returns_not_found() -> anyhow::Result<()> {
        let source = "CREATE TABLE users (id int);";

        assert_eq!(
            unresolved(&sql(source)?, source, "/USERS")?,
            "symbol not found"
        );
        Ok(())
    }

    #[test]
    fn name_defined_twice_resolve_returns_ambiguous() -> anyhow::Result<()> {
        for source in [
            "CREATE TABLE app.t (id int);
CREATE TABLE audit.t (id int);",
            "CREATE TABLE public.t (id int);
CREATE VIEW api.t AS SELECT 1;",
            "CREATE FUNCTION t(a int) RETURNS int RETURN 1;
CREATE FUNCTION t(a text) RETURNS int RETURN 1;",
        ] {
            assert_eq!(
                unresolved(&sql(source)?, source, "/t")?,
                "ambiguous symbol, defined at 1:1, 2:1",
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn body_without_a_clear_end_parse_symbols_stops_only_its_path() -> anyhow::Result<()> {
        // The first `;` in such a body looks like the end of the statement.
        for function in [
            "CREATE PROCEDURE t AS
BEGIN
  SELECT b FROM c;
  SELECT 1;
END;",
            "CREATE PROCEDURE t @a int AS SET NOCOUNT ON; SELECT b FROM c;",
            "CREATE PROCEDURE t WITH EXECUTE AS 'b' AS SET NOCOUNT ON; SELECT 1;",
            "CREATE PROCEDURE t WITH EXEC AS 'b' AS SET NOCOUNT ON; SELECT 1;",
            "CREATE PROCEDURE t AS SELECT a AS 'b'; SELECT 1;",
            "CREATE PROCEDURE t AS (SELECT a AS 'b'); SELECT 1;",
            "CREATE FUNCTION t RETURN int IS
  b int;
BEGIN
  RETURN 1;
END;",
            r#"CREATE PROCEDURE t IS "b" int; BEGIN a(1); END;"#,
            "CREATE PROCEDURE t IS $b int; BEGIN a(1); END;",
            "CREATE PROCEDURE t() BEGIN SELECT a AS 'b'; SELECT 1; END;",
            "CREATE PROCEDURE t() CASE a WHEN 1 THEN SELECT a AS 'b'; END CASE;",
            "CREATE PROCEDURE t() IF a THEN SELECT a AS 'b'; SELECT 1; END IF;",
            "CREATE PROCEDURE t() b: LOOP SELECT a AS 'b'; LEAVE b; END LOOP;",
            "CREATE PROCEDURE t() REPEAT SELECT a AS 'b'; UNTIL a END REPEAT;",
            "CREATE PROCEDURE t() WHILE a DO SELECT a AS 'b'; END WHILE;",
        ] {
            // A line `DELIMITER $$` doesn't show where a body before it ends.
            let source = format!(
                "{function}
CREATE TABLE after (z int);
DELIMITER $$
DROP TABLE c$$"
            );
            let symbols = sql(&source)?;

            assert_eq!(
                unresolved(&symbols, &source, "/t")?,
                "blockwatch can't tell where the statement at line 1, column 1 ends. End it with a line `GO` or `/`, put MySQL's `DELIMITER` around it, or move it to its own file",
                "{function}"
            );
            assert_eq!(
                unresolved(&symbols, &source, "/b")?,
                "symbol not found",
                "{function}"
            );
            assert_eq!(paths(&source)?, ["/after", "/after/z"], "{function}");
        }
        Ok(())
    }

    #[test]
    fn unreadable_column_or_label_parse_symbols_stops_its_statement_and_the_names_in_it()
    -> anyhow::Result<()> {
        for (before, part) in [
            ("CREATE TABLE t (a int, ", "{% if extra %} b int"),
            // MySQL reads a comment here. Elsewhere, `#` can be an operator.
            ("CREATE TABLE t (a int, ", "#b int"),
            ("CREATE TYPE t AS (a int, ", "{% if extra %} b int"),
            ("CREATE TYPE t AS ENUM ('a', ", "{% if extra %} 'b'"),
            // A label is one string in single quotes.
            ("CREATE TYPE t AS ENUM ('a', ", "b"),
            ("CREATE TYPE t AS ENUM ('a', ", r#""b""#),
            ("CREATE TYPE t AS ENUM ('a', ", "'b' {% endif %}"),
        ] {
            let source = format!("{before}{part});\nCREATE TABLE other (b int, c int);");
            let symbols = sql(&source)?;

            for (path, name) in [("/t", "t"), ("/t/b", "b")] {
                assert_eq!(
                    unresolved(&symbols, &source, path)?,
                    syntax_error(1, before.len() + 1, name),
                    "{before}{part}"
                );
            }
            assert_eq!(
                paths(&source)?,
                ["/t/a", "/other", "/other/b", "/other/c"],
                "{before}{part}"
            );
        }
        Ok(())
    }

    #[test]
    fn unreadable_statement_parse_symbols_stops_each_name_in_it() -> anyhow::Result<()> {
        for statement in [
            // The list of columns never closes, so the next table could be in it.
            "CREATE TABLE t (a int,
CREATE TABLE b (c int);",
            "CREATE TABLE t (a int[, b int);",
            // A name in `[]` ends on its line.
            "CREATE TABLE t (b int[max);
SELECT 'x]';",
            "CREATE TABLE {database}.t (a int, b int);",
            "CREATE TABLE ${t}.x (b int);",
            "CREATE TABLE x_{t} (b int);",
            "CREATE TABLE `{env}.app.t` (a int[, b int);",
            "CREATE TYPE {t} AS (b int);",
            "CREATE TYPE {t} AS ENUM ('b');",
            "CREATE VIEW {t}.b AS SELECT 1;",
            "CREATE FUNCTION {t}.b() RETURNS int RETURN 1;",
            "CREATE VIEW t AS SELECT (a FROM c
CREATE TABLE b (c int);",
            "CREATE VIEW t AS SELECT 1) (SELECT a FROM c
CREATE TABLE b (c int);",
            "CREATE TABLE t ) (b int;",
            "CREATE TEMP TABLE t (a int,
CREATE TABLE b (c int);",
            "CREATE TRIGGER t ON a (c
CREATE TABLE b (c int);",
            "CREATE PROCEDURE t AS SELECT (1
CREATE TABLE b (c int);",
            "CREATE VIEW {t}.a AS SELECT (1
CREATE TABLE b (c int);",
        ] {
            let source = format!("{statement}\nCREATE TABLE after (z int);");
            let symbols = sql(&source)?;

            for name in ["t", "b"] {
                assert_eq!(
                    unresolved(&symbols, &source, &format!("/{name}"))?,
                    syntax_error(1, 1, name),
                    "{statement}"
                );
            }
            assert_eq!(paths(&source)?, ["/after", "/after/z"], "{statement}");
        }
        Ok(())
    }

    #[test]
    fn view_or_procedure_with_an_unreadable_name_parse_symbols_does_not_stop_the_names_in_its_body()
    -> anyhow::Result<()> {
        for statement in [
            "CREATE VIEW {env}.active AS SELECT id FROM users;",
            "CREATE VIEW {{ schema('app') }}.active AS SELECT id FROM users;",
            "CREATE DEFINER = CURRENT_USER() VIEW {env}.active AS SELECT id FROM users;",
            "CREATE PROCEDURE {env}.active AS BEGIN SELECT id FROM users; END;",
            "CREATE PROCEDURE {env}.active IS BEGIN SELECT id FROM users; END;",
            "CREATE PROCEDURE {env}.active() BEGIN SELECT id FROM users; END;",
        ] {
            let source = format!("CREATE TABLE users (id int);\n{statement}");
            let symbols = sql(&source)?;

            assert_eq!(
                unresolved(&symbols, &source, "/active")?,
                syntax_error(2, 1, "active"),
                "{statement}"
            );
            assert!(
                symbols.resolve(&SymbolPath::parse("/users/id")?).is_ok(),
                "{statement}"
            );
        }
        Ok(())
    }
}
