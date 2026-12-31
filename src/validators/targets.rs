//! Reads the files that references, such as those of `affects` and `same-as`, point into.

use super::ValidationContext;
use crate::fs::FileSystem;
use crate::position::{LineIndex, LineStarts};
use crate::repo_path::RepoPath;
use crate::symbols::{
    LeafPath, LeafPathsError, ResolveError, Symbol, SymbolPath, SymbolRoot, Symbols,
};
use anyhow::{Context, anyhow};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// What a reference's target resolves to, or the reason it does not resolve, such as a missing
/// block or a missing symbol. The reason is reported as the reference's violation. A failure that
/// ends the run is the `Err` of an enclosing `anyhow::Result` instead.
pub(super) type TargetResult<T> = Result<T, String>;

/// The text, line starts, symbols, and leaf paths of the files that references point into, each
/// read and derived at most once.
pub(super) struct TargetFiles<'a, Fs: FileSystem> {
    context: &'a ValidationContext,
    /// Reads the target files that are not in `context`.
    file_system: &'a Fs,
    /// The text of the target files that are not in `context`.
    contents: HashMap<RepoPath, String>,
    /// Where the lines of each target file start, to place a symbol at its line.
    line_starts: HashMap<RepoPath, LineStarts>,
    /// The symbols of every file a symbol reference points into.
    symbols: HashMap<RepoPath, Symbols>,
    /// Extracted leaf paths (or why extraction failed) for each `(file, root)`.
    leaf_paths: HashMap<(RepoPath, SymbolRoot), TargetResult<Vec<LeafPath>>>,
}

impl<'a, Fs: FileSystem> TargetFiles<'a, Fs> {
    pub(super) fn new(context: &'a ValidationContext, file_system: &'a Fs) -> Self {
        Self {
            context,
            file_system,
            contents: HashMap::new(),
            line_starts: HashMap::new(),
            symbols: HashMap::new(),
            leaf_paths: HashMap::new(),
        }
    }

    /// The text of `file`: from the validation context when the file is in it, and otherwise read
    /// through the file system.
    ///
    /// # Errors
    /// Returns an error if the file is not in the context and cannot be read.
    pub(super) fn content(&mut self, file: &RepoPath) -> anyhow::Result<&str> {
        file_content(self.context, self.file_system, &mut self.contents, file)
    }

    /// Resolves `path` among the symbols of `file`. Returns the line index of the text of `file`,
    /// together with the symbol or with the reason why no single symbol has `path`.
    ///
    /// # Errors
    /// Returns an error that shows the reference if `file` cannot be read, has no grammar, is in a
    /// language without symbols, or does not parse, or if `path` starts with a name whose
    /// definition or value can't be read reliably.
    pub(super) fn resolve_symbol(
        &mut self,
        file: &RepoPath,
        path: &SymbolPath,
    ) -> anyhow::Result<(LineIndex<'_>, TargetResult<&Symbol>)> {
        let context = || format!("failed to resolve symbol reference {file}#{path}");
        let (lines, symbols) = self.lines_and_symbols(file).with_context(context)?;
        let resolution = match symbols.resolve(path) {
            Ok(symbol) => Ok(symbol),
            // The file is as broken near the name as a data file with a syntax error is, so it
            // stops the run the same way.
            Err(ResolveError::Unreadable(unreadable)) => {
                return Err(anyhow!("{unreadable}").context(context()));
            }
            Err(
                error @ (ResolveError::NotFound { .. }
                | ResolveError::AmbiguousSymbol { .. }
                | ResolveError::MissingParent { .. }
                | ResolveError::UnmatchedFilter { .. }
                | ResolveError::AmbiguousFilter { .. }),
            ) => Err(error.reason(&lines)),
        };
        Ok((lines, resolution))
    }

