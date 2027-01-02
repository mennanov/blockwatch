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

/// A token of an SQL file.
#[derive(Debug)]
struct SqlToken<'s> {
    kind: TokenKind,
    /// The token as written, with its quotes.
    text: &'s str,
    /// The byte offset in the file where `text` starts.
    start: usize,
    /// Whether it is the first token of the file or of its line, or comes right after the end of a
    /// statement. In the lines that MySQL's client reads with another delimiter, only the last one
    /// counts.
    can_start_statement: bool,
}

/// What a token of an SQL file is.
#[derive(Debug, PartialEq, Eq)]
enum TokenKind {
    /// A keyword, or a name without quotes.
    Word,
    /// A name in `"`, in backticks or in `[]`. It holds the text without the quotes.
    QuotedName(String),
    /// A string in `'`. It holds the text without the quotes.
    String(String),
    /// Any other string, such as `$$ ... $$` or `E'a\nb'`. It is never a name.
    Block,
    /// A `;` that ends a statement.
    Semicolon,
    /// What ends a whole batch of statements, also in the middle of a body: a line `GO` in SQL
    /// Server, a line `/` in Oracle, and in MySQL each `$$` after a line `DELIMITER $$`.
    BatchEnd,
    /// A line such as `DELIMITER $$`. It ends a batch too, but the last body before it could have
    /// ended at any `;`.
    DelimiterLine,
    /// Any other token, such as a number or a bracket.
    Other,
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

    /// Whether this is a `CREATE` that can start a statement.
    fn starts_create(&self) -> bool {
        self.can_start_statement && self.is("CREATE")
    }

    /// Whether a batch of statements ends before this token.
    fn ends_batch(&self) -> bool {
        self.kind == TokenKind::BatchEnd || self.kind == TokenKind::DelimiterLine
    }

    /// Whether a statement with no body ends before this token.
    fn ends_statement(&self) -> bool {
        self.kind == TokenKind::Semicolon || self.ends_batch()
    }

    /// The name that the token can be, without its quotes. SQLite also takes a string as a name.
    fn name(&self) -> Option<&str> {
        match &self.kind {
            TokenKind::Word => Some(self.text),
            TokenKind::QuotedName(name) | TokenKind::String(name) => Some(name),
            TokenKind::Block
            | TokenKind::Semicolon
            | TokenKind::BatchEnd
            | TokenKind::DelimiterLine
            | TokenKind::Other => None,
        }
    }

    /// The text of the token without its quotes, if it is a string in `'`.
    fn string(&self) -> Option<&str> {
        match &self.kind {
            TokenKind::String(text) => Some(text),
            TokenKind::Word
            | TokenKind::QuotedName(_)
            | TokenKind::Block
            | TokenKind::Semicolon
            | TokenKind::BatchEnd
            | TokenKind::DelimiterLine
            | TokenKind::Other => None,
        }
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
    let mut tokenizer = Tokenizer {
        source,
        start: 0,
        tokens: Vec::new(),
        delimiter: ";",
        starts_line: true,
    };
    while tokenizer.start < source.len() {
        if tokenizer.read_next().is_none() {
            let Position { line, character } = LineIndex::new(source).position(tokenizer.start);
            bail!(
                "file has a syntax error at line {line}, column {character}: a quote or a comment starts here and never closes"
            );
        }
    }
    Ok(tokenizer.tokens)
}

/// Splits an SQL file into its tokens, one after the other.
struct Tokenizer<'s> {
    source: &'s str,
    /// The byte offset in `source` of the first character that isn't read yet.
    start: usize,
    /// The tokens before `start`, in order.
    tokens: Vec<SqlToken<'s>>,
    /// What ends a statement at `start`. Anything but a `;` means that MySQL's client reads the file.
    delimiter: &'s str,
    /// Whether the line of `start` has no token before it.
    starts_line: bool,
}

