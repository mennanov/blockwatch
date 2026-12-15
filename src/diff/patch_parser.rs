//! Parses a unified diff into the files, hunks and lines it changes.
//!
//! Understands standard unified diffs (`---`/`+++` with `@@` hunks), Git-extended headers
//! (`diff --git`, `deleted file mode`, `rename`/`copy`, `Binary files … differ`,
//! `GIT binary patch`), standalone `Binary files … differ` lines from `diff -ru`, and Mercurial's
//! `Binary file … has changed` lines.

use super::patch::{FileTarget, Hunk, HunkLine, ParseError, PatchedFile, PatchedFileKind};
use super::target_path::DEV_NULL;
use winnow::Result as PResult;
use winnow::ascii::dec_uint;
use winnow::combinator::{alt, delimited, opt, preceded, repeat};
use winnow::prelude::*;
use winnow::token::{any, rest, take_while};

/// Parses `input` into every text or binary file it changes, in diff order.
///
/// Leaves out a file the diff deletes: one under `deleted file mode`, one with a `/dev/null`
/// target, or one whose only hunk leaves it empty (`+0,0`). A [`FileTarget::RepoRelative`] entry
/// may still be a deleted file, because plain Mercurial writes the same line for one. Returns no
/// files for empty or whitespace-only input.
///
/// # Errors
/// Returns [`ParseError`] if `input` holds no diff header, or has a malformed header or hunk.
pub(super) fn parse_patch(input: &str) -> Result<Vec<PatchedFile<'_>>, ParseError> {
    ParserState::new(input).run()
}

/// What one line outside a hunk body starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind<'a> {
    GitDiff(&'a str),
    OtherDiff,
    SourceFile(&'a str),
    TargetFile(&'a str),
    Hunk(Option<HunkHeader>),
    GitBinaryPatch,
    BinaryFilesDiffer(&'a str),
    BinaryFileChanged(&'a str),
    Other,
}

/// A `diff --git <rest>` line and the extended header lines after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GitHeader<'a> {
    rest: &'a str,
    /// 1-based line of the `diff --git` line.
    line: usize,
    deleted: bool,
    /// The path of a `rename from` or `copy from` line.
    source_hint: Option<&'a str>,
    /// The path of a `rename to` or `copy to` line.
    target_hint: Option<&'a str>,
}

impl<'a> GitHeader<'a> {
    /// The source and target paths of the `diff --git` line. Returns `None` when both paths hold
    /// spaces and no rename or copy line shows where they split.
    fn paths(&self) -> Option<(&'a str, &'a str)> {
        split_path_pair(self.rest, " ", self.source_hint, self.target_hint)
    }
}

/// One extended header line after a `diff --git` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtendedHeader<'a> {
    DeletedFile,
    /// The path of a `rename from` or `copy from` line.
    From(&'a str),
    /// The path of a `rename to` or `copy to` line.
    To(&'a str),
    /// Any other line, such as `index …` or `similarity index …`.
    Other,
}

/// A text file entry collecting hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TextFile<'a> {
    source: &'a str,
    target: &'a str,
    hunks: Vec<Hunk<'a>>,
}

impl<'a> TextFile<'a> {
    /// The finished entry. Returns `None` when the diff deletes the file.
    fn into_patched_file(self) -> Option<PatchedFile<'a>> {
        // Only an empty target starts at line 0.
        let empties_file = match self.hunks.as_slice() {
            [hunk] => hunk.target_start == 0,
            _ => false,
        };
        (self.target != DEV_NULL && !empties_file).then_some(PatchedFile {
            target: FileTarget::Header {
                source: self.source,
                target: self.target,
            },
            kind: PatchedFileKind::Text(self.hunks),
        })
    }
}

/// The lines of a diff, without their `\n` or `\r\n` endings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lines<'a> {
    rest: &'a str,
    /// 1-based number of the line returned last, or 0 before the first.
    line_no: usize,
}

impl<'a> Lines<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            rest: input,
            line_no: 0,
        }
    }

    /// Consumes the next line and returns what `parse` makes of it. Consumes nothing and returns
    /// `None` when there is no next line or `parse` returns `None`.
    fn next_if_map<T>(&mut self, parse: impl FnOnce(&'a str) -> Option<T>) -> Option<T> {
        let mut ahead = self.clone();
        let parsed = parse(ahead.next()?)?;
        *self = ahead;
        Some(parsed)
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() {
            return None;
        }
        let (line, rest) = self.rest.split_once('\n').unwrap_or((self.rest, ""));
        self.rest = rest;
        self.line_no += 1;
        Some(line.strip_suffix('\r').unwrap_or(line))
    }
}

/// Cursor and accumulated state for one pass over a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParserState<'a> {
    lines: Lines<'a>,
    files: Vec<PatchedFile<'a>>,
    git_header: Option<GitHeader<'a>>,
    /// Source path and 1-based line number from a `--- ` header waiting for `+++ `.
    pending_source: Option<(&'a str, usize)>,
    current_text: Option<TextFile<'a>>,
    saw_non_whitespace: bool,
    saw_header: bool,
}