    /// Extracts leaf symbol paths from `file`, relative to `root`. Returns the line index of the
    /// text of `file`, together with the leaf paths or the reason why `root` has no nested paths.
    ///
    /// # Errors
    /// Returns an error showing `file` (and `root`, when given) if `file` cannot be read, has no
    /// grammar, is in a language without symbols, does not parse, or holds an unreadable or skipped
    /// syntax error in the compared subtree.
    pub(super) fn leaf_paths(
        &mut self,
        file: &RepoPath,
        root: SymbolRoot<&SymbolPath>,
    ) -> anyhow::Result<(LineIndex<'_>, Result<&[LeafPath], &str>)> {
        let context = || match root {
            SymbolRoot::File => format!("failed to read symbol paths from {file}"),
            SymbolRoot::Symbol(path) => format!("failed to read symbol paths from {file}#{path}"),
        };
        let lines = file_lines(
            self.context,
            self.file_system,
            &mut self.contents,
            &mut self.line_starts,
            file,
        )
        .with_context(context)?;
        let cached = match self.leaf_paths.entry((file.clone(), root.cloned())) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let symbols = file_symbols(self.context, &mut self.symbols, file, lines.text())
                    .with_context(context)?;
                let result = match symbols.leaf_paths(root) {
                    Ok(leaves) => Ok(leaves),
                    Err(LeafPathsError::Unreadable(unreadable)) => {
                        return Err(anyhow!("{unreadable}").context(context()));
                    }
                    Err(
                        error @ (LeafPathsError::RootIsSequence
                        | LeafPathsError::TargetIsSequence
                        | LeafPathsError::TargetIsScalar
                        | LeafPathsError::Resolve(_)),
                    ) => Err(error.reason(&lines)),
                };
                entry.insert(result)
            }
        };
        let result = match cached {
            Ok(leaves) => Ok(leaves.as_slice()),
            Err(reason) => Err(reason.as_str()),
        };
        Ok((lines, result))
    }

    /// The line index of the text of `file`, and the symbols derived from that text.
    fn lines_and_symbols(&mut self, file: &RepoPath) -> anyhow::Result<(LineIndex<'_>, &Symbols)> {
        let lines = file_lines(
            self.context,
            self.file_system,
            &mut self.contents,
            &mut self.line_starts,
            file,
        )?;
        let symbols = file_symbols(self.context, &mut self.symbols, file, lines.text())?;
        Ok((lines, symbols))
    }
}

/// Derives and caches the symbols of `file` from `content`.
///
/// # Errors
/// Returns an error if `file` has no grammar, is in a language without symbols, or does not parse.
fn file_symbols<'c>(
    context: &ValidationContext,
    symbols: &'c mut HashMap<RepoPath, Symbols>,
    file: &RepoPath,
    content: &str,
) -> anyhow::Result<&'c Symbols> {
    match symbols.entry(file.clone()) {
        Entry::Occupied(entry) => Ok(entry.into_mut()),
        Entry::Vacant(entry) => {
            let parser = context
                .parsers
                .parser_for(file.as_path())
                .context("file format is unsupported")?;
            let parsed = parser
                .lock()
                .expect("a thread panicked while it held the parser")
                .parse_symbols(content)?;
            Ok(entry.insert(parsed))
        }
    }
}

/// The line index of the text of `file`, as [`file_content`] finds it. Where its lines start is
/// found once and kept in `line_starts`.
///
/// # Errors
/// Returns an error if the file is not in `context` and cannot be read.
fn file_lines<'c, Fs: FileSystem>(
    context: &'c ValidationContext,
    file_system: &Fs,
    contents: &'c mut HashMap<RepoPath, String>,
    line_starts: &'c mut HashMap<RepoPath, LineStarts>,
    file: &RepoPath,
) -> anyhow::Result<LineIndex<'c>> {
    let content = file_content(context, file_system, contents, file)?;
    let starts = line_starts
        .entry(file.clone())
        .or_insert_with(|| LineStarts::new(content));
    Ok(starts.index(content))
}

