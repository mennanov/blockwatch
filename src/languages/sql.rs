//! Finds the comments in SQL files with tree-sitter, and the symbols with the tokenizer of sqlparser.
//! `tree-sitter-sequel` 0.3 has a syntax error in many valid files, such as one with SQLite's
//! `AUTOINCREMENT` or SQL Server's `[name]`. Each database has its own syntax, but names, quotes
//! and brackets are nearly the same in all of them, and that is enough to find a table.

use crate::languages::code_symbols::syntax_error_reason;
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, TreeSitterCommentsParser,
    blank_line_marker, c_style_multiline_comment_processor, comment_visitor, node_text,
};
use crate::position::LineIndex;
use crate::symbols::{NodeId, Symbol, Symbols, SymbolsBuilder, SymbolsParser};
use anyhow::anyhow;
use dialect::FileDialect;
use sqlparser::tokenizer::{Location, Token, Tokenizer, Word};
use std::collections::HashMap;
use std::ops::Range;
use std::str::Chars;

/// Returns a [`LanguageParser`] for SQL, with its symbols.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(SqlSymbolsParser)
}

fn comments_parser() -> impl CommentsParser {
    let sql_language = tree_sitter_sequel::LANGUAGE.into();
    TreeSitterCommentsParser::new(
        &sql_language,
        comment_visitor(|node, source_code| match node.kind() {
            "comment" => blank_line_marker(node_text(node, source_code), &["--"]),
            "marginalia" => Some(c_style_multiline_comment_processor(node_text(
                node,
                source_code,
            ))),
            _ => None,
        }),
    )
}

/// A [`SymbolsParser`] for SQL. Each table that a `CREATE TABLE` statement defines is a symbol, and
/// so is each of its columns, such as `/users/email`. The schema is not part of the path.
///
/// Only the statements of the file itself count, and not those in a string, in the body of a
/// procedure or in a comment. A temporary table gives no symbol.
struct SqlSymbolsParser;

impl SymbolsParser for SqlSymbolsParser {
    /// # Errors
    /// Returns an error if a string, a quoted name or a comment in `source` never ends.
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        let tokens = tokens(source)?;
        let mut walk = Walk {
            source,
            lines: LineIndex::new(source),
            builder: SymbolsBuilder::new(),
            skipped: HashMap::new(),
        };
        let mut rest = tokens.as_slice();
        while let Some((first, after)) = rest.split_first() {
            if !(first.can_start_statement && first.is("CREATE")) {
                rest = after;
                continue;
            }
            let (statement, after) = rest.split_at(create_len(rest));
            walk.add_table(statement);
            rest = after;
        }
        walk.builder.set_skipped(walk.skipped);
        Ok(walk.builder.build())
    }
}

/// What a walk of an SQL file has found so far.
struct Walk<'s> {
    source: &'s str,
    lines: LineIndex<'s>,
    builder: SymbolsBuilder,
    /// Each name in the text that the walk can't read, with the reason to report for it.
    skipped: HashMap<String, String>,
}

impl Walk<'_> {
    /// Adds the table that `statement` creates, and its columns. Adds nothing for another
    /// statement, or for a temporary table.
    fn add_table(&mut self, statement: &[SqlToken]) {
        let Some(definition) = table_definition(statement) else {
            return;
        };
        let Some((name, elements)) = name_and_elements(self.source, definition) else {
            self.skip(statement);
            return;
        };
        // A `#` starts the name of a temporary table in SQL Server.
        if name.starts_with('#') {
            return;
        }
        let mut columns = Vec::new();
        let mut unreadable = Vec::new();
        for element in elements {
            if is_constraint(self.source, element) {
                continue;
            }
            match read_name(self.source, element) {
                Some((column, _)) => columns.push((column, element)),
                None => unreadable.push(element),
            }
        }
        let table = match unreadable.first() {
            Some(element) => {
                let reason = self.syntax_error(element, name);
                self.builder.add_unreadable(NodeId::ROOT, name, reason)
            }
            None => {
                self.builder
                    .add_symbol(NodeId::ROOT, name, Symbol::new(range(statement), None))
            }
        };
        for (column, element) in columns {
            self.builder
                .add_symbol(table, column, Symbol::new(range(element), None));
        }
        for element in unreadable {
            self.skip(element);
        }
    }

    /// Makes each name in `tokens`, a part of the file that the walk can't read, unreadable.
    fn skip(&mut self, tokens: &[SqlToken]) {
        for name in tokens.iter().filter_map(|token| token.name.as_deref()) {
            if !self.skipped.contains_key(name) {
                let reason = self.syntax_error(tokens, name);
                self.skipped.insert(name.to_string(), reason);
            }
        }
    }

    /// The reason to report for `name`, which is unreadable because of `tokens`.
    fn syntax_error(&self, tokens: &[SqlToken], name: &str) -> String {
        syntax_error_reason(self.lines.position(range(tokens).start), name)
    }
}