impl<'s> Tokenizer<'s> {
    /// Reads the white space, the comment or the token at `start`.
    ///
    /// Returns `None` if a quote or a comment there never closes.
    ///
    /// # Panics
    /// Panics if nothing is left to read.
    fn read_next(&mut self) -> Option<()> {
        let (_, rest) = self.source.split_at(self.start);
        let blank = self.blank_len(rest)?;
        if blank > 0 {
            let (text, _) = rest.split_at(blank);
            self.starts_line |= text.contains('\n');
            self.start += blank;
            return Some(());
        }
        let (length, kind) = match self.read_client_line(rest) {
            Some(token) => token,
            None => read_token(rest, self.delimiter)?,
        };
        let (text, rest) = rest.split_at(length);
        self.tokens.push(SqlToken {
            kind,
            text,
            start: self.start,
            can_start_statement: self.can_start_statement(),
        });
        self.starts_line = false;
        self.start += length + skipped_len(&self.tokens, rest);
        Some(())
    }

    /// Whether a token at `start` can be the first one of a statement.
    fn can_start_statement(&self) -> bool {
        let follows_end = self.tokens.last().is_none_or(SqlToken::ends_statement);
        follows_end || (self.starts_line && self.delimiter == ";")
    }

    /// The length of the white space or the comment that `rest`, the text from `start` on, starts
    /// with. It is 0 if there is none.
    ///
    /// Returns `None` if it is a comment that never closes.
    fn blank_len(&self, rest: &str) -> Option<usize> {
        // In MySQL, a `#` starts a comment anywhere. In other databases, it can be an operator or the
        // start of a name, but not at the start of a statement.
        let has_hash_comments = self.can_start_statement() || self.delimiter != ";";
        if rest.starts_with(self.delimiter) {
            // MySQL's delimiter can look like a comment, as in `DELIMITER //`.
            Some(0)
        } else if rest.starts_with('#') && has_hash_comments {
            Some(line_len(rest))
        } else {
            blank_len(rest)
        }
    }

    /// The length and the kind of the token that `rest`, the text from `start` on, starts with, if it
    /// is a line for the client of a database, such as `GO` or `DELIMITER $$`. Such a `DELIMITER`
    /// changes what ends a statement after it.
    fn read_client_line(&mut self, rest: &'s str) -> Option<(usize, TokenKind)> {
        if !self.starts_line {
            return None;
        }
        let (line, _) = rest.split_at(line_len(rest));
        // An indented `delimiter` or `/` is a part of a query, such as a column or a division.
        let (before, _) = self.source.split_at(self.start);
        let unindented = if before.ends_with([' ', '\t']) {
            ""
        } else {
            line.trim_end()
        };
        if let Some(delimiter) = new_delimiter(unindented) {
            self.delimiter = delimiter;
            return Some((unindented.len(), TokenKind::DelimiterLine));
        }
        if self.delimiter != ";" {
            return None;
        }
        let length = if unindented == "/" { 1 } else { go_len(line)? };
        Some((length, TokenKind::BatchEnd))
    }
}

/// The length of the first line of `rest`, without its line break.
fn line_len(rest: &str) -> usize {
    rest.find('\n').unwrap_or(rest.len())
}

/// What ends a statement after `line`, if it is one for MySQL's client, such as `DELIMITER $$`. In
/// other databases, `delimiter` can be a column, as in `delimiter = ','`.
fn new_delimiter(line: &str) -> Option<&str> {
    let (word, delimiter) = line.split_once(char::is_whitespace)?;
    let delimiter = delimiter.trim_start();
    let is_delimiter = delimiter.chars().all(|c| "!#$%&*/:;?@\\^|~".contains(c));
    (word.eq_ignore_ascii_case("DELIMITER") && is_delimiter).then_some(delimiter)
}

/// The length of SQL Server's `GO`, `GO;` or `GO 5`, if `line` has nothing else but a comment after it.
fn go_len(line: &str) -> Option<usize> {
    let (line, _) = line.split_once("--").unwrap_or((line, ""));
    let (go, comment) = line.split_once("/*").unwrap_or((line, ""));
    let (_, after_comment) = comment.split_once("*/").unwrap_or_default();
    let mut words = go
        .split(|c: char| c.is_whitespace() || c == ';')
        .filter(|word| !word.is_empty());
    let is_go = words.next()?.eq_ignore_ascii_case("GO")
        && words.all(|word| word.parse::<u32>().is_ok())
        && after_comment.trim().is_empty();
    is_go.then(|| go.trim_end().len())
}

