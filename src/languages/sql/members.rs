use crate::languages::sql::definition::{Kind, read_name};
use crate::languages::sql::tokens::{SqlToken, range, with_depth};
use crate::symbols::ScalarValue;

/// A column of a table, a field of a type or a label of an enum.
pub(super) struct Member<'a, 's> {
    pub(super) tokens: &'a [SqlToken<'s>],
    /// `None` if `tokens` can't be read.
    pub(super) name: Option<&'a str>,
    /// The text of a label. `None` for a column and a field.
    pub(super) value: Option<ScalarValue>,
}

/// The columns of a table, or the fields or the labels of a type. `after_name` has the tokens of its
/// statement after the name.
///
/// Returns `None` if the list of members never closes, or a `[` or a `{` in it.
pub(super) fn members<'a, 's>(
    kind: Kind,
    after_name: &'a [SqlToken<'s>],
) -> Option<Vec<Member<'a, 's>>> {
    Some(match kind {
        Kind::Table => columns(elements(after_name)?),
        Kind::Type => {
            let list_start = after_name.iter().position(|token| token.is("("));
            let (before, list) = after_name.split_at(list_start.unwrap_or(after_name.len()));
            match before.last() {
                Some(word) if word.is("ENUM") => labels(elements(list)?),
                Some(word) if word.is_any(&["AS", "OBJECT", "TABLE"]) => columns(elements(list)?),
                // Another list, such as in `AS RANGE (subtype = date)` or `AS varchar(20)`.
                _ => Vec::new(),
            }
        }
        Kind::View | Kind::Function | Kind::Procedure | Kind::Trigger => Vec::new(),
    })
}

/// The columns in `elements`, the elements in the list of a table or a type.
fn columns<'a, 's>(elements: Vec<&'a [SqlToken<'s>]>) -> Vec<Member<'a, 's>> {
    let names: Vec<&str> = elements
        .iter()
        .filter_map(|element| element.first()?.name())
        .collect();
    elements
        .into_iter()
        .filter(|element| !is_constraint(element, &names))
        .map(|tokens| Member {
            tokens,
            name: read_name(tokens).map(|(name, _)| name),
            value: None,
        })
        .collect()
}

/// The labels in `elements`, the elements in the list of an enum.
fn labels<'a, 's>(elements: Vec<&'a [SqlToken<'s>]>) -> Vec<Member<'a, 's>> {
    elements
        .into_iter()
        .map(|tokens| {
            let name = match tokens {
                [label] => label.string(),
                _ => None,
            };
            let value = name.map(|text| ScalarValue {
                text: text.to_string(),
                byte_range: range(tokens),
            });
            Member {
                tokens,
                name,
                value,
            }
        })
        .collect()
}

/// The elements of the list in brackets that `tokens` starts with, split at its commas. A comma
/// inside inner brackets, such as in `numeric(10, 2)`, doesn't split. There are none if `tokens`
/// don't start with a list, or if it is a query, such as in `CREATE TABLE t (SELECT 1)`.
///
/// Returns `None` if the list never closes, or a `[` or a `{` in it.
fn elements<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<Vec<&'a [SqlToken<'s>]>> {
    match tokens {
        [open, first, ..] if open.is("(") && !first.is_any(&["SELECT", "WITH"]) => {}
        _ => return Some(Vec::new()),
    }
    let end = with_depth(tokens, "(", ")").position(|(depth, _)| depth == 0)?;
    let mut brackets = OpenBrackets::default();
    let elements = tokens[1..end]
        .split(|token| {
            brackets.read(token);
            token.is(",") && brackets.round + brackets.inner + brackets.angles == 0
        })
        // Some databases allow a comma after the last column.
        .filter(|element| !element.is_empty())
        .collect();
    (brackets.inner == 0).then_some(elements)
}

/// The number of brackets that are open inside a list.
#[derive(Default)]
struct OpenBrackets {
    round: usize,
    /// The `[` of an array and the `{` of an object.
    inner: usize,
    /// Those of a type with commas, such as `STRUCT<a INT64, b STRING>`. Elsewhere, `<` compares.
    angles: usize,
    /// Whether the last token was the name of such a type.
    after_type: bool,
}