/// The text of `file`: from `context` when the file is in it, and otherwise read through
/// `file_system` once and kept in `contents`.
///
/// # Errors
/// Returns an error if the file is not in `context` and cannot be read.
fn file_content<'c, Fs: FileSystem>(
    context: &'c ValidationContext,
    file_system: &Fs,
    contents: &'c mut HashMap<RepoPath, String>,
    file: &RepoPath,
) -> anyhow::Result<&'c str> {
    if let Some(file_blocks) = context.blocks.get(file) {
        return Ok(&file_blocks.file_content);
    }
    match contents.entry(file.clone()) {
        Entry::Occupied(entry) => Ok(entry.into_mut()),
        Entry::Vacant(entry) => Ok(entry.insert(file_system.read_to_string(file.as_path())?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::test_utils::FakeFileSystem;
    use crate::validators::test_utils::validation_context;

    /// The error of resolving `path` in `file`, a file on the disk that holds `content`.
    fn resolve_symbol_error(file: &str, content: &str, path: &str) -> anyhow::Result<String> {
        let context = validation_context("referencing.py", "");
        let file_system =
            FakeFileSystem::new(HashMap::from([(file.to_string(), content.to_string())]));
        let mut files = TargetFiles::new(&context, &file_system);
        let err = files
            .resolve_symbol(&RepoPath::from_reference(file)?, &SymbolPath::parse(path)?)
            .unwrap_err();
        Ok(format!("{err:#}"))
    }

    #[test]
    fn file_without_a_grammar_resolve_symbol_returns_an_error_with_the_reference()
    -> anyhow::Result<()> {
        assert_eq!(
            resolve_symbol_error("VERSION", "1.2.3\n", "/x")?,
            "failed to resolve symbol reference VERSION#/x: file format is unsupported"
        );
        Ok(())
    }

    #[test]
    fn unreadable_name_resolve_symbol_returns_an_error_with_the_reference() -> anyhow::Result<()> {
        assert_eq!(
            resolve_symbol_error("consts.go", "package p\n\nconst X = (1\n", "/X")?,
            "failed to resolve symbol reference consts.go#/X: file has a syntax error at line 3, column 1 near X, and the path could resolve to the wrong value"
        );
        Ok(())
    }

    #[test]
    fn language_without_symbols_resolve_symbol_returns_an_error_with_the_reference()
    -> anyhow::Result<()> {
        let message = resolve_symbol_error("config.lua", "x = 1\n", "/x")?;
        assert!(
            message.starts_with("failed to resolve symbol reference config.lua#/x: "),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn unmatched_filter_and_missing_parent_resolve_symbol_return_violation_reasons()
    -> anyhow::Result<()> {
        let context = validation_context("referencing.py", "");
        let file_system = FakeFileSystem::new(HashMap::from([(
            "items.yaml".to_string(),
            "items:\n  - name: red\n".to_string(),
        )]));
        let mut files = TargetFiles::new(&context, &file_system);
        let (_, unmatched) = files.resolve_symbol(
            &RepoPath::from_reference("items.yaml")?,
            &SymbolPath::parse("/items/~[name=blue]")?,
        )?;
        assert_eq!(unmatched, Err("no item matches ~[name=blue]".to_string()));

        let (_, missing_parent) = files.resolve_symbol(
            &RepoPath::from_reference("items.yaml")?,
            &SymbolPath::parse("/itms/~[name=red]")?,
        )?;
        assert_eq!(missing_parent, Err("/itms not found".to_string()));
        Ok(())
    }

    #[test]
    fn repeated_leaf_paths_returns_cached_leaves() -> anyhow::Result<()> {
        let context = validation_context("referencing.py", "");
        let file_system = FakeFileSystem::new(HashMap::from([(
            "en.json".to_string(),
            r#"{"auth": {"title": "Hi"}}"#.to_string(),
        )]));
        let mut files = TargetFiles::new(&context, &file_system);
        let repo_path = RepoPath::from_reference("en.json")?;

        let first_ptr = {
            let (_, leaves) = files.leaf_paths(&repo_path, SymbolRoot::File)?;
            let leaves = leaves.expect("root mapping extracts");
            assert_eq!(leaves.len(), 1);
            leaves.as_ptr()
        };
        let (_, second) = files.leaf_paths(&repo_path, SymbolRoot::File)?;
        let second = second.expect("cached leaves extract");
        assert!(std::ptr::eq(first_ptr, second.as_ptr()));
        assert_eq!(second[0].path.to_string(), "/auth/title");
        Ok(())
    }

    #[test]
    fn repeated_leaf_paths_returns_cached_error_reason() -> anyhow::Result<()> {
        let context = validation_context("referencing.py", "");
        let file_system = FakeFileSystem::new(HashMap::from([(
            "list.json".to_string(),
            "[1, 2]".to_string(),
        )]));
        let mut files = TargetFiles::new(&context, &file_system);
        let repo_path = RepoPath::from_reference("list.json")?;

        let first_ptr = {
            let (_, result) = files.leaf_paths(&repo_path, SymbolRoot::File)?;
            let reason = result.expect_err("root list returns reason");
            assert_eq!(reason, "file root is a list and has no nested paths");
            reason.as_ptr()
        };
        let (_, second) = files.leaf_paths(&repo_path, SymbolRoot::File)?;
        let second_reason = second.expect_err("cached reason");
        assert!(std::ptr::eq(first_ptr, second_reason.as_ptr()));
        Ok(())
    }
}
