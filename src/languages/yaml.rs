use crate::languages::{
    CommentsParser, LanguageParser, LanguageParserImpl, ensure_no_syntax_error, members, node_text,
    python_style_comments_parser, tree_sitter_parser,
};
use crate::position::LineIndex;
use crate::symbols::SymbolPath;
use crate::symbols::{ScalarValue, Symbol, Symbols, SymbolsParser, extended_past_line_break};
use anyhow::{Context, bail};
use std::ops::Range;
use tree_sitter::Node;

/// Returns a [`LanguageParser`] for Yaml.
pub(super) fn parser() -> impl LanguageParser {
    LanguageParserImpl::new(comments_parser()).with_symbols(YamlSymbolsParser::new())
}

fn comments_parser() -> impl CommentsParser {
    let yaml_language = tree_sitter_yaml::LANGUAGE.into();
    python_style_comments_parser(&yaml_language, "comment", &["#"])
}

/// Finds the symbols of a YAML file by walking its syntax tree.
///
/// Every key and every list item is a symbol. When a file holds two or more non-empty documents,
/// each document is a root symbol indexed from 0 (`/0`, `/1`, ...) with its contents nested under
/// it. Strings are decoded, other values are kept as written. Aliases get no symbol.
struct YamlSymbolsParser {
    parser: tree_sitter::Parser,
}

impl YamlSymbolsParser {
    fn new() -> Self {
        let parser = tree_sitter_parser(&tree_sitter_yaml::LANGUAGE.into());
        Self { parser }
    }
}

impl SymbolsParser for YamlSymbolsParser {
    /// # Errors
    /// Returns an error if the file has a syntax error or has a string YAML can't decode.
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols> {
        let tree = self
            .parser
            .parse(source, None)
            .context("failed to parse syntax tree")?;
        ensure_no_syntax_error(&tree, source)?;

        // The value of each document. Documents without one, such as the empty document after a
        // trailing `---`, are left out, so they don't count toward the document count or indices.
        let contents: Vec<Node> = members(tree.root_node())
            .into_iter()
            .filter_map(|document| {
                members(document)
                    .into_iter()
                    .find(|child| matches!(child.kind(), "block_node" | "flow_node"))
            })
            .collect();
        match contents.as_slice() {
            [] => Ok(Symbols::default()),
            [content] => Walk::symbols_in(source, *content),
            documents => Ok(Walk::symbols_in_documents(source, documents)?.into()),
        }
    }
}

/// What a YAML value holds, ignoring its anchor and tag.
#[derive(Clone, Copy)]
enum Content<'tree> {
    Mapping(Node<'tree>),
    Sequence(Node<'tree>),
    Scalar(Node<'tree>, ScalarStyle),
    /// An alias, such as `*defaults`.
    Alias,
    /// Nothing, as after `key:`.
    Empty,
}

impl<'tree> Content<'tree> {
    /// What `node` holds. `node` wraps a value together with its anchor and tag.
    ///
    /// # Errors
    /// Returns an error for a node kind the grammar isn't expected to produce here.
    fn of(node: Node<'tree>) -> anyhow::Result<Self> {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            let content = match child.kind() {
                "anchor" | "tag" => continue,
                _ if child.is_extra() => continue,
                "block_mapping" | "flow_mapping" => Self::Mapping(child),
                "block_sequence" | "flow_sequence" => Self::Sequence(child),
                "plain_scalar" => Self::Scalar(child, ScalarStyle::Plain),
                "single_quote_scalar" => Self::Scalar(child, ScalarStyle::SingleQuoted),
                "double_quote_scalar" => Self::Scalar(child, ScalarStyle::DoubleQuoted),
                "block_scalar" => Self::Scalar(child, ScalarStyle::Block),
                "alias" => Self::Alias,
                other => bail!("unexpected {other} in a YAML {}", node.kind()),
            };
            return Ok(content);
        }
        Ok(Self::Empty)
    }
}

/// How a scalar is written, which decides how to decode it.
#[derive(Clone, Copy)]
enum ScalarStyle {
    Plain,
    SingleQuoted,
    DoubleQuoted,
    /// A `|` or `>` block.
    Block,
}