impl<'a> ParserState<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            lines: Lines::new(input),
            files: Vec::new(),
            git_header: None,
            pending_source: None,
            current_text: None,
            saw_non_whitespace: false,
            saw_header: false,
        }
    }

    fn run(mut self) -> Result<Vec<PatchedFile<'a>>, ParseError> {
        while let Some(line) = self.lines.next() {
            self.step(line)?;
        }
        self.finish_text_entry()?;
        if self.saw_non_whitespace && !self.saw_header {
            return Err(ParseError::NotAUnifiedDiff);
        }
        Ok(self.files)
    }

    fn step(&mut self, line: &'a str) -> Result<(), ParseError> {
        if line.starts_with('\x1b') {
            return Err(ParseError::AnsiColorEscapes);
        }
        if !line.trim().is_empty() {
            self.saw_non_whitespace = true;
        }
        match classify_line(line) {
            LineKind::GitDiff(rest) => {
                self.finish_text_entry()?;
                self.saw_header = true;
                let line = self.lines.line_no;
                self.git_header = Some(read_git_header(rest, line, &mut self.lines));
            }
            LineKind::OtherDiff => {
                self.finish_text_entry()?;
                self.git_header = None;
            }
            LineKind::SourceFile(source) => {
                self.finish_text_entry()?;
                self.saw_header = true;
                self.git_header = None;
                self.pending_source = Some((source, self.lines.line_no));
            }
            LineKind::TargetFile(target) => self.start_target_file(target)?,
            LineKind::Hunk(header) => self.read_hunk(header)?,
            LineKind::GitBinaryPatch => self.handle_git_binary_patch()?,
            LineKind::BinaryFilesDiffer(rest) => {
                self.saw_header = true;
                self.handle_binary_files_differ(rest)?;
            }
            LineKind::BinaryFileChanged(path) => {
                self.saw_header = true;
                self.handle_binary_file_changed(path)?;
            }
            LineKind::Other => {}
        }
        Ok(())
    }

    fn finish_text_entry(&mut self) -> Result<(), ParseError> {
        if let Some((_, line)) = self.pending_source.take() {
            return Err(ParseError::SourceWithoutTarget { line });
        }
        if let Some(text_file) = self.current_text.take() {
            self.files.extend(text_file.into_patched_file());
        }
        Ok(())
    }

    fn push_binary(&mut self, target: FileTarget<'a>) {
        self.files.push(PatchedFile {
            target,
            kind: PatchedFileKind::Binary,
        });
    }

    /// Pushes the binary file that the `diff --git` section of `header` changes, unless the
    /// section deletes it. The paths come from `header`, or from `fallback` when the header can't
    /// be split.
    fn push_git_binary(
        &mut self,
        header: GitHeader<'a>,
        fallback: Option<(&'a str, &'a str)>,
    ) -> Result<(), ParseError> {
        if header.deleted {
            return Ok(());
        }
        let (source, target) = header
            .paths()
            .or(fallback)
            .ok_or(ParseError::UnparseableHeader { line: header.line })?;
        self.push_binary(FileTarget::Header { source, target });
        Ok(())
    }

    fn start_target_file(&mut self, target: &'a str) -> Result<(), ParseError> {
        let Some((source, _)) = self.pending_source.take() else {
            return Err(ParseError::TargetWithoutSource {
                line: self.lines.line_no,
            });
        };
        self.current_text = Some(TextFile {
            source,
            target,
            hunks: Vec::new(),
        });
        Ok(())
    }

    fn read_hunk(&mut self, header: Option<HunkHeader>) -> Result<(), ParseError> {
        let line = self.lines.line_no;
        let Some(text_file) = self.current_text.as_mut() else {
            return Err(ParseError::UnexpectedHunk { line });
        };
        let header = header.ok_or(ParseError::InvalidHunkHeader { line })?;
        let hunk = parse_hunk(header, text_file.target, &mut self.lines)?;
        text_file.hunks.push(hunk);
        Ok(())
    }

    fn handle_git_binary_patch(&mut self) -> Result<(), ParseError> {
        self.finish_text_entry()?;
        let line = self.lines.line_no;
        let header = self
            .git_header
            .take()
            .ok_or(ParseError::UnexpectedBinaryPatch { line })?;
        if !skip_git_binary_patch(&mut self.lines) {
            return Err(ParseError::TruncatedBinaryPatch { line });
        }
        self.push_git_binary(header, None)
    }

    fn handle_binary_files_differ(&mut self, rest: &'a str) -> Result<(), ParseError> {
        self.finish_text_entry()?;
        let header = self.git_header.take();
        if rest
            .strip_suffix(DEV_NULL)
            .is_some_and(|source| source.ends_with(" and "))
        {
            return Ok(());
        }
        let paths = split_binary_files_paths(rest);
        match header {
            // `diff --git a/dir one/x b/dir two/y` has no rename lines to show where its paths
            // split, but this line splits them on ` and `.
            Some(header) => self.push_git_binary(header, paths),
            None => {
                let (source, target) = paths.ok_or(ParseError::UnparseableHeader {
                    line: self.lines.line_no,
                })?;
                self.push_binary(FileTarget::Header { source, target });
                Ok(())
            }
        }
    }

    fn handle_binary_file_changed(&mut self, path: &'a str) -> Result<(), ParseError> {
        self.finish_text_entry()?;
        match self.git_header.take() {
            Some(header) => self.push_git_binary(header, None),
            None => {
                self.push_binary(FileTarget::RepoRelative(path));
                Ok(())
            }
        }
    }
}