/// The length of the white space or the comment that `rest` starts with. It is 0 if there is none.
///
/// Returns `None` if it is a comment that never closes.
fn blank_len(rest: &str) -> Option<usize> {
    // Snowflake also has `//`.
    if rest.starts_with("--") || rest.starts_with("//") {
        return Some(line_len(rest));
    }
    if let Some(comment) = rest.strip_prefix("/*") {
        return Some(comment.find("*/")? + 4);
    }
    // Some editors start a file with a byte order mark.
    let is_blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    Some(rest.len() - rest.trim_start_matches(is_blank).len())
}

/// The length of the token that `rest` starts with, and what it is. `delimiter` is what ends a
/// statement there. Anything but a `;` means that MySQL's client reads the file.
///
/// Returns `None` if it is a quote that never closes.
///
/// # Panics
/// Panics if `rest` is empty.
fn read_token(rest: &str, delimiter: &str) -> Option<(usize, TokenKind)> {
    if rest.starts_with(delimiter) {
        let kind = match delimiter {
            ";" => TokenKind::Semicolon,
            _ => TokenKind::BatchEnd,
        };
        return Some((delimiter.len(), kind));
    }
    let first = rest.chars().next().expect("there is text left");
    let mysql_escape = (delimiter != ";").then_some('\\');
    // A letter can touch the quote, as in Postgres' `E'...'`, SQL Server's `N'...'` and BigQuery's
    // `r"""..."""`.
    let string = rest.strip_prefix(|c: char| c.is_ascii_alphabetic());
    let string = string.unwrap_or(rest);
    let (prefix, _) = rest.split_at(rest.len() - string.len());
    if string.starts_with('\'') {
        return read_string(prefix, string, mysql_escape);
    }
    // Elsewhere, `"""a"" b"` is a name with quotes in it, and `""""` is a `"` in quotes.
    if string.starts_with("\"\"\"")
        && !string.starts_with("\"\"\"\"")
        && let Some(length) = block_len(string, "\"\"\"")
    {
        return Some((prefix.len() + length, TokenKind::Block));
    }
    Some(match first {
        '"' | '`' => {
            let escape = if first == '"' { mysql_escape } else { None };
            let (length, name) = quoted(rest, first, escape)?;
            (length, TokenKind::QuotedName(name))
        }
        '[' if let Some(name) = bracket_name(rest) => {
            (name.len() + 2, TokenKind::QuotedName(name.to_string()))
        }
        '$' if let Some(quote) = dollar_quote(rest) => (block_len(rest, quote)?, TokenKind::Block),
        _ if is_word(first) && first != '#' => read_word(rest, delimiter),
        _ => (first.len_utf8(), TokenKind::Other),
    })
}

/// The length of `prefix` and the string in `'` after it, and what they are. `prefix` is the letter
/// that touches the quote, or empty, and `rest` starts with the quote. `mysql_escape` is what
/// [`quoted`] takes as its `escape`, unless the letter is an `E`.
///
/// Returns `None` if the string never closes.
fn read_string(prefix: &str, rest: &str, mysql_escape: Option<char>) -> Option<(usize, TokenKind)> {
    let escape = match prefix {
        "E" | "e" => Some('\\'),
        _ => mysql_escape,
    };
    let (length, text) = quoted(rest, '\'', escape)?;
    // `E'a\nb'` and `B'101'` are not the text in their quotes.
    let kind = if prefix.is_empty() {
        TokenKind::String(text)
    } else {
        TokenKind::Block
    };
    Some((prefix.len() + length, kind))
}