/// A member of a mapping or a list, whose symbols the walk still has to add.
#[derive(Clone, Copy)]
enum Member<'tree> {
    /// An entry of a mapping, such as `a: 1`.
    Entry(Node<'tree>),
    /// An item of a list, with its index.
    Item(Node<'tree>, usize),
}

/// The state of a walk over a YAML document.
struct Walk<'s, 'tree> {
    source: &'s str,
    /// The path to the last member walked. Before each member, the walk cuts it back to the path
    /// to the value that holds the member.
    path: Vec<String>,
    symbols: Vec<Symbol>,
    /// The members that still need symbols, the next one last. Each comes with the length of the
    /// path to the value that holds it.
    pending: Vec<(usize, Member<'tree>)>,
}

impl<'s, 'tree> Walk<'s, 'tree> {
    /// The symbols of everything inside `content`, a document's value in `source`, in document
    /// order.
    ///
    /// # Errors
    /// Returns an error if a string can't be decoded. The error is about the first such string.
    fn symbols_in(source: &'s str, content: Node<'tree>) -> anyhow::Result<Symbols> {
        let mut walk = Walk {
            source,
            path: Vec::new(),
            symbols: Vec::new(),
            pending: Vec::new(),
        };
        let root_content = Content::of(content)?;
        let root_is_sequence = match root_content {
            Content::Sequence(_) => true,
            Content::Mapping(_) | Content::Scalar(..) | Content::Alias | Content::Empty => false,
        };
        walk.push_members(root_content);
        walk.drain()?;
        if root_is_sequence {
            Ok(Symbols::with_sequence_root(walk.symbols))
        } else {
            Ok(Symbols::from(walk.symbols))
        }
    }

    /// The symbols of `documents`, the values of a multi-document file in `source`, indexed from
    /// 0, in document order.
    ///
    /// # Errors
    /// Returns an error if a string can't be decoded. The error is about the first such string.
    fn symbols_in_documents(
        source: &'s str,
        documents: &[Node<'tree>],
    ) -> anyhow::Result<Vec<Symbol>> {
        let mut walk = Walk {
            source,
            path: Vec::new(),
            symbols: Vec::new(),
            pending: Vec::new(),
        };
        for (index, &document) in documents.iter().enumerate() {
            walk.path.clear();
            walk.path.push(index.to_string());
            walk.add_value_symbol(document, Some(document))?;
            walk.drain()?;
        }
        Ok(walk.symbols)
    }

    /// Walks every queued member in document order.
    fn drain(&mut self) -> anyhow::Result<()> {
        // The walk keeps its own stack, as deeply nested values could overflow the call stack.
        while let Some((depth, member)) = self.pending.pop() {
            // Members come off the stack in document order. So every member walked since the
            // value that holds `member` is inside that value, and the path still starts with the
            // path to that value.
            self.path.truncate(depth);
            self.add_member_symbols(member)?;
        }
        Ok(())
    }

    /// Puts the members of `content`, the value at the current path, on `pending`.
    fn push_members(&mut self, content: Content<'tree>) {
        let depth = self.path.len();
        let first = self.pending.len();
        match content {
            Content::Mapping(mapping) => {
                for entry in members(mapping) {
                    self.pending.push((depth, Member::Entry(entry)));
                }
            }
            Content::Sequence(sequence) => {
                for (index, item) in members(sequence).into_iter().enumerate() {
                    self.pending.push((depth, Member::Item(item, index)));
                }
            }
            Content::Scalar(..) | Content::Alias | Content::Empty => {}
        }
        // The stack takes the last member first, so the members go on it in reverse.
        self.pending[first..].reverse();
    }

    /// Adds the symbols of `member`. The current path is the path to the value that holds it.
    /// The members of its value go to `pending`.
    fn add_member_symbols(&mut self, member: Member<'tree>) -> anyhow::Result<()> {
        match member {
            Member::Entry(entry) => match entry.kind() {
                "block_mapping_pair" | "flow_pair" => self.add_pair_symbol(entry),
                // A key without a value, such as `a` in `{a, b}`.
                "flow_node" => self.add_key_symbol(entry, Some(entry), None),
                other => bail!("unexpected {other} in a YAML mapping"),
            },
            Member::Item(item, index) => {
                self.path.push(index.to_string());
                match item.kind() {
                    "block_sequence_item" => {
                        self.add_value_symbol(item, members(item).first().copied())
                    }
                    "flow_node" => self.add_value_symbol(item, Some(item)),
                    // `[a: 1]` holds a mapping with one pair.
                    "flow_pair" => {
                        let range = self.written_range(item);
                        self.add_symbol(range, None);
                        self.add_pair_symbol(item)
                    }
                    other => bail!("unexpected {other} in a YAML list"),
                }
            }
        }
    }

    /// Adds a symbol for `pair`. Its value's members go to `pending`.
    fn add_pair_symbol(&mut self, pair: Node<'tree>) -> anyhow::Result<()> {
        self.add_key_symbol(
            pair,
            pair.child_by_field_name("key"),
            pair.child_by_field_name("value"),
        )
    }

    /// Adds a symbol for the entry `entry`. Its value's members go to `pending`.
    fn add_key_symbol(
        &mut self,
        entry: Node<'tree>,
        key: Option<Node<'tree>>,
        value: Option<Node<'tree>>,
    ) -> anyhow::Result<()> {
        let key = match key {
            Some(key) => Content::of(key)?,
            None => Content::Empty,
        };
        let name = match key {
            Content::Scalar(scalar, style) => self.decoded(scalar, style)?,
            // A key like `? [a, b]` can't be part of a path, so it is skipped with everything
            // under it.
            Content::Mapping(_) | Content::Sequence(_) | Content::Alias | Content::Empty => {
                return Ok(());
            }
        };
        self.path.push(name);
        self.add_value_symbol(entry, value)
    }

    /// Adds a symbol for `written` at the current path. The members of `value` go to `pending`.
    /// `value` is `None` when nothing follows the key or `-`.
    fn add_value_symbol(
        &mut self,
        written: Node<'tree>,
        value: Option<Node<'tree>>,
    ) -> anyhow::Result<()> {
        let content = match value {
            Some(value) => Content::of(value)?,
            None => Content::Empty,
        };
        let range = self.written_range(written);
        match &content {
            Content::Scalar(scalar, style) => {
                let value = ScalarValue {
                    text: self.decoded(*scalar, *style)?,
                    byte_range: scalar.byte_range(),
                };
                self.add_symbol(range, Some(value));
            }
            Content::Mapping(_) => self.add_symbol(range, None),
            Content::Sequence(_) => self.add_sequence_symbol(range),
            Content::Empty => {
                // A value that is left out has no text to point at, so its range is the point
                // where `written` ends. That is before the line break that `written_range` can add.
                let end = written.end_byte();
                let value = ScalarValue {
                    text: String::new(),
                    byte_range: end..end,
                };
                self.add_symbol(range, Some(value));
            }
            // An alias only points at content elsewhere, so it gets no symbol.
            Content::Alias => return Ok(()),
        }
        self.push_members(content);
        Ok(())
    }

    fn add_symbol(&mut self, def_byte_range: Range<usize>, value: Option<ScalarValue>) {
        self.symbols.push(Symbol {
            path: SymbolPath::from_segments(self.path.clone()),
            def_byte_ranges: vec![def_byte_range],
            value,
            is_sequence: false,
        });
    }

    fn add_sequence_symbol(&mut self, def_byte_range: Range<usize>) {
        self.symbols.push(Symbol {
            path: SymbolPath::from_segments(self.path.clone()),
            def_byte_ranges: vec![def_byte_range],
            value: None,
            is_sequence: true,
        });
    }

    /// Where `node` is written. A node on several lines also covers its last line break.
    fn written_range(&self, node: Node) -> Range<usize> {
        // tree-sitter-yaml can extend block containers past trailing comments and line breaks up
        // to the next `---` or EOF. Walking to the last non-extra child stops at the node's own
        // content.
        let mut end_node = node;
        while matches!(
            end_node.kind(),
            "block_node"
                | "block_mapping"
                | "block_sequence"
                | "block_mapping_pair"
                | "block_sequence_item"
        ) {
            let mut cursor = end_node.walk();
            let Some(last) = end_node
                .children(&mut cursor)
                .filter(|child| !child.is_extra())
                .last()
            else {
                break;
            };
            end_node = last;
        }
        let range = node.start_byte()..end_node.end_byte();
        #[expect(
            clippy::string_slice,
            reason = "tree-sitter nodes start and end on whole characters"
        )]
        if self.source[range.clone()].contains('\n') {
            extended_past_line_break(self.source, range)
        } else {
            range
        }
    }

    /// The text that `scalar` stands for.
    ///
    /// # Errors
    /// Returns an error if the scalar has an invalid escape. The error shows where it starts.
    fn decoded(&self, scalar: Node, style: ScalarStyle) -> anyhow::Result<String> {
        // The `saphyr-parser` crate was tried instead, but it decodes a scalar read on its own
        // wrongly (`v: ---` gives an empty string), and it is slower.
        let text = node_text(&scalar, self.source);
        let decoded = match style {
            ScalarStyle::Plain => Ok(folded(text)),
            ScalarStyle::SingleQuoted => Ok(folded(unquoted(text)).replace("''", "'")),
            ScalarStyle::DoubleQuoted => double_quoted_decoded(unquoted(text)),
            ScalarStyle::Block => Ok(block_scalar_decoded(self.source, scalar)),
        };
        decoded.with_context(|| {
            let position = LineIndex::new(self.source).position(scalar.start_byte());
            format!(
                "the string at line {}, column {} is not valid YAML",
                position.line, position.character
            )
        })
    }
}

/// `text` without its quotes.
fn unquoted(text: &str) -> &str {
    #[expect(clippy::string_slice, reason = "quotes are ASCII")]
    &text[1..text.len() - 1]
}

/// `text` with its lines joined the way YAML joins them: a line break becomes a space, and an
/// empty line becomes a line break.
fn folded(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    let mut folded = String::new();
    let mut empty_lines = 0;
    for (index, line) in lines.into_iter().enumerate() {
        let line = if index > 0 {
            line.trim_start_matches([' ', '\t'])
        } else {
            line
        };
        let line = if index < last {
            line.trim_end_matches([' ', '\t'])
        } else {
            line
        };
        if index > 0 {
            if line.is_empty() && index < last {
                empty_lines += 1;
                continue;
            }
            folded.push_str(&line_breaks_or_space(empty_lines));
            empty_lines = 0;
        }
        folded.push_str(line);
    }
    folded
}

/// A space, or one line break per empty line.
fn line_breaks_or_space(empty_lines: usize) -> String {
    if empty_lines == 0 {
        " ".to_string()
    } else {
        "\n".repeat(empty_lines)
    }
}

/// `text`, a double-quoted string without its quotes, with its escapes decoded and its lines
/// joined.
///
/// # Errors
/// Returns an error for an invalid escape.
fn double_quoted_decoded(text: &str) -> anyhow::Result<String> {
    let text = text.replace("\r\n", "\n");
    let mut chars = text.chars().peekable();
    let mut decoded = String::new();
    // An escaped space is kept, so trimming before a line break stops here.
    let mut escaped_end = 0;
    while let Some(char) = chars.next() {
        match char {
            '\\' => {
                match chars.next().context("a string ends in `\\`")? {
                    // An escaped line break joins lines without a space.
                    '\n' => {
                        let empty_lines = skip_line_prefixes(&mut chars);
                        decoded.push_str(&"\n".repeat(empty_lines));
                    }
                    escape => decoded.push(escaped_char(escape, &mut chars)?),
                }
                escaped_end = decoded.len();
            }
            '\n' => {
                #[expect(
                    clippy::string_slice,
                    reason = "`escaped_end` was the length of `decoded`"
                )]
                let kept = decoded[escaped_end..].trim_end_matches([' ', '\t']).len();
                decoded.truncate(escaped_end + kept);
                let empty_lines = skip_line_prefixes(&mut chars);
                decoded.push_str(&line_breaks_or_space(empty_lines));
            }
            other => decoded.push(other),
        }
    }
    Ok(decoded)
}