/// Classifies one top-level line outside a hunk body.
fn classify_line(line: &str) -> LineKind<'_> {
    if let Some(rest) = line.strip_prefix("diff --git ") {
        LineKind::GitDiff(rest)
    } else if line.starts_with("diff ") {
        LineKind::OtherDiff
    } else if let Some(source) = parse_file_header("--- ", line) {
        LineKind::SourceFile(source)
    } else if let Some(target) = parse_file_header("+++ ", line) {
        LineKind::TargetFile(target)
    } else if line.starts_with("@@ ") {
        LineKind::Hunk(parse_hunk_header(line))
    } else if line == "GIT binary patch" {
        LineKind::GitBinaryPatch
    } else if let Some(rest) = line
        .strip_prefix("Binary files ")
        .and_then(|s| s.strip_suffix(" differ"))
        .filter(|rest| !rest.is_empty())
    {
        LineKind::BinaryFilesDiffer(rest)
    } else if let Some(path) = line
        .strip_prefix("Binary file ")
        .and_then(|s| s.strip_suffix(" has changed"))
        .filter(|path| !path.is_empty())
    {
        LineKind::BinaryFileChanged(path)
    } else {
        LineKind::Other
    }
}

/// Reads the extended header lines that follow the `diff --git <rest>` line at `line`. They end
/// at the first line that starts something else, such as `--- ` or `Binary files `.
fn read_git_header<'a>(rest: &'a str, line: usize, lines: &mut Lines<'a>) -> GitHeader<'a> {
    let mut deleted = false;
    let mut source_hint = None;
    let mut target_hint = None;
    while let Some(extended) = lines.next_if_map(|line| {
        (classify_line(line) == LineKind::Other).then(|| parse_extended_header(line))
    }) {
        match extended {
            ExtendedHeader::DeletedFile => deleted = true,
            ExtendedHeader::From(path) => source_hint = Some(path),
            // An empty path can't show where the header splits.
            ExtendedHeader::To(path) => target_hint = Some(path).filter(|p| !p.is_empty()),
            ExtendedHeader::Other => {}
        }
    }
    GitHeader {
        rest,
        line,
        deleted,
        source_hint,
        target_hint,
    }
}

/// Parses one extended header line.
fn parse_extended_header(line: &str) -> ExtendedHeader<'_> {
    if line.starts_with("deleted file mode ") {
        ExtendedHeader::DeletedFile
    } else if let Some(from) = line
        .strip_prefix("rename from ")
        .or_else(|| line.strip_prefix("copy from "))
    {
        ExtendedHeader::From(from)
    } else if let Some(to) = line
        .strip_prefix("rename to ")
        .or_else(|| line.strip_prefix("copy to "))
    {
        ExtendedHeader::To(to)
    } else {
        ExtendedHeader::Other
    }
}

/// Splits the `<source> and <target>` part of a `Binary files <source> and <target> differ`
/// line. Returns `None` when the split is ambiguous or a path is empty.
fn split_binary_files_paths(rest: &str) -> Option<(&str, &str)> {
    // `/dev/null` holds no ` and `, so an added file's target starts right after it.
    match rest
        .strip_prefix(DEV_NULL)
        .and_then(|after| after.strip_prefix(" and "))
    {
        Some(target) => (!target.is_empty()).then_some((DEV_NULL, target)),
        None => split_path_pair(rest, " and ", None, None),
    }
}

/// Parses a `--- <path>[\t<timestamp>]` or `+++ <path>[\t<timestamp>]` header line. Returns
/// `None` when `line` lacks `prefix` or the path is empty.
fn parse_file_header<'a>(prefix: &str, line: &'a str) -> Option<&'a str> {
    let header = line.strip_prefix(prefix)?;
    let path = header
        .split_once('\t')
        .map_or(header, |(path, _timestamp)| path);
    (!path.is_empty()).then_some(path)
}

/// The line ranges from a `@@ -s[,sl] +t[,tl] @@` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct HunkHeader {
    source_length: usize,
    target_start: usize,
    target_length: usize,
}

/// Parses `@@ -<src_start>[,<src_len>] +<dst_start>[,<dst_len>] @@...` from one line, rejecting
/// invalid 0-based non-empty ranges or ranges that would overflow `usize` line numbers.
fn parse_hunk_header(line: &str) -> Option<HunkHeader> {
    let header = (
        preceded("@@ -", hunk_range),
        preceded(" +", hunk_range),
        " @@",
        rest,
    )
        .map(
            |((_, source_length), (target_start, target_length), _, _)| HunkHeader {
                source_length,
                target_start,
                target_length,
            },
        )
        .parse(line)
        .ok()?;
    if header.target_length > 0 && header.target_start == 0 {
        return None;
    }
    header
        .target_start
        .checked_add(header.target_length.max(1))?;
    Some(header)
}

/// Parses `<start>[,<length>]`. An omitted length means 1 line.
fn hunk_range(input: &mut &str) -> PResult<(usize, usize)> {
    (
        dec_uint,
        opt(preceded(',', dec_uint)).map(|len| len.unwrap_or(1)),
    )
        .parse_next(input)
}

/// One parsed line inside a hunk body, before discarding `\ No newline` markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedHunkLine<'a> {
    Line(HunkLine<'a>),
    NoNewline,
}