impl OpenBrackets {
    /// Reads `token`, the next one in the list.
    fn read(&mut self, token: &SqlToken) {
        match token.text {
            "(" => self.round += 1,
            ")" => self.round = self.round.saturating_sub(1),
            "[" | "{" => self.inner += 1,
            "]" | "}" => self.inner = self.inner.saturating_sub(1),
            "<" if self.round == 0 && (self.angles > 0 || self.after_type) => self.angles += 1,
            ">" => self.angles = self.angles.saturating_sub(1),
            _ => {}
        }
        self.after_type = token.is_any(&["MAP", "ROW", "STRUCT", "UNIONTYPE"]);
    }
}

/// Whether `element`, an element in the list of a table or a type, is a constraint or an index, and
/// not a column. `names` has the first name of each element in the list.
///
/// # Panics
/// Panics if `element` is empty.
fn is_constraint(element: &[SqlToken], names: &[&str]) -> bool {
    let (first, rest) = element.split_first().expect("an element has a token");
    // No type starts with one of these, so the element can't be a column.
    let has_no_type = rest
        .first()
        .is_some_and(|next| next.is_any(&["(", "FOR", "INDEX", "KEY", "NULLS", "USING"]));
    first.is_any(&["CONSTRAINT", "LIKE", "NOT"])
        || (first.is_any(&["CHECK", "EXCLUDE", "FOREIGN", "PERIOD", "PRIMARY"]) && has_no_type)
        // Some databases allow these as the name of a column.
        || (first.is_any(&["FULLTEXT", "INDEX", "KEY", "PROJECTION", "SPATIAL", "UNIQUE"])
            && (has_no_type || is_index(rest, names)))
}

/// Whether `tokens`, which come after a word such as `KEY`, are the name of an index and its
/// definition, such as `by_name (name)`, and not the type of a column, such as `varchar(255)`.
/// `names` has the names of the columns.
fn is_index(tokens: &[SqlToken], names: &[&str]) -> bool {
    // A string, as in `enum('a')`, is not a column.
    let is_column = |token: &SqlToken| {
        token.string().is_none()
            && token
                .name()
                .is_some_and(|name| names.iter().any(|other| name.eq_ignore_ascii_case(other)))
    };
    match tokens {
        [_, open, inside @ ..] if open.is("(") => inside
            .iter()
            .take_while(|token| !token.is(")"))
            .any(|token| token.is("SELECT") || is_column(token)),
        [_, kind, ..] if kind.is_any(&["CLUSTERED", "HASH", "NONCLUSTERED", "USING"]) => true,
        // ClickHouse's `INDEX by_name name TYPE minmax GRANULARITY 1`.
        _ => tokens.iter().any(|token| token.is("GRANULARITY")),
    }
}

#[cfg(test)]
mod tests {
    use crate::languages::code_symbols::test_utils::{symbol, symbols, values_as_written};
    use crate::languages::sql::symbols_tests::{paths, sql};

    #[test]
    fn constraint_or_index_in_a_table_parse_symbols_returns_only_the_columns() -> anyhow::Result<()>
    {
        for constraint in [
            "CONSTRAINT positive CHECK (a > 0)",
            "PRIMARY KEY (a)",
            "FOREIGN KEY (a) REFERENCES b (c)",
            "UNIQUE (a)",
            "UNIQUE KEY by_a (a)",
            "UNIQUE by_a (a)",
            "UNIQUE CLUSTERED (a)",
            "UNIQUE NULLS NOT DISTINCT (a)",
            "NOT NULL a",
            "CHECK (a > 0)",
            "EXCLUDE (a WITH =)",
            "EXCLUDE USING gist (a WITH &&)",
            "LIKE b INCLUDING ALL",
            "PERIOD FOR SYSTEM_TIME (a, b)",
            "KEY (a)",
            "KEY by_a (a)",
            "KEY by_a (A)",
            "KEY `by_a` (`a`(10))",
            "KEY by_lower ((lower(a)))",
            "KEY by_a USING BTREE (a)",
            "INDEX USING BTREE (a)",
            "INDEX [by_a] NONCLUSTERED ([a])",
            "INDEX by_a CLUSTERED COLUMNSTORE",
            "INDEX by_a HASH (a)",
            "INDEX by_a a TYPE minmax GRANULARITY 1",
            "FULLTEXT KEY by_a (a)",
            "SPATIAL INDEX by_a (a)",
            "PROJECTION by_a (SELECT a ORDER BY a)",
            "PROJECTION by_z (SELECT count(), z GROUP BY z)",
        ] {
            let source = format!("CREATE TABLE t (a int, {constraint}, z int);");

            assert_eq!(paths(&source)?, ["/t", "/t/a", "/t/z"], "{constraint}");
        }
        Ok(())
    }

