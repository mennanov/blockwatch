//! Finds the comments in SQL files with tree-sitter, and the symbols with its own tokenizer.
//! `tree-sitter-sequel` 0.3 has a syntax error in many valid files, such as one with SQLite's
//! `AUTOINCREMENT` or SQL Server's `[name]`. Each database has its own syntax, but names, quotes
//! and brackets are nearly the same in all of them, and that is enough to find a table.

use crate::languages::code_symbols::syntax_error_reason;
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, c_style_comments_parser,
};
use crate::position::LineIndex;
use crate::symbols::{NodeId, Symbol, Symbols, SymbolsBuilder, SymbolsParser};
use anyhow::bail;
use std::collections::HashMap;
use std::ops::Range;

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

/// A [`SymbolsParser`] for SQL. Each table that a `CREATE TABLE` statement defines is a symbol, and
/// so is each of its columns, such as `/users/email`. The schema is not part of the path.
///
/// Only the statements of the file itself count, and not those in a string, in the body of a
/// procedure or in a comment. A temporary table gives no symbol.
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
        let mut rest = tokens.as_slice();
        while let Some((first, after)) = rest.split_first() {
            if !(first.can_start_statement && first.is("CREATE")) {
                rest = after;
                continue;
            }
            let Some(length) = create_len(rest) else {
                walk.skip(rest);
                break;
            };
            let (statement, after) = rest.split_at(length);
            walk.add_table(statement);
            rest = after;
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
    /// Adds the table that `statement` creates, and its columns. Adds nothing for another
    /// statement, or for a temporary table.
    fn add_table(&mut self, statement: &[SqlToken]) {
        let Some(definition) = table_definition(statement) else {
            return;
        };
        let Some((name, mut elements)) = name_and_elements(definition) else {
            self.skip(statement);
            return;
        };
        let names: Vec<&str> = elements
            .iter()
            .filter_map(|element| element.first()?.name.as_deref())
            .collect();
        elements.retain(|element| !is_constraint(element, &names));
        let unreadable = elements.iter().find(|element| read_name(element).is_none());
        let table = match unreadable {
            Some(element) => {
                let position = self.lines.position(range(element).start);
                let reason = syntax_error_reason(position, name);
                self.builder.add_unreadable(NodeId::ROOT, name, reason)
            }
            None => {
                self.builder
                    .add_symbol(NodeId::ROOT, name, Symbol::new(range(statement), None))
            }
        };
        for element in elements {
            match read_name(element) {
                Some((column, _)) => {
                    self.builder
                        .add_symbol(table, column, Symbol::new(range(element), None));
                }
                None => self.skip(element),
            }
        }
    }

    /// Makes each name in `tokens`, a part of the file that the walk can't read, unreadable.
    fn skip(&mut self, tokens: &[SqlToken]) {
        let position = self.lines.position(range(tokens).start);
        for name in tokens.iter().filter_map(|token| token.name.as_deref()) {
            self.skipped
                .entry(name.to_string())
                .or_insert_with_key(|name| syntax_error_reason(position, name));
        }
    }
}

/// A token of an SQL file.
struct SqlToken<'s> {
    /// The token as written, with its quotes.
    text: &'s str,
    /// The byte offset in the file where `text` starts.
    start: usize,
    /// The name that the token can be, without its quotes: a word, a quoted name or a string, as
    /// SQLite takes a string as a name. `None` for any other token, such as a number or a bracket.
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
/// Returns an error if a quote or a comment never closes.
fn tokens(source: &str) -> anyhow::Result<Vec<SqlToken<'_>>> {
    let mut tokens = Vec::new();
    let mut can_start_statement = true;
    let mut start = 0;
    while start < source.len() {
        let (before, rest) = source.split_at(start);
        let Some((length, lexeme)) = lexeme(before, rest, can_start_statement) else {
            let position = LineIndex::new(source).position(start);
            bail!(
                "file has a syntax error at line {}, column {}: a quote or a comment starts here and never closes",
                position.line,
                position.character
            );
        };
        let (text, rest) = rest.split_at(length);
        let name = match lexeme {
            Lexeme::Blank => {
                can_start_statement |= text.contains('\n');
                start += length;
                continue;
            }
            Lexeme::Name(name) => Some(name),
            Lexeme::Other => None,
        };
        tokens.push(SqlToken {
            text,
            start,
            name,
            can_start_statement,
        });
        can_start_statement = text == ";";
        start += length + skipped_len(&tokens, rest);
    }
    Ok(tokens)
}

