use crate::languages::sql::tokens::{SqlToken, TokenKind, with_depth};

/// What a `CREATE` statement defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Table,
    /// A type or a domain.
    Type,
    View,
    Function,
    Procedure,
    /// It gives no symbol, but its body can have statements that look like definitions.
    Trigger,
}

impl Kind {
    /// What `word` stands for in a `CREATE` statement. `None` if it is something else, such as an
    /// index.
    fn from_word(word: &SqlToken) -> Option<Self> {
        match word.text.to_ascii_uppercase().as_str() {
            "TABLE" => Some(Self::Table),
            "DOMAIN" | "TYPE" => Some(Self::Type),
            "VIEW" => Some(Self::View),
            "FUNCTION" => Some(Self::Function),
            "PROC" | "PROCEDURE" => Some(Self::Procedure),
            "TRIGGER" => Some(Self::Trigger),
            _ => None,
        }
    }
}

/// What a `CREATE` statement defines.
pub(super) struct Definition<'a, 's> {
    pub(super) kind: Kind,
    /// Whether it defines something temporary, such as a `CREATE TEMP TABLE`.
    pub(super) is_temporary: bool,
    /// Its name without the schema. `None` if it can't be read, such as `{env}.users`.
    pub(super) name: Option<&'a str>,
    /// The tokens after its name, or from its name on if that can't be read.
    pub(super) rest: &'a [SqlToken<'s>],
}

/// What the `CREATE` statement at the start of `tokens` defines. `None` if it is something else, such
/// as an index.
pub(super) fn definition<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<Definition<'a, 's>> {
    let (_create, rest) = tokens.split_first()?;
    let rest = match rest {
        // `OR REPLACE`, SQL Server's `OR ALTER` or Databricks' `OR REFRESH`.
        [or, _, after @ ..] if or.is("OR") => after,
        _ => rest,
    };
    let (words, rest) = rest.split_at(kind_index(rest)?);
    let (kind, rest) = rest.split_first()?;
    let kind = Kind::from_word(kind)?;
    // In `CREATE TABLE if (...)`, `if` is the name.
    let tokens = after_words(rest, &["IF", "NOT", "EXISTS"]).unwrap_or(rest);
    // In SQL Server, a `#` starts the name of a temporary table, also in `[#tmp]`.
    let is_temporary = words.iter().any(|word| word.is_any(&["TEMP", "TEMPORARY"]))
        || tokens
            .first()
            .is_some_and(|name| name.is("#") || name.text.starts_with("[#"));
    let (name, rest) = match read_qualified_name(tokens) {
        Some((name, rest)) => (Some(name), rest),
        None => (None, tokens),
    };
    Some(Definition {
        kind,
        is_temporary,
        name,
        rest,
    })
}

/// The index in `tokens`, which come after a `CREATE`, of the word for what it defines, such as
/// `TABLE`. Other words can come before it.
///
/// Returns `None` if the word isn't there.
fn kind_index(tokens: &[SqlToken]) -> Option<usize> {
    match tokens {
        // Such as MySQL's `CREATE DEFINER = admin SQL SECURITY INVOKER VIEW`.
        [first, ..]
            if first.is_any(&["ALGORITHM", "DEFINER", "MATERIALIZED", "RECURSIVE", "SQL"]) =>
        {
            let kinds = ["EVENT", "FUNCTION", "PROCEDURE", "TABLE", "TRIGGER", "VIEW"];
            tokens.iter().position(|token| token.is_any(&kinds))
        }
        // Many databases have kinds of tables of their own, such as `CREATE UNLOGGED TABLE`.
        [first, table, ..] if table.is("TABLE") && !first.is("TABLE") => Some(1),
        _ => Some(0),
    }
}

/// The tokens after `words`, if `tokens` start with them.
fn after_words<'a, 's>(tokens: &'a [SqlToken<'s>], words: &[&str]) -> Option<&'a [SqlToken<'s>]> {
    let (start, after) = tokens.split_at_checked(words.len())?;
    let is_start = start.iter().zip(words).all(|(token, word)| token.is(word));
    is_start.then_some(after)
}