/// The character that the escape `escape`, the character after a backslash, stands for. Reads
/// the hex digits of `\x`, `\u` and `\U` from `chars`.
///
/// # Errors
/// Returns an error if `escape` starts no escape, or the hex digits are missing or stand for no
/// character.
fn escaped_char(escape: char, chars: &mut impl Iterator<Item = char>) -> anyhow::Result<char> {
    Ok(match escape {
        '0' => '\0',
        'a' => '\u{07}',
        'b' => '\u{08}',
        't' | '\t' => '\t',
        'n' => '\n',
        'v' => '\u{0B}',
        'f' => '\u{0C}',
        'r' => '\r',
        'e' => '\u{1B}',
        ' ' => ' ',
        '"' => '"',
        '/' => '/',
        '\\' => '\\',
        'N' => '\u{85}',
        '_' => '\u{A0}',
        'L' => '\u{2028}',
        'P' => '\u{2029}',
        'x' => hex_escape(chars, 2)?,
        'u' => hex_escape(chars, 4)?,
        'U' => hex_escape(chars, 8)?,
        other => bail!("`\\{other}` is not an escape"),
    })
}

/// Skips the indentation of the next line and any empty lines before it. Returns how many empty
/// lines were skipped.
fn skip_line_prefixes(chars: &mut std::iter::Peekable<std::str::Chars>) -> usize {
    let mut empty_lines = 0;
    loop {
        while chars.next_if(|char| matches!(char, ' ' | '\t')).is_some() {}
        if chars.next_if_eq(&'\n').is_none() {
            return empty_lines;
        }
        empty_lines += 1;
    }
}