/// What a part of an SQL file is.
enum Lexeme {
    /// White space or a comment.
    Blank,
    /// A word, a quoted name or a string, without its quotes.
    Name(String),
    /// Any other token.
    Other,
}

/// The length of the white space, comment or token that `rest` starts with, and what it is. `before`
/// is the text before `rest`, and `can_start_statement` is whether a statement can start at `rest`.
///
/// Returns `None` if it is a quote or a comment that never closes.
///
/// # Panics
/// Panics if `rest` is empty.
fn lexeme(before: &str, rest: &str, can_start_statement: bool) -> Option<(usize, Lexeme)> {
    let first = rest.chars().next().expect("there is text left");
    // Some editors start a file with a byte order mark.
    let is_blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    Some(match first {
        _ if is_blank(first) => {
            let length = rest.len() - rest.trim_start_matches(is_blank).len();
            (length, Lexeme::Blank)
        }
        // Snowflake also has `//`. In MySQL, a `#` starts a comment anywhere. In other databases, it
        // can be an operator or the start of a name, but not at the start of a statement.
        _ if rest.starts_with("--")
            || rest.starts_with("//")
            || (first == '#' && can_start_statement) =>
        {
            (rest.find('\n').unwrap_or(rest.len()), Lexeme::Blank)
        }
        _ if rest.starts_with("/*") => (comment_len(rest)?, Lexeme::Blank),
        '\'' | '"' | '`' => {
            let (length, name) = quoted(before, rest, first)?;
            (length, Lexeme::Name(name))
        }
        // SQL Server's `[First Name]`. After a word, as in `int[3]`, it is an array. So are both in
        // `[[1, 2]]`, where the `]]` would count as a `]` in the name.
        '[' if !before.ends_with(|c| is_word(c) || c == '[')
            && !rest.starts_with("[[")
            && let Some((length, name)) = quoted(before, rest, ']') =>
        {
            (length, Lexeme::Name(name))
        }
        '$' if let Some(quote) = dollar_quote(rest) => {
            let (_, body) = rest.split_at(quote.len());
            let (_, after) = body.split_once(quote)?;
            (rest.len() - after.len(), Lexeme::Other)
        }
        _ if is_word(first) && first != '#' => {
            let length = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            let (word, _) = rest.split_at(length);
            if first.is_ascii_digit() {
                (length, Lexeme::Other)
            } else {
                (length, Lexeme::Name(word.to_string()))
            }
        }
        _ => (first.len_utf8(), Lexeme::Other),
    })
}

/// Whether `c` can be in a word. Oracle allows names such as `order#` and `v$session`.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

/// The length of the comment that `rest` starts with. `None` if it never closes.
fn comment_len(rest: &str) -> Option<usize> {
    let mut length = 2;
    let mut depth = 1_usize;
    let mut first_end = None;
    while depth > 0 {
        let (_, inside) = rest.split_at(length);
        // In Postgres and SQL Server, a comment can hold another. In other databases, the first `*/`
        // ends it, so an inner comment that never closes is not one.
        let Some(close) = inside.find("*/") else {
            return first_end;
        };
        let (text, _) = inside.split_at(close);
        if let Some(open) = text.find("/*") {
            depth += 1;
            length += open + 2;
        } else {
            depth -= 1;
            length += close + 2;
            first_end = first_end.or(Some(length));
        }
    }
    Some(length)
}