#[expect(unreachable_pub, reason = "the macro makes the struct public")]
mod dialect {
    use sqlparser::derive_dialect;
    use sqlparser::dialect::GenericDialect;

    derive_dialect!(
        FileDialect,
        GenericDialect,
        preserve_type_id = true,
        // Only MySQL runs the text of a `/*!50100 ... */` comment. The tokenizer also gives a wrong
        // position for each token in it.
        overrides = {
            supports_multiline_comment_hints = false,
        }
    );
}

/// A token of an SQL file.
struct SqlToken<'s> {
    /// The token as written, with its quotes.
    text: &'s str,
    /// The byte offset in the file where `text` starts.
    start: usize,
    /// The name that the token can be, without its quotes: that of a word, a quoted name or a
    /// string. `None` for any other token, such as a number or a bracket.
    name: Option<String>,
    /// Whether it is the first token of the file or of its line, or comes right after a `;`.
    can_start_statement: bool,
}

impl SqlToken<'_> {
    /// Whether this is `text`, a keyword or a punctuation mark, in any letter case. A name in quotes
    /// is never a keyword.
    fn is(&self, text: &str) -> bool {
        self.text.eq_ignore_ascii_case(text)
    }

    /// Whether this is one of `texts`, as [`Self::is`] compares them.
    fn is_any(&self, texts: &[&str]) -> bool {
        texts.iter().any(|text| self.is(text))
    }

    /// The byte offset in the file right after the token.
    fn end(&self) -> usize {
        self.start + self.text.len()
    }
}

/// The tokens of `source`, an SQL file, in order, without white space and comments.
///
/// # Errors
/// Returns an error if a string, a quoted name or a comment never ends.
fn tokens(source: &str) -> anyhow::Result<Vec<SqlToken<'_>>> {
    let dialect = FileDialect::new();
    let found = Tokenizer::new(&dialect, source)
        .tokenize_with_location()
        .map_err(|error| {
            anyhow!(
                "file has a syntax error at line {}, column {}: {}. \
                 MySQL's `\\'` in a string and its `#` comments are not supported",
                error.location.line,
                error.location.column,
                error.message.trim_end_matches('.')
            )
        })?;
    let mut offsets = Offsets {
        rest: source.chars(),
        location: Location::new(1, 1),
        offset: 0,
    };
    let mut tokens = Vec::new();
    // The line where the last token ends. `None` at the start of the file and after a `;`.
    let mut last_line = None;
    for token in found {
        let span = token.span;
        let start = offsets.advance_to(span.start);
        let end = offsets.advance_to(span.end);
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "a name in SQL is a word or a text in quotes"
        )]
        let name = match token.token {
            // Some editors start a file with a byte order mark.
            Token::Whitespace(_) | Token::Char('\u{feff}') => continue,
            // SQLite takes a string as a name. ClickHouse allows names such as `$session_id`, which
            // the tokenizer reads as the placeholder of a value.
            Token::Word(Word { value, .. })
            | Token::SingleQuotedString(value)
            | Token::Placeholder(value) => Some(value),
            _ => None,
        };
        #[expect(clippy::string_slice, reason = "both offsets are between characters")]
        let text = &source[start..end];
        tokens.push(SqlToken {
            text,
            start,
            name,
            can_start_statement: last_line.is_none_or(|line| line < span.start.line),
        });
        last_line = (text != ";").then_some(span.end.line);
    }
    Ok(tokens)
}

/// Turns the lines and columns that the tokenizer gives into byte offsets. It reads the file once
/// for all of them, as a data dump can have a line of several megabytes.
struct Offsets<'s> {
    /// The text from `offset` on.
    rest: Chars<'s>,
    location: Location,
    offset: usize,
}