/// The length of the word or the number that `rest` starts with, and what it is. A `delimiter` in it
/// ends it.
fn read_word(rest: &str, delimiter: &str) -> (usize, TokenKind) {
    let (word, _) = rest.split_at(rest.find(|c| !is_word(c)).unwrap_or(rest.len()));
    // A delimiter can come right after a word, as in `END$$`.
    let length = word.find(delimiter).unwrap_or(word.len());
    let kind = if word.starts_with(|c: char| c.is_ascii_digit()) {
        TokenKind::Other
    } else {
        TokenKind::Word
    };
    (length, kind)
}

/// Whether `c` can be in a word. Oracle allows names such as `order#` and `v$session`.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

/// The length of the quoted text that `rest` starts with, and the text without its quotes. `close`
/// ends it, and two of them stand for one in the text. `escape` makes the character after it a part
/// of the text, if there is one.
///
/// Returns `None` if it never closes.
fn quoted(rest: &str, close: char, escape: Option<char>) -> Option<(usize, String)> {
    let mut text = String::new();
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((index, c)) = chars.next() {
        // MySQL reads a `\'` as a quote in the text. Elsewhere, it ends the text, but then no letter
        // can follow it, as in `'it\'s'`.
        let is_escape = escape == Some(c)
            || (c == '\\'
                && close != '`'
                && rest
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

/// The length of the text up to the second `quote` in `rest`, which starts with the first one.
///
/// Returns `None` if there is no second one.
fn block_len(rest: &str, quote: &str) -> Option<usize> {
    let (end, _) = rest.match_indices(quote).nth(1)?;
    Some(end + quote.len())
}

/// The text in the brackets that `rest` starts with, such as SQL Server's `[First Name]`. It ends on
/// its line.
///
/// Returns `None` for an array with brackets or strings in it, such as `[[1, 2], [3, 4]]` or `['a]']`.
/// Its first `]` isn't its end.
fn bracket_name(rest: &str) -> Option<&str> {
    let text = rest.strip_prefix('[')?;
    let (name, after) = text.split_at(text.find([']', '\n'])?);
    // In `[User's Name]`, the `'` doesn't start a string.
    let has_string = name
        .split_once('\'')
        .is_some_and(|(before, _)| !before.ends_with(char::is_alphabetic));
    let is_array = has_string || name.contains(['[', '"']);
    (!is_array && after.starts_with(']')).then_some(name)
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
        && others
            .windows(2)
            .any(|pair| pair[0].is("FROM") && pair[1].is("STDIN"))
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

/// `tokens` without the end of the batch and each `;` at their end.
fn trim_end<'a, 's>(tokens: &'a [SqlToken<'s>]) -> &'a [SqlToken<'s>] {
    let last = tokens
        .iter()
        .rposition(|token| !token.is(";") && !token.ends_batch());
    &tokens[..last.map_or(0, |index| index + 1)]
}

/// What a `CREATE` statement defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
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
struct Definition<'a, 's> {
    kind: Kind,
    /// Whether it defines something temporary, such as a `CREATE TEMP TABLE`.
    is_temporary: bool,
    /// Its name without the schema. `None` if it can't be read, such as `{env}.users`.
    name: Option<&'a str>,
    /// The tokens after its name, or from its name on if that can't be read.
    rest: &'a [SqlToken<'s>],
}

/// A column of a table, a field of a type or a label of an enum.
struct Member<'a, 's> {
    tokens: &'a [SqlToken<'s>],
    /// `None` if `tokens` can't be read.
    name: Option<&'a str>,
    /// The text of a label. `None` for a column and a field.
    value: Option<ScalarValue>,
}

/// What the `CREATE` statement at the start of `tokens` defines. `None` if it is something else, such
/// as an index.
fn definition<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<Definition<'a, 's>> {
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
fn without_schema(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(_schema, name)| name)
}