/// Parses the body lines of a hunk of `file` whose header was just read, plus any trailing
/// `\ No newline` marker.
fn parse_hunk<'a>(
    header: HunkHeader,
    file: &str,
    lines: &mut Lines<'a>,
) -> Result<Hunk<'a>, ParseError> {
    let mut hunk_lines = Vec::new();
    let mut source_seen = 0usize;
    let mut target_seen = 0usize;
    let mut target_line_no = header.target_start;

    while source_seen < header.source_length || target_seen < header.target_length {
        let Some(raw_line) = lines.next() else {
            // Tools that trim trailing whitespace, such as `$(…)` in a shell, drop the blank
            // context lines that end the last hunk. Missing context lines change no line of the
            // file, and only they shorten both sides by the same count.
            if header.source_length - source_seen == header.target_length - target_seen {
                break;
            }
            return Err(ParseError::TruncatedHunk {
                line: lines.line_no,
                file: file.to_owned(),
            });
        };
        if raw_line.starts_with('\x1b') {
            return Err(ParseError::AnsiColorEscapes);
        }
        let parsed = parse_hunk_line(raw_line, target_line_no).ok_or_else(|| {
            ParseError::UnexpectedHunkLine {
                line: lines.line_no,
                file: file.to_owned(),
            }
        })?;
        match parsed {
            ParsedHunkLine::Line(line) => {
                match line {
                    HunkLine::Added { .. } => {
                        target_seen += 1;
                        target_line_no += 1;
                    }
                    HunkLine::Removed { .. } => {
                        source_seen += 1;
                    }
                    HunkLine::Context { .. } => {
                        source_seen += 1;
                        target_seen += 1;
                        target_line_no += 1;
                    }
                }
                if source_seen > header.source_length || target_seen > header.target_length {
                    return Err(ParseError::HunkLongerThanHeader {
                        line: lines.line_no,
                        file: file.to_owned(),
                    });
                }
                hunk_lines.push(line);
            }
            ParsedHunkLine::NoNewline => {}
        }
    }

    // A `\ No newline at end of file` marker for the hunk's final line sits right after the
    // counted lines, so consume it as part of this hunk.
    let _ = lines.next_if_map(|line| line.starts_with('\\').then_some(line));
    // A changed line right after the counted lines means the header's counts are too small.
    // Skipping it would leave that change unchecked.
    if lines
        .next_if_map(|line| continues_hunk(line).then_some(line))
        .is_some()
    {
        return Err(ParseError::HunkLongerThanHeader {
            line: lines.line_no,
            file: file.to_owned(),
        });
    }

    Ok(Hunk {
        target_start: header.target_start,
        target_length: header.target_length,
        lines: hunk_lines,
    })
}

/// Whether `line` reads as an added, removed or context line of a hunk. `--- ` starts the next
/// file of a plain diff, and `-- ` starts the signature of a `git format-patch` mail.
fn continues_hunk(line: &str) -> bool {
    line.starts_with(['+', '-', ' ']) && !line.starts_with("--- ") && line.trim_end() != "--"
}

/// Parses one line inside a hunk body. Returns `None` for a line that does not start with `+`,
/// `-`, a space or `\`.
fn parse_hunk_line(raw_line: &str, target_line_no: usize) -> Option<ParsedHunkLine<'_>> {
    let context = ParsedHunkLine::Line(HunkLine::Context {
        line_no: target_line_no,
    });
    if raw_line.is_empty() {
        // A blank context line whose trailing space was stripped.
        return Some(context);
    }
    match raw_line.split_at_checked(1)? {
        ("+", text) => Some(ParsedHunkLine::Line(HunkLine::Added {
            line_no: target_line_no,
            text,
        })),
        ("-", text) => Some(ParsedHunkLine::Line(HunkLine::Removed { text })),
        (" ", _) => Some(context),
        ("\\", _) => Some(ParsedHunkLine::NoNewline),
        _ => None,
    }
}

/// Consumes all `literal`/`delta` base85 stanzas that follow a `GIT binary patch` line.
/// Returns `true` if at least one stanza was present.
fn skip_git_binary_patch(lines: &mut Lines<'_>) -> bool {
    let mut saw_stanza = false;
    while skip_binary_patch_stanza(lines) {
        saw_stanza = true;
    }
    saw_stanza
}

/// Consumes one `literal <n>` or `delta <n>` stanza and its base85 lines. Returns `false` when
/// the next line does not start a stanza.
fn skip_binary_patch_stanza(lines: &mut Lines<'_>) -> bool {
    if lines
        .next_if_map(|line| is_binary_patch_stanza_header(line).then_some(line))
        .is_none()
    {
        return false;
    }
    // Git base85 lines never contain spaces; stopping on one avoids eating the next diff header
    // when a hand-written patch omits the blank line after a stanza.
    while let Some(line) = lines.next_if_map(|line| (!line.contains(' ')).then_some(line)) {
        if line.is_empty() {
            break;
        }
    }
    true
}

fn is_binary_patch_stanza_header(line: &str) -> bool {
    line.strip_prefix("literal ")
        .or_else(|| line.strip_prefix("delta "))
        .is_some_and(|size| !size.is_empty() && size.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Splits `<source><sep><target>` into `(source, target)`, handling C-style quoted paths, spaces,
/// and optional `rename`/`copy` path hints.
fn split_path_pair<'a>(
    rest_text: &'a str,
    sep: &str,
    source_hint: Option<&str>,
    target_hint: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    if rest_text.starts_with('"') {
        return split_quoted_source(rest_text, sep);
    }
    rest_text
        .ends_with('"')
        .then(|| split_quoted_target(rest_text, sep))
        .flatten()
        .or_else(|| split_with_hints(rest_text, sep, source_hint, target_hint))
        .or_else(|| split_midpoint(rest_text, sep))
        .or_else(|| split_single_sep(rest_text, sep))
}

/// Splits `"<source>"<sep><target>` by consuming the balanced quoted token first.
fn split_quoted_source<'a>(rest_text: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    let (source, target) = (quoted_token, preceded(sep, rest)).parse(rest_text).ok()?;
    (!target.is_empty()).then_some((source, target))
}