impl Offsets<'_> {
    /// The byte offset of `location`. Calls must go forward in the file: for a location before
    /// that of the last call, this gives the offset of the last call again.
    fn advance_to(&mut self, location: Location) -> usize {
        while self.location < location
            && let Some(character) = self.rest.next()
        {
            self.offset += character.len_utf8();
            if character == '\n' {
                self.location.line += 1;
                self.location.column = 1;
            } else {
                self.location.column += 1;
            }
        }
        self.offset
    }
}

/// The byte range in the file from the first of `tokens` to the last.
///
/// # Panics
/// Panics if `tokens` is empty.
fn range(tokens: &[SqlToken]) -> Range<usize> {
    let first = tokens.first().expect("a part of a file has a token");
    let last = tokens.last().expect("a part of a file has a token");
    first.start..last.end()
}

/// The number of tokens in the `CREATE` statement that `tokens` starts with. It ends before:
/// - a `;`;
/// - a `GO` on its own line, which ends a batch in SQL Server;
/// - another `CREATE` at the start of a line, for a statement without a `;`;
/// - the `END` of a block around the statement.
///
/// The body of a procedure or a trigger, from `BEGIN` to `END`, is part of its statement.
fn create_len(tokens: &[SqlToken]) -> usize {
    // Elsewhere, `begin` is a name.
    let has_body = tokens
        .iter()
        .take_while(|token| !token.is_any(&["(", "AS"]))
        .any(|token| token.is_any(&["FUNCTION", "PROCEDURE", "PROC", "TRIGGER"]));
    let mut brackets = 0_usize;
    let mut blocks = 0_usize;
    for (index, token) in tokens.iter().enumerate().skip(1) {
        let next_in_line = tokens
            .get(index + 1)
            .filter(|next| !next.can_start_statement);
        let next_is = |texts| next_in_line.is_some_and(|next| next.is_any(texts));
        // `GO 5` runs the batch 5 times.
        let is_batch_end = token.is("GO")
            && token.can_start_statement
            && next_in_line.is_none_or(|next| next.text.starts_with(|c: char| c.is_ascii_digit()));
        if is_batch_end || (token.is(";") && blocks == 0) {
            return index;
        }
        if token.is("(") {
            brackets += 1;
        } else if token.is(")") {
            brackets = brackets.saturating_sub(1);
        }
        if brackets > 0 {
            continue;
        }
        let starts_another = token.is("CREATE") && token.can_start_statement;
        if blocks == 0 && (starts_another || token.is("END")) {
            return index;
        }
        if token.is("END") {
            // `END IF` closes an `IF`, which doesn't count as a block.
            if !next_is(&["IF", "LOOP", "REPEAT", "WHILE"]) {
                blocks -= 1;
            }
        } else if (token.is("CASE") && !tokens[index - 1].is("END"))
            || (has_body && token.is("BEGIN") && !next_is(&["TRAN", "TRANSACTION"]))
        {
            blocks += 1;
        }
    }
    tokens.len()
}

/// The tokens of `statement` from the name of the table on, if `statement` is a `CREATE TABLE`.
/// `None` for another statement, and for one that creates a temporary table.
fn table_definition<'a, 's>(statement: &'a [SqlToken<'s>]) -> Option<&'a [SqlToken<'s>]> {
    // Another word before `TABLE` can make it a statement such as `CREATE TYPE ... AS TABLE`.
    let mut rest = statement.get(1..)?;
    while let [first, after @ ..] = rest
        && first.is_any(&[
            "OR",
            "REPLACE",
            "EXTERNAL",
            "FOREIGN",
            "TRANSIENT",
            "UNLOGGED",
            "VIRTUAL",
        ])
    {
        rest = after;
    }
    match rest {
        // In `CREATE TABLE if (...)`, `if` is the name.
        [table, if_, not, _exists, after @ ..]
            if table.is("TABLE") && if_.is("IF") && not.is("NOT") =>
        {
            Some(after)
        }
        [table, after @ ..] if table.is("TABLE") => Some(after),
        _ => None,
    }
}

