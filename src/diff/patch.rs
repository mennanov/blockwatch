//! The files, hunks and lines a unified diff holds, before their paths are resolved against the
//! repository.

use std::fmt;

/// One changed file parsed from a unified diff.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct PatchedFile<'a> {
    /// How the diff refers to the file.
    pub(super) target: FileTarget<'a>,
    /// The text hunks or binary marker for this file.
    pub(super) kind: PatchedFileKind<'a>,
}

/// How a diff entry refers to the file it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum FileTarget<'a> {
    /// Source and target header paths, such as `("a/foo.rs", "b/foo.rs")` or
    /// `("/dev/null", "b/new.png")`. The target is never `/dev/null`.
    Header { source: &'a str, target: &'a str },
    /// A repository-relative path with no diff prefix, from Mercurial's
    /// `Binary file <path> has changed` line when no `diff --git` line came before it. Mercurial
    /// prints the same line for a deleted file, so the path may not exist.
    RepoRelative(&'a str),
}

/// What a diff carries for one file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum PatchedFileKind<'a> {
    /// Unified diff text hunks. Empty when `---`/`+++` headers have no hunks, such as a newly
    /// created empty file.
    Text(Vec<Hunk<'a>>),
    /// A binary file change with no line-level hunks.
    Binary,
}

/// One `@@ -s[,sl] +t[,tl] @@` hunk of a text diff.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Hunk<'a> {
    /// 1-based starting line in the target file, or 0 for an empty target.
    pub(super) target_start: usize,
    /// Number of target-file lines the hunk covers.
    pub(super) target_length: usize,
    /// Lines in the hunk, in diff order.
    pub(super) lines: Vec<HunkLine<'a>>,
}

/// One line inside a [`Hunk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum HunkLine<'a> {
    /// A line added to the target file, with its 1-based target line number.
    Added { line_no: usize, text: &'a str },
    /// A line removed from the source file.
    Removed { text: &'a str },
    /// An unchanged context line, with its 1-based target line number.
    Context { line_no: usize },
}

/// Why a unified diff failed to parse. `line` is the 1-based line of the diff, and `file` is the
/// target path as the diff writes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum ParseError {
    /// Input carries ANSI color escapes (e.g. `git diff --color=always`).
    AnsiColorEscapes,
    /// Non-empty input contains no recognized diff header.
    NotAUnifiedDiff,
    /// A `--- ` header had no matching `+++ ` header before the next section or EOF.
    SourceWithoutTarget { line: usize },
    /// A `+++ ` header appeared with no preceding `--- ` header.
    TargetWithoutSource { line: usize },
    /// An `@@ ...` hunk header could not be parsed or had invalid line ranges.
    InvalidHunkHeader { line: usize },
    /// An `@@ ... @@` hunk header appeared with no preceding `--- ` and `+++ ` headers.
    UnexpectedHunk { line: usize },
    /// A `GIT binary patch` appeared with no preceding `diff --git` header.
    UnexpectedBinaryPatch { line: usize },
    /// A `GIT binary patch` had no `literal` or `delta` stanza following it.
    TruncatedBinaryPatch { line: usize },
    /// The input ended before the last hunk had all of its source and target lines. A last hunk
    /// that misses only trailing context lines is not an error.
    TruncatedHunk { line: usize, file: String },
    /// A line inside a hunk did not start with `+`, `-`, a space or `\`.
    UnexpectedHunkLine { line: usize, file: String },
    /// A hunk had more source or target lines than its `@@` header counts.
    HunkLongerThanHeader { line: usize, file: String },
    /// A `diff --git` or `Binary files … differ` line could not be split into two paths.
    UnparseableHeader { line: usize },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnsiColorEscapes => write!(
                f,
                "stdin carries ANSI color escapes, which cannot be parsed as a diff. Turn off \
                 color in the tool that writes the diff"
            ),
            Self::NotAUnifiedDiff => write!(
                f,
                "stdin is not a unified diff: no line starts with `diff --git `, `--- `, \
                 `Binary files ` or `Binary file `"
            ),
            Self::SourceWithoutTarget { line } => write!(
                f,
                "diff line {line}: the `--- ` line has no `+++ ` line after it"
            ),
            Self::TargetWithoutSource { line } => write!(
                f,
                "diff line {line}: the `+++ ` line has no `--- ` line before it"
            ),
            Self::InvalidHunkHeader { line } => write!(
                f,
                "diff line {line}: invalid `@@` line. Expected `@@ -<start>,<count> \
                 +<start>,<count> @@`, where a non-empty range starts at line 1 or later"
            ),
            Self::UnexpectedHunk { line } => write!(
                f,
                "diff line {line}: the `@@` line has no `--- ` and `+++ ` lines before it"
            ),
            Self::UnexpectedBinaryPatch { line } => write!(
                f,
                "diff line {line}: `GIT binary patch` has no `diff --git` line before it"
            ),
            Self::TruncatedBinaryPatch { line } => write!(
                f,
                "diff line {line}: `GIT binary patch` has no `literal` or `delta` line after it. \
                 The diff looks cut off: pipe it in unchanged"
            ),
            Self::TruncatedHunk { line, file } => write!(
                f,
                "diff line {line}: the diff ends before the last hunk of {file} has all the lines \
                 its `@@` line counts. The diff looks cut off: pipe it in unchanged"
            ),
            Self::UnexpectedHunkLine { line, file } => write!(
                f,
                "diff line {line}: a line in a hunk of {file} does not start with `+`, `-`, a \
                 space or `\\`. Either the hunk has fewer lines than its `@@` line counts, or the \
                 diff was edited: pipe it in unchanged"
            ),
            Self::HunkLongerThanHeader { line, file } => write!(
                f,
                "diff line {line}: a hunk of {file} has more lines than its `@@` line counts. \
                 The diff was edited: fix the counts in the `@@` line, or pipe the diff in \
                 unchanged"
            ),
            Self::UnparseableHeader { line } => write!(
                f,
                "diff line {line}: cannot tell where the first path ends, because both paths hold \
                 spaces"
            ),
        }
    }
}

impl std::error::Error for ParseError {}