/// Splits `<source><sep>"<target>"`. An unquoted source never holds `"`, so the first `"` opens
/// the target.
fn split_quoted_target<'a>(rest_text: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    let quote_pos = rest_text.find('"')?;
    let (before_quote, target) = rest_text.split_at_checked(quote_pos)?;
    let source = before_quote.strip_suffix(sep)?;
    (!source.is_empty()).then_some((source, target))
}

/// Splits an unquoted rename or copy header using its `rename to`/`copy to` target hint.
fn split_with_hints<'a>(
    rest_text: &'a str,
    sep: &str,
    source_hint: Option<&str>,
    target_hint: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let to = target_hint?;
    let before_to = rest_text.strip_suffix(to)?;
    let (source, _target_prefix) = before_to.rsplit_once(sep)?;
    if !source_hint.is_none_or(|from| source.ends_with(from)) {
        return None;
    }
    let (_, target) = rest_text.split_at_checked(source.len() + sep.len())?;
    (!source.is_empty() && !target.is_empty()).then_some((source, target))
}

/// Splits an unquoted same-path entry where both sides have equal length, so `sep` sits in the
/// middle (e.g. `a/a and b.png b/a and b.png` or unprefixed `img.png img.png`).
fn split_midpoint<'a>(rest_text: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    if rest_text.len() <= sep.len() || !(rest_text.len() - sep.len()).is_multiple_of(2) {
        return None;
    }
    let mid = (rest_text.len() - sep.len()) / 2;
    let (left, after_left) = rest_text.split_at_checked(mid)?;
    let right = after_left.strip_prefix(sep)?;
    (left == right || same_tail_after_prefix(left, right)).then_some((left, right))
}

/// Splits `<left><sep><right>` when `sep` appears only once (e.g. asymmetric custom prefixes or
/// differing paths without spaces).
fn split_single_sep<'a>(rest_text: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    let (left, right) = rest_text.split_once(sep)?;
    (!right.contains(sep) && !left.is_empty() && !right.is_empty()).then_some((left, right))
}

/// Consumes a C-style double-quoted token, returning the raw slice including its quotes.
fn quoted_token<'a>(input: &mut &'a str) -> PResult<&'a str> {
    delimited(
        '"',
        repeat::<_, _, (), _, _>(
            0..,
            alt((
                preceded('\\', any).void(),
                take_while(1.., |c: char| c != '"' && c != '\\').void(),
            )),
        ),
        '"',
    )
    .take()
    .parse_next(input)
}

/// Whether `left` and `right` have the same path after their first `/`.
fn same_tail_after_prefix(left: &str, right: &str) -> bool {
    left.split_once('/')
        .zip(right.split_once('/'))
        .is_some_and(|((_, a), (_, b))| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A changed binary file whose header lists `source` and `target`.
    fn binary_entry<'a>(source: &'a str, target: &'a str) -> PatchedFile<'a> {
        PatchedFile {
            target: FileTarget::Header { source, target },
            kind: PatchedFileKind::Binary,
        }
    }

    /// The `old` to `new` rewrite of line 1 of `a/file.txt`.
    fn one_line_rewrite() -> PatchedFile<'static> {
        PatchedFile {
            target: FileTarget::Header {
                source: "a/file.txt",
                target: "b/file.txt",
            },
            kind: PatchedFileKind::Text(vec![Hunk {
                target_start: 1,
                target_length: 1,
                lines: vec![
                    HunkLine::Removed { text: "old" },
                    HunkLine::Added {
                        line_no: 1,
                        text: "new",
                    },
                ],
            }]),
        }
    }

    #[test]
    fn text_hunk_with_omitted_lengths_parses_as_single_lines() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
";
        assert_eq!(parse_patch(diff)?, vec![one_line_rewrite()]);
        Ok(())
    }

    #[test]
    fn removed_line_starting_with_double_dash_inside_hunk_is_not_a_file_header()
    -> Result<(), ParseError> {
        let diff = r"--- a/doc.md
+++ b/doc.md
@@ -1,2 +1,2 @@
--- separator
+-- kept
 next
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                target: FileTarget::Header {
                    source: "a/doc.md",
                    target: "b/doc.md",
                },
                kind: PatchedFileKind::Text(vec![Hunk {
                    target_start: 1,
                    target_length: 2,
                    lines: vec![
                        HunkLine::Removed {
                            text: "-- separator",
                        },
                        HunkLine::Added {
                            line_no: 1,
                            text: "-- kept",
                        },
                        HunkLine::Context { line_no: 2 },
                    ],
                }]),
            }]
        );
        Ok(())
    }

    #[test]
    fn headers_with_tab_timestamps_strip_timestamps() -> Result<(), ParseError> {
        let diff = "diff -ru a/file.txt b/file.txt
--- a/file.txt\t2026-12-14 16:17:09
+++ b/file.txt\t2026-12-14 16:17:09
@@ -1 +1 @@
-old
+new
";
        assert_eq!(parse_patch(diff)?, vec![one_line_rewrite()]);
        Ok(())
    }

    #[test]
    fn crlf_diff_parses_without_trailing_carriage_returns() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