/// The name that `tokens` start with, without its quotes and its schema, and the tokens after it.
///
/// Returns `None` if they don't start with a whole name, such as in the template `{env}.users`.
fn read_qualified_name<'a, 's>(
    tokens: &'a [SqlToken<'s>],
) -> Option<(&'a str, &'a [SqlToken<'s>])> {
    let (mut name, mut rest) = read_name(tokens)?;
    while let Some(after) = after_words(rest, &["."]) {
        (name, rest) = read_name(after)?;
    }
    Some((without_schema(name), rest))
}

/// `name` without its schema. `BigQuery` writes the project and the schema in the same quotes as the
/// name.
pub(super) fn without_schema(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_schema, name)| name)
}

/// The name that `tokens` start with, without its quotes, and the tokens after it.
///
/// Returns `None` if they don't start with a whole name, such as in the template `users_{env}`.
pub(super) fn read_name<'a, 's>(
    tokens: &'a [SqlToken<'s>],
) -> Option<(&'a str, &'a [SqlToken<'s>])> {
    let (first, rest) = tokens.split_first()?;
    let name = first.name()?;
    // A type can touch a name in quotes, as in `"id"int`.
    let is_cut = rest.first().is_some_and(|next| {
        next.start == first.end()
            && next.name().is_none()
            && !next.ends_statement()
            && !next.is_any(&["(", "."])
    });
    (!is_cut).then_some((name, rest))
}

/// Whether the definition of a `kind` can have no `;` outside of a string. `after_name` has the
/// tokens between its name and the first `;`.
pub(super) fn is_one_statement(kind: Kind, after_name: &[SqlToken]) -> bool {
    match kind {
        Kind::Table | Kind::Type | Kind::View => return true,
        Kind::Function | Kind::Procedure | Kind::Trigger => {}
    }
    let mut has_result_type = false;
    for (index, (depth, token)) in with_depth(after_name, "(", ")").enumerate() {
        let (before, after) = (&after_name[..index], &after_name[index + 1..]);
        if depth > 0 {
            // Such as the name of a parameter.
        } else if token.is("RETURNS") {
            has_result_type = true;
        } else if token.is("RETURN") && has_result_type {
            // In Oracle, a `RETURN` starts the type of the result, and the body comes later.
            return true;
        } else if token.is_any(&["BEGIN", "CASE", "IF", "LOOP", "REPEAT", "WHILE"]) {
            return false;
        } else if token.is_any(&["AS", "IS"])
            // SQL Server's `WITH EXECUTE AS 'admin'`.
            && !before.last().is_some_and(|word| word.is_any(&["EXEC", "EXECUTE"]))
        {
            return after.first().is_some_and(|body| is_one_value(kind, body));
        }
    }
    // Without an `AS`, it is one of MySQL's, such as `UPDATE a SET b = 1`.
    true
}

/// Whether the body of a `kind` is a string or one expression. `first` is its first token, after an
/// `AS` or an `IS`.
fn is_one_value(kind: Kind, first: &SqlToken) -> bool {
    match first.kind {
        TokenKind::String(_) | TokenKind::Block => true,
        // BigQuery's `AS (a + 1)` and SQL Server's `AS RETURN SELECT 1`. In a procedure, more
        // statements can follow.
        TokenKind::Word | TokenKind::Other => {
            kind == Kind::Function && first.is_any(&["(", "RETURN"])
        }
        TokenKind::QuotedName(_)
        | TokenKind::Semicolon
        | TokenKind::BatchEnd
        | TokenKind::DelimiterLine => false,
    }
}

/// The number of tokens in the statement that `tokens` starts with, and whether each `(` in it closes.
/// Without a `;` or the end of a batch, it goes on to the next `CREATE`.
pub(super) fn statement_len(tokens: &[SqlToken]) -> (usize, bool) {
    let mut brackets = 0;
    let end = with_depth(tokens, "(", ")")
        .skip(1)
        .position(|(depth, token)| {
            brackets = depth;
            token.ends_statement() || (depth == 0 && token.starts_create())
        });
    (end.map_or(tokens.len(), |index| index + 1), brackets == 0)
}

/// Whether nothing else in the file can be between the `CREATE` statement at the start of `tokens` and
/// their end, which is the end of a batch or of the file.
pub(super) fn is_last_statement(tokens: &[SqlToken]) -> bool {
    tokens
        .last()
        .is_some_and(|last| last.kind == TokenKind::BatchEnd)
        || !(1..tokens.len()).any(|index| {
            tokens[index].starts_create()
                && definition(&tokens[index..]).is_some_and(|definition| !definition.is_temporary)
        })
}

/// The number of tokens of `definition` that can have names to skip. `definition` starts with a name
/// that can't be read, such as the template `{{ schema('app') }}.active`.
pub(super) fn unreadable_len(kind: Kind, definition: &[SqlToken]) -> usize {
    match kind {
        Kind::Table | Kind::Type => return definition.len(),
        // The query or the body after the name defines no names.
        Kind::View | Kind::Function | Kind::Procedure | Kind::Trigger => {}
    }
    with_depth(definition, "{", "}")
        .position(|(braces, token)| braces == 0 && token.is_any(&["(", "AS", "IS"]))
        .unwrap_or(definition.len())
}

#[cfg(test)]
mod tests {
    use crate::languages::code_symbols::test_utils::{symbol, symbols, text_of, unresolved};
    use crate::languages::sql::symbols_tests::{paths, sql};

    #[test]
    fn name_in_quotes_or_with_a_schema_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        // Each database has its own quotes: "" in the standard, `` in MySQL, [] in SQL Server.
        // SQLite also takes ''. ClickHouse allows a `$` at the start of a name, and Oracle a `#` and
        // a `$$` in it.
        let source = r#"
CREATE TABLE public."Order Items" ("""Unit"" Price" int, "a/b" int, order# int, a$$b int);
CREATE TABLE `shop`.`posts` (`key` int);
CREATE TABLE [db].[dbo]._Users ([First Name] int, [User's #] int, [2FA] bit);
CREATE TABLE 'units' ('uuid' text, $group_0 String);
"#;

        assert_eq!(
            paths(source)?,
            [
                "/Order Items",
                "/Order Items/%22Unit%22 Price",
                "/Order Items/a~1b",
                "/Order Items/order%23",
                "/Order Items/a$$b",
                "/posts",
                "/posts/key",
                "/_Users",
                "/_Users/First Name",
                "/_Users/User%27s %23",
                "/_Users/2FA",
                "/units",
                "/units/uuid",
                "/units/$group_0",
            ]
        );
        Ok(())
    }

    #[test]
    fn several_names_in_one_pair_of_backticks_parse_symbols_returns_only_the_last()
    -> anyhow::Result<()> {
        // BigQuery's way to write a project and a schema.
        let source = "CREATE TABLE `my-project.app.users` (id int);";

        assert_eq!(paths(source)?, ["/users", "/users/id"]);
        Ok(())
    }

    #[test]
    fn type_right_after_a_quoted_name_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        let source = r#"CREATE TABLE t ("a"int, [b][int], `c\`int);"#;

        assert_eq!(paths(source)?, ["/t", "/t/a", "/t/b", r"/t/c\"]);
        Ok(())
    }

    #[test]
    fn view_parse_symbols_returns_only_the_view() -> anyhow::Result<()> {
        for view in [
            "CREATE VIEW t AS SELECT a, b FROM c",
            "CREATE VIEW t (a, b) AS SELECT 1, 2",
            "CREATE VIEW IF NOT EXISTS app.t AS SELECT 1",
            "CREATE OR REPLACE VIEW t AS SELECT 1",
            "CREATE OR ALTER VIEW [dbo].[t] AS SELECT 1",
            "CREATE OR REFRESH MATERIALIZED VIEW t AS SELECT 1",
            "CREATE MATERIALIZED VIEW t AS SELECT 1 WITH NO DATA",
            "CREATE MATERIALIZED VIEW t TO b (a int) AS SELECT 1",
            "CREATE RECURSIVE VIEW t (a) AS SELECT 1",
            "CREATE DEFINER=CURRENT_USER VIEW t AS SELECT 1",
            "CREATE SQL SECURITY INVOKER VIEW t AS SELECT 1",
            "CREATE ALGORITHM = MERGE DEFINER = `root`@`localhost` SQL SECURITY INVOKER VIEW t AS
SELECT 1",
            // Only in a procedure or a trigger, `begin` starts a body.
            "CREATE VIEW t AS SELECT function, begin FROM a",
            "CREATE VIEW t AS
SELECT *
FROM c",
            r"CREATE VIEW t AS SELECT * FROM b WHERE a LIKE'C:\'",
            // These are columns.
            "CREATE VIEW t AS SELECT
  delimiter,
  delete,
  go - b,
  end
FROM c",
            "CREATE VIEW t AS SELECT
  delimiter ,
  b
FROM c",
            "CREATE VIEW t AS SELECT\n  delimiter \nFROM c",
            "CREATE VIEW t AS SELECT * FROM b WHERE\n\tdelimiter ~\n\t'c'",
        ] {
            let source = format!("{view};\nCREATE TABLE after (z int);");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", view, None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{view}"
            );
        }
        Ok(())
    }

    #[test]
    fn body_with_one_statement_parse_symbols_ends_at_its_semicolon() -> anyhow::Result<()> {
        for function in [
            // The body is a string.
            "CREATE OR REPLACE FUNCTION app.t() RETURNS int LANGUAGE plpgsql AS $body$
BEGIN
  RETURN 1;
END;
$body$",
            "CREATE FUNCTION t() RETURNS int AS 'SELECT 1;' LANGUAGE sql",
            r"CREATE FUNCTION t() RETURNS int AS e'SELECT \'a\';' LANGUAGE sql",
            r#"CREATE FUNCTION t() RETURNS STRING LANGUAGE js AS """ return "a;b"; """"#,
            r#"CREATE FUNCTION t() RETURNS STRING LANGUAGE js AS r""" return a; """"#,
            "CREATE PROCEDURE t() AS $$ SELECT 1; $$ LANGUAGE sql",
            "CREATE FUNCTION t(a int = CAST(1 AS int), begin int) RETURNS int AS 'SELECT 1;'",
            // It is one expression or query.
            "CREATE DEFINER = a FUNCTION t(type int unsigned) RETURNS int RETURN 1",
            "CREATE FUNCTION t(a int) RETURNS int RETURN IF(a > 0, a, 0)",
            "CREATE FUNCTION t(a int) RETURNS int RETURN a IS NULL",
            "CREATE FUNCTION [dbo].[t](@a int) RETURNS TABLE AS RETURN SELECT a AS b FROM c",
            "CREATE FUNCTION t(a INT64) AS (a + 1)",
            "CREATE DEFINER = a PROCEDURE t(a int)
UPDATE b SET c = a",
        ] {
            let source = format!("{function};\nCREATE TABLE after (z int)");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", function, None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{function}"
            );
        }
        Ok(())
    }

    #[test]
    fn body_with_several_statements_parse_symbols_ends_with_its_batch() -> anyhow::Result<()> {
        let procedure = "CREATE OR ALTER PROC [dbo].[t] @a AS [dbo].[b] READONLY AS
SET NOCOUNT ON;
BEGIN
  SELECT 1;
END;
SELECT 2";
        // The SQL Server and the Oracle way to end a batch.
        for batch_end in ["GO", "/"] {
            let source = format!("{procedure};\n{batch_end}\nCREATE TABLE after (z int);");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", procedure, None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{batch_end}"
            );
        }
        Ok(())
    }

    #[test]
    fn body_before_no_other_symbol_parse_symbols_ends_with_the_file() -> anyhow::Result<()> {
        let source = "CREATE TABLE before (a int);
CREATE PROCEDURE t AS
CREATE TABLE #b (c int);
CREATE INDEX b_c ON #b (c);
SELECT c FROM #b;
";

        assert_eq!(
            symbols(&sql(source)?, source),
            [
                symbol("/before", "CREATE TABLE before (a int)", None),
                symbol("/before/a", "a int", None),
                symbol(
                    "/t",
                    text_of(source, "CREATE PROCEDURE", "SELECT c FROM #b")?,
                    None
                ),
            ]
        );
        Ok(())
    }

    #[test]
    fn body_before_a_trigger_parse_symbols_stops_its_path() -> anyhow::Result<()> {
        let source = "CREATE PROCEDURE t AS SELECT 1; SELECT 2;
CREATE TRIGGER b ON c AFTER INSERT AS SELECT 1;";

        assert_eq!(
            unresolved(&sql(source)?, source, "/t")?,
            "blockwatch can't tell where the statement at line 1, column 1 ends. End it with a line `GO` or `/`, put MySQL's `DELIMITER` around it, or move it to its own file"
        );
        Ok(())
    }

    #[test]
    fn words_around_the_name_of_a_table_parse_symbols_returns_it_with_its_columns()
    -> anyhow::Result<()> {
        for table in [
            "CREATE OR REPLACE TABLE t (a int)",
            "CREATE OR ALTER TABLE t (a int)",
            "CREATE OR REPLACE TRANSIENT TABLE t (a int)",
            "CREATE UNLOGGED TABLE t (a int)",
            "CREATE CACHED TABLE t (a int)",
            "CREATE FOREIGN TABLE t (a int) SERVER s",
            "CREATE EXTERNAL TABLE t (a int) LOCATION 's3://bucket'",
            // These are not MySQL's `DELIMITER`.
            "CREATE EXTERNAL TABLE t (a int) AS COPY FROM 'b'
DELIMITER ','
NULL 'c'",
            r#"CREATE TABLE t (a int) USING csv OPTIONS (
  delimiter ","
)"#,
            "CREATE TRANSIENT TABLE t (a int)",
            "CREATE MATERIALIZED TABLE t (a int) AS SELECT 1",
        ] {
            let source = format!("{table};\nCREATE TABLE after (z int);");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", table, None),
                    symbol("/t/a", "a int", None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{table}"
            );
        }
        Ok(())
    }

    #[test]
    fn name_that_is_also_a_keyword_parse_symbols_returns_it() -> anyhow::Result<()> {
        for (source, path) in [
            ("CREATE TABLE if ()", "/if"),
            ("CREATE TABLE table ()", "/table"),
            ("CREATE TABLE log ()", "/log"),
            ("CREATE TABLE function ()", "/function"),
            ("CREATE TABLE function AS SELECT 1", "/function"),
            ("CREATE TABLE function AS (SELECT 1)", "/function"),
            ("CREATE TABLE function LIKE other", "/function"),
            ("CREATE TABLE function ON CLUSTER main ()", "/function"),
            (
                "CREATE FUNCTION repeat(a text) RETURNS text AS 'b'",
                "/repeat",
            ),
            (
                "CREATE FUNCTION app.repeat(a text) RETURNS text AS 'b'",
                "/repeat",
            ),
            ("CREATE FUNCTION function() AS (1)", "/function"),
            ("CREATE TYPE body AS ()", "/body"),
            ("CREATE TYPE body FROM int", "/body"),
            ("CREATE TYPE body (INPUT = a)", "/body"),
            ("CREATE PROCEDURE body IS BEGIN SELECT 1; END", "/body"),
            ("CREATE VIEW body WITH SCHEMABINDING AS SELECT 1", "/body"),
            ("CREATE TYPE type AS ()", "/type"),
            ("CREATE VIEW view AS SELECT 1", "/view"),
            (
                "CREATE MATERIALIZED VIEW log ON CLUSTER main AS SELECT 1",
                "/log",
            ),
        ] {
            assert_eq!(paths(source)?, [path], "{source}");
        }
        Ok(())
    }

    #[test]
    fn quoted_table_name_with_a_hash_parse_symbols_returns_it() -> anyhow::Result<()> {
        // Joomla replaces the `#__` with the prefix of a site. Only SQL Server has temporary tables
        // that start with `#`, and it doesn't use these quotes.
        let source = "CREATE TABLE `#__users` (`id` int);";

        assert_eq!(paths(source)?, ["/%23__users", "/%23__users/id"]);
        Ok(())
    }

    #[test]
    fn temporary_definition_parse_symbols_returns_nothing() -> anyhow::Result<()> {
        for source in [
            "CREATE TEMP TABLE t (a int);",
            "CREATE OR REPLACE TEMP TABLE t (a int);",
            "CREATE TEMPORARY TABLE IF NOT EXISTS t (a int);",
            "CREATE GLOBAL TEMPORARY TABLE t (a int);",
            "CREATE TABLE #t (a int);",
            "CREATE TABLE [#t] (a int);",
            "CREATE TEMP VIEW t AS SELECT 1;",
            "CREATE OR REPLACE TEMPORARY VIEW t AS SELECT 1;",
            "CREATE GLOBAL TEMPORARY VIEW t AS SELECT 1;",
            "CREATE TEMP FUNCTION t(a INT64) AS (a + 1);",
            "CREATE PROCEDURE #t AS BEGIN SELECT 1; END;",
        ] {
            assert_eq!(paths(source)?, [""; 0], "{source}");
        }
        Ok(())
    }

    #[test]
    fn statement_without_a_symbol_parse_symbols_returns_only_the_table_after_it()
    -> anyhow::Result<()> {
        for statement in [
            "ALTER TABLE t ADD COLUMN a int;",
            "DROP TABLE t;",
            "SHOW CREATE TABLE t;",
            "ALTER TYPE t ADD VALUE 'a';",
            "CREATE PUBLICATION p FOR TABLE t;",
            "GRANT CREATE ON SCHEMA t TO a;",
            "CREATE INDEX t ON a (trigger) WHERE begin > 1;",
            "CREATE INDEX type ON a (b);",
            "CREATE INDEX t ON a (b",
            "CREATE POLICY view ON a USING (b);",
            "CREATE SCHEMA domain;",
            "CREATE INDEX function ON a (b);",
            "CREATE AGGREGATE t (int) (SFUNC = a, STYPE = b);",
            "CREATE DEFINER = a TRIGGER type BEFORE INSERT ON b FOR EACH ROW INSERT INTO view SELECT 1;",
            "CREATE DEFINER = a EVENT type ON SCHEDULE EVERY 1 DAY DO TRUNCATE TABLE t;",
            "DELIMITER $$
CREATE EVENT b ON SCHEDULE EVERY 1 DAY DO BEGIN
CREATE TABLE t (a int);
END$$
DELIMITER ;",
            "CREATE PACKAGE p AS
  TYPE t IS RECORD (a int);
END;",
        ] {
            let source = format!("{statement}\nCREATE TABLE after (z int);");

            assert_eq!(paths(&source)?, ["/after", "/after/z"], "{statement}");
        }
        Ok(())
    }

    #[test]
    fn table_in_a_body_or_a_string_parse_symbols_does_not_return_it() -> anyhow::Result<()> {
        for (before, functions) in [
            (
                "DO $$ BEGIN
  CREATE TABLE t (a int);
END $$;",
                &[] as &[&str],
            ),
            (
                "CREATE FUNCTION f() RETURNS void AS $the_body$
  CREATE TABLE t (a int);
$the_body$ LANGUAGE sql;",
                &["/f"],
            ),
            (
                "CREATE FUNCTION f() RETURNS void AS '
  CREATE TABLE t (a int);
' LANGUAGE sql;",
                &["/f"],
            ),
            (
                "/*
CREATE TABLE t (a int);
*/",
                &[],
            ),
            // The rows that `pg_dump` writes after `COPY` are not SQL.
            (
                r"SET a = 1;
COPY t (a) FROM stdin;
it's
\.
",
                &[],
            ),
            ("COPY t (stdin) FROM '/tmp/a.csv';", &[]),
            (
                "CREATE PROCEDURE f AS
BEGIN
  CREATE TABLE t (a int);
END
GO",
                &["/f"],
            ),
            (
                "CREATE PROCEDURE f AS SELECT (1;
CREATE TABLE t (a int);
GO",
                &[],
            ),
            (
                "CREATE PROCEDURE #f AS
BEGIN
  CREATE TABLE t (a int);
END
GO",
                &[],
            ),
            (
                "CREATE PROCEDURE {env}.f AS
BEGIN
  CREATE TABLE t (a int);
END
GO",
                &[],
            ),
            (
                "CREATE TRIGGER f ON b AFTER INSERT AS
BEGIN
  CREATE TABLE t (a int);
END
GO",
                &[],
            ),
        ] {
            let source = format!("{before}\nCREATE TABLE after (z int);");

            assert_eq!(
                paths(&source)?,
                [functions, &["/after", "/after/z"]].concat(),
                "{before}"
            );
        }
        Ok(())
    }
}
