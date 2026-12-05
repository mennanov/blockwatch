//! Places in a text, as 1-based lines and characters, and how to find them from a byte offset.

use serde::Serialize;
use std::borrow::Cow;
use std::ops::Range;

/// A place in a source file.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Position {
    /// 1-based line number.
    pub(crate) line: usize,
    /// 1-based character (column) number.
    pub(crate) character: usize,
}

impl Position {
    /// Creates a position from a 1-based `line` and `character`.
    ///
    /// Callers converting from a 0-based source (tree-sitter rows/columns, diff offsets) must add
    /// one first.
    pub(crate) fn new(line: usize, character: usize) -> Self {
        Self { line, character }
    }
}

/// Finds the [`Position`] of a byte offset in a text.
///
/// It finds where the lines start once. Counting the line breaks before each offset would scan
/// the text from its start every time, which is slow for a file with many comments.
#[derive(Debug)]
pub(crate) struct LineIndex<'a> {
    text: &'a str,
    /// The byte offset where each line of `text` starts, in order.
    line_starts: Cow<'a, [usize]>,
}

impl<'a> LineIndex<'a> {
    /// Finds where the lines of `text` start, in time proportional to its length.
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            line_starts: Cow::Owned(LineStarts::new(text).starts),
        }
    }

    /// The text this indexes.
    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    /// The 1-based line number of `byte_offset` in the text, found in `O(log(lines))` time
    /// without scanning the line for its column.
    pub(crate) fn line(&self, byte_offset: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= byte_offset)
    }

    /// The position of `byte_offset` in the text.
    ///
    /// # Panics
    /// Panics if `byte_offset` is past the end of the text or not on a character boundary.
    pub(crate) fn position(&self, byte_offset: usize) -> Position {
        Position::new(
            self.line(byte_offset),
            character_column_at(self.text, byte_offset),
        )
    }

    /// The positions of the start and the end of `byte_range`.
    ///
    /// # Panics
    /// Panics if an end of `byte_range` is past the end of the text or not on a character
    /// boundary.
    pub(crate) fn range(&self, byte_range: &Range<usize>) -> Range<Position> {
        self.position(byte_range.start)..self.position(byte_range.end)
    }
}

/// Where each line of a text starts, without the text. It can be stored next to a text that is
/// owned elsewhere, so that the text is scanned for line breaks only once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LineStarts {
    /// The byte offset where each line starts, in order.
    starts: Vec<usize>,
    /// The length of the text the lines are in.
    text_len: usize,
}

impl LineStarts {
    /// Finds where the lines of `text` start, in time proportional to its length.
    pub(crate) fn new(text: &str) -> Self {
        Self {
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
            text_len: text.len(),
        }
    }

    /// The [`LineIndex`] of `text`, which must be the text these line starts were found in.
    ///
    /// # Panics
    /// Panics if `text` is longer or shorter than that text.
    pub(crate) fn index<'a>(&'a self, text: &'a str) -> LineIndex<'a> {
        assert_eq!(
            text.len(),
            self.text_len,
            "line starts of a text of {} bytes can't index a text of {} bytes",
            self.text_len,
            text.len()
        );
        LineIndex {
            text,
            line_starts: Cow::Borrowed(&self.starts),
        }
    }
}

/// The 1-based character column of `byte_offset` within its line in `text`.
pub(crate) fn character_column_at(text: &str, byte_offset: usize) -> usize {
    #[expect(
        clippy::string_slice,
        reason = "callers give an offset on a character boundary"
    )]
    let line_start = text[..byte_offset].rfind('\n').map_or(0, |i| i + 1);
    #[expect(
        clippy::string_slice,
        reason = "`line_start` is right after a `\\n` or at 0"
    )]
    let before = &text[line_start..byte_offset];
    before.chars().count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_line_text_line_returns_one_for_every_offset() {
        let text = r#"{"clé":"val","nested":{"k":1}}"#;
        let index = LineIndex::new(text);

        assert_eq!(index.line(0), 1);
        assert_eq!(index.line(4), 1);
        assert_eq!(index.line(text.len() / 2), 1);
        assert_eq!(index.line(text.len()), 1);
    }

    #[test]
    fn multiline_text_line_returns_one_based_line_number() {
        assert_eq!(LineIndex::new("").line(0), 1);

        let text = "first\ncafé\nlast";
        let index = LineIndex::new(text);

        assert_eq!(index.line(0), 1);
        assert_eq!(index.line(5), 1); // `\n` ending line 1
        assert_eq!(index.line(6), 2); // start of line 2
        assert_eq!(index.line(9), 2); // inside multibyte `é` line
        assert_eq!(index.line(11), 2); // `\n` ending line 2
        assert_eq!(index.line(12), 3); // start of line 3
        assert_eq!(index.line(text.len()), 3); // EOF
    }

    #[test]
    fn stored_line_starts_index_finds_the_same_positions_as_a_new_index() {
        let text = "first\ncafé\nlast";
        let starts = LineStarts::new(text);

        let stored = starts.index(text);

        let fresh = LineIndex::new(text);
        for offset in [0, 5, 6, 11, 12, text.len()] {
            assert_eq!(stored.position(offset), fresh.position(offset));
        }
    }

    #[test]
    #[should_panic(expected = "line starts of a text of 4 bytes can't index a text of 5 bytes")]
    fn stored_line_starts_index_of_another_text_panics() {
        let starts = LineStarts::new("a\nb\n");

        starts.index("a\nbc\n");
    }
}

#[cfg(test)]
pub(crate) mod test_utils {
    use std::ops::Range;

    /// Finds the byte range of the first occurrence of a substring within a string.
    ///
    /// # Arguments
    /// * `input` - The string to search in
    /// * `substr` - The substring to find
    pub(crate) fn substr_range(input: &str, substr: &str) -> Range<usize> {
        let pos = input.find(substr).unwrap();
        pos..(pos + substr.len())
    }
}