/// The name that `tokens` start with, without its quotes, and the tokens after it.
///
/// Returns `None` if they don't start with a whole name, such as in the template `users_{env}`.
fn read_name<'a, 's>(tokens: &'a [SqlToken<'s>]) -> Option<(&'a str, &'a [SqlToken<'s>])> {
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
fn is_one_statement(kind: Kind, after_name: &[SqlToken]) -> bool {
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

/// Each of `tokens`, in order, after the number of brackets that are open right after it. `open` and
/// `close` are the brackets to count. A `close` without an `open` doesn't count.
fn with_depth<'a, 's>(
    tokens: &'a [SqlToken<'s>],
    open: &str,
    close: &str,
) -> impl Iterator<Item = (usize, &'a SqlToken<'s>)> {
    let mut depth = 0_usize;
    tokens.iter().map(move |token| {
        if token.is(open) {
            depth += 1;
        } else if token.is(close) {
            depth = depth.saturating_sub(1);
        }
        (depth, token)
    })
}

/// The number of tokens in the statement that `tokens` starts with, and whether each `(` in it closes.
/// Without a `;` or the end of a batch, it goes on to the next `CREATE`.
fn statement_len(tokens: &[SqlToken]) -> (usize, bool) {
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
fn is_last_statement(tokens: &[SqlToken]) -> bool {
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
fn unreadable_len(kind: Kind, definition: &[SqlToken]) -> usize {
    match kind {
        Kind::Table | Kind::Type => return definition.len(),
        // The query or the body after the name defines no names.
        Kind::View | Kind::Function | Kind::Procedure | Kind::Trigger => {}
    }
    with_depth(definition, "{", "}")
        .position(|(braces, token)| braces == 0 && token.is_any(&["(", "AS", "IS"]))
        .unwrap_or(definition.len())
}

/// The columns of a table, or the fields or the labels of a type. `after_name` has the tokens of its
/// statement after the name.
///
/// Returns `None` if the list of members never closes, or a `[` or a `{` in it.
fn members<'a, 's>(kind: Kind, after_name: &'a [SqlToken<'s>]) -> Option<Vec<Member<'a, 's>>> {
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
    fn type_right_after_a_quoted_name_parse_symbols_returns_only_the_name() -> anyhow::Result<()> {
        let source = r#"CREATE TABLE t ("a"int, [b][int], `c\`int);"#;

        assert_eq!(paths(source)?, ["/t", "/t/a", "/t/b", r"/t/c\"]);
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
    fn comment_with_the_start_of_another_parse_symbols_ends_at_the_first_end() -> anyhow::Result<()>
    {
        let source = "/* See db/*.sql */
CREATE TABLE t (a int);
-- See db/*/b.sql";

        assert_eq!(paths(source)?, ["/t", "/t/a"]);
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
    fn mysql_file_with_another_delimiter_parse_symbols_returns_each_procedure() -> anyhow::Result<()>
    {
        for delimiter in ["$$", "//", ";;", "|", "??", r"\\"] {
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
            // In MySQL, a `#` always starts a comment, and a `\` always escapes a quote.
            "BEGIN SELECT 1, # It's a comment.
2; END",
            r"BEGIN SELECT '\' OR 1'; END",
            r"BEGIN SELECT `a\` FROM b; END",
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
GO -- A comment.
ALTER TABLE t ADD b int",
            "
GO /* A comment. */
ALTER TABLE t ADD b int",
            "
GO /*
CREATE TABLE b (c int);
*/",
            "
    GO
ALTER TABLE t ADD b int",
            "
DELIMITER $$
ALTER TABLE t ADD b int$$",
            "
CREATE INDEX t_a ON t (a)",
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
    fn label_with_a_prefix_parse_symbols_stops_its_type() -> anyhow::Result<()> {
        // The label of `E'b\nc'` has a line break, which the text in the quotes doesn't show.
        for label in [r"E'b\nc'", "B'101'"] {
            let before = "CREATE TYPE t AS ENUM ('a', ";
            let source = format!("{before}{label});");

            assert_eq!(
                unresolved(&sql(&source)?, &source, "/t")?,
                syntax_error(1, before.len() + 1, "t"),
                "{label}"
            );
            assert_eq!(paths(&source)?, ["/t/a"], "{label}");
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
            (r#"SELECT """a"#, 1, 8),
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