"
        .replace('\n', "\r\n");
        assert_eq!(parse_patch(&diff)?, vec![one_line_rewrite()]);
        Ok(())
    }

    #[test]
    fn no_newline_markers_between_and_after_hunk_lines_are_consumed() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
\ No newline at end of file
+new
\ No newline at end of file
";
        assert_eq!(parse_patch(diff)?, vec![one_line_rewrite()]);
        Ok(())
    }

    #[test]
    fn empty_line_in_hunk_parses_as_blank_context_line() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@

-old
+new
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                kind: PatchedFileKind::Text(vec![Hunk {
                    target_start: 1,
                    target_length: 2,
                    lines: vec![
                        HunkLine::Context { line_no: 1 },
                        HunkLine::Removed { text: "old" },
                        HunkLine::Added {
                            line_no: 2,
                            text: "new",
                        },
                    ],
                }]),
                ..one_line_rewrite()
            }]
        );
        Ok(())
    }

    #[test]
    fn text_hunk_containing_binary_marker_text_is_not_treated_as_binary() -> Result<(), ParseError>
    {
        let diff = r"diff --git a/file.txt b/file.txt
--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,3 @@
 one
+diff --git a/fake.png b/fake.png
+Binary files a/fake.png and b/fake.png differ
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                target: FileTarget::Header {
                    source: "a/file.txt",
                    target: "b/file.txt",
                },
                kind: PatchedFileKind::Text(vec![Hunk {
                    target_start: 1,
                    target_length: 3,
                    lines: vec![
                        HunkLine::Context { line_no: 1 },
                        HunkLine::Added {
                            line_no: 2,
                            text: "diff --git a/fake.png b/fake.png",
                        },
                        HunkLine::Added {
                            line_no: 3,
                            text: "Binary files a/fake.png and b/fake.png differ",
                        },
                    ],
                }]),
            }]
        );
        Ok(())
    }

    #[test]
    fn text_file_emptied_by_its_only_hunk_is_omitted() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,2 +0,0 @@
-one
-two
";
        assert_eq!(parse_patch(diff)?, Vec::new());
        Ok(())
    }

    #[test]
    fn dev_null_target_without_hunks_is_omitted() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ /dev/null
";
        assert_eq!(parse_patch(diff)?, Vec::new());
        Ok(())
    }

    #[test]
    fn deletion_hunk_after_line_zero_keeps_the_file() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -3,1 +2,0 @@