/// The character the next `digits` hex digits stand for.
///
/// # Errors
/// Returns an error if the digits are missing or stand for no character.
fn hex_escape(chars: &mut impl Iterator<Item = char>, digits: usize) -> anyhow::Result<char> {
    let hex: String = chars.take(digits).collect();
    let code = u32::from_str_radix(&hex, 16)
        .ok()
        .filter(|_| hex.len() == digits)
        .with_context(|| format!("`{hex}` is not {digits} hex digits"))?;
    char::from_u32(code).with_context(|| format!("`{hex}` stands for no character"))
}

/// The text of a `|` or `>` block.
fn block_scalar_decoded(source: &str, scalar: Node) -> String {
    let start = scalar.start_byte();
    #[expect(
        clippy::string_slice,
        reason = "`start` is where a tree-sitter node starts"
    )]
    let header_line = source[start..]
        .split_inclusive('\n')
        .next()
        .unwrap_or_default();
    let header = BlockHeader::parse(without_line_break(header_line));
    let lines = block_lines(source, start + header_line.len(), scalar.end_byte());
    let indent = block_indent(source, start, header.extra_indent, &lines);

    // The content ends at the last line longer than the indentation.
    let content_end = lines
        .iter()
        .rposition(|line| without_line_break(line).len() > indent)
        .map_or(0, |last| last + 1);
    let (content, trailing) = lines.split_at(content_end);
    let text_lines: Vec<&str> = content
        .iter()
        .map(|line| without_line_break(line).get(indent..).unwrap_or_default())
        .collect();
    let text = match header.style {
        BlockStyle::Literal => text_lines.join("\n"),
        BlockStyle::Folded => folded_block_lines(&text_lines),
    };

    let ends_in_line_break = content.last().is_some_and(|line| line.ends_with('\n'));
    let empty_lines = trailing.iter().filter(|line| line.ends_with('\n')).count();
    header.chomping.apply(text, ends_in_line_break, empty_lines)
}

/// The header of a `|` or `>` block, such as `|-` or `>2`.
struct BlockHeader {
    style: BlockStyle,
    chomping: Chomping,
    /// How much deeper than the header's line the content is indented, if the header says.
    extra_indent: Option<usize>,
}

impl BlockHeader {
    /// Reads `header`, the first line of a block.
    fn parse(header: &str) -> Self {
        let style = if header.starts_with('|') {
            BlockStyle::Literal
        } else {
            BlockStyle::Folded
        };
        #[expect(clippy::string_slice, reason = "a header starts with `|` or `>`")]
        let indicators = header[1..]
            .split([' ', '\t', '#'])
            .next()
            .unwrap_or_default();
        let chomping = if indicators.contains('-') {
            Chomping::Strip
        } else if indicators.contains('+') {
            Chomping::Keep
        } else {
            Chomping::Clip
        };
        let extra_indent = indicators
            .chars()
            .find_map(|char| char.to_digit(10))
            .map(|digit| digit as usize);
        Self {
            style,
            chomping,
            extra_indent,
        }
    }
}

/// How a block treats the line breaks inside it.
enum BlockStyle {
    /// `|`: keeps them.
    Literal,
    /// `>`: turns most of them into spaces.
    Folded,
}

/// What to do with the line breaks at the end of a block.
enum Chomping {
    /// `-`: drop them.
    Strip,
    /// No indicator: keep one.
    Clip,
    /// `+`: keep them all.
    Keep,
}

impl Chomping {
    /// `text` with the line breaks this keeps at its end. `ends_in_line_break` says whether the
    /// last line of text has one, and `empty_lines` how many empty lines follow it.
    fn apply(&self, mut text: String, ends_in_line_break: bool, empty_lines: usize) -> String {
        match self {
            Self::Strip => {}
            Self::Clip => {
                if ends_in_line_break {
                    text.push('\n');
                }
            }
            Self::Keep => {
                if ends_in_line_break {
                    text.push('\n');
                }
                text.push_str(&"\n".repeat(empty_lines));
            }
        }
        text
    }
}

/// The lines of a block from `offset` in `source`, each with its line break. They run to the
/// block's `end` and then on through the empty lines after it, since `+` keeps those.
fn block_lines(source: &str, mut offset: usize, end: usize) -> Vec<&str> {
    let mut lines = Vec::new();
    #[expect(
        clippy::string_slice,
        reason = "`offset` is right after the header line"
    )]
    let rest = &source[offset..];
    for line in rest.split_inclusive('\n') {
        if offset >= end && !line.trim().is_empty() {
            break;
        }
        lines.push(line);
        offset += line.len();
    }
    lines
}

/// How many spaces indent the content of a block whose header starts at `start` in `source`.
/// `extra_indent` is the header's digit, if any, and `lines` are the block's lines.
fn block_indent(source: &str, start: usize, extra_indent: Option<usize>, lines: &[&str]) -> usize {
    match extra_indent {
        // The digit counts from the indentation of the header's line.
        #[expect(
            clippy::string_slice,
            reason = "`start` is where a tree-sitter node starts"
        )]
        Some(extra) => line_indent(source[..start].rsplit('\n').next().unwrap_or_default()) + extra,
        // Otherwise the first line with text sets it.
        None => lines
            .iter()
            .find(|line| !line.trim().is_empty())
            .map_or(0, |line| line_indent(line)),
    }
}

/// `line` without its line break.
fn without_line_break(line: &str) -> &str {
    line.strip_suffix('\n')
        .map_or(line, |line| line.strip_suffix('\r').unwrap_or(line))
}