/// The length of the quoted text that `rest` starts with, and the text without its quotes. `close`
/// ends it, and two of them stand for one in the text. `before` is the text before `rest`.
///
/// Returns `None` if it never closes.
fn quoted(before: &str, rest: &str, close: char) -> Option<(usize, String)> {
    // Postgres reads each `\` in `E'...'` as an escape.
    let has_escapes = before.ends_with(['E', 'e']);
    let mut text = String::new();
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        // MySQL reads a `\'` as a quote in the text. Elsewhere, it ends the text, but then no letter
        // can follow it, as in `'it\'s'`.
        let is_escape = c == '\\'
            && (has_escapes
                || rest
                    .split_at(index + 1)
                    .1
                    .strip_prefix(close)
                    .is_some_and(|after| after.starts_with(char::is_alphanumeric)));
        if is_escape {
            text.extend(chars.next().map(|(_, escaped)| escaped));
        } else if c != close || chars.next_if(|(_, next)| *next == close).is_some() {
            text.push(c);
        } else {
            return Some((index + close.len_utf8(), text));
        }
    }
    None
}

/// The quote that `rest` starts with, if it is a `$$` or a `$tag$`, as in Postgres.
fn dollar_quote(rest: &str) -> Option<&str> {
    let (tag, _) = rest.strip_prefix('$')?.split_once('$')?;
    let is_tag = tag.chars().all(|c| c.is_alphanumeric() || c == '_');
    is_tag.then(|| rest.split_at(tag.len() + 2).0)
}

/// The length of the lines at the start of `rest` that hold no statement of the file, because of
/// the last of `tokens`, which come before them. They are:
/// - the rows after `COPY ... FROM stdin;`, up to the line `\.`, as `pg_dump` writes them;
/// - the procedures after a `DELIMITER $$`, up to the next `DELIMITER`. It tells the client of MySQL
///   that a `$$` ends them and a `;` doesn't.
///
/// # Panics
/// Panics if `tokens` is empty.
fn skipped_len(tokens: &[SqlToken], rest: &str) -> usize {
    let (last, before) = tokens.split_last().expect("a token comes before the rest");
    let lines = rest.split_inclusive('\n');
    if last.is("DELIMITER") && rest.lines().next().is_some_and(|line| line.trim() == "$$") {
        return lines
            .take_while(|line| !line.to_ascii_uppercase().starts_with("DELIMITER"))
            .map(str::len)
            .sum();
    }
    if last.is(";")
        && let Some([first, others @ ..]) = before.rsplit(|token| token.is(";")).next()
        && first.is("COPY")
        && others.iter().any(|token| token.is("STDIN"))
    {
        return lines
            .take_while(|line| line.trim_end() != r"\.")
            .map(str::len)
            .sum();
    }
    0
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
/// - a `GO` or a `/` on its own line, which SQL Server and Oracle read as an end;
/// - a line that starts another statement, or the `END` of a block around this one.
///
/// The body of a procedure or a trigger, from `BEGIN` to `END`, is part of its statement. Returns
/// `None` if the body never ends.
fn create_len(tokens: &[SqlToken]) -> Option<usize> {
    // Elsewhere, `begin` is a name. Without the `;` and the `GO`, each short statement would read the
    // rest of the file.
    let has_body = tokens
        .iter()
        .take_while(|token| !token.is_any(&["(", ";", "AS", "GO"]))
        .any(|token| token.is_any(&["FUNCTION", "PROCEDURE", "PROC", "TRIGGER"]));
    let mut brackets = 0_usize;
    let mut blocks = 0_usize;
    for (index, token) in tokens.iter().enumerate().skip(1) {
        let next_in_line = tokens
            .get(index + 1)
            .filter(|next| !next.can_start_statement);
        let next_is = |texts| next_in_line.is_some_and(|next| next.is_any(texts));
        // `GO 5` runs the batch 5 times.
        let is_batch_end = token.can_start_statement
            && token.is_any(&["/", "GO"])
            && next_in_line.is_none_or(|next| {
                token.is("GO") && next.text.starts_with(|c: char| c.is_ascii_digit())
            });
        let starts_another = brackets == 0
            && token.can_start_statement
            && token.is_any(&[
                "ALTER", "CREATE", "DELETE", "DROP", "END", "EXEC", "GRANT", "INSERT", "UPDATE",
            ]);
        if is_batch_end || (blocks == 0 && (token.is(";") || starts_another)) {
            return Some(index);
        }
        match token.text.to_ascii_uppercase().as_str() {
            "(" => brackets += 1,
            ")" => brackets = brackets.saturating_sub(1),
            _ if brackets > 0 => {}
            // `END IF` closes an `IF`, which doesn't count as a block.
            "END" if next_is(&["FOR", "IF", "LOOP", "REPEAT", "WHILE"]) => {}
            "END" => blocks = blocks.saturating_sub(1),
            "CASE" if !tokens[index - 1].is("END") => blocks += 1,
            "BEGIN" if has_body && !next_is(&["TRAN", "TRANSACTION"]) => blocks += 1,
            _ => {}
        }
    }
    (blocks == 0).then_some(tokens.len())
}

/// The tokens after `words`, if `tokens` start with them.
fn after_words<'a, 's>(tokens: &'a [SqlToken<'s>], words: &[&str]) -> Option<&'a [SqlToken<'s>]> {
    let (start, after) = tokens.split_at_checked(words.len())?;
    let is_start = start.iter().zip(words).all(|(token, word)| token.is(word));
    is_start.then_some(after)
}