/// The name of a table, and the elements in the list after it: its columns, constraints and
/// indexes. There are none for a table without such a list, such as `CREATE TABLE t AS SELECT 1`.
/// `definition` starts at the name.
///
/// Returns `None` if the name can't be read, or if the list never closes.
fn name_and_elements<'a, 's>(
    source: &'s str,
    definition: &'a [SqlToken<'s>],
) -> Option<(&'a str, Vec<&'a [SqlToken<'s>]>)> {
    let (mut name, mut rest) = read_name(source, definition)?;
    while let [dot, after @ ..] = rest
        && dot.is(".")
    {
        (name, rest) = read_name(source, after)?;
    }
    // ClickHouse's `CREATE TABLE t ON CLUSTER main (...)`.
    if let [on, cluster, after @ ..] = rest
        && on.is("ON")
        && cluster.is("CLUSTER")
    {
        (_, rest) = read_name(source, after)?;
    }
    let elements = match rest {
        [open, first, ..] if open.is("(") && !first.is_any(&["SELECT", "WITH"]) => elements(rest)?,
        _ => Vec::new(),
    };
    Some((name, elements))
}

/// The name that `tokens` start with, without its quotes, and the tokens after it.
///
/// Returns `None` if they don't start with a whole name, such as in the template `users_{env}`.
fn read_name<'a, 's: 'a>(
    source: &'s str,
    tokens: &'a [SqlToken<'s>],
) -> Option<(&'a str, &'a [SqlToken<'s>])> {
    let (name, end, rest) = match tokens {
        // SQL Server's `[First Name]`.
        [open, inside @ ..] if open.is("[") => {
            let length = inside.iter().position(|token| token.is("]"))?;
            let (_, rest) = inside.split_at(length);
            let (close, rest) = rest.split_first()?;
            (source.get(open.end()..close.start)?, close.end(), rest)
        }
        [first, rest @ ..] => (first.name.as_deref()?, first.end(), rest),
        [] => return None,
    };
    let is_cut = rest
        .first()
        .is_some_and(|next| next.start == end && !next.is_any(&["(", "."]));
    (!is_cut).then_some((name, rest))
}

/// The elements of the list in brackets that `tokens` starts with, split at its commas. A comma
/// inside inner brackets, such as in `numeric(10, 2)`, doesn't split.
///
/// Returns `None` if the list never closes.
fn elements<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<Vec<&'a [SqlToken<'s>]>> {
    let mut elements = Vec::new();
    let mut start = 1;
    let mut brackets = 0_usize;
    // Those of a type, such as `STRUCT<a INT64, b STRING>`. Elsewhere, `<` compares.
    let mut angles = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        match token.text {
            "(" | "[" | "{" => brackets += 1,
            ")" | "]" | "}" => brackets -= 1,
            "<" if tokens[index - 1].is_any(&["ARRAY", "MAP", "STRUCT"]) => angles += 1,
            ">" | ">>" => angles = angles.saturating_sub(token.text.len()),
            _ => {}
        }
        let is_closed = brackets == 0;
        if is_closed || (token.is(",") && brackets == 1 && angles == 0) {
            elements.push(&tokens[start..index]);
            start = index + 1;
        }
        if is_closed {
            // Some databases allow a comma after the last column.
            elements.retain(|element| !element.is_empty());
            return Some(elements);
        }
    }
    None
}

/// Whether `element`, an element in the list of a table, is a constraint or an index and not a
/// column.
///
/// # Panics
/// Panics if `element` is empty.
fn is_constraint(source: &str, element: &[SqlToken]) -> bool {
    let (first, rest) = element.split_first().expect("an element has a token");
    let next_is = |texts| rest.first().is_some_and(|next| next.is_any(texts));
    first.is_any(&["CONSTRAINT", "LIKE", "UNIQUE"])
        || (first.is_any(&["PRIMARY", "FOREIGN"]) && next_is(&["KEY"]))
        || (first.is("CHECK") && next_is(&["("]))
        || (first.is("EXCLUDE") && next_is(&["(", "USING"]))
        || (first.is("PERIOD") && next_is(&["FOR"]))
        // Some databases allow these as the name of a column.
        || (first.is_any(&["FULLTEXT", "INDEX", "KEY", "PROJECTION", "SPATIAL"])
            && is_index(source, rest))
}