/// How many spaces start `line`.
fn line_indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The lines of a `>` block, joined: a line break becomes a space, except next to a line that
/// starts with a space.
fn folded_block_lines(lines: &[&str]) -> String {
    let mut folded = String::new();
    let mut empty_lines = 0;
    let mut previous_more_indented = None;
    for line in lines {
        if line.is_empty() {
            empty_lines += 1;
            continue;
        }
        let more_indented = line.starts_with([' ', '\t']);
        let separator = match previous_more_indented {
            // Empty lines before the first text are kept.
            None => "\n".repeat(empty_lines),
            Some(false) if !more_indented => line_breaks_or_space(empty_lines),
            Some(_) => "\n".repeat(empty_lines + 1),
        };
        folded.push_str(&separator);
        folded.push_str(line);
        empty_lines = 0;
        previous_more_indented = Some(more_indented);
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::{LeafPathsError, SymbolRoot};
    use crate::{languages::Comment, position::Position};

    #[test]
    fn source_with_comments_parse_returns_every_comment() {
        let mut comments_parser = comments_parser();

        let blocks: Vec<Comment> = comments_parser
            .parse(
                r"
# This is a YAML comment
key: value  # Inline comment on a key-value pair

# Another comment
list:
  - item1  # Comment in a list
  - item2
# End of comments
## @param image.tag Bitnami Helm charts document each value this way.
",
            )
            .collect();

        assert_eq!(
            blocks,
            vec![
                Comment {
                    position_range: Position::new(2, 1)..Position::new(2, 25),
                    source_range: 1..25,
                    comment_text: "  This is a YAML comment".to_string()
                },
                Comment {
                    position_range: Position::new(3, 13)..Position::new(3, 49),
                    source_range: 38..74,
                    comment_text: "  Inline comment on a key-value pair".to_string()
                },
                Comment {
                    position_range: Position::new(5, 1)..Position::new(5, 18),
                    source_range: 76..93,
                    comment_text: "  Another comment".to_string()
                },
                Comment {
                    position_range: Position::new(7, 12)..Position::new(7, 31),
                    source_range: 111..130,
                    comment_text: "  Comment in a list".to_string()
                },
                Comment {
                    position_range: Position::new(9, 1)..Position::new(9, 18),
                    source_range: 141..158,
                    comment_text: "  End of comments".to_string()
                },
                Comment {
                    position_range: Position::new(10, 1)..Position::new(10, 70),
                    source_range: 159..228,
                    comment_text:
                        "   @param image.tag Bitnami Helm charts document each value this way."
                            .to_string()
                },
            ]
        );
    }

    /// A symbol as `(path, value, the text of its range)`.
    type DerivedSymbol = (String, Option<String>, String);

    /// The symbols `source` derives, in order.
    fn derived_symbols(source: &str) -> anyhow::Result<Vec<DerivedSymbol>> {
        Ok(parser()
            .parse_symbols(source)?
            .symbols
            .into_iter()
            .map(|symbol| {
                let [range] = symbol.def_byte_ranges.as_slice() else {
                    panic!(
                        "{} has {} ranges",
                        symbol.path,
                        symbol.def_byte_ranges.len()
                    );
                };
                (
                    symbol.path.to_string(),
                    symbol.value.map(|value| value.text),
                    source[range.clone()].to_string(),
                )
            })
            .collect())
    }

    /// The same symbols, written as string literals.
    fn expected_symbols(symbols: &[(&str, Option<&str>, &str)]) -> Vec<DerivedSymbol> {
        symbols
            .iter()
            .map(|(path, value, text)| {
                (
                    path.to_string(),
                    value.map(str::to_string),
                    text.to_string(),
                )
            })
            .collect()
    }

    /// The value of the first symbol at `path` in `source`.
    fn value_at(source: &str, path: &str) -> anyhow::Result<Option<String>> {
        Ok(derived_symbols(source)?
            .into_iter()
            .find(|(derived, _, _)| derived == path)
            .and_then(|(_, value, _)| value))
    }

    /// Where `source` writes the value of each symbol it derives, in order.
    fn value_ranges(source: &str) -> anyhow::Result<Vec<(String, Option<Range<usize>>)>> {
        Ok(parser()
            .parse_symbols(source)?
            .symbols
            .into_iter()
            .map(|symbol| {
                let range = symbol.value.map(|value| value.byte_range);
                (symbol.path.to_string(), range)
            })
            .collect())
    }

    #[test]
    fn document_with_every_yaml_shape_parse_symbols_returns_every_symbol_in_order()
    -> anyhow::Result<()> {
        let source = r#"# A comment before any key
plain: hello world
"double": "tab\there \u00e9"
'single': 'it''s'
empty:
number: 1_000
tagged: !!str 123
tag_only: !!null
anchored: &a 5
alias: *a
nested:
  key: value
list:
  # A comment takes no position
  - first
  - *a
  - name: item
flow: {x: 1, "y": [2, *a, 3]}
pairs: [k: v]
keys: {bare, j: 1}
literal: |
  line one
  line two
folded: >-
  folded
  text
multi: this is
  one line
<<: {merged: 1}
? [complex, key]
: skipped
last: end
"#;

        // <block affects="docs/symbols.md:yaml-paths">
        assert_eq!(
            derived_symbols(source)?,
            expected_symbols(&[
                ("/plain", Some("hello world"), "plain: hello world"),
                (
                    "/double",
                    Some("tab\there é"),
                    r#""double": "tab\there \u00e9""#
                ),
                ("/single", Some("it's"), "'single': 'it''s'"),
                ("/empty", Some(""), "empty:"),
                ("/number", Some("1_000"), "number: 1_000"),
                ("/tagged", Some("123"), "tagged: !!str 123"),
                ("/tag_only", Some(""), "tag_only: !!null"),
                ("/anchored", Some("5"), "anchored: &a 5"),
                ("/nested", None, "nested:\n  key: value\n"),
                ("/nested/key", Some("value"), "key: value"),
                (
                    "/list",
                    None,
                    "list:\n  # A comment takes no position\n  - first\n  - *a\n  - name: item\n"
                ),
                ("/list/0", Some("first"), "- first"),
                ("/list/2", None, "- name: item"),
                ("/list/2/name", Some("item"), "name: item"),
                ("/flow", None, r#"flow: {x: 1, "y": [2, *a, 3]}"#),
                ("/flow/x", Some("1"), "x: 1"),
                ("/flow/y", None, r#""y": [2, *a, 3]"#),
                ("/flow/y/0", Some("2"), "2"),
                ("/flow/y/2", Some("3"), "3"),
                ("/pairs", None, "pairs: [k: v]"),
                ("/pairs/0", None, "k: v"),
                ("/pairs/0/k", Some("v"), "k: v"),
                ("/keys", None, "keys: {bare, j: 1}"),
                ("/keys/bare", Some(""), "bare"),
                ("/keys/j", Some("1"), "j: 1"),
                (
                    "/literal",
                    Some("line one\nline two\n"),
                    "literal: |\n  line one\n  line two\n"
                ),
                (
                    "/folded",
                    Some("folded text"),
                    "folded: >-\n  folded\n  text\n"
                ),
                (
                    "/multi",
                    Some("this is one line"),
                    "multi: this is\n  one line\n"
                ),
                ("/<<", None, "<<: {merged: 1}"),
                ("/<</merged", Some("1"), "merged: 1"),
                ("/last", Some("end"), "last: end"),
            ])
        );
        // </block>
        Ok(())
    }

    #[test]
    fn block_and_flow_spellings_parse_symbols_derive_the_same_symbols() -> anyhow::Result<()> {
        let spellings = [
            "image:\n  tags:\n    - '1.0'\n    - latest\n",
            "image: {tags: ['1.0', latest]}\n",
            "image:\n  tags: [\"1.0\", latest]\n",
            "{image: {tags: [1.0, latest]}}\n",
        ];

        for source in spellings {
            let values: Vec<(String, Option<String>)> = derived_symbols(source)?
                .into_iter()
                .map(|(path, value, _)| (path, value))
                .collect();
            assert_eq!(
                values,
                vec![
                    ("/image".to_string(), None),
                    ("/image/tags".to_string(), None),
                    ("/image/tags/0".to_string(), Some("1.0".to_string())),
                    ("/image/tags/1".to_string(), Some("latest".to_string())),
                ],
                "{source:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn every_string_style_parse_symbols_returns_the_text_yaml_reads() -> anyhow::Result<()> {
        let cases = [
            ("v: a\n  b\n\n  c\n", "/v", "a b\nc"),
            // Only at the start of a line are these document markers.
            ("v: ---\n", "/v", "---"),
            ("v: ...\n", "/v", "..."),
            ("v: 'it''s\n  folded'\n", "/v", "it's folded"),
            (
                r#"v: "\x41\u00e9\U0001F600\N\_\t\ \"\\\/""#,
                "/v",
                "A\u{e9}\u{1F600}\u{85}\u{a0}\t \"\\/",
            ),
            (
                r#"v: "\0\a\b\n\v\f\r\e\L\P""#,
                "/v",
                "\0\u{7}\u{8}\n\u{b}\u{c}\r\u{1b}\u{2028}\u{2029}",
            ),
            ("v: \"a\\\n  b\"\n", "/v", "ab"),
            ("v: \"a\\ \n  b\"\n", "/v", "a  b"),
            ("v: \"a   \n\n  b\"\n", "/v", "a\nb"),
            ("v: |+\n  a\n\n\nw: 1\n", "/v", "a\n\n\n"),
            ("v: |-\n  a\n\nw: 1\n", "/v", "a"),
            ("v: |\n\n  a\n", "/v", "\na\n"),
            (
                "v: >\n  a\n  b\n\n    code\n  c\n",
                "/v",
                "a b\n\n  code\nc\n",
            ),
            ("v: |2\n    x\n", "/v", "  x\n"),
            ("a:\n  v: |1\n    x\n", "/a/v", " x\n"),
            ("v: |\n  a\n    \nw: 1\n", "/v", "a\n  \n"),
            ("v: |\n  a\n  \nw: 1\n", "/v", "a\n"),
            ("v: >-\n  a \nw: 1\n", "/v", "a "),
            ("v: |\r\n  a\r\n  b\r\n", "/v", "a\nb\n"),
            ("v: a\r\n  b\r\n", "/v", "a b"),
        ];

        for (source, path, expected) in cases {
            assert_eq!(
                value_at(source, path)?.as_deref(),
                Some(expected),
                "{source:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn block_scalar_at_the_end_of_a_file_without_a_line_break_parse_symbols_keeps_none()
    -> anyhow::Result<()> {
        // As in libyaml, no line break is added when the file has none.
        assert_eq!(value_at("v: |\n  a", "/v")?.as_deref(), Some("a"));
        Ok(())
    }

    #[test]
    fn scalar_values_parse_symbols_returns_correct_byte_range() -> anyhow::Result<()> {
        let source = r#"plain: hello world
"double": "tab\there"
tagged: !!str 123
literal: |
  line one
  line two
list:
  - first
"#;

        let byte_range: Vec<(String, Option<&str>)> = value_ranges(source)?
            .into_iter()
            .map(|(path, range)| (path, range.map(|range| &source[range])))
            .collect();

        assert_eq!(
            byte_range,
            vec![
                ("/plain".to_string(), Some("hello world")),
                ("/double".to_string(), Some(r#""tab\there""#)),
                ("/tagged".to_string(), Some("123")),
                ("/literal".to_string(), Some("|\n  line one\n  line two")),
                ("/list".to_string(), None),
                ("/list/0".to_string(), Some("first")),
            ]
        );
        Ok(())
    }

    #[test]
    fn keys_without_a_value_parse_symbols_returns_an_empty_range_where_each_entry_ends()
    -> anyhow::Result<()> {
        // `explicit` ends on its second line, before the line break that its definition covers.
        let source = "empty:\n? explicit\n:\n";

        assert_eq!(
            value_ranges(source)?,
            vec![
                ("/empty".to_string(), Some(6..6)),
                ("/explicit".to_string(), Some(19..19)),
            ]
        );
        Ok(())
    }

    #[test]
    fn duplicate_key_parse_symbols_returns_one_symbol_each() -> anyhow::Result<()> {
        let paths: Vec<String> = derived_symbols("v: 1\nv: 2\n")?
            .into_iter()
            .map(|(path, _, _)| path)
            .collect();

        assert_eq!(paths, vec!["/v", "/v"]);
        Ok(())
    }

    #[test]
    fn trailing_comment_after_container_parse_symbols_excludes_comment_from_range()
    -> anyhow::Result<()> {
        // A comment written after a YAML mapping or list is not part of its symbol range.
        let source = "x:\n  y: 1\n# trailing\n";

        assert_eq!(
            derived_symbols(source)?,
            expected_symbols(&[("/x", None, "x:\n  y: 1\n"), ("/x/y", Some("1"), "y: 1"),])
        );
        Ok(())
    }

    #[test]
    fn documents_without_content_parse_symbols_do_not_count() -> anyhow::Result<()> {
        // A file with one non-empty document keeps unprefixed paths even with empty or
        // comment-only documents around it.
        for source in [
            "---\nv: 1\n---\n",
            "# only a comment\n---\nv: 1\n...\n",
            "---\n# comment\n---\nv: 1\n---\n# trailing\n",
        ] {
            assert_eq!(value_at(source, "/v")?.as_deref(), Some("1"), "{source:?}");
        }
        assert_eq!(derived_symbols("")?, Vec::new());
        Ok(())
    }

    #[test]
    fn deeply_nested_flow_collections_parse_symbols_does_not_overflow_stack() -> anyhow::Result<()>
    {
        // Each level is a mapping and a list, so the paths grow with the square of the depth. This
        // depth is enough to overflow a recursive walk.
        let depth = 1_000;
        let source = format!("{}1{}", "{a: [".repeat(depth), "]}".repeat(depth));

        let symbols = parser().parse_symbols(&source)?;

        assert_eq!(symbols.symbols.len(), 2 * depth);
        Ok(())
    }

    #[test]
    fn several_documents_parse_symbols_indexes_each_document_from_zero() -> anyhow::Result<()> {
        // Two or more non-empty documents become `/0`, `/1`, ... with their contents nested under
        // them. Each document's range covers its value without `---`, `...`, or leading comments,
        // extended past the trailing line break when multiline.
        let source = "\
# leading comment
---
kind: Service
metadata:
  name: api
...
# between documents
---
kind: Rollout
# comment before next separator
---
apiVersion: v1
metadata:
  name: config
# trailing comment at end of file
";

        assert_eq!(
            derived_symbols(source)?,
            expected_symbols(&[
                ("/0", None, "kind: Service\nmetadata:\n  name: api\n"),
                ("/0/kind", Some("Service"), "kind: Service"),
                ("/0/metadata", None, "metadata:\n  name: api\n"),
                ("/0/metadata/name", Some("api"), "name: api"),
                ("/1", None, "kind: Rollout"),
                ("/1/kind", Some("Rollout"), "kind: Rollout"),
                ("/2", None, "apiVersion: v1\nmetadata:\n  name: config\n"),
                ("/2/apiVersion", Some("v1"), "apiVersion: v1"),
                ("/2/metadata", None, "metadata:\n  name: config\n"),
                ("/2/metadata/name", Some("config"), "name: config"),
            ])
        );
        Ok(())
    }

    #[test]
    fn empty_documents_in_multi_document_file_parse_symbols_are_skipped() -> anyhow::Result<()> {
        // Blank and comment-only documents between `---` markers do not take an index.
        let source = "\
---
# header comment
---
a: 1
---
---
# middle comment
---
b: 2
...
---
";

        assert_eq!(
            derived_symbols(source)?,
            expected_symbols(&[
                ("/0", None, "a: 1"),
                ("/0/a", Some("1"), "a: 1"),
                ("/1", None, "b: 2"),
                ("/1/b", Some("2"), "b: 2"),
            ])
        );
        Ok(())
    }

    #[test]
    fn scalar_and_sequence_documents_parse_symbols_work_like_list_items() -> anyhow::Result<()> {
        // Scalar documents carry their decoded value at `/0`, `/1`, ...; sequence documents nest
        // their items at `/0/0`, `/0/1`, ....
        let scalars = "---\nhello\n---\nworld\n";
        assert_eq!(
            derived_symbols(scalars)?,
            expected_symbols(&[
                ("/0", Some("hello"), "hello"),
                ("/1", Some("world"), "world"),
            ])
        );
        let scalar_ranges: Vec<(String, Option<&str>)> = value_ranges(scalars)?
            .into_iter()
            .map(|(path, range)| (path, range.map(|range| &scalars[range])))
            .collect();
        assert_eq!(
            scalar_ranges,
            vec![
                ("/0".to_string(), Some("hello")),
                ("/1".to_string(), Some("world")),
            ]
        );

        let mixed = "\
---
- a
- name: b
# trailing comment after sequence
---
|
  line one
  line two
---
!!str 123
---
!!null
---
{x: 1}
";
        assert_eq!(
            derived_symbols(mixed)?,
            expected_symbols(&[
                ("/0", None, "- a\n- name: b\n"),
                ("/0/0", Some("a"), "- a"),
                ("/0/1", None, "- name: b"),
                ("/0/1/name", Some("b"), "name: b"),
                (
                    "/1",
                    Some("line one\nline two\n"),
                    "|\n  line one\n  line two\n"
                ),
                ("/2", Some("123"), "!!str 123"),
                ("/3", Some(""), "!!null"),
                ("/4", None, "{x: 1}"),
                ("/4/x", Some("1"), "x: 1"),
            ])
        );
        Ok(())
    }

    #[test]
    fn duplicate_keys_in_multi_document_file_parse_symbols_stay_scoped_to_their_document()
    -> anyhow::Result<()> {
        // The same key in two different documents gets distinct paths, while duplicate keys inside
        // one document still share a path.
        let source = "v: 1\nv: 2\n---\nv: 3\n";
        let paths: Vec<String> = derived_symbols(source)?
            .into_iter()
            .map(|(path, _, _)| path)
            .collect();

        assert_eq!(paths, vec!["/0", "/0/v", "/0/v", "/1", "/1/v"]);
        Ok(())
    }

    #[test]
    fn multi_document_yaml_resolve_supports_indexed_paths_and_root_compound_filters()
    -> anyhow::Result<()> {
        // Multi-document manifests resolve by document index and by root-level compound filters,
        // while unprefixed keys are not found and matching several documents is ambiguous.
        let source = "\
apiVersion: v1
kind: Service
metadata:
  name: api
---
apiVersion: argoproj.io/v1alpha1
kind: Rollout
metadata:
  name: api
spec:
  replicas: 2
";
        let symbols = parser().parse_symbols(source)?;

        let value = |path: &str| -> anyhow::Result<String> {
            let symbol = symbols
                .resolve(&SymbolPath::parse(path)?)
                .map_err(|err| anyhow::anyhow!("{}", err.reason(source)))?;
            Ok(symbol.value_or_definition(source).into_owned())
        };

        assert_eq!(value("/0/kind")?, "Service");
        assert_eq!(value("/1/spec/replicas")?, "2");
        assert_eq!(
            value("/0")?,
            "apiVersion: v1\nkind: Service\nmetadata:\n  name: api\n"
        );
        assert_eq!(
            value("/~[kind=Rollout][metadata/name=api]/spec/replicas")?,
            "2"
        );

        let ambiguous = symbols
            .resolve(&SymbolPath::parse("/~[metadata/name=api]/spec/replicas")?)
            .unwrap_err();
        assert_eq!(
            ambiguous.reason(source),
            "2 items match ~[metadata/name=api], at 4:3, 9:3"
        );

        let missing = symbols
            .resolve(&SymbolPath::parse("/spec/replicas")?)
            .unwrap_err();
        assert_eq!(
            missing.reason(source),
            "symbol not found; did you mean: /1/spec/replicas"
        );
        Ok(())
    }

    #[test]
    fn invalid_string_in_later_document_parse_symbols_reports_its_file_position() {
        // An undecodable string in a later document reports its line and column in the file.
        for (source, expected) in [
            (
                "a: 1\n---\nb: \"\\ud800\"\n---\nc: \"\\U00110000\"\n",
                "the string at line 3, column 4 is not valid YAML: `d800` stands for no character",
            ),
            (
                "a: 1\n---\n\"\\ud800\"\n",
                "the string at line 3, column 1 is not valid YAML: `d800` stands for no character",
            ),
        ] {
            let err = parser().parse_symbols(source).unwrap_err();
            assert_eq!(format!("{err:#}"), expected, "{source:?}");
        }
    }

    #[test]
    fn syntax_error_parse_symbols_returns_error_with_its_position() {
        let err = parser().parse_symbols("v: [1, 2\nw: 3\n").unwrap_err();

        assert!(
            err.to_string()
                .starts_with("file has a syntax error at line "),
            "unexpected error message: {err}"
        );
    }

    #[test]
    fn escape_for_no_character_parse_symbols_returns_error_with_its_position() {
        let err = parser().parse_symbols("v: \"\\ud800\"\n").unwrap_err();

        assert_eq!(
            format!("{err:#}"),
            "the string at line 1, column 4 is not valid YAML: `d800` stands for no character"
        );
    }

    #[test]
    fn several_invalid_strings_parse_symbols_returns_error_for_the_first() {
        let source = r#"a:
  b: "\U00110000"
c: "\U00110000"
"#;

        let err = parser().parse_symbols(source).unwrap_err();

        assert_eq!(
            format!("{err:#}"),
            "the string at line 2, column 6 is not valid YAML: `00110000` stands for no character"
        );
    }

    #[test]
    fn mapping_with_sequences_parse_symbols_marks_only_sequences() -> anyhow::Result<()> {
        let mapping_symbols = parser().parse_symbols(
            r"arr: [1, 2]
empty_arr: []
block_arr:
  - a: 1
  - [x]
map: {k: 1}
empty_map: {}
",
        )?;
        assert!(
            mapping_symbols.leaf_paths(SymbolRoot::File).is_ok(),
            "root mapping has leaf paths"
        );
        let sequence_paths: Vec<String> = mapping_symbols
            .symbols
            .iter()
            .filter(|symbol| symbol.is_sequence)
            .map(|symbol| symbol.path.to_string())
            .collect();
        assert_eq!(
            sequence_paths,
            ["/arr", "/empty_arr", "/block_arr", "/block_arr/1"]
        );
        Ok(())
    }

    #[test]
    fn root_sequence_parse_symbols_marks_root_as_sequence() -> anyhow::Result<()> {
        for source in ["- a\n- b\n", "[]\n"] {
            assert_eq!(
                parser().parse_symbols(source)?.leaf_paths(SymbolRoot::File),
                Err(LeafPathsError::RootIsSequence)
            );
        }
        Ok(())
    }

    #[test]
    fn multi_document_yaml_parse_symbols_marks_only_sequence_documents() -> anyhow::Result<()> {
        // Multi-document roots are documents, not sequences, unless a document itself is a sequence.
        let multi_doc = parser().parse_symbols("---\na: 1\n---\n- x\n- y\n")?;
        assert!(
            multi_doc.leaf_paths(SymbolRoot::File).is_ok(),
            "multi-document YAML has indexed document paths"
        );
        let doc_flags: Vec<(String, bool)> = multi_doc
            .symbols
            .iter()
            .filter(|symbol| symbol.path.segments().len() == 1)
            .map(|symbol| (symbol.path.to_string(), symbol.is_sequence))
            .collect();
        assert_eq!(
            doc_flags,
            vec![("/0".to_string(), false), ("/1".to_string(), true)]
        );
        Ok(())
    }
}
