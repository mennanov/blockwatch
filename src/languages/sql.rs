//! Finds the comments in SQL files with tree-sitter, and the symbols with its own tokenizer.
//! `tree-sitter-sequel` 0.3 has a syntax error in many valid files, such as one with SQLite's
//! `AUTOINCREMENT` or SQL Server's `[name]`. Each database has its own syntax, but names, quotes
//! and brackets are nearly the same in all of them, and that is enough to find what a `CREATE`
//! defines.

use crate::languages::code_symbols::syntax_error_reason;
use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, c_style_comments_parser,
};
use crate::position::{LineIndex, Position};
use crate::symbols::{NodeId, ScalarValue, Symbol, Symbols, SymbolsBuilder, SymbolsParser};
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

/// A [`SymbolsParser`] for SQL. Each table, type, domain, view, function and procedure that a
/// `CREATE` statement defines is a symbol. So is each column of a table, each field of a type and
/// each label of an enum, such as `/users/email` and `/mood/sad`. The value of a label is its text.
/// Nothing else has a value. The schema is not part of the path.
///
/// Only the statements of the file itself count, and not those in a string, in the body of a
/// procedure or in a comment. A temporary one, such as a `CREATE TEMP TABLE`, gives no symbol.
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
        let is_create = |token: &SqlToken| token.can_start_statement && token.is("CREATE");
        while let Some(start) = rest.iter().position(is_create) {
            let unread = &rest[start..];
            let Some(length) = create_len(unread) else {
                walk.skip(unread);
                break;
            };
            let (statement, after) = unread.split_at(length);
            walk.add_definition(statement);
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
    /// Adds what `statement` defines, and its members. Adds nothing for a statement that defines no
    /// symbol, such as a `CREATE INDEX`.
    fn add_definition(&mut self, statement: &[SqlToken]) {
        let Some((kind, definition)) = definition(statement) else {
            return;
        };
        let count = |bracket| statement.iter().filter(|token| token.is(bracket)).count();
        // The next statement could be in a bracket that never closes.
        if count("(") > count(")") {
            self.skip(statement);
            return;
        }
        let Some((name, members)) = name_and_members(kind, definition) else {
            let body = match kind {
                Kind::Table | Kind::Type => &[],
                // A query or a body defines no names.
                Kind::View | Kind::Function | Kind::Procedure => body(definition),
            };
            self.skip(&statement[..statement.len() - body.len()]);
            return;
        };
        let position = |tokens| self.lines.position(range(tokens).start);
        let unreadable = if has_clear_end(kind, definition) {
            members
                .iter()
                .find(|member| member.name.is_none())
                .map(|member| syntax_error_reason(position(member.tokens), name))
        } else {
            let Position { line, character } = position(statement);
            Some(format!(
                "blockwatch can't tell where the function or procedure at line {line}, column {character} ends: its body is neither a string nor between BEGIN and END"
            ))
        };
        let parent = match unreadable {
            Some(reason) => self.builder.add_unreadable(NodeId::ROOT, name, reason),
            None => {
                self.builder
                    .add_symbol(NodeId::ROOT, name, Symbol::new(range(statement), None))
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
    /// Whether it is the first token of the file or of its line, or comes right after the end of a
    /// statement.
    can_start_statement: bool,
    /// What ends a statement here. It is a `;`, or another one after a line for MySQL's client, such
    /// as `DELIMITER $$`.
    delimiter: &'s str,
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
    let mut delimiter = ";";
    let mut start = 0;
    while start < source.len() {
        let (before, rest) = source.split_at(start);
        let Some((length, lexeme)) = lexeme(before, rest, delimiter, can_start_statement) else {
            let Position { line, character } = LineIndex::new(source).position(start);
            bail!(
                "file has a syntax error at line {line}, column {character}: a quote or a comment starts here and never closes"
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
        if can_start_statement && text.eq_ignore_ascii_case("DELIMITER") {
            delimiter = new_delimiter(rest).unwrap_or(delimiter);
        }
        tokens.push(SqlToken {
            text,
            start,
            name,
            can_start_statement,
            delimiter,
        });
        can_start_statement = text == delimiter;
        start += length + skipped_len(&tokens, rest);
    }
    Ok(tokens)
}

/// What ends a statement after a `DELIMITER` that MySQL's client reads, such as `$$`. `rest` is the
/// text after the word. Returns `None` for any other `DELIMITER`, such as the option `DELIMITER ','`
/// of a `COPY`.
fn new_delimiter(rest: &str) -> Option<&str> {
    let line = rest.lines().next()?;
    let delimiter = line.strip_prefix(char::is_whitespace)?.trim();
    let is_mark = |c: char| c.is_ascii_punctuation() && c != '\'' && c != '"';
    (!delimiter.is_empty() && delimiter.chars().all(is_mark)).then_some(delimiter)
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
/// is the text before `rest`, `delimiter` is what ends a statement there, and `can_start_statement`
/// is whether a statement can start at `rest`.
///
/// Returns `None` if it is a quote or a comment that never closes.
///
/// # Panics
/// Panics if `rest` is empty.
fn lexeme(
    before: &str,
    rest: &str,
    delimiter: &str,
    can_start_statement: bool,
) -> Option<(usize, Lexeme)> {
    let first = rest.chars().next().expect("there is text left");
    // Some editors start a file with a byte order mark.
    let is_blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    Some(match first {
        _ if rest.starts_with(delimiter) => (delimiter.len(), Lexeme::Other),
        _ if is_blank(first) => {
            let length = rest.len() - rest.trim_start_matches(is_blank).len();
            (length, Lexeme::Blank)
        }
        // Snowflake also has `//`. In MySQL, a `#` starts a comment anywhere. In other databases, it
        // can be an operator or the start of a name, but not at the start of a statement.
        _ if rest.starts_with("--")
            || rest.starts_with("//")
            || (first == '#' && (can_start_statement || delimiter != ";")) =>
        {
            (rest.find('\n').unwrap_or(rest.len()), Lexeme::Blank)
        }
        _ if rest.starts_with("/*") => (comment_len(rest)?, Lexeme::Blank),
        // BigQuery's `"""..."""` can have a `"` in it. Elsewhere, `""""` is the string `"`.
        '"' if let Some(inside) = rest.strip_prefix("\"\"\"")
            && !inside.starts_with('"')
            && let Some((text, _)) = inside.split_once("\"\"\"") =>
        {
            (text.len() + 6, Lexeme::Other)
        }
        '\'' | '"' | '`' => {
            let (length, name) = quoted(before, rest, first, delimiter)?;
            (length, Lexeme::Name(name))
        }
        // SQL Server's `[First Name]`. After a word, as in `int[3]`, it is an array. So are both in
        // `[[1, 2]]`, where the `]]` would count as a `]` in the name. A name ends on its line, or
        // the `]]` of `[1, [2]]` would join it to the next `]`, however far below.
        '[' if !before.ends_with(|c| is_word(c) || c == '[')
            && !rest.starts_with("[[")
            && let Some(line) = rest.lines().next()
            && let Some((length, name)) = quoted(before, line, ']', delimiter) =>
        {
            (length, Lexeme::Name(name))
        }
        '$' if let Some(quote) = dollar_quote(rest) => {
            let (_, body) = rest.split_at(quote.len());
            let (_, after) = body.split_once(quote)?;
            (rest.len() - after.len(), Lexeme::Other)
        }
        // SQL Server's variables, such as `@end`, are not keywords.
        '@' => {
            let length = rest.find(|c| c != '@' && !is_word(c));
            (length.unwrap_or(rest.len()), Lexeme::Other)
        }
        _ if is_word(first) && first != '#' => {
            let length = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            let (word, _) = rest.split_at(length);
            // A delimiter can come right after a word, as in `END$$`.
            let word = word
                .split(delimiter)
                .next()
                .expect("a split has a first part");
            let length = word.len();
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
/// ends it, and two of them stand for one in the text. `before` is the text before `rest`, and
/// `delimiter` is what ends a statement there.
///
/// Returns `None` if it never closes.
fn quoted(before: &str, rest: &str, close: char, delimiter: &str) -> Option<(usize, String)> {
    // Postgres reads each `\` in `E'...'` as an escape, and MySQL in any string.
    let has_escapes = before.ends_with(['E', 'e']) || delimiter != ";";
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

/// The length of the rows at the start of `rest` that `pg_dump` writes after a
/// `COPY ... FROM stdin;`, up to the line `\.`. They are not SQL. It is 0 if the last of `tokens`,
/// which come before `rest`, doesn't end such a statement.
///
/// # Panics
/// Panics if `tokens` is empty.
fn skipped_len(tokens: &[SqlToken], rest: &str) -> usize {
    let (last, before) = tokens.split_last().expect("a token comes before the rest");
    if last.is(";")
        && let Some([first, others @ ..]) = before.rsplit(|token| token.is(";")).next()
        && first.is("COPY")
        && others.iter().any(|token| token.is("STDIN"))
    {
        rest.split_inclusive('\n')
            .take_while(|line| line.trim_end() != r"\.")
            .map(str::len)
            .sum()
    } else {
        0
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

/// The words that make a `BEGIN` or an `END` before them a statement, and not an edge of a block.
const NO_BLOCK: &[&str] = &[
    "CONVERSATION",
    "DIALOG",
    "DISTRIBUTED",
    "TRAN",
    "TRANSACTION",
];

/// The number of tokens in the `CREATE` statement that `tokens` starts with. After a line such as
/// MySQL's `DELIMITER $$`, it ends only before a `$$`. Elsewhere, it ends before:
/// - a `;`;
/// - a `GO` or a `/` on its own line, which SQL Server and Oracle read as an end;
/// - a line that starts another statement, or the `END` of a block around this one.
///
/// The body of a procedure or a trigger, from `BEGIN` to `END`, is part of its statement. Returns
/// `None` if the body never ends.
fn create_len(tokens: &[SqlToken]) -> Option<usize> {
    let delimiter = tokens.first()?.delimiter;
    if delimiter != ";" {
        let is_inside = |token: &&SqlToken| token.delimiter == delimiter && !token.is(delimiter);
        return Some(tokens.iter().take_while(is_inside).count());
    }
    // Elsewhere, `begin` is a name. Without the `CREATE`, each short statement would read the rest of
    // the file.
    let has_body = tokens
        .iter()
        .skip(1)
        .take_while(|token| !token.is_any(&["AS", "CREATE", "INDEX"]))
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
                token.is("GO")
                    && next
                        .text
                        .starts_with(|c: char| c == ';' || c.is_ascii_digit())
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
            // In `a.end`, it is a name.
            _ if brackets > 0 || tokens[index - 1].is(".") => {}
            "BEGIN" | "END" if next_is(NO_BLOCK) => {}
            // `END IF` closes an `IF`, which doesn't count as a block.
            "END" if next_is(&["FOR", "IF", "LOOP", "REPEAT", "WHILE"]) => {}
            "END" => blocks = blocks.saturating_sub(1),
            "CASE" if !tokens[index - 1].is("END") => blocks += 1,
            "BEGIN" if has_body => blocks += 1,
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

/// What a `CREATE` statement defines.
#[derive(Clone, Copy)]
enum Kind {
    Table,
    /// A type or a domain.
    Type,
    View,
    Function,
    Procedure,
}

/// A column of a table, a field of a type or a label of an enum.
struct Member<'a, 's> {
    tokens: &'a [SqlToken<'s>],
    /// `None` if `tokens` can't be read.
    name: Option<&'a str>,
    /// The text of a label. `None` for a column and a field.
    value: Option<ScalarValue>,
}

/// What `statement` defines, and its tokens from the name on. `None` for a statement that defines
/// no symbol, and for a temporary one, such as a `CREATE TEMP TABLE`.
fn definition<'a, 's>(statement: &'a [SqlToken<'s>]) -> Option<(Kind, &'a [SqlToken<'s>])> {
    let (_create, rest) = statement.split_first()?;
    let rest = match rest {
        // `OR REPLACE`, SQL Server's `OR ALTER` or Databricks' `OR REFRESH`.
        [or, _, after @ ..] if or.is("OR") => after,
        _ => rest,
    };
    let kind_index = match rest {
        // Such as Oracle's `CREATE FORCE EDITIONABLE VIEW`, or MySQL's
        // `CREATE DEFINER = admin SQL SECURITY INVOKER VIEW`.
        [first, ..]
            if first.is_any(&[
                "ALGORITHM",
                "DEFINER",
                "EDITIONABLE",
                "FORCE",
                "MATERIALIZED",
                "NONEDITIONABLE",
                "RECURSIVE",
                "SECURE",
                "SQL",
            ]) =>
        {
            rest.iter().position(|token| {
                token.is_any(&[
                    "EVENT",
                    "FUNCTION",
                    "PACKAGE",
                    "PROCEDURE",
                    "TABLE",
                    "TRIGGER",
                    "TYPE",
                    "VIEW",
                ])
            })?
        }
        // Many databases have kinds of tables of their own, such as `CREATE UNLOGGED TABLE`.
        [first, table, ..] if table.is("TABLE") && !first.is("TABLE") => 1,
        _ => 0,
    };
    let (words, rest) = rest.split_at(kind_index);
    let (kind, rest) = rest.split_first()?;
    let (kind, rest) = match (kind.text.to_ascii_uppercase().as_str(), rest) {
        // BigQuery's `CREATE TABLE FUNCTION app.total(...)`. In `CREATE TABLE function (...)`, it is
        // the name.
        ("TABLE", [function, name, next, ..])
            if function.is("FUNCTION") && !name.is("AS") && next.is_any(&["(", "."]) =>
        {
            (Kind::Function, &rest[1..])
        }
        // Oracle's `CREATE TYPE BODY invoice AS ...` has the code of the functions of a type. In
        // `CREATE TYPE body AS ENUM (...)`, `body` is the name.
        ("TYPE", [body, next, ..])
            if body.is("BODY") && next.name.is_some() && !next.is_any(&["AS", "FROM"]) =>
        {
            return None;
        }
        // Oracle's `CREATE MATERIALIZED VIEW LOG ON users` keeps the changes to a table. ClickHouse
        // can have a view called `log` there: `CREATE MATERIALIZED VIEW log ON CLUSTER main`.
        ("VIEW", [log, on, next, ..]) if log.is("LOG") && on.is("ON") && !next.is("CLUSTER") => {
            return None;
        }
        ("TABLE", _) => (Kind::Table, rest),
        ("DOMAIN" | "TYPE", _) => (Kind::Type, rest),
        ("VIEW", _) => (Kind::View, rest),
        ("FUNCTION", _) => (Kind::Function, rest),
        ("PROC" | "PROCEDURE", _) => (Kind::Procedure, rest),
        _ => return None,
    };
    // In `CREATE TABLE if (...)`, `if` is the name.
    let definition = after_words(rest, &["IF", "NOT", "EXISTS"]).unwrap_or(rest);
    // In SQL Server, a `#` starts the name of a temporary table.
    let is_temporary = words.iter().any(|word| word.is_any(&["TEMP", "TEMPORARY"]))
        || definition
            .first()
            .is_some_and(|name| name.text.starts_with('#') || name.text.starts_with("[#"));
    (!is_temporary).then_some((kind, definition))
}

/// The name of what `definition` defines, and its members. `definition` starts at the name.
///
/// Returns `None` if the name can't be read, or if the list of members never closes.
fn name_and_members<'a, 's>(
    kind: Kind,
    definition: &'a [SqlToken<'s>],
) -> Option<(&'a str, Vec<Member<'a, 's>>)> {
    let (mut name, mut rest) = read_name(definition)?;
    while let Some(after) = after_words(rest, &["."]) {
        (name, rest) = read_name(after)?;
    }
    // BigQuery writes the project and the schema in the same quotes as the name.
    if let Some((_schema, last)) = name.rsplit_once('.') {
        name = last;
    }
    let members = match kind {
        Kind::Table => {
            // ClickHouse's `CREATE TABLE t ON CLUSTER main (...)`.
            if let Some(after) = after_words(rest, &["ON", "CLUSTER"]) {
                (_, rest) = read_name(after)?;
            }
            columns(elements(rest)?)
        }
        Kind::Type => {
            let list_start = rest.iter().position(|token| token.is("("));
            let (before, list) = rest.split_at(list_start.unwrap_or(rest.len()));
            match before.last() {
                Some(word) if word.is("ENUM") => labels(elements(list)?),
                Some(word) if word.is("OBJECT") => {
                    // Oracle also lists the functions of the type, such as `MAP MEMBER FUNCTION total`.
                    let is_function = |token: &SqlToken| token.is_any(&["FUNCTION", "PROCEDURE"]);
                    let mut elements = elements(list)?;
                    elements.retain(|element| !element.iter().any(is_function));
                    columns(elements)
                }
                Some(word) if word.is_any(&["AS", "TABLE"]) => columns(elements(list)?),
                // Another list, such as in `AS RANGE (subtype = date)` or `AS varchar(20)`.
                _ => Vec::new(),
            }
        }
        Kind::View | Kind::Function | Kind::Procedure => Vec::new(),
    };
    Some((name, members))
}

/// Whether [`create_len`] finds the end of the statement of `definition`, which starts at the name.
/// It doesn't for a function or a procedure whose body can have a `;` outside of a string and of a
/// `BEGIN ... END`.
fn has_clear_end(kind: Kind, definition: &[SqlToken]) -> bool {
    let single_statement: &[&str] = match kind {
        Kind::Table | Kind::Type | Kind::View => return true,
        Kind::Function => &["(", "RETURN", "SELECT", "WITH"],
        // More statements can follow a query.
        Kind::Procedure => &[],
    };
    // After MySQL's `DELIMITER $$`, only a `$$` ends a statement.
    if definition.first().is_some_and(|name| name.delimiter != ";") {
        return true;
    }
    // BigQuery also has strings in double quotes.
    let is_string = |token: &SqlToken| token.text.starts_with(['\'', '"', '$']);
    match body(definition) {
        [begin, next, ..] if begin.is("BEGIN") => !next.is("TRY") && !next.is_any(NO_BLOCK),
        // Postgres' `E'...'` and BigQuery's `r"..."`.
        [prefix, string, ..] if prefix.end() == string.start && is_string(string) => true,
        [first, ..] => is_string(first) || first.is_any(single_statement),
        [] => false,
    }
}

/// The tokens of the query or the body in `definition`, which starts at the name. There are none if
/// it doesn't come after an `AS` or an `IS`, and doesn't start with a word such as `BEGIN`.
fn body<'a, 's>(definition: &'a [SqlToken<'s>]) -> &'a [SqlToken<'s>] {
    let mut brackets = 0_usize;
    let mut has_returns = false;
    for (index, token) in definition.iter().enumerate().skip(1) {
        let previous = &definition[index - 1];
        match token.text.to_ascii_uppercase().as_str() {
            "(" => brackets += 1,
            ")" => brackets = brackets.saturating_sub(1),
            _ if brackets > 0 || previous.is(".") => {}
            // In MySQL, no `AS` comes before the body.
            "BEGIN" | "IF" | "LOOP" | "REPEAT" | "WHILE" => return &definition[index..],
            "RETURNS" => has_returns = true,
            // In Oracle's `FUNCTION total RETURN int IS ...`, the type of the result comes after it.
            "RETURN" if has_returns => return &definition[index..],
            // SQL Server's `@id AS int` and `WITH EXECUTE AS OWNER`.
            "AS" if previous.text.starts_with('@') || previous.is_any(&["EXEC", "EXECUTE"]) => {}
            "AS" | "IS" => return &definition[index + 1..],
            _ => {}
        }
    }
    &[]
}

/// The columns in `elements`, the elements in the list of a table or a type.
fn columns<'a, 's>(elements: Vec<&'a [SqlToken<'s>]>) -> Vec<Member<'a, 's>> {
    let names: Vec<&str> = elements
        .iter()
        .filter_map(|element| element.first()?.name.as_deref())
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
                [label] if label.text.starts_with('\'') => label.name.as_deref(),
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
/// inside inner brackets, such as in `numeric(10, 2)`, doesn't split. There are none if `tokens`
/// don't start with a list, or if it is a query, such as in `CREATE TABLE t (SELECT 1)`.
///
/// Returns `None` if the list never closes.
fn elements<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<Vec<&'a [SqlToken<'s>]>> {
    let mut elements = Vec::new();
    match tokens {
        [open, first, ..] if open.is("(") && !first.is_any(&["SELECT", "WITH"]) => {}
        _ => return Some(elements),
    }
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
        || (first.is_any(&[
            "FAMILY", "FULLTEXT", "INDEX", "INVERTED", "KEY", "PROJECTION", "SPATIAL", "UNIQUE",
        ]) && (has_no_type || is_index(rest, names)))
        // ClickHouse's `INDEX by_name name TYPE minmax`.
        || (first.is("INDEX") && rest.iter().any(|token| token.is("TYPE")))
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
        // ClickHouse's `PROJECTION by_name (SELECT name ORDER BY name)`.
        [_, open, inside @ ..]
            if open.is("(")
                && inside
                    .iter()
                    .take_while(|token| !token.is(")"))
                    .any(|token| token.is("SELECT") || is_column(token)) =>
        {
            true
        }
        [_, kind, open, ..] if kind.is_any(&["HASH", "UNIQUE"]) && open.is("(") => true,
        [_, kind, ..] if kind.is_any(&["CLUSTERED", "NONCLUSTERED", "USING"]) => true,
        _ => false,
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
        symbol, symbols, syntax_error, text_of, unresolved, values_as_written,
    };
    use crate::symbols::SymbolPath;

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
    fn name_in_quotes_or_with_a_schema_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        // Each database has its own quotes: "" in the standard, `` in MySQL, [] in SQL Server.
        // SQLite also takes ''. ClickHouse allows a `$` at the start of a name, and Oracle a `#` and
        // a `$$` in it.
        let source = r#"
CREATE TABLE public."Order Items" ("Unit ""Price""" int, "a/b" int, order# int, a$$b int);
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
                "/Order Items/a$$b",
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
    fn column_with_a_keyword_as_its_name_or_type_parse_symbols_returns_it() -> anyhow::Result<()> {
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
            ("key text CHECK (type = 'a')", "/t/key"),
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
            ("member int", "/t/member"),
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
            "a int[][] DEFAULT ARRAY[[1, 2], [3, 4]]",
            "a Array(Array(Int8)) DEFAULT [[1, 2], [3, 4]]",
            "a text DEFAULT 'x, b int'",
            // Each `""""` is the string `"`.
            r#"a text DEFAULT concat("""", 'b', """")"#,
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
            "CREATE OR REPLACE EDITIONABLE TYPE t FORCE AS OBJECT (a int, b int)",
            "CREATE OR REPLACE NONEDITIONABLE TYPE t AS OBJECT (a int, b int)",
            "CREATE TYPE t AS OBJECT (
  a int,
  b int,
  CONSTRUCTOR FUNCTION t RETURN SELF AS RESULT,
  MEMBER FUNCTION c RETURN int,
  MAP MEMBER FUNCTION d RETURN int,
  ORDER MEMBER FUNCTION e (f t) RETURN int,
  FINAL MAP MEMBER FUNCTION g RETURN int,
  OVERRIDING INSTANTIABLE MEMBER FUNCTION h RETURN int,
  INSTANTIABLE MEMBER FUNCTION k RETURN int,
  STATIC PROCEDURE i (j int)
)",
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
            "CREATE SECURE VIEW t AS SELECT 1",
            "CREATE OR REPLACE FORCE EDITIONABLE VIEW t AS SELECT 1",
            "CREATE DEFINER=CURRENT_USER VIEW t AS SELECT 1",
            "CREATE SQL SECURITY INVOKER VIEW t AS SELECT 1",
            "CREATE ALGORITHM = MERGE DEFINER = `root`@`localhost` SQL SECURITY INVOKER VIEW t AS
SELECT 1",
            // Only in a procedure or a trigger, `begin` starts a body.
            "CREATE VIEW t AS SELECT function, begin FROM a",
            "CREATE VIEW t AS
SELECT *
FROM c",
            // `delimiter` is a column too.
            "CREATE VIEW t AS SELECT
  delimiter,
  b
FROM c",
            "CREATE VIEW t AS SELECT
  delimiter AS b
FROM c",
            "CREATE VIEW t AS SELECT\n  delimiter \nFROM c",
            "CREATE VIEW t AS SELECT * FROM b WHERE delimiter =
  'c'",
            "CREATE VIEW t AS SELECT
  CASE WHEN a THEN b
  END
FROM c",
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
    fn function_or_procedure_parse_symbols_returns_it_with_its_whole_body() -> anyhow::Result<()> {
        for function in [
            // The body is a string.
            "CREATE OR REPLACE FUNCTION app.t() RETURNS int LANGUAGE plpgsql AS $body$
BEGIN
  RETURN 1;
END;
$body$",
            "CREATE FUNCTION t() RETURNS int AS 'SELECT 1;' LANGUAGE sql",
            "CREATE FUNCTION t() RETURNS int AS E'SELECT 1;' LANGUAGE sql",
            r#"CREATE FUNCTION t() RETURNS INT64 LANGUAGE js AS "return 1;" OPTIONS (a = 1)"#,
            r#"CREATE FUNCTION t() RETURNS STRING LANGUAGE js AS """ return "a;b"; """"#,
            r#"CREATE FUNCTION t() RETURNS STRING LANGUAGE js AS r""" return "a;b"; """"#,
            "CREATE PROCEDURE t() AS $$ SELECT 1; $$ LANGUAGE sql",
            "CREATE FUNCTION t(a int = CAST(1 AS int), begin int) RETURNS int AS 'SELECT 1;'",
            // It is between `BEGIN` and `END`.
            "CREATE FUNCTION t() RETURNS int LANGUAGE sql BEGIN ATOMIC
  SELECT 1;
  SELECT 2;
END",
            "CREATE OR ALTER PROC [dbo].[t] @a AS [dbo].[b] READONLY, @c int = 1 AS
BEGIN
  SELECT 1;
  SELECT 2;
END",
            "CREATE PROCEDURE t WITH EXECUTE AS OWNER AS BEGIN SELECT 1; SELECT 2; END",
            "CREATE PROCEDURE t WITH EXEC AS OWNER AS BEGIN SELECT 1; SELECT 2; END",
            // `@begin`, `@end` and `b.end` are not the keywords.
            "CREATE PROCEDURE t @begin int, @end int AS BEGIN SELECT @begin; SELECT b.end FROM b; SELECT @end; END",
            // These don't start or end a block.
            "CREATE PROCEDURE t AS
BEGIN
  BEGIN DIALOG @a FROM SERVICE b TO SERVICE 'c';
  END CONVERSATION @a;
  BEGIN DISTRIBUTED TRAN;
  COMMIT;
END",
            "CREATE PROCEDURE t IS
BEGIN
  a(1);
  a(2);
END",
            "CREATE DEFINER = CURRENT_USER() PROCEDURE t() BEGIN SELECT 1; SELECT 2; END",
            "CREATE DEFINER = a PROCEDURE t(type int unsigned) READS SQL DATA
b: BEGIN
  SELECT 1;
  SELECT 2;
END",
            // It is one expression or query.
            "CREATE DEFINER = a FUNCTION t(type int unsigned) RETURNS int RETURN 1",
            "CREATE FUNCTION [dbo].[t](@a int) RETURNS TABLE AS RETURN SELECT a AS b FROM c",
            "CREATE FUNCTION t(a INT64) AS (a + 1)",
            "CREATE TABLE FUNCTION app.t(a INT64) AS SELECT b AS c FROM d",
            "CREATE TABLE FUNCTION t(a INT64) AS WITH b AS (SELECT 1) SELECT * FROM b",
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
    fn function_without_a_clear_end_parse_symbols_stops_only_its_path() -> anyhow::Result<()> {
        // The first `;` in such a body looks like the end of the statement.
        for function in [
            "CREATE PROCEDURE t @a int AS
SET NOCOUNT ON;
SELECT b FROM c;",
            "CREATE PROCEDURE t @begin int AS SET NOCOUNT ON; SELECT @begin;",
            "CREATE PROCEDURE t WITH EXEC AS 'b' AS SET NOCOUNT ON; SELECT 1;",
            "CREATE PROCEDURE t AS SELECT a AS 'b'; SELECT 1;",
            "CREATE PROCEDURE t AS PRINT 'b'; SELECT 1;",
            "CREATE PROCEDURE t AS
BEGIN TRANSACTION;
SELECT b FROM c;
COMMIT;",
            "CREATE PROCEDURE t AS BEGIN TRAN; SELECT b FROM c; COMMIT;",
            "CREATE PROCEDURE t AS IF a = 1 BEGIN SELECT 1; END SELECT b;",
            "CREATE PROCEDURE t AS
BEGIN TRY
  SELECT b FROM c;
END TRY
BEGIN CATCH
  SELECT 1;
END CATCH;
SELECT 2;",
            "CREATE FUNCTION t RETURN int IS
  b int;
BEGIN
  RETURN 1;
END;",
            // Oracle's `CURSOR` and `PROCEDURE` are declarations, and the body comes after them.
            "CREATE FUNCTION t RETURN int IS
  CURSOR b IS WITH c AS (SELECT 1 FROM dual) SELECT * FROM c;
BEGIN
  RETURN 1;
END;",
            "CREATE PROCEDURE t IS
  PROCEDURE b IS BEGIN SELECT 1; END;
BEGIN
  b;
END;",
            "CREATE PROCEDURE t()
UPDATE a SET b = 1;",
            "CREATE PROCEDURE t() IF a THEN SELECT a AS 'b'; SELECT 1; END IF;",
            "CREATE PROCEDURE t() WHILE a DO BEGIN SELECT 1; END; SELECT 2; END WHILE;",
            "CREATE PROCEDURE t() REPEAT SELECT a AS 'b'; UNTIL a END REPEAT;",
            "CREATE PROCEDURE t() b: LOOP SELECT a AS 'b'; LEAVE b; END LOOP;",
        ] {
            let source = format!("{function}\nCREATE TABLE after (z int);");
            let symbols = sql(&source)?;

            assert_eq!(
                unresolved(&symbols, &source, "/t")?,
                "blockwatch can't tell where the function or procedure at line 1, column 1 ends: its body is neither a string nor between BEGIN and END",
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
    fn mysql_file_with_another_delimiter_parse_symbols_returns_each_procedure() -> anyhow::Result<()>
    {
        for delimiter in ["$$", "//", ";;", "|"] {
            let procedure = "CREATE PROCEDURE t() BEGIN
  SELECT 'it''s';
  SELECT 2;
END";
            let source = format!(
                "DELIMITER {delimiter}
DROP PROCEDURE IF EXISTS t{delimiter} {procedure}{delimiter} # It's a comment.
CALL t(){delimiter}
CREATE TABLE b (a int) {delimiter}
DELIMITER ;
CREATE TABLE after (z int);"
            );

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", procedure, None),
                    symbol("/b", "CREATE TABLE b (a int)", None),
                    symbol("/b/a", "a int", None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{delimiter}"
            );
        }
        Ok(())
    }

    #[test]
    fn mysql_body_before_another_delimiter_parse_symbols_ends_only_at_the_delimiter()
    -> anyhow::Result<()> {
        for body in [
            // Here, `begin` is a column.
            "BEGIN SELECT begin FROM a; END",
            "IF a THEN BEGIN SELECT 1; END; SELECT 2; END IF",
            // In MySQL, a `#` always starts a comment, and a `\` always escapes a quote.
            "BEGIN SELECT 1, # It's a comment.
2; END",
            r"BEGIN SELECT '\' OR 1'; END",
        ] {
            let procedure = format!("CREATE PROCEDURE t() {body}");
            let source = format!(
                "DELIMITER $$ \n{procedure}$$
DELIMITER ;
CREATE TABLE after (z int);"
            );

            assert_eq!(
                symbols(&sql(&source)?, &source),
                [
                    symbol("/t", &procedure, None),
                    symbol("/after", "CREATE TABLE after (z int)", None),
                    symbol("/after/z", "z int", None),
                ],
                "{body}"
            );
        }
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
            "CREATE TABLE t ON CLUSTER main (a int)",
            "CREATE TABLE t ON CLUSTER '{cluster}' (a int)",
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
            "CREATE SECURE TEMP VIEW t AS SELECT 1;",
            "CREATE SECURE TEMPORARY VIEW t AS SELECT 1;",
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
            "CREATE POLICY view ON a USING (b);",
            "CREATE SCHEMA domain;",
            "CREATE INDEX function ON a (b);",
            "CREATE AGGREGATE t (int) (SFUNC = a, STYPE = b);",
            "CREATE DEFINER = a TRIGGER type BEFORE INSERT ON b FOR EACH ROW SET c = 1;",
            "CREATE DEFINER = a EVENT type ON SCHEDULE EVERY 1 DAY DO SELECT 1;",
            "DELIMITER $$
CREATE EVENT b ON SCHEDULE EVERY 1 DAY DO BEGIN
CREATE TABLE t (a int);
END$$
DELIMITER ;",
            // Oracle's code of the functions of a type.
            "CREATE TYPE BODY t AS
  MEMBER FUNCTION a RETURN int IS
  BEGIN
    RETURN 1;
  END;
END;",
            "CREATE TYPE BODY app.t IS END;",
            "CREATE TYPE BODY IF NOT EXISTS t AS END;",
            "CREATE TYPE BODY t wrapped a000000;",
            "CREATE EDITIONABLE PACKAGE p AS
  TYPE t IS RECORD (a int);
END;",
            // Oracle keeps the changes to the table `t` there.
            "CREATE MATERIALIZED VIEW LOG ON t;",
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
                r"COPY t (a) FROM stdin;
it's
\.
",
                &[],
            ),
            (
                "CREATE TRIGGER f AFTER INSERT ON b BEGIN
  SELECT 1;
  CREATE TABLE t (a int);
END;",
                &[],
            ),
            (
                "CREATE PROCEDURE f AS
BEGIN
  BEGIN TRANSACTION;
  CREATE TABLE t (a int);
  COMMIT;
END
CREATE INDEX b_a ON b (a);",
                &["/f"],
            ),
            (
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
                &["/f"],
            ),
            (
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
                &["/f"],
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
GO;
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
            "CREATE TABLE t (a int[, b int);",
            "CREATE TABLE {database}.t (a int, b int);",
            "CREATE TABLE ${t}.x (b int);",
            "CREATE TABLE x_{t} (b int);",
            "CREATE TABLE b ON CLUSTER {cluster} (t int);",
            "CREATE TYPE {t} AS (b int);",
            "CREATE TYPE {t} AS ENUM ('b');",
            "CREATE VIEW {t}.b AS SELECT 1;",
            "CREATE FUNCTION {t}.b() RETURNS int RETURN 1;",
            "CREATE VIEW t AS SELECT (a FROM c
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
            "CREATE PROCEDURE {env}.active AS BEGIN SELECT id FROM users; END;",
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