/// The tokens of `statement` from the name of the table on, if `statement` is a `CREATE TABLE`.
/// `None` for another statement, and for one that creates a temporary table.
fn table_definition<'a, 's>(statement: &'a [SqlToken<'s>]) -> Option<&'a [SqlToken<'s>]> {
    let (_create, rest) = statement.split_first()?;
    let mut rest = after_words(rest, &["OR", "REPLACE"]).unwrap_or(rest);
    // Many databases have kinds of tables of their own, such as `CREATE UNLOGGED TABLE`.
    if let [kind, after @ ..] = rest
        && !kind.is_any(&["TABLE", "TEMP", "TEMPORARY"])
    {
        rest = after;
    }
    let rest = after_words(rest, &["TABLE"])?;
    // In `CREATE TABLE if (...)`, `if` is the name.
    let definition = after_words(rest, &["IF", "NOT", "EXISTS"]).unwrap_or(rest);
    // In SQL Server, a `#` starts the name of a temporary table.
    let is_temporary = definition
        .first()
        .is_some_and(|name| name.text.starts_with('#') || name.text.starts_with("[#"));
    (!is_temporary).then_some(definition)
}

/// The name of a table, and the elements in the list after it: its columns, constraints and
/// indexes. There are none for a table without such a list, such as `CREATE TABLE t AS SELECT 1`.
/// `definition` starts at the name.
///
/// Returns `None` if the name can't be read, or if the list never closes.
fn name_and_elements<'a, 's>(
    definition: &'a [SqlToken<'s>],
) -> Option<(&'a str, Vec<&'a [SqlToken<'s>]>)> {
    let (mut name, mut rest) = read_name(definition)?;
    while let Some(after) = after_words(rest, &["."]) {
        (name, rest) = read_name(after)?;
    }
    // BigQuery writes the project and the schema in the same quotes as the name.
    if let Some((_schema, table)) = name.rsplit_once('.') {
        name = table;
    }
    // ClickHouse's `CREATE TABLE t ON CLUSTER main (...)`.
    if let Some(after) = after_words(rest, &["ON", "CLUSTER"]) {
        (_, rest) = read_name(after)?;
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
fn read_name<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<(&'a str, &'a [SqlToken<'s>])> {
    let (first, rest) = tokens.split_first()?;
    let name = first.name.as_deref()?;
    // A type can touch a name in quotes, as in `"id"int`.
    let is_cut = rest.first().is_some_and(|next| {
        next.start == first.end() && next.name.is_none() && !next.is_any(&["(", "."])
    });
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
    // Those of a type with commas, such as `STRUCT<a INT64, b STRING>`. Elsewhere, `<` compares.
    let mut angles = 0_usize;
    for (index, token) in tokens.iter().enumerate() {
        match token.text {
            "(" | "[" | "{" => brackets += 1,
            ")" | "]" | "}" => brackets -= 1,
            "<" if brackets == 1
                && (angles > 0
                    || tokens[index - 1].is_any(&["MAP", "ROW", "STRUCT", "UNIONTYPE"])) =>
            {
                angles += 1;
            }
            ">" => angles = angles.saturating_sub(1),
            _ => {}
        }
        if brackets == 0 || (token.is(",") && brackets == 1 && angles == 0) {
            // Some databases allow a comma after the last column.
            if start < index {
                elements.push(&tokens[start..index]);
            }
            start = index + 1;
        }
        if brackets == 0 {
            return Some(elements);
        }
    }
    None
}

/// Whether `element`, an element in the list of a table, is a constraint or an index and not a
/// column. `names` has the first name of each element in the list.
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
        || (first.is_any(&[
            "FAMILY", "FULLTEXT", "INDEX", "INVERTED", "KEY", "PROJECTION", "SPATIAL", "UNIQUE",
        ]) && (has_no_type || is_index(rest, names)))
}

/// Whether `tokens`, which come after a word such as `KEY`, are the name of an index and its
/// definition, such as `by_name (name)`, and not the type of a column, such as `varchar(255)`.
/// `names` has the names of the columns.
fn is_index(tokens: &[SqlToken], names: &[&str]) -> bool {
    let is_column = |token: &SqlToken| {
        // A string, as in `enum('a')`, is not a column.
        !token.text.starts_with('\'')
            && token
                .name
                .as_deref()
                .is_some_and(|name| names.iter().any(|other| name.eq_ignore_ascii_case(other)))
    };
    match tokens {
        [_, open, first, ..] if open.is("(") && first.is("SELECT") => true,
        [_, open, inside @ ..]
            if open.is("(")
                && inside
                    .iter()
                    .take_while(|token| !token.is(")"))
                    .any(is_column) =>
        {
            true
        }
        [_, kind, open, ..] if kind.is_any(&["HASH", "UNIQUE"]) && open.is("(") => true,
        [_, kind, ..] if kind.is_any(&["CLUSTERED", "NONCLUSTERED", "USING"]) => true,
        // ClickHouse's `INDEX by_name name TYPE minmax`.
        _ => tokens.iter().any(|token| token.is("TYPE")),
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
        // SQLite also takes ''. ClickHouse allows a `$` at the start of a name, and Oracle a `#` in
        // it.
        let source = r#"
CREATE TABLE public."Order Items" ("Unit ""Price""" int, "a/b" int, order# int);
CREATE TABLE `shop`.`posts` (`key` int);
CREATE TABLE [db].[dbo]._Users ([First Name] int, [Order #] int, [User's [x]]] int);
CREATE TABLE 'units' ('uuid' text, $group_0 String);
"#;

        assert_eq!(
            paths(source)?,
            [
                "/Order Items",
                "/Order Items/Unit %22Price%22",
                "/Order Items/a~1b",
                "/Order Items/order%23",
                "/posts",
                "/posts/key",
                "/_Users",
                "/_Users/First Name",
                "/_Users/Order %23",
                "/_Users/User%27s [x]",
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
            "INDEX by_a UNIQUE (a)",
            "INDEX by_a HASH (a)",
            "INVERTED INDEX by_a (a)",
            "FAMILY by_a (a, z)",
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
    fn column_with_the_name_of_an_index_keyword_parse_symbols_returns_it() -> anyhow::Result<()> {
        for (column, path) in [
            // SQLite allows a column without a type.
            ("key", "/t/key"),
            ("key PRIMARY KEY", "/t/key"),
            ("key text", "/t/key"),
            ("key varchar(255) NOT NULL", "/t/key"),
            ("key enum('key', 'b')", "/t/key"),
            ("key varchar(max)", "/t/key"),
            ("key Map(String, String)", "/t/key"),
            ("key LowCardinality(String)", "/t/key"),
            ("index int CHECK (index > 0)", "/t/index"),
            ("fulltext tsvector", "/t/fulltext"),
            ("projection numeric(10, 2)", "/t/projection"),
            ("period int", "/t/period"),
            ("exclude boolean", "/t/exclude"),
            ("unique boolean", "/t/unique"),
            ("family text", "/t/family"),
            ("inverted boolean", "/t/inverted"),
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
            "a text[] DEFAULT ARRAY['x]', 'y, b int']",
            "a Array(Array(Int8)) DEFAULT [[1, 2], [3, 4]]",
            "a text DEFAULT 'x, b int'",
            r"a text DEFAULT 'C:\'",
            r"a text DEFAULT E'\', b int, \xE9'",
            "a int /* x, b int */ NOT NULL",
            // In Postgres, a comment can hold another. Elsewhere, the first `*/` ends it.
            "a int /* x /* y */, b int /* c */, d int */ NOT NULL",
            "a int /* db/*.sql, b int */ NOT NULL",
            "a int -- x, b int
            NOT NULL",
            // Snowflake's.
            "a int // x, b int
            NOT NULL",
            "a int DEFAULT {'x': 1, 'y': 2}",
            "a int CHECK (a < 5)",
            "a UInt8 DEFAULT 1 < 5",
            "a int CHECK (map < 5)",
            "a STRUCT<x INT64, b STRING>",
            "a STRUCT<x ARRAY<INT64>, b STRING>",
            "a MAP<STRING, INT64>",
            "a ROW<x INT, b STRING>",
            "a UNIONTYPE<INT, STRING>",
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
    fn type_right_after_a_quoted_name_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        let source = r#"CREATE TABLE t ("a"int, [b][int]);"#;

        assert_eq!(paths(source)?, ["/t", "/t/a", "/t/b"]);
        Ok(())
    }

    #[test]
    fn mysql_file_parse_symbols_reads_its_quotes_and_comments() -> anyhow::Result<()> {
        let source = r#"/* A dump.
*/ # It's from the server.
#
# The table's columns
#
CREATE TABLE t (
  a int COMMENT 'user\'s id',
  #b int,
  c int COMMENT 'a \'quoted\'s name'
);
INSERT INTO t VALUES (1, "it\"s"); # It's a comment.
CREATE TABLE after (z int);"#;

        assert_eq!(
            symbols(&sql(source)?, source),
            [
                symbol("/t", text_of(source, "CREATE TABLE t", "\n)")?, None),
                symbol("/t/a", r"a int COMMENT 'user\'s id'", None),
                symbol("/t/c", r"c int COMMENT 'a \'quoted\'s name'", None),
                symbol("/after", "CREATE TABLE after (z int)", None),
                symbol("/after/z", "z int", None),
            ]
        );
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
    fn words_around_the_name_of_a_table_parse_symbols_returns_it_with_its_columns()
    -> anyhow::Result<()> {
        for source in [
            "CREATE OR REPLACE TABLE t (a int)",
            "CREATE OR REPLACE TRANSIENT TABLE t (a int)",
            "CREATE UNLOGGED TABLE t (a int)",
            "CREATE CACHED TABLE t (a int)",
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
    fn quoted_table_name_with_a_hash_parse_symbols_returns_it() -> anyhow::Result<()> {
        // Joomla replaces the `#__` with the prefix of a site. Only SQL Server has temporary tables
        // that start with `#`, and it doesn't use these quotes.
        let source = "CREATE TABLE `#__users` (`id` int);";

        assert_eq!(paths(source)?, ["/%23__users", "/%23__users/id"]);
        Ok(())
    }

    #[test]
    fn temporary_table_parse_symbols_returns_nothing() -> anyhow::Result<()> {
        for source in [
            "CREATE TEMP TABLE t (a int);",
            "CREATE OR REPLACE TEMP TABLE t (a int);",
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
    fn statement_other_than_create_table_parse_symbols_returns_only_the_table_after_it()
    -> anyhow::Result<()> {
        for statement in [
            "ALTER TABLE t ADD COLUMN a int;",
            "DROP TABLE t;",
            "SHOW CREATE TABLE t;",
            "CREATE TYPE t AS TABLE (a int);",
            "CREATE PUBLICATION p FOR TABLE t;",
            "GRANT CREATE ON SCHEMA t TO a;",
            // Only in a procedure or a trigger, `begin` starts a body.
            "CREATE VIEW t AS SELECT function, begin FROM a;",
            "CREATE INDEX t ON a (trigger) WHERE begin > 1;",
        ] {
            let source = format!("{statement}\nCREATE TABLE after (z int);");

            assert_eq!(paths(&source)?, ["/after", "/after/z"], "{statement}");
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
            "CREATE FUNCTION f() RETURNS void AS $the_body$
  CREATE TABLE t (a int);
$the_body$ LANGUAGE sql;",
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
            "CREATE FUNCTION f(begin int) RETURNS int
BEGIN
  IF a THEN
    SELECT CASE WHEN b THEN 1 END;
  END IF;
  CASE a WHEN 1 THEN SELECT 1; END CASE;
  WHILE a DO SELECT 1; END WHILE;
  REPEAT SELECT 1; UNTIL a END REPEAT;
  c: LOOP LEAVE c; END LOOP;
  FOR d AS SELECT 1 DO SELECT d; END FOR;
  CREATE TABLE t (a int);
END;",
            // The client of MySQL reads `DELIMITER`, so that a `;` doesn't end the procedure.
            "DELIMITER $$
CREATE PROCEDURE f() BEGIN
  CREATE TABLE t (a int);
END$$
CREATE PROCEDURE g() BEGIN
  CREATE TABLE t (a int);
END$$
DELIMITER ;",
            "DELIMITER //
CREATE PROCEDURE f() BEGIN
  CREATE TABLE t (a int);
END//
DELIMITER ;",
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
/
ALTER TABLE t ADD b int",
            "
ALTER TABLE t ADD b int",
            "
CREATE INDEX t_a ON t (a)",
            "
DELETE FROM t",
            "
DROP TABLE b",
            "
EXEC f",
            "
GRANT SELECT ON t TO b",
            "
INSERT INTO t VALUES (1)",
            "
UPDATE t SET a = 1",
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
        for part in [
            "{% if extra %} b int",
            // MySQL reads a comment here. Elsewhere, `#` can be an operator.
            "#b int",
        ] {
            let source =
                format!("CREATE TABLE t (a int, {part});\nCREATE TABLE other (b int, c int);");
            let symbols = sql(&source)?;

            for (path, name) in [("/t", "t"), ("/t/b", "b")] {
                assert_eq!(
                    unresolved(&symbols, &source, path)?,
                    syntax_error(1, 24, name),
                    "{part}"
                );
            }
            assert_eq!(
                paths(&source)?,
                ["/t/a", "/other", "/other/b", "/other/c"],
                "{part}"
            );
        }
        Ok(())
    }

    #[test]
    fn body_that_never_ends_parse_symbols_stops_each_name_after_its_start() -> anyhow::Result<()> {
        let source = "CREATE TABLE before (a int);
CREATE PROCEDURE f() BEGIN
  SELECT 1;
CREATE TABLE t (b int);";
        let symbols = sql(source)?;

        assert_eq!(unresolved(&symbols, source, "/t")?, syntax_error(2, 1, "t"));
        assert_eq!(paths(source)?, ["/before", "/before/a"]);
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
            // After code, a `#` can be an operator, so it doesn't start a comment.
            ("SELECT 1 # it's", 1, 14),
            ("DO $$ BEGIN", 1, 4),
            ("SELECT 1; /* x", 1, 11),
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