    #[test]
    fn column_with_a_keyword_as_its_name_or_type_parse_symbols_returns_it() -> anyhow::Result<()> {
        for (column, path) in [
            // SQLite allows a column without a type.
            ("key", "/t/key"),
            ("key PRIMARY KEY", "/t/key"),
            ("key text", "/t/key"),
            ("key varchar(255) NOT NULL", "/t/key"),
            ("key enum('key', 'b')", "/t/key"),
            ("key varchar(max)", "/t/key"),
            ("key varchar(255) CHECK (key > 'a')", "/t/key"),
            ("key Map(String, String)", "/t/key"),
            ("key LowCardinality(String)", "/t/key"),
            ("key text CHECK (type = 'a')", "/t/key"),
            ("index int CHECK (index > 0)", "/t/index"),
            ("index text CHECK (type = 'a')", "/t/index"),
            ("fulltext tsvector", "/t/fulltext"),
            ("projection numeric(10, 2)", "/t/projection"),
            ("period int", "/t/period"),
            ("exclude boolean", "/t/exclude"),
            ("unique boolean", "/t/unique"),
            ("primary boolean", "/t/primary"),
            ("check boolean", "/t/check"),
            ("a procedure NOT NULL", "/t/a"),
            (r#""unique" int"#, "/t/unique"),
            ("`constraint` int", "/t/constraint"),
        ] {
            let source = format!("CREATE TABLE t ({column});");

            assert_eq!(paths(&source)?, ["/t", path], "{column}");
        }
        Ok(())
    }

    #[test]
    fn comma_inside_a_column_parse_symbols_does_not_start_another_column() -> anyhow::Result<()> {
        for column in [
            "a numeric(10, 2)",
            "a int[] DEFAULT ARRAY[1, 2]",
            "a text[] DEFAULT ARRAY['x]', 'y, b int']",
            "a text[] DEFAULT ['x]', 'y, b int']",
            r#"a ARRAY<STRING> DEFAULT [ "x]", "y, b int" ]"#,
            "a int[][] DEFAULT ARRAY[ARRAY[1, 2], ARRAY[3, 4]]",
            "a text[] DEFAULT ARRAY[COALESCE(c, 'x]'), 'y, b int']",
            "a int[] DEFAULT [1, [2]] CHECK (a <> b[1])",
            "a int[][] DEFAULT ARRAY[[1, 2], [3, 4]]",
            "a Array(Array(Int8)) DEFAULT [[1, 2], [3, 4]]",
            "a text DEFAULT 'x, b int'",
            // Each `""""` is the string `"`.
            r#"a text DEFAULT concat("""", 'b', """")"#,
            r"a text DEFAULT 'C:\'",
            r"a text DEFAULT E'\', b int, \xE9'",
            "a int /* x, b int */ NOT NULL",
            "a int /* db/*.sql, b int */ NOT NULL",
            "a int -- x, b int
            NOT NULL",
            // These lines are not Oracle's `/` and SQL Server's `GO`.
            "a int GENERATED ALWAYS AS (b
  /
  2)",
            "a int GENERATED ALWAYS AS (
  go /* x */ + 1)",
            // Snowflake's.
            "a int // x, b int
            NOT NULL",
            "a int DEFAULT {'x': 1, 'y': 2}",
            // Only a `)` closes the list.
            "a int }",
            "a int ]",
            "a int CHECK (a < 5)",
            "a UInt8 DEFAULT 1 < 5",
            "a int CHECK (map < 5)",
            "a STRUCT<x INT64, b STRING>",
            "a STRUCT<x INT64> DEFAULT 1 < 5",
            "a STRUCT<x ARRAY<INT64>, b STRING>",
            "a MAP<STRING, INT64>",
            "a ROW<x INT, b STRING>",
            "a UNIONTYPE<INT, STRING>",
            "a ARRAY<STRUCT<x INT64, b MAP<STRING, INT64>>> NOT NULL",
        ] {
            let table = format!("CREATE TABLE t ({column}, z int)");
            let source = format!("{table};\nCREATE TABLE after (b int[])");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", &table, None),
                    symbol("/t/a", column, None),
                    symbol("/t/z", "z int", None),
                    symbol("/after", "CREATE TABLE after (b int[])", None),
                    symbol("/after/b", "b int[]", None),
                ],
                "{column}"
            );
        }
        Ok(())
    }

    #[test]
    fn comma_after_the_last_column_parse_symbols_returns_the_columns() -> anyhow::Result<()> {
        assert_eq!(
            paths("CREATE TABLE t (a int, b int,);")?,
            ["/t", "/t/a", "/t/b"]
        );
        Ok(())
    }

    #[test]
    fn table_without_a_column_list_parse_symbols_returns_only_the_table() -> anyhow::Result<()> {
        for source in [
            "CREATE TABLE t AS SELECT a, b FROM c",
            "CREATE TABLE t AS SELECT a.b, a.end, a.c FROM a",
            "CREATE TABLE t AS SELECT
  CASE WHEN a THEN b
  END
FROM c",
            "CREATE TABLE t AS SELECT a
  / 2
FROM c",
            "CREATE TABLE t AS (SELECT a, b FROM c)",
            "CREATE TABLE t (SELECT a, b FROM c)",
            "CREATE TABLE t (WITH c AS (SELECT 1) SELECT a, b FROM c)",
            "CREATE TABLE t ()",
            "CREATE TABLE t (LIKE b)",
            "CREATE TABLE t PARTITION OF b (a DEFAULT 1) FOR VALUES IN (1)",
            "CREATE TABLE t ON CLUSTER main AS b ENGINE = Distributed(main, c, d)",
            "CREATE VIRTUAL TABLE t USING fts5(a, b)",
        ] {
            assert_eq!(
                symbols(&sql(source)?, source),
                [symbol("/t", source, None)],
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn enum_label_parse_symbols_returns_its_string_as_its_value() -> anyhow::Result<()> {
        let source = "CREATE TYPE IF NOT EXISTS t AS ENUM (
  'on', -- the default
  'a/b', '3D', 'two words'
);";

        assert_eq!(
            values_as_written(&sql(source)?, source),
            [
                ("/t", None),
                ("/t/on", Some("'on'")),
                ("/t/a~1b", Some("'a/b'")),
                ("/t/3D", Some("'3D'")),
                ("/t/two words", Some("'two words'")),
            ]
            .map(|(path, value)| (path.to_string(), value))
        );
        Ok(())
    }

    #[test]
    fn type_with_fields_parse_symbols_returns_only_it_and_its_fields() -> anyhow::Result<()> {
        for source in [
            "CREATE TYPE t AS (a int, b numeric(10, 2))",
            "CREATE TYPE IF NOT EXISTS t AS (a int, b text)",
            "CREATE TYPE [dbo].[t] AS TABLE ([a] int, [b] int, PRIMARY KEY ([a]), INDEX by_a (a))",
            "CREATE OR REPLACE TYPE t AS OBJECT (a int, b int)",
        ] {
            assert_eq!(paths(source)?, ["/t", "/t/a", "/t/b"], "{source}");
        }
        Ok(())
    }

    #[test]
    fn type_without_fields_parse_symbols_returns_only_the_type() -> anyhow::Result<()> {
        for source in [
            "CREATE TYPE t",
            "CREATE TYPE t AS ()",
            "CREATE TYPE t AS ENUM ()",
            "CREATE TYPE t AS ENUM (SELECT a FROM b)",
            "CREATE TYPE t AS RANGE (subtype = float8)",
            "CREATE TYPE t (INPUT = a, OUTPUT = b)",
            "CREATE TYPE t FROM varchar(20) NOT NULL",
            "CREATE TYPE t AS TABLE OF varchar(20)",
            "CREATE TYPE t AS VARRAY(5) OF b",
            "CREATE DOMAIN t integer",
            "CREATE DOMAIN app.t AS text CHECK (VALUE IN ('a', 'b'))",
        ] {
            assert_eq!(
                symbols(&sql(source)?, source),
                [symbol("/t", source, None)],
                "{source}"
            );
        }
        Ok(())
    }
}