-three
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                target: FileTarget::Header {
                    source: "a/file.txt",
                    target: "b/file.txt",
                },
                kind: PatchedFileKind::Text(vec![Hunk {
                    target_start: 2,
                    target_length: 0,
                    lines: vec![HunkLine::Removed { text: "three" }],
                }]),
            }]
        );
        Ok(())
    }

    #[test]
    fn binary_files_differ_in_git_section_parses_binary_entry() -> Result<(), ParseError> {
        let diff = r"diff --git a/docs/red.png b/docs/red.png
index d919ccf..fe5d88c 100644
Binary files a/docs/red.png and b/docs/red.png differ
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/docs/red.png", "b/docs/red.png")]
        );
        Ok(())
    }

    #[test]
    fn git_binary_patch_followed_by_text_file_parses_both() -> Result<(), ParseError> {
        let diff = r"diff --git a/red.png b/red.png
index bccac03..46b8f05 100644
GIT binary patch
literal 10
RcmeAS@N?(olHy`u0ssx20jvN3

literal 10
RcmeAS@N?(olHy`u1ON@30jmH2

diff --git a/file.txt b/file.txt
--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/red.png", "b/red.png"), one_line_rewrite()]
        );
        Ok(())
    }

    #[test]
    fn git_binary_patch_without_trailing_blank_line_does_not_eat_next_header()
    -> Result<(), ParseError> {
        let diff = r"diff --git a/red.png b/red.png
GIT binary patch
literal 10
RcmeAS@N?(olHy`u0ssx20jvN3
diff --git a/file.txt b/file.txt
--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/red.png", "b/red.png"), one_line_rewrite()]
        );
        Ok(())
    }

    #[test]
    fn deleted_binary_file_with_git_binary_patch_is_omitted() -> Result<(), ParseError> {
        let diff = r"diff --git a/del.png b/del.png
deleted file mode 100644
index bccac03..0000000
GIT binary patch
literal 0
HcmV?d00001

";
        assert_eq!(parse_patch(diff)?, Vec::new());
        Ok(())
    }

    #[test]
    fn deleted_binary_file_without_mode_line_is_omitted() -> Result<(), ParseError> {
        let diff = r"diff --git a/del.png b/del.png
Binary files a/del.png and /dev/null differ
";
        assert_eq!(parse_patch(diff)?, Vec::new());
        Ok(())
    }

    #[test]
    fn pure_binary_rename_is_omitted() -> Result<(), ParseError> {
        let diff = r"diff --git a/old.png b/new.png
similarity index 100%
rename from old.png
rename to new.png
";
        assert_eq!(parse_patch(diff)?, Vec::new());
        Ok(())
    }

    #[test]
    fn renamed_and_modified_binary_with_spaces_parses_new_target() -> Result<(), ParseError> {
        let diff = r"diff --git a/old name.png b/new name.png
similarity index 79%
rename from old name.png
rename to new name.png
index 27164e6..dc30e11 100644
GIT binary patch
delta 6
Ncmb1;m>|yh9{>cD0oVWl

";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/old name.png", "b/new name.png")]
        );
        Ok(())
    }

    #[test]
    fn copied_and_modified_binary_with_spaces_parses_new_target() -> Result<(), ParseError> {
        let diff = r"diff --git a/orig name.png b/copy name.png
similarity index 80%
copy from orig name.png
copy to copy name.png
GIT binary patch
delta 6
Ncmb1;m>|yh9{>cD0oVWl

";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/orig name.png", "b/copy name.png")]
        );
        Ok(())
    }

    #[test]
    fn binary_files_differ_with_unsplittable_git_header_uses_differ_line() -> Result<(), ParseError>
    {
        let diff = r"diff --git a/dir one/a.png b/dir two/b.png
Binary files a/dir one/a.png and b/dir two/b.png differ
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/dir one/a.png", "b/dir two/b.png")]
        );
        Ok(())
    }

    #[test]
    fn quoted_source_with_unquoted_target_splits_cleanly() -> Result<(), ParseError> {
        let diff = r#"diff --git "a/say \"hi\".png" b/new name.png
Binary files "a/say \"hi\".png" and b/new name.png differ
"#;
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry(r#""a/say \"hi\".png""#, "b/new name.png")]
        );
        Ok(())
    }

    #[test]
    fn unquoted_source_with_quoted_target_splits_cleanly() -> Result<(), ParseError> {
        let diff = r#"diff --git a/old name.png "b/caf\303\251.png"
Binary files a/old name.png and "b/caf\303\251.png" differ
"#;
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/old name.png", r#""b/caf\303\251.png""#)]
        );
        Ok(())
    }

    #[test]
    fn path_with_spaces_and_word_and_parses_in_git_diff() -> Result<(), ParseError> {
        let diff = r"diff --git a/a and b.png b/a and b.png
Binary files a/a and b.png and b/a and b.png differ
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/a and b.png", "b/a and b.png")]
        );
        Ok(())
    }

    #[test]
    fn standalone_added_binary_file_with_word_and_parses_entry() -> Result<(), ParseError> {
        let diff = "Binary files /dev/null and b/a and b.png differ\n";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("/dev/null", "b/a and b.png")]
        );
        Ok(())
    }

    #[test]
    fn unquoted_filename_ending_with_quote_splits_via_midpoint() -> Result<(), ParseError> {
        let diff = r#"Binary files a/foo" and b/foo" differ
"#;
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry(r#"a/foo""#, r#"b/foo""#)]
        );
        Ok(())
    }

    #[test]
    fn plain_mercurial_binary_file_parses_repo_relative_path() -> Result<(), ParseError> {
        let diff = r"diff -r fda217069c47 docs/café.png
Binary file docs/café.png has changed
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                target: FileTarget::RepoRelative("docs/café.png"),
                kind: PatchedFileKind::Binary,
            }]
        );
        Ok(())
    }

    #[test]
    fn mercurial_git_mode_no_binary_parses_header_paths() -> Result<(), ParseError> {
        let diff = r"diff --git a/docs/café.png b/docs/café.png
Binary file docs/café.png has changed
";
        assert_eq!(
            parse_patch(diff)?,
            vec![binary_entry("a/docs/café.png", "b/docs/café.png")]
        );
        Ok(())
    }

    #[test]
    fn hunk_followed_by_extra_removed_line_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,1 @@
 a
-b
+c
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::HunkLongerThanHeader {
                line: 5,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_followed_by_extra_added_line_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,1 @@
 a
+b
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::HunkLongerThanHeader {
                line: 5,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_followed_by_extra_context_line_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,1 @@
-a
+b
 c
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::HunkLongerThanHeader {
                line: 6,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_followed_by_mail_signature_parses() -> Result<(), ParseError> {
        // The signature line is `-- ` with a trailing space.
        let diff = concat!(
            r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
",
            "-- \n",
            "2.43.0\n",
        );
        assert_eq!(parse_patch(diff)?, vec![one_line_rewrite()]);
        Ok(())
    }

    #[test]
    fn hunk_followed_by_next_plain_file_header_parses() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
-old
+new
";
        assert_eq!(
            parse_patch(diff)?,
            vec![one_line_rewrite(), one_line_rewrite()]
        );
        Ok(())
    }

    #[test]
    fn last_hunk_short_only_by_trailing_context_lines_parses() -> Result<(), ParseError> {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,3 +1,3 @@
-old
+new
";
        assert_eq!(
            parse_patch(diff)?,
            vec![PatchedFile {
                kind: PatchedFileKind::Text(vec![Hunk {
                    target_start: 1,
                    target_length: 3,
                    lines: vec![
                        HunkLine::Removed { text: "old" },
                        HunkLine::Added {
                            line_no: 1,
                            text: "new",
                        },
                    ],
                }]),
                ..one_line_rewrite()
            }]
        );
        Ok(())
    }

    #[test]
    fn last_hunk_short_by_more_target_than_source_lines_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,3 @@
 a
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::TruncatedHunk {
                line: 4,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn last_hunk_short_by_more_source_than_target_lines_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,3 +1,3 @@
 one
+two
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::TruncatedHunk {
                line: 5,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn invalid_line_inside_hunk_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@
!bad
 one
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnexpectedHunkLine {
                line: 4,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_line_starting_with_multi_byte_character_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
éold
+new
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnexpectedHunkLine {
                line: 4,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_with_excess_removed_line_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,1 @@
-a
-b
+c
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::HunkLongerThanHeader {
                line: 5,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn hunk_with_excess_added_line_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,1 +1,1 @@
+a
+b
-c
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::HunkLongerThanHeader {
                line: 5,
                file: "b/file.txt".to_owned(),
            })
        );
    }

    #[test]
    fn target_header_without_source_returns_error() {
        assert_eq!(
            parse_patch("+++ b/file.txt\n"),
            Err(ParseError::TargetWithoutSource { line: 1 })
        );
    }

    #[test]
    fn hunk_without_file_headers_returns_error() {
        let diff = r"@@ -1 +1 @@
-a
+b
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnexpectedHunk { line: 1 })
        );
    }

    #[test]
    fn git_binary_patch_without_diff_git_header_returns_error() {
        let diff = r"GIT binary patch
literal 0
HcmV?d00001
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnexpectedBinaryPatch { line: 1 })
        );
    }

    #[test]
    fn unparseable_binary_header_returns_error() {
        let diff = r"diff --git a/one two b/three four
GIT binary patch
literal 0
HcmV?d00001
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnparseableHeader { line: 1 })
        );
    }

    #[test]
    fn empty_rename_hint_does_not_mis_split_header() {
        // The `rename to ` line ends with a space and holds no path.
        let diff = concat!(
            "diff --git a/one two b/three four\n",
            "rename to \n",
            r"GIT binary patch
literal 0
HcmV?d00001
",
        );
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::UnparseableHeader { line: 1 })
        );
    }

    #[test]
    fn whitespace_only_input_returns_no_files() -> Result<(), ParseError> {
        assert_eq!(parse_patch(" \n\t\n")?, Vec::new());
        Ok(())
    }

    #[test]
    fn colorized_diff_header_returns_ansi_error() {
        let diff = "\x1b[1mdiff --git a/file.txt b/file.txt\x1b[m\n";
        assert_eq!(parse_patch(diff), Err(ParseError::AnsiColorEscapes));
    }

    #[test]
    fn colorized_hunk_line_returns_ansi_error() {
        let diff = concat!(
            r"--- a/file.txt
+++ b/file.txt
@@ -1 +1 @@
",
            "\x1b[31m-old\x1b[m\n",
        );
        assert_eq!(parse_patch(diff), Err(ParseError::AnsiColorEscapes));
    }

    #[test]
    fn input_without_diff_header_returns_error() {
        let diff = r"apple
banana
";
        assert_eq!(parse_patch(diff), Err(ParseError::NotAUnifiedDiff));
    }

    #[test]
    fn binary_files_line_with_empty_paths_is_not_a_diff() {
        assert_eq!(
            parse_patch("Binary files  differ\n"),
            Err(ParseError::NotAUnifiedDiff)
        );
    }

    #[test]
    fn binary_file_line_with_empty_path_is_not_a_diff() {
        assert_eq!(
            parse_patch("Binary file  has changed\n"),
            Err(ParseError::NotAUnifiedDiff)
        );
    }

    #[test]
    fn source_header_with_empty_path_is_not_a_diff() {
        assert_eq!(parse_patch("--- \n"), Err(ParseError::NotAUnifiedDiff));
    }

    #[test]
    fn hunk_starting_at_line_zero_with_non_zero_length_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -0,0 +0,1 @@
+x
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::InvalidHunkHeader { line: 3 })
        );
    }

    #[test]
    fn hunk_overflowing_target_line_with_zero_length_returns_error() {
        let diff = format!(
            "--- a/file.txt\n+++ b/file.txt\n@@ -1,1 +{},0 @@\n-x\n",
            usize::MAX
        );
        assert_eq!(
            parse_patch(&diff),
            Err(ParseError::InvalidHunkHeader { line: 3 })
        );
    }

    #[test]
    fn malformed_hunk_header_returns_error() {
        let diff = r"--- a/file.txt
+++ b/file.txt
@@ -1,bad +1,1 @@
-a
+b
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::InvalidHunkHeader { line: 3 })
        );
    }

    #[test]
    fn source_header_without_target_at_eof_returns_error() {
        assert_eq!(
            parse_patch("--- a/file.txt\n"),
            Err(ParseError::SourceWithoutTarget { line: 1 })
        );
    }

    #[test]
    fn source_header_without_target_before_next_file_returns_error() {
        let diff = r"--- a/one.txt
diff --git a/two.png b/two.png
Binary files a/two.png and b/two.png differ
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::SourceWithoutTarget { line: 1 })
        );
    }

    #[test]
    fn truncated_git_binary_patch_without_stanza_returns_error() {
        let diff = r"diff --git a/red.png b/red.png
GIT binary patch
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::TruncatedBinaryPatch { line: 2 })
        );
    }

    #[test]
    fn git_binary_patch_with_non_numeric_stanza_size_returns_error() {
        let diff = r"diff --git a/red.png b/red.png
GIT binary patch
literal ten
";
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::TruncatedBinaryPatch { line: 2 })
        );
    }

    #[test]
    fn git_binary_patch_with_empty_stanza_size_returns_error() {
        // The `literal ` line ends with a space and holds no size.
        let diff = concat!(
            "diff --git a/red.png b/red.png\n",
            "GIT binary patch\n",
            "literal \n",
        );
        assert_eq!(
            parse_patch(diff),
            Err(ParseError::TruncatedBinaryPatch { line: 2 })
        );
    }

    #[test]
    fn standalone_added_binary_with_empty_target_returns_error() {
        assert_eq!(
            parse_patch("Binary files /dev/null and  differ\n"),
            Err(ParseError::UnparseableHeader { line: 1 })
        );
    }
}
