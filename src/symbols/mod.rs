//! Derives the symbols of a file: the elements a symbol reference can address.

mod leaf_paths;
mod path;
mod resolve;
mod tree;

pub(crate) use leaf_paths::{LeafPath, LeafPathsError, SymbolRoot};
pub(crate) use path::SymbolPath;
pub(crate) use resolve::ResolveError;
pub(crate) use tree::{NodeId, ScalarValue, Symbol, Symbols, SymbolsBuilder};

use std::ops::Range;

/// `range` extended to just after the line break that ends its last line in `source`, or to the
/// end of `source` when no line break follows.
///
/// # Panics
/// Panics if `range` does not end on a character of `source`.
pub(crate) fn extended_past_line_break(source: &str, range: Range<usize>) -> Range<usize> {
    // `LineChanges::touches` places a deleted line at the start of the line after it. Ending
    // after the line break puts that point inside the range, so deleting the last line of a
    // symbol counts as touching it.
    #[expect(
        clippy::string_slice,
        reason = "parsers give symbol ranges of whole characters"
    )]
    let end = source[range.end..]
        .find('\n')
        .map_or(source.len(), |offset| range.end + offset + 1);
    range.start..end
}

/// Derives the addressable symbols of one language's source files.
pub(crate) trait SymbolsParser: Send + Sync {
    /// Derives all the addressable symbols in `source`, and the names a reference must not
    /// resolve in it.
    ///
    /// # Errors
    /// Returns an error if no symbol of `source` can be derived reliably, such as when a data file
    /// has a syntax error. The error mentions the position of the problem when there is one.
    fn parse(&mut self, source: &str) -> anyhow::Result<Symbols>;
}

#[cfg(test)]
pub(crate) mod test_utils {
    pub(crate) use super::path::test_utils::key_path;
}