/// Whether `tokens`, which come after a word such as `KEY`, define an index, such as
/// `by_name (name)`, and not the type of a column, such as `varchar(255)`.
fn is_index(source: &str, tokens: &[SqlToken]) -> bool {
    let after_name = read_name(source, tokens).map_or(&[][..], |(_, rest)| rest);
    let has_columns = [tokens, after_name].into_iter().any(|tokens| match tokens {
        // The brackets of a type hold numbers, or the strings of an `enum`.
        [open, first, ..] if open.is("(") => !first
            .text
            .starts_with(|c: char| c == '\'' || c.is_ascii_digit()),
        [first, ..] => first.is_any(&["CLUSTERED", "INDEX", "KEY", "NONCLUSTERED", "USING"]),
        [] => false,
    });
    // ClickHouse's `INDEX by_name name TYPE minmax`.
    has_columns || tokens.iter().any(|token| token.is("TYPE"))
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

    /// The symbols of `source`, an SQL file.
    fn sql(source: &str) -> anyhow::Result<Symbols> {
        SqlSymbolsParser.parse(source)
    }

    /// The path of each symbol of `source`, an SQL file.
    fn paths(source: &str) -> anyhow::Result<Vec<String>> {
        Ok(sql(source)?
            .entries()
            .into_iter()
            .map(|(path, _)| path.to_string())
            .collect())
    }

    #[test]
    fn schema_file_parse_symbols_returns_each_table_and_column_in_order() -> anyhow::Result<()> {
        let source = r#"-- Keep in sync with user.ts.
CREATE TABLE IF NOT EXISTS public.users (
  id BIGINT PRIMARY KEY, -- never reused
  "Email" TEXT NOT NULL DEFAULT 'x',
  status TEXT CHECK (status IN ('on', 'off')),
  CONSTRAINT users_email_key UNIQUE ("Email")
);

CREATE INDEX users_status ON users (status);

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
                symbol("/logs", "create table logs (message text)", None),
                symbol("/logs/message", "message text", None),
            ]
        );
        // </block>
        Ok(())
    }

    #[test]
    fn name_in_quotes_or_with_a_schema_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        // Each database has its own quotes: "" in the standard, `` in MySQL, [] in SQL Server.
        // SQLite also takes ''. ClickHouse allows a `$` at the start of a name.
        let source = r#"
CREATE TABLE public."Order Items" ("Unit ""Price""" int, "a/b" int);
CREATE TABLE `shop`.`posts` (`key` int);
CREATE TABLE [db].[dbo].[Users] ([First Name] int);
CREATE TABLE 'units' ('uuid' text, $group_0 String);
"#;

        assert_eq!(
            paths(source)?,
            [
                "/Order Items",
                "/Order Items/Unit %22Price%22",
                "/Order Items/a~1b",
                "/posts",
                "/posts/key",
                "/Users",
                "/Users/First Name",
                "/units",
                "/units/uuid",
                "/units/$group_0",
            ]
        );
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
    fn table_name_in_two_schemas_resolve_returns_ambiguous() -> anyhow::Result<()> {
        let source = "CREATE TABLE app.users (id int);
CREATE TABLE audit.users (id int);";

        assert_eq!(
            unresolved(&sql(source)?, source, "/users")?,
            "ambiguous symbol, defined at 1:1, 2:1"
        );
        Ok(())
    }

    #[test]
    fn constraint_or_index_in_a_table_parse_symbols_returns_only_the_columns() -> anyhow::Result<()>
    {
        for constraint in [
            "CONSTRAINT positive CHECK (a > 0)",
            "PRIMARY KEY (a)",
            "FOREIGN KEY (a) REFERENCES b (c)",
            "UNIQUE (a)",
            "UNIQUE KEY by_a (a)",
            "CHECK (a > 0)",
            "EXCLUDE (a WITH =)",
            "EXCLUDE USING gist (a WITH &&)",
            "LIKE b INCLUDING ALL",
            "PERIOD FOR SYSTEM_TIME (a, b)",
            "KEY (a)",
            "KEY by_a (a)",
            "KEY `by_a` (`a`(10))",
            "KEY by_lower ((lower(a)))",
            "KEY by_a USING BTREE (a)",
            "INDEX USING HASH (a)",
            "INDEX [by_a] NONCLUSTERED ([a])",
            "INDEX by_a CLUSTERED COLUMNSTORE",
            "INDEX by_a a TYPE minmax GRANULARITY 1",
            "FULLTEXT KEY by_a (a)",
            "SPATIAL INDEX by_a (a)",
            "PROJECTION by_a (SELECT a ORDER BY a)",
        ] {
            let source = format!("CREATE TABLE t (a int, {constraint}, z int);");

            assert_eq!(paths(&source)?, ["/t", "/t/a", "/t/z"], "{constraint}");
        }
        Ok(())
    }

    #[test]
    fn column_with_the_name_of_an_index_keyword_parse_symbols_returns_it() -> anyhow::Result<()> {
        for (column, path) in [
            // SQLite allows a column without a type.
            ("key", "/t/key"),
            ("key text", "/t/key"),
            ("key varchar(255) NOT NULL", "/t/key"),
            ("key enum('a', 'b')", "/t/key"),
            ("index int CHECK (index > 0)", "/t/index"),
            ("fulltext tsvector", "/t/fulltext"),
            ("projection numeric(10, 2)", "/t/projection"),
            ("period int", "/t/period"),
            ("exclude boolean", "/t/exclude"),
            ("primary boolean", "/t/primary"),
            ("check boolean", "/t/check"),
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
            "a text DEFAULT 'x, b int'",
            "a int /* x, b int */ NOT NULL",
            "a int DEFAULT {'x': 1, 'y': 2}",
            "a int CHECK (a < 5)",
            "a STRUCT<x INT64, b STRING>",
            "a ARRAY<STRUCT<x INT64, b MAP<STRING, INT64>>> NOT NULL",
        ] {
            let source = format!("CREATE TABLE t ({column}, z int)");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", &source, None),
                    symbol("/t/a", column, None),
                    symbol("/t/z", "z int", None),
                ]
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
    fn words_around_the_name_of_a_table_parse_symbols_returns_it_with_its_columns()
    -> anyhow::Result<()> {
        for source in [
            "CREATE OR REPLACE TABLE t (a int)",
            "CREATE UNLOGGED TABLE t (a int)",
            "CREATE FOREIGN TABLE t (a int) SERVER s",
            "CREATE EXTERNAL TABLE t (a int) LOCATION 's3://bucket'",
            "CREATE TRANSIENT TABLE t (a int)",
            "CREATE TABLE t ON CLUSTER main (a int)",
            "CREATE TABLE t ON CLUSTER '{cluster}' (a int)",
        ] {
            assert_eq!(
                symbols(&sql(source)?, source),
                [symbol("/t", source, None), symbol("/t/a", "a int", None)],
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn table_called_if_parse_symbols_returns_it_with_its_columns() -> anyhow::Result<()> {
        assert_eq!(paths("CREATE TABLE if (a int);")?, ["/if", "/if/a"]);
        Ok(())
    }

    #[test]
    fn temporary_table_parse_symbols_returns_nothing() -> anyhow::Result<()> {
        for source in [
            "CREATE TEMP TABLE t (a int);",
            "CREATE TEMPORARY TABLE IF NOT EXISTS t (a int);",
            "CREATE GLOBAL TEMPORARY TABLE t (a int);",
            "CREATE TABLE #t (a int);",
            "CREATE TABLE [#t] (a int);",
        ] {
            assert_eq!(paths(source)?, [""; 0], "{source}");
        }
        Ok(())
    }

    #[test]
    fn statement_other_than_create_table_parse_symbols_returns_nothing() -> anyhow::Result<()> {
        for source in [
            "ALTER TABLE t ADD COLUMN a int;",
            "DROP TABLE t;",
            "SHOW CREATE TABLE t;",
            "CREATE TYPE t AS TABLE (a int);",
            "CREATE PUBLICATION p FOR TABLE t;",
            "GRANT CREATE ON SCHEMA t TO a;",
        ] {
            assert_eq!(paths(source)?, [""; 0], "{source}");
        }
        Ok(())
    }

    #[test]
    fn table_in_a_body_or_a_string_parse_symbols_returns_only_the_table_after_it()
    -> anyhow::Result<()> {
        for before in [
            "DO $$ BEGIN
  CREATE TABLE t (a int);
END $$;",
            "CREATE FUNCTION f() RETURNS void AS $body$
  CREATE TABLE t (a int);
$body$ LANGUAGE sql;",
            "CREATE FUNCTION f() RETURNS void AS '
  CREATE TABLE t (a int);
' LANGUAGE sql;",
            "/*
CREATE TABLE t (a int);
*/",
            // The rows that `pg_dump` writes after `COPY` are not SQL.
            r"COPY t (a) FROM stdin;
it's
\.
",
            "CREATE TRIGGER f AFTER INSERT ON b BEGIN
  SELECT 1;
  CREATE TABLE t (a int);
END;",
            "CREATE PROCEDURE f AS
BEGIN
  BEGIN TRANSACTION;
  CREATE TABLE t (a int);
  COMMIT;
END
CREATE INDEX b_a ON b (a);",
            "CREATE FUNCTION f() RETURNS int
BEGIN
  IF a THEN
    SELECT CASE WHEN b THEN 1 END;
  END IF;
  CASE a WHEN 1 THEN SELECT 1; END CASE;
  WHILE a DO SELECT 1; END WHILE;
  REPEAT SELECT 1; UNTIL a END REPEAT;
  c: LOOP LEAVE c; END LOOP;
  CREATE TABLE t (a int);
END;",
            "CREATE PROC f AS
BEGIN
  BEGIN TRAN;
  BEGIN TRY
    SELECT 1;
  END TRY
  IF a = 1
  BEGIN
    SELECT 1;
  END
  IF a = 2
    CREATE TABLE t (a int);
  COMMIT;
END;",
        ] {
            let source = format!("{before}\nCREATE TABLE after (z int);");

            assert_eq!(paths(&source)?, ["/after", "/after/z"], "{before}");
        }
        Ok(())
    }

    #[test]
    fn end_of_a_table_parse_symbols_ends_its_definition_there() -> anyhow::Result<()> {
        let table = "CREATE TABLE t (a int) WITH (x = ';')";
        for after in [
            "",
            "; ALTER TABLE t ADD b int;",
            " /* A comment. */;",
            // MySQL runs such a comment. Other databases don't.
            " /*!50100 PARTITION BY HASH (a) */;",
            "
GO
ALTER TABLE t ADD b int",
            "
go 5
ALTER TABLE t ADD b int",
            "
CREATE INDEX t_a ON t (a)",
            "
END
ALTER TABLE t ADD b int",
        ] {
            let source = format!("{table}{after}");

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [symbol("/t", table, None), symbol("/t/a", "a int", None)],
                "{after}"
            );
        }
        Ok(())
    }

    #[test]
    fn characters_of_several_bytes_parse_symbols_returns_the_text_around_them() -> anyhow::Result<()>
    {
        // Some editors on Windows start a file with a byte order mark.
        let source =
            "\u{feff}CREATE TABLE caf\u{e9} (na\u{ef}ve text DEFAULT '\u{1f600}', b int);\r\n";

        assert_eq!(
            symbols(&sql(source)?, source),
            vec![
                symbol("/caf\u{e9}", text_of(source, "CREATE", ")")?, None),
                symbol(
                    "/caf\u{e9}/na\u{ef}ve",
                    "na\u{ef}ve text DEFAULT '\u{1f600}'",
                    None
                ),
                symbol("/caf\u{e9}/b", "b int", None),
            ]
        );
        Ok(())
    }

    #[test]
    fn unreadable_column_parse_symbols_stops_its_table_and_the_names_in_it() -> anyhow::Result<()> {
        let source = "CREATE TABLE t (
  a int,
  {% if extra %} b int
);
CREATE TABLE other (b int, c int);";
        let symbols = sql(source)?;

        assert_eq!(unresolved(&symbols, source, "/t")?, syntax_error(3, 3, "t"));
        assert_eq!(
            unresolved(&symbols, source, "/t/b")?,
            syntax_error(3, 3, "b")
        );
        assert_eq!(paths(source)?, ["/t/a", "/other", "/other/b", "/other/c"]);
        Ok(())
    }

    #[test]
    fn unreadable_statement_parse_symbols_stops_each_name_in_it() -> anyhow::Result<()> {
        for statement in [
            // The list of columns never closes, so the next table could be in it.
            "CREATE TABLE t (a int,
CREATE TABLE b (c int);",
            "CREATE TABLE {database}.t (a int, b int);",
            "CREATE TABLE ${t}.x (b int);",
            "CREATE TABLE x_{t} (b int);",
            "CREATE TABLE b ON CLUSTER {cluster} (t int);",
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
    fn quote_left_open_parse_symbols_returns_an_error_with_its_position() {
        for (source, line, column) in [
            ("CREATE TABLE t (a text DEFAULT 'x);", 1, 32),
            (
                r#"SELECT 1;
CREATE TABLE "t (a int);"#,
                2,
                14,
            ),
            // MySQL reads the `\'` as a quote in the string, and the `#` as the start of a
            // comment. Other databases don't.
            (r"SELECT 'it\'s';", 1, 14),
            ("SELECT 1; # it's", 1, 15),
        ] {
            let error = sql(source).unwrap_err().to_string();

            assert!(
                error.starts_with(&format!(
                    "file has a syntax error at line {line}, column {column}: "
                )),
                "{source}: {error}"
            );
        }
    }
}
