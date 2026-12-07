use crate::attributes::{
    Format, Formats, Mode, ResolvedTarget, SameAsSymbols, TargetKind, TargetPaths, TargetReference,
    WHOLE_GROUP, parse_number,
};
use crate::blocks::{Block, Content, FileBlocks};
use crate::fs::FileSystem;
use crate::position::LineIndex;
use crate::repo_path::RepoPath;
use crate::symbols::{LeafPath, SymbolPath, SymbolRoot};
use crate::validators::{
    self, SyncValidator, TargetFiles, TargetResult, ValidationReport, Validator, Violation,
};
use anyhow::{Context, anyhow, bail};
use heck::AsSnakeCase;
use regex::Regex;
use serde::Serialize;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Enforces `same-as="file:name"`: the block's content must equal that of the blocks it names.
///
/// Where `affects` only checks that linked blocks were edited together, this compares their actual
/// contents, catching a constant or version duplicated in two places that have drifted apart. That
/// is also why it runs on a full-tree scan and not only on the blocks a diff touched.
///
/// A target spelled without a `:` names a whole file, whose entire text is then the thing compared
/// against — so a file with no comments to declare a block in can still be a target.
///
/// A `same-as-paths` glob compares the block with the repository paths that match it, so a list in
/// the docs can't miss a directory that was added later.
///
/// Adding `same-as-symbols="paths"` compares the leaf symbol paths of each file or symbol root
/// instead of its text, so two config or locale files stay in sync by key structure.
pub(super) struct SameAsValidator<Fs: FileSystem> {
    /// Reads files containing referenced target blocks that are not already parsed into the
    /// validation context.
    file_system: Arc<Fs>,
}

impl<Fs: FileSystem + 'static> SameAsValidator<Fs> {
    /// Creates the validator over the filesystem it will read referenced files from.
    pub(super) fn new(file_system: Arc<Fs>) -> Self {
        Self { file_system }
    }
}

impl<Fs: FileSystem + 'static> SyncValidator for SameAsValidator<Fs> {
    fn validate(
        &self,
        context: &validators::ValidationContext,
    ) -> anyhow::Result<ValidationReport> {
        let mut targets = TargetRecords::new(context, self.file_system.as_ref());
        let mut report = ValidationReport::default();
        for (file_path, file_blocks) in &context.blocks {
            for block_with_context in &file_blocks.blocks_with_context {
                if !Validator::SameAs.is_turned_on_by(&block_with_context.block.attributes) {
                    continue;
                }
                let (violations, trace) = block_violations(
                    &mut targets,
                    file_path,
                    &file_blocks.file_content,
                    &block_with_context.block,
                    context.traces_requested,
                )?;
                report.add_all(file_path, &block_with_context.block, violations);
                if let Some(trace) = trace {
                    report.add_trace(file_path, &block_with_context.block, &trace)?;
                }
            }
        }
        Ok(report)
    }
}

/// One block's side of a `same-as` comparison: the records it contributes and the rules the two
/// sides are held to. Built once per block and reused for each of its references.
struct Comparison<'a> {
    mode: Mode,
    formats: &'a Formats,
    /// `Err` carries why the block's records failed to load or format (such as an invalid symbol
    /// root or a value that does not match `same-as-format`). It is reported against every
    /// reference the block makes rather than aborting the run.
    source_records: TargetResult<Vec<Record>>,
    /// The block's `same-as-pattern`. It also reads a whole-file, symbol or paths target, because
    /// such a target has no block of its own to carry one.
    pattern: Option<&'a Regex>,
    symbols: Option<SameAsSymbols>,
}

impl<'a> Comparison<'a> {
    fn new(block: &'a Block, raw_records: TargetResult<Vec<Record>>) -> Self {
        let pattern = block.attributes.same_as_pattern();
        let symbols = block.attributes.same_as_symbols();
        let mode = block
            .attributes
            .same_as_mode()
            .unwrap_or(match (pattern, symbols) {
                (Some(_), _) | (_, Some(SameAsSymbols::Paths)) => Mode::Set,
                (None, None) => Mode::Sequence,
            });
        let formats = block
            .attributes
            .same_as_format()
            .unwrap_or(&Formats::VERBATIM);
        Self {
            mode,
            source_records: raw_records.and_then(|records| canonicalize(records, formats, symbols)),
            pattern,
            symbols,
            formats,
        }
    }

    /// Compares `target_records` with the block, returning why they disagree (or `None` when they
    /// agree) together with the target's formatted records when formatting succeeds.
    fn compare(&self, target_records: Vec<Record>) -> (Option<String>, Option<Vec<Record>>) {
        let groups_error = self
            .source_records
            .as_ref()
            .ok()
            .and_then(|source| groups_disagreement(source, &target_records));
        let canonical = canonicalize(target_records, self.formats, self.symbols);
        let reason = match (&self.source_records, groups_error, &canonical) {
            (Ok(_), Some(reason), _) => Some(reason),
            (Err(reason), _, _) | (Ok(_), None, Err(reason)) => Some(reason.clone()),
            (Ok(source), None, Ok(target)) => disagreement(source, target, self.mode),
        };
        (reason, canonical.ok())
    }
}

/// Every violation one block's `same-as` and `same-as-paths` produce: at most one per reference in
/// `same-as`, then at most one for `same-as-paths`. With `traced`, also returns what the validator
/// saw in the block.
fn block_violations<Fs: FileSystem>(
    targets: &mut TargetRecords<'_, Fs>,
    file_path: &RepoPath,
    file_content: &str,
    block: &Block,
    traced: bool,
) -> anyhow::Result<(Vec<Violation>, Option<SameAsTrace>)> {
    let (raw_records, symbol_paths) = match source_records(targets, file_path, file_content, block)?
    {
        Ok(extracted) => (Ok(extracted.records), extracted.symbol_paths),
        Err(reason) => (Err(reason), None),
    };
    let comparison = Comparison::new(block, raw_records);
    let mut trace = traced.then(|| SameAsTrace {
        mode: comparison.mode,
        paths: None,
        records: comparison.source_records.as_ref().ok().cloned(),
        symbol_paths,
        targets: Vec::new(),
    });
    let mut violations = Vec::new();
    if let Some(same_as) = block.attributes.same_as() {
        for reference in same_as {
            let violation = reference_violation(
                targets,
                &comparison,
                file_path,
                block,
                reference,
                trace.as_mut().map(|trace| &mut trace.targets),
            )?;
            violations.extend(violation);
        }
    }
    if let Some(target_paths) = block.attributes.same_as_paths() {
        violations.extend(paths_violation(
            targets.file_system,
            &comparison,
            file_path,
            block,
            target_paths,
            trace.as_mut().map(|trace| &mut trace.paths),
        )?);
    }
    Ok((violations, trace))
}

/// The violation a `same-as-paths` glob produces, or `None` when the block agrees with the
/// repository paths that match `target_paths`. Sets `trace`, when given, to what the comparison saw.
///
/// # Errors
/// Returns an error if the repository can't be walked.
fn paths_violation(
    file_system: &impl FileSystem,
    comparison: &Comparison<'_>,
    file_path: &RepoPath,
    block: &Block,
    target_paths: &TargetPaths,
    trace: Option<&mut Option<PathsTrace>>,
) -> anyhow::Result<Option<Violation>> {
    let glob = target_paths.as_str();
    let paths = target_paths.matches(file_system)?;
    let records = extract_records_from(&paths.join("\n"), comparison.pattern, |_| None);
    let (reason, formatted) = if paths.is_empty() {
        (Some("no paths match".to_string()), Some(Vec::new()))
    } else {
        comparison.compare(records)
    };
    if let Some(trace) = trace {
        *trace = Some(PathsTrace {
            glob: glob.to_string(),
            matched: paths,
            reason: reason.clone(),
            records: formatted,
        });
    }
    reason
        .map(|reason| {
            create_violation(
                file_path,
                block,
                &format!("paths matching {glob}"),
                SameAsViolation {
                    target_file: None,
                    target_name: None,
                    target_paths: Some(glob),
                    reason: &reason,
                },
            )
        })
        .transpose()
}

/// The violation one reference produces, or `None` when the block and the target agree. Adds what
/// the comparison saw to `trace`, when given.
///
/// A target that cannot be found is reported rather than aborting the run; a target *file* that
/// cannot be read is an `Err`, which is [`TargetRecords`]'s call to make.
fn reference_violation<Fs: FileSystem>(
    targets: &mut TargetRecords<'_, Fs>,
    comparison: &Comparison<'_>,
    file_path: &RepoPath,
    block: &Block,
    reference: &TargetReference,
    trace: Option<&mut Vec<TargetTrace>>,
) -> anyhow::Result<Option<Violation>> {
    let target = reference.resolve(file_path);
    let (reason, formatted, symbol_paths) = match resolve_target(targets, comparison, &target)? {
        Ok(extracted) => {
            let (reason, formatted) = comparison.compare(extracted.records);
            (reason, formatted, extracted.symbol_paths)
        }
        Err(reason) => (Some(reason), None, None),
    };
    if let Some(trace) = trace {
        trace.push(TargetTrace {
            reason: reason.clone(),
            records: formatted,
            symbol_paths,
            target: target.to_string(),
        });
    }
    let target_name = target.name();
    reason
        .map(|reason| {
            create_violation(
                file_path,
                block,
                &target.to_string(),
                SameAsViolation {
                    target_file: Some(&target.file),
                    target_name: target_name.as_deref(),
                    target_paths: None,
                    reason: &reason,
                },
            )
        })
        .transpose()
}

/// The records extracted from one side of a `same-as` comparison, together with the raw leaf symbol
/// paths they came from when `same-as-symbols` is set and traces are requested.
struct ExtractedRecords {
    records: Vec<Record>,
    /// Raw leaf symbol paths before `same-as-pattern` and `same-as-format`, when `same-as-symbols`
    /// is set and traces are requested.
    symbol_paths: Option<Vec<String>>,
}

impl ExtractedRecords {
    /// Wraps text records that did not come from `same-as-symbols`.
    fn plain(records: Vec<Record>) -> Self {
        Self {
            records,
            symbol_paths: None,
        }
    }
}

/// Resolves one `same-as` target to its [`ExtractedRecords`]: leaf symbol paths when
/// `comparison.symbols` is set, or text records otherwise.
///
/// Resolves to `Ok(Err(reason))` when the target block or symbol cannot be resolved.
///
/// # Errors
/// Returns an error when the target file cannot be read, has an unsupported format, or fails to
/// parse, or when `same-as-symbols` targets a named block.
fn resolve_target<Fs: FileSystem>(
    targets: &mut TargetRecords<'_, Fs>,
    comparison: &Comparison<'_>,
    target: &ResolvedTarget,
) -> anyhow::Result<TargetResult<ExtractedRecords>> {
    match (comparison.symbols, &target.kind) {
        (Some(SameAsSymbols::Paths), TargetKind::WholeFile) => {
            targets.symbol_path_records(&target.file, SymbolRoot::File, comparison.pattern)
        }
        (Some(SameAsSymbols::Paths), TargetKind::Symbol(path)) => {
            targets.symbol_path_records(&target.file, SymbolRoot::Symbol(path), comparison.pattern)
        }
        (Some(SameAsSymbols::Paths), TargetKind::Block(_)) => {
            bail!("`same-as-symbols` cannot target a named block (`{target}`)")
        }
        (None, TargetKind::Block(name)) => Ok(targets
            .named_block_records(&target.file, name)?
            .map(ExtractedRecords::plain)),
        (None, TargetKind::WholeFile) => Ok(targets
            .whole_file_records(&target.file, comparison.pattern)?
            .map(ExtractedRecords::plain)),
        (None, TargetKind::Symbol(path)) => Ok(targets
            .symbol_records(&target.file, path, comparison.pattern)?
            .map(ExtractedRecords::plain)),
    }
}

/// Extracts the block's own [`ExtractedRecords`]: leaf symbol paths under its root when
/// `same-as-symbols` is set, or regex/line records from its content otherwise.
///
/// Resolves to `Ok(Err(reason))` when `same-as-symbols` cannot extract nested paths from the
/// block's root.
///
/// # Errors
/// Returns an error when `same-as-symbols` is set on a block without a file or symbol root, or
/// when its file cannot be parsed for symbols.
fn source_records<Fs: FileSystem>(
    targets: &mut TargetRecords<'_, Fs>,
    file_path: &RepoPath,
    file_content: &str,
    block: &Block,
) -> anyhow::Result<TargetResult<ExtractedRecords>> {
    match block.attributes.same_as_symbols() {
        Some(SameAsSymbols::Paths) => {
            let root = block.symbol_root.as_ref().ok_or_else(|| {
                anyhow!(
                    "block {} uses `same-as-symbols` without a file or symbol root",
                    block.label(file_path)
                )
            })?;
            targets.symbol_path_records(
                file_path,
                root.as_ref(),
                block.attributes.same_as_pattern(),
            )
        }
        None => Ok(Ok(ExtractedRecords::plain(extract_records(
            block,
            file_content,
        )))),
    }
}

/// One match of a `same-as-pattern`: the text of each of its named groups.
///
/// A pattern without named groups, or no pattern at all, gives the one group `value`, so it can be
/// compared with a pattern whose only group is `value`. Every record of one pattern has the same
/// groups, because a match without one of them is skipped.
///
/// Two records are equal when their values are, wherever and however each one is written.
#[derive(Clone, Debug, Eq, Serialize)]
struct Record {
    /// The text of each group, by group name. Sorted by name, so two patterns that list the same
    /// groups in a different order give equal records.
    #[serde(rename = "groups")]
    values: BTreeMap<String, String>,
    /// The line of the file where the match is. `None` for a match in a list of paths.
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    /// The text that the whole pattern matched, or the trimmed line read without a pattern.
    #[serde(rename = "match")]
    matched: String,
}

impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

impl Hash for Record {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.values.hash(state);
    }
}

impl Record {
    /// The record of a whole match, or of a line read without a pattern, at `line`: the one
    /// group `value`.
    fn whole(text: String, line: Option<usize>) -> Self {
        Self {
            values: BTreeMap::from([(WHOLE_GROUP.to_string(), text.clone())]),
            line,
            matched: text,
        }
    }

    /// The names of the groups, sorted.
    fn groups(&self) -> Vec<&str> {
        self.values.keys().map(String::as_str).collect()
    }

    /// The value of the only group, or `None` when the record has several groups.
    fn lone_value(&self) -> Option<&String> {
        match self.values.len() {
            1 => self.values.values().next(),
            _ => None,
        }
    }
}

impl fmt::Display for Record {
    /// Shows `"red"` for one group, and `{name: "red", value: "1"}` for several.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.lone_value() {
            // The one group is almost always `value`, which adds nothing to the message.
            Some(value) => write!(f, "{value:?}"),
            None => {
                let fields: Vec<String> = self
                    .values
                    .iter()
                    .map(|(group, value)| format!("{group}: {value:?}"))
                    .collect();
                f.write_str(&["{", &fields.join(", "), "}"].concat())
            }
        }
    }
}

/// Extracts a block's records.
///
/// With a `same-as-pattern` attribute, every match on every content line gives one record: the
/// text of each named group, or the whole match when the pattern has no named groups. Lines that do
/// not match are skipped. A pattern selects which parts of a block take part in the comparison.
/// A match where a group took no part, or captured nothing, has nothing to compare and is skipped.
///
/// The regex runs against each trimmed line rather than the whole block, so `^` and `$` anchor to
/// the entry rather than to its indentation, and the records stay in the order the two sides list
/// them.
///
/// Without a pattern, each line that isn't blank gives one record: the trimmed line.
fn extract_records(block: &Block, file_content: &str) -> Vec<Record> {
    extract_records_from(
        block.content.text(file_content),
        block.attributes.same_as_pattern(),
        |index| Some(block.content.position(index, 0).line),
    )
}

/// Extracts records from `content` for the given `pattern`. `line_of` maps the 0-based index of a
/// line of `content` to the line of the file that each record of it gets.
///
/// If `pattern` is `None`, each line that isn't blank gives one record: the trimmed line.
fn extract_records_from(
    content: &str,
    pattern: Option<&Regex>,
    line_of: impl Fn(usize) -> Option<usize>,
) -> Vec<Record> {
    let Some(regex) = pattern else {
        return content
            .lines()
            .enumerate()
            .map(|(index, line)| (index, line.trim()))
            .filter(|(_, line)| !line.is_empty())
            .map(|(index, line)| Record::whole(line.to_string(), line_of(index)))
            .collect();
    };
    let groups: Vec<&str> = regex.capture_names().flatten().collect();
    let mut records = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let line_number = line_of(index);
        records.extend(
            regex
                .captures_iter(line.trim())
                .filter_map(|captures| record(&groups, &captures, line_number)),
        );
    }
    records
}

/// The record of one match at `line`: the text of each group in `groups`, or the whole match when
/// `groups` is empty. Returns `None` when a group took no part in the match or captured nothing.
fn record(groups: &[&str], captures: &regex::Captures<'_>, line: Option<usize>) -> Option<Record> {
    if groups.is_empty() {
        return non_empty(captures.get(0)).map(|text| Record::whole(text, line));
    }
    let values = groups
        .iter()
        .map(|group| Some((group.to_string(), non_empty(captures.name(group))?)))
        .collect::<Option<_>>()?;
    Some(Record {
        values,
        line,
        matched: captures[0].to_string(),
    })
}

/// The text of `matched`, or `None` when its group took no part in the match or captured nothing.
fn non_empty(matched: Option<regex::Match<'_>>) -> Option<String> {
    matched
        .map(|matched| matched.as_str())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Find a named block in a file and extract its records.
fn extract_named(file_blocks: &FileBlocks, name: &str) -> Option<Vec<Record>> {
    for bwc in &file_blocks.blocks_with_context {
        if bwc.block.name() == Some(name) {
            return Some(extract_records(&bwc.block, &file_blocks.file_content));
        }
    }
    None
}

/// Resolves the targets a `same-as` reference names to their records.
struct TargetRecords<'a, Fs: FileSystem> {
    context: &'a validators::ValidationContext,
    /// Reads target files that are not already parsed into the validation context.
    file_system: &'a Fs,
    /// Files parsed from the disk while looking for a named target block.
    parsed: HashMap<RepoPath, FileBlocks>,
    /// The text and the symbols of whole-file and symbol targets.
    files: TargetFiles<'a, Fs>,
}

impl<'a, Fs: FileSystem> TargetRecords<'a, Fs> {
    fn new(context: &'a validators::ValidationContext, file_system: &'a Fs) -> Self {
        Self {
            context,
            file_system,
            parsed: HashMap::new(),
            files: TargetFiles::new(context, file_system),
        }
    }

    /// Resolves a named target block's records via a three-step lookup:
    /// 1. blocks already parsed into the validation context (no I/O),
    /// 2. the files read earlier during this run,
    /// 3. reading and parsing the file, keeping the result.
    ///
    /// Resolves to a reason instead when the file has no block with that name.
    fn named_block_records(
        &mut self,
        target_file: &RepoPath,
        target_name: &str,
    ) -> anyhow::Result<TargetResult<Vec<Record>>> {
        if let Some(file_blocks) = self.context.blocks.get(target_file)
            && let Some(records) = extract_named(file_blocks, target_name)
        {
            return Ok(Ok(records));
        }
        let file_blocks = match self.parsed.entry(target_file.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let parsed = self
                    .context
                    .parse_file(self.file_system, target_file)?
                    .ok_or_else(|| {
                        anyhow!("same-as target file format is unsupported: {target_file}")
                    })?;
                entry.insert(parsed)
            }
        };
        Ok(extract_named(file_blocks, target_name)
            .ok_or_else(|| "target block not found".to_string()))
    }

    /// Resolves a whole-file target's records from the file's entire text.
    ///
    /// No grammar is involved, which is what lets a `same-as` target be a file blockwatch cannot
    /// parse. A file already in the validation context is read from there; otherwise it is read
    /// through the filesystem and kept. A missing or unreadable file is an `Err`, as it is for a
    /// named target.
    fn whole_file_records(
        &mut self,
        target_file: &RepoPath,
        pattern: Option<&Regex>,
    ) -> anyhow::Result<TargetResult<Vec<Record>>> {
        let content = self
            .files
            .content(target_file)
            .with_context(|| format!("failed to read same-as target file: {target_file}"))?;
        Ok(Ok(extract_records_from(content, pattern, |index| {
            Some(index + 1)
        })))
    }

    /// Resolves a symbol target's records from the symbol's value, or from the text of
    /// its definition when it has no value.
    ///
    /// Resolves to a reason instead when no symbol, or more than one, has `path`. A file that
    /// cannot be read, has no grammar or no symbols, or does not parse, is an `Err`.
    fn symbol_records(
        &mut self,
        target_file: &RepoPath,
        path: &SymbolPath,
        pattern: Option<&Regex>,
    ) -> anyhow::Result<TargetResult<Vec<Record>>> {
        let (lines, resolution) = self.files.resolve_symbol(target_file, path)?;
        match resolution {
            Ok(symbol) => {
                let symbol_content = Content::of_symbol(symbol, &lines);
                Ok(Ok(extract_records_from(
                    symbol_content.text(lines.text()),
                    pattern,
                    |index| Some(symbol_content.position(index, 0).line),
                )))
            }
            Err(reason) => Ok(Err(reason)),
        }
    }

    /// Extracts leaf symbol-path records from `file`, relative to `root`, in document order,
    /// filtered and split by `pattern` when given.
    ///
    /// When traces are requested, each record carries its 1-based start line and `symbol_paths`
    /// holds the raw leaf paths before `pattern` ran; otherwise both are `None`. Resolves to
    /// `Ok(Err(reason))` when `root` does not resolve to a container with nested paths.
    ///
    /// # Errors
    /// Returns an error when `file` cannot be read, has no grammar or symbols, or fails to parse.
    fn symbol_path_records(
        &mut self,
        file: &RepoPath,
        root: SymbolRoot<&SymbolPath>,
        pattern: Option<&Regex>,
    ) -> anyhow::Result<TargetResult<ExtractedRecords>> {
        let (lines, leaves) = self.files.leaf_paths(file, root)?;
        let trace_lines = self.context.traces_requested.then_some(&lines);
        Ok(leaves
            .map(|leaves| extract_leaf_records(leaves, pattern, trace_lines))
            .map_err(str::to_string))
    }
}

/// Extracts [`ExtractedRecords`] from `leaves` in the order `leaves` lists them, filtered and
/// split by `pattern` when given.
///
/// When `trace_lines` is `Some`, each record gets its 1-based start line and `symbol_paths` holds
/// the raw leaf paths before `pattern` ran. When `trace_lines` is `None`, both are `None`.
fn extract_leaf_records(
    leaves: &[LeafPath],
    pattern: Option<&Regex>,
    trace_lines: Option<&LineIndex<'_>>,
) -> ExtractedRecords {
    let symbol_paths = trace_lines.map(|_| {
        leaves
            .iter()
            .map(|leaf| leaf.path.to_string())
            .collect::<Vec<_>>()
    });
    let records = match pattern {
        None => leaves
            .iter()
            .map(|leaf| {
                Record::whole(
                    leaf.path.to_string(),
                    trace_lines.map(|lines| lines.line(leaf.start_byte)),
                )
            })
            .collect(),
        Some(regex) => match_leaf_records(leaves, regex, trace_lines),
    };
    ExtractedRecords {
        records,
        symbol_paths,
    }
}

/// Runs `regex` over each leaf path in `leaves` in order, collecting one [`Record`] per match
/// whose groups all participate and are non-empty.
///
/// Each record carries its 1-based start line when `trace_lines` is `Some`, or `None` otherwise.
fn match_leaf_records(
    leaves: &[LeafPath],
    regex: &Regex,
    trace_lines: Option<&LineIndex<'_>>,
) -> Vec<Record> {
    let groups: Vec<&str> = regex.capture_names().flatten().collect();
    let mut records = Vec::new();
    for leaf in leaves {
        let line = trace_lines.map(|lines| lines.line(leaf.start_byte));
        let path = leaf.path.to_string();
        records.extend(
            regex
                .captures_iter(&path)
                .filter_map(|captures| record(&groups, &captures, line)),
        );
    }
    records
}

/// Canonicalizes every value of `records` under the format of its group ahead of comparison (see
/// [`canonicalize_value`]). Under [`SameAsSymbols::Paths`], each `/`-separated path segment is
/// formatted independently. Returns `Err` with the reason of the first value that fails.
fn canonicalize(
    records: Vec<Record>,
    formats: &Formats,
    symbols: Option<SameAsSymbols>,
) -> Result<Vec<Record>, String> {
    if formats.is_verbatim() {
        return Ok(records);
    }
    records
        .into_iter()
        .map(|record| {
            let values = record
                .values
                .into_iter()
                .map(|(group, value)| {
                    let format = formats.of(&group);
                    let value = match symbols {
                        Some(SameAsSymbols::Paths) => canonicalize_path(value, format)?,
                        None => canonicalize_value(value, format)?,
                    };
                    Ok((group, value))
                })
                .collect::<Result<_, String>>()?;
            Ok(Record { values, ..record })
        })
        .collect()
}

/// Formats each `/`-separated segment of a symbol path independently while keeping `/` separators
/// intact, so `/a/b_c` and `/a_b/c` stay distinct.
fn canonicalize_path(value: String, format: Format) -> Result<String, String> {
    match format {
        Format::Verbatim => Ok(value),
        Format::Numeric | Format::Identifier | Format::Flat => {
            let mut out = String::with_capacity(value.len());
            let rest = match value.strip_prefix('/') {
                Some(rest) => {
                    out.push('/');
                    rest
                }
                None => value.as_str(),
            };
            for (index, segment) in rest.split('/').enumerate() {
                if index > 0 {
                    out.push('/');
                }
                append_formatted(&mut out, segment, format)?;
            }
            Ok(out)
        }
    }
}

/// Canonicalizes one extracted value ahead of comparison.
///
/// Under [`Format::Numeric`] the value is parsed as a number (see [`parse_number`]) and re-formatted
/// so that different spellings of the same value (`"10"`, `"10.0"`, `"1_0"`) compare equal; a value
/// that is not a number yields `Err` with a human-readable reason, which the caller surfaces as a
/// violation rather than aborting the run. Under [`Format::Identifier`] the value becomes its
/// `snake_case` form (`"HTTPServer"` becomes `"http_server"`) and never fails. Under [`Format::Flat`]
/// the value keeps only its lower-cased letters and digits (`"Sign-In"` becomes `"signin"`) and
/// never fails. Under [`Format::Verbatim`] the value is returned unchanged.
///
/// Normalizing drops the trailing zeros and the exponent notation that would otherwise leave two
/// spellings of one value differing as strings.
fn canonicalize_value(value: String, format: Format) -> Result<String, String> {
    match format {
        Format::Verbatim => Ok(value),
        Format::Numeric | Format::Identifier | Format::Flat => {
            let mut out = String::with_capacity(value.len());
            append_formatted(&mut out, &value, format)?;
            Ok(out)
        }
    }
}

/// Formats `value` according to `format` and appends the result to `out`.
fn append_formatted(out: &mut String, value: &str, format: Format) -> Result<(), String> {
    match format {
        Format::Verbatim => out.push_str(value),
        Format::Numeric => {
            let number = parse_number(value)
                .ok_or_else(|| format!("same-as-format=numeric but \"{value}\" is not a number"))?;
            write!(out, "{}", number.normalized()).expect("writing to a String is infallible");
        }
        // snake_case keeps the word breaks, so a violation message stays readable, and two names
        // that only split the same letters differently still differ.
        Format::Identifier => {
            write!(out, "{}", AsSnakeCase(value)).expect("writing to a String is infallible");
        }
        Format::Flat => {
            out.extend(
                value
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase),
            );
        }
    }
    Ok(())
}

/// Returns `None` when the two sides agree under `mode`, or `Some(reason)` describing the mismatch.
///
/// Set, sequence, and single are symmetric; `Mode::Subset` is directional (`source` ⊆ `target`).
/// A side without records is a mismatch in every mode, naming which side has no values.
fn disagreement(source: &[Record], target: &[Record], mode: Mode) -> Option<String> {
    match (source.is_empty(), target.is_empty()) {
        (true, false) => Some("this block has no values".to_string()),
        (false, true) => Some("the target has no values".to_string()),
        (true, true) => Some("neither side has values".to_string()),
        (false, false) => match mode {
            Mode::Single => single_disagreement(source, target),
            Mode::Sequence => sequence_disagreement(source, target),
            Mode::Set => set_disagreement(source, target),
            Mode::Subset => subset_disagreement(source, target),
        },
    }
}

/// Returns `None` when the records of `source` and `target` have the same groups, or when a side
/// has no records. Records with different groups are never equal, and a message that listed them
/// all would hide why.
///
/// Every record of one side has the same groups, so the first record of each side is enough.
fn groups_disagreement(source: &[Record], target: &[Record]) -> Option<String> {
    match (source.first(), target.first()) {
        (Some(source), Some(target)) => (source.groups() != target.groups()).then(|| {
            format!(
                "same-as-pattern groups differ: {} != {}",
                source.groups().join(", "),
                target.groups().join(", ")
            )
        }),
        // A side without records has no groups. `disagreement` reports that side.
        (None, _) | (_, None) => None,
    }
}

/// Returns `None` when each side holds exactly one record and the two are equal.
///
/// A side with a different count is itself a mismatch: the block's content does not have the
/// shape the mode asks for, so it is reported like any other mismatch.
fn single_disagreement(source: &[Record], target: &[Record]) -> Option<String> {
    match (source, target) {
        ([source], [target]) => (source != target).then(|| {
            match (source.lone_value(), target.lone_value()) {
                // Quotes keep values apart in a list or a record. A lone value on each side needs
                // none.
                (Some(source_value), Some(target_value)) => {
                    format!("{source_value} != {target_value}")
                }
                (None, _) | (_, None) => format!("{source} != {target}"),
            }
        }),
        _ => Some(format!(
            "same-as-mode=single requires exactly one value per side (got {} and {})",
            source.len(),
            target.len()
        )),
    }
}

/// Returns `None` when both sides hold the same records in the same order.
fn sequence_disagreement(source: &[Record], target: &[Record]) -> Option<String> {
    (source != target)
        .then(|| format!("{} != {}", records_display(source), records_display(target)))
}

/// Returns `None` when both sides hold the same records, in any order and with any repeats.
///
/// When they differ, lists the records in `target` that `source` lacks as `missing`, and the
/// records in `source` that `target` lacks as `missing from target`, omitting an empty side. Each
/// list keeps first-seen order without repeats: repeats don't change the result, and listing
/// shared records hides what disagrees in a long block.
fn set_disagreement(source: &[Record], target: &[Record]) -> Option<String> {
    let source_set: HashSet<&Record> = source.iter().collect();
    let target_set: HashSet<&Record> = target.iter().collect();
    if source_set == target_set {
        return None;
    }
    let missing = missing_from(target, &source_set);
    let missing_from_target = missing_from(source, &target_set);
    match (missing.is_empty(), missing_from_target.is_empty()) {
        (true, true) => None,
        (false, true) => Some(format!("missing: {}", records_display(missing))),
        (true, false) => Some(format!(
            "missing from target: {}",
            records_display(missing_from_target)
        )),
        (false, false) => Some(format!(
            "missing: {}; missing from target: {}",
            records_display(missing),
            records_display(missing_from_target)
        )),
    }
}

/// Returns `None` when every record of `source` is also in `target`.
///
/// The reason lists each missing record once, at its first position in `source`. A repeat doesn't
/// change the result, and in a long block it makes a long message.
fn subset_disagreement(source: &[Record], target: &[Record]) -> Option<String> {
    let target_set: HashSet<&Record> = target.iter().collect();
    let missing = missing_from(source, &target_set);
    (!missing.is_empty()).then(|| {
        format!(
            "not a subset; missing from target: {}",
            records_display(missing)
        )
    })
}

/// Elements of `candidates` that are absent from `present`, without repeats, in first-seen order.
fn missing_from<'a>(candidates: &'a [Record], present: &HashSet<&Record>) -> Vec<&'a Record> {
    let mut seen = HashSet::new();
    candidates
        .iter()
        .filter(|record| !present.contains(record) && seen.insert(*record))
        .collect()
}

/// How a message shows a list of records, such as `["red", "blue"]`.
fn records_display<'r>(records: impl IntoIterator<Item = &'r Record>) -> String {
    let records: Vec<String> = records.into_iter().map(ToString::to_string).collect();
    format!("[{}]", records.join(", "))
}

#[derive(Serialize)]
struct SameAsViolation<'a> {
    /// The file of a `same-as` reference. Absent for a `same-as-paths` glob.
    #[serde(skip_serializing_if = "Option::is_none")]
    target_file: Option<&'a RepoPath>,
    /// A block name, or a symbol path with its leading `#`. Absent for a whole-file reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    target_name: Option<&'a str>,
    /// The `same-as-paths` glob. Absent for a `same-as` reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    target_paths: Option<&'a str>,
    reason: &'a str,
}

/// The violation of `block` in `file_path`. `target` is how the message shows the target, such as
/// `file VERSION`.
fn create_violation(
    file_path: &RepoPath,
    block: &Block,
    target: &str,
    data: SameAsViolation<'_>,
) -> anyhow::Result<Violation> {
    let message = format!(
        "Block {} disagrees with {target}: {}",
        block.label(file_path),
        data.reason,
    );
    Ok(Violation::new(
        block.start_tag_position_range.clone().into(),
        file_path,
        block,
        Validator::SameAs,
        message,
        // A block may be compared against several targets, so the target identifies this violation.
        Some(target),
        Some(serde_json::to_value(data)?),
    ))
}

/// What `same-as` saw in one block.
///
/// serde writes the keys in the order the fields are declared, and the output keeps its keys
/// sorted. So declare the fields in alphabetical order.
#[derive(Serialize, Debug)]
struct SameAsTrace {
    mode: Mode,
    /// What `same-as-paths` saw. `None` for a block without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    paths: Option<PathsTrace>,
    /// The block's records after `same-as-format`. `None` when extracting or formatting them fails.
    records: Option<Vec<Record>>,
    /// The block's raw leaf symbol paths before `same-as-pattern` and `same-as-format`. `None`
    /// when `same-as-symbols` is not set or extracting leaf paths fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    symbol_paths: Option<Vec<String>>,
    /// One entry for each reference in `same-as`, in the order the attribute lists them.
    targets: Vec<TargetTrace>,
}

/// What `same-as` saw in one target of a block.
#[derive(Serialize, Debug)]
struct TargetTrace {
    /// The reason the violation shows, or `None` when the two sides agree.
    reason: Option<String>,
    /// The target's records after the block's `same-as-format`. `None` when extracting or
    /// formatting them fails.
    records: Option<Vec<Record>>,
    /// The target's raw leaf symbol paths before `same-as-pattern` and `same-as-format`. `None`
    /// when `same-as-symbols` is not set or extracting leaf paths fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    symbol_paths: Option<Vec<String>>,
    /// The target, as the violation shows it.
    target: String,
}

/// What `same-as` saw in the paths that a `same-as-paths` glob matches.
#[derive(Serialize, Debug)]
struct PathsTrace {
    glob: String,
    /// The paths the glob matches, sorted. A directory ends with `/`.
    matched: Vec<String>,
    /// The reason the violation shows, or `None` when the two sides agree.
    reason: Option<String>,
    /// The records of the paths after the block's `same-as-format`. `None` when a value fails the
    /// format.
    records: Option<Vec<Record>>,
}

#[cfg(test)]
mod validate_tests {
    use super::*;
    use crate::blocks::test_utils::virtual_block;
    use crate::diff::{LineChange, LineChangeKind};
    use crate::fs::test_utils::FakeFileSystem;
    use crate::repo_path::RepoPath;
    use crate::validators::test_utils::validation_context;
    use crate::validators::test_utils::validation_context_with_changes;
    use crate::validators::test_utils::{
        checked_lines, merge_validation_contexts, violation_count, with_virtual_blocks,
    };

    /// Build a validator with a fake filesystem seeded with `files` (path, contents). Used by every
    /// same-as unit test; pass `&[]` when the target is in-scope (no disk read).
    pub(super) fn validator(files: &[(&str, &str)]) -> SameAsValidator<FakeFileSystem> {
        let map = files
            .iter()
            .map(|(p, c)| (p.to_string(), c.to_string()))
            .collect();
        SameAsValidator::new(Arc::new(FakeFileSystem::new(map)))
    }

    #[test]
    fn block_differing_from_a_target_in_the_same_file_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "config.py",
            "# <block same-as=\":b\">\nvalue = 10\n# </block>\n# <block name=\"b\">\nvalue = 20\n# </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations
            .get(&RepoPath::from_reference("config.py")?)
            .unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        Ok(())
    }

    #[test]
    fn block_equal_to_a_target_in_the_same_file_returns_no_violations() -> anyhow::Result<()> {
        let context = validation_context(
            "config.py",
            "# <block same-as=\":b\">\nvalue = 10\n# </block>\n# <block name=\"b\">\nvalue = 10\n# </block>",
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn block_equal_to_a_target_in_another_in_scope_file_returns_no_violations() -> anyhow::Result<()>
    {
        let context = merge_validation_contexts(vec![
            validation_context("a.rs", "// <block same-as=\"b.md:doc\">\nX\n// </block>"),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"doc\">)\n\nX\n\n[//]: # (</block>)",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn block_referencing_a_missing_target_returns_a_violation() -> anyhow::Result<()> {
        let source = "# <block same-as=\":nope\">\nvalue = 10\n# </block>";
        let context = validation_context("config.py", source);
        // The file exists but has no block named "nope"; confirming its absence requires reading the
        // full file, so the filesystem is seeded with it.
        let violations = validator(&[("config.py", source)])
            .validate(&context)?
            .violations;
        let violations = violations
            .get(&RepoPath::from_reference("config.py")?)
            .unwrap();
        assert_eq!(violations.len(), 1);
        assert!(
            violations[0]
                .as_simple_diagnostic()
                .message()
                .ends_with("disagrees with config.py:nope: target block not found"),
            "unexpected message: {}",
            violations[0].as_simple_diagnostic().message()
        );
        Ok(())
    }

    #[test]
    fn block_referencing_an_out_of_scope_target_resolves_it_from_disk() -> anyhow::Result<()> {
        // Only the source is in scope; the target file is provided through the fake filesystem.
        let context = validation_context("a.rs", "// <block same-as=\"b.md:doc\">\nX\n// </block>");
        let v = validator(&[(
            "b.md",
            "[//]: # (<block name=\"doc\">)\n\nX\n\n[//]: # (</block>)",
        )]);
        assert!(v.validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn block_equal_to_a_virtual_block_outside_the_scan_returns_no_violations() -> anyhow::Result<()>
    {
        let source = r#"// <block same-as="package.json:version">
1.2.3
// </block>
"#;
        // Only `a.rs` is in scope, so the validator reads `package.json` itself. The block it
        // refers to is declared in the config file. The block of `other.json` must not be looked
        // for in `package.json`.
        let context = with_virtual_blocks(
            validation_context("a.rs", source),
            vec![
                virtual_block("other.json#/x", &[])?,
                virtual_block("package.json#/version", &[("name", "version")])?,
            ],
        );
        let v = validator(&[("package.json", r#"{"version": "1.2.3"}"#)]);

        assert!(v.validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn virtual_block_that_does_not_resolve_in_a_file_outside_the_scan_returns_an_error()
    -> anyhow::Result<()> {
        let source = r#"// <block same-as="package.json:version">
1.2.3
// </block>
"#;
        let context = with_virtual_blocks(
            validation_context("a.rs", source),
            vec![
                virtual_block("package.json#/version", &[("name", "version")])?,
                virtual_block("package.json#/versoin", &[])?,
            ],
        );
        let v = validator(&[("package.json", r#"{"version": "1.2.3"}"#)]);

        let error = v.validate(&context).unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            "invalid block at line 7 of \"blockwatch.toml\": target package.json#/versoin does \
             not resolve: symbol not found; did you mean: /version"
        );
        Ok(())
    }

    #[test]
    fn block_with_an_unmodified_sibling_target_resolves_it_from_disk() -> anyhow::Result<()> {
        // Diff mode: only the source block is modified, so the sibling target block in the same file
        // is filtered out of the validation context. The target must still be resolved (from disk),
        // not reported as missing.
        let source = "# <block same-as=\":b\">\nvalue = 10\n# </block>\n# <block name=\"b\">\nvalue = 10\n# </block>";
        let context = validation_context_with_changes(
            "config.py",
            source,
            vec![LineChange {
                line: 2,
                kind: LineChangeKind::Added,
            }],
        );
        let v = validator(&[("config.py", source)]);
        assert!(v.validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn no_pattern_in_the_default_mode_with_lines_in_another_order_returns_a_violation()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b">
red
blue
# </block>
# <block name="b">
blue
red
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"["red", "blue"] != ["blue", "red"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn no_pattern_in_set_mode_with_lines_in_another_order_returns_no_violations()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-mode="set">
red
blue
# </block>
# <block name="b">
blue
red
blue
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn no_pattern_in_subset_mode_with_each_line_in_the_target_returns_no_violations()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-mode="subset">
blue
# </block>
# <block name="b">
red
blue
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn no_pattern_in_single_mode_with_two_lines_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-mode="single">
red
blue
# </block>
# <block name="b">
red
blue
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.ends_with("(got 2 and 2)"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn no_pattern_and_a_target_with_one_in_another_order_returns_a_violation() -> anyhow::Result<()>
    {
        // Only the block's own pattern decides the default mode. The target's pattern doesn't.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b">
red
blue
# </block>
# <block name="b" same-as-pattern="[a-z]+">
blue, red, blue
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"["red", "blue"] != ["blue", "red", "blue"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn pattern_and_a_target_without_one_in_another_order_returns_no_violations()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="[a-z]+">
red, blue
# </block>
# <block name="b">
blue
red
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn no_pattern_with_empty_blocks_returns_a_violation() -> anyhow::Result<()> {
        // Two empty blocks agree, but they keep nothing in sync. That is almost always a start or
        // an end tag in the wrong place.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b">
# </block>
# <block name="b">

# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with("disagrees with a.py:b: neither side has values"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn pattern_in_the_default_mode_ignores_value_order() -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"(?P<value>[a-z]+)\">\ngo\nrust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[a-z]+\">)\n\nrust\ngo\n\n[//]: # (</block>)",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_with_a_missing_value_returns_a_violation() -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"(?P<value>[a-z]+)\">\ngo\nrust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[a-z]+\">)\n\ngo\n\n[//]: # (</block>)",
            ),
        ]);
        assert_eq!(validator(&[]).validate(&context)?.violations.len(), 1);
        Ok(())
    }

    #[test]
    fn pattern_collects_every_value_on_a_line() -> anyhow::Result<()> {
        // Both sides hold the same two values; only the layout differs.
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"(?P<value>[a-z]+)\">\ngo rust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[a-z]+\">)\n\ngo\nrust\n\n[//]: # (</block>)",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_compares_values_regardless_of_how_lines_group_them() -> anyhow::Result<()> {
        // Both sides list A, B, C, D in that order, split across lines differently. A pattern
        // compares the values a block yields, not the layout it yields them in, which is what lets
        // two blocks in unrelated formats be compared at all. Regrouping alone is therefore not a
        // disagreement, even in sequence mode.
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"(?P<value>[A-Z]+)\" same-as-mode=\"sequence\">\nA, B\nC, D\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[A-Z]+\">)\n\nA, B, C\nD\n\n[//]: # (</block>)",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_matches_that_are_empty_are_skipped() -> anyhow::Result<()> {
        // "[a-z]*" produces the following matches: "go", "", "", "", "rust", "".
        // The empty ones should be skipped.
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"(?P<value>[a-z]*)\" same-as-mode=\"sequence\">\ngo 1 rust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[a-z]*\">)\n\ngo\nrust\n\n[//]: # (</block>)",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_with_a_value_group_not_in_the_match_skips_the_match() -> anyhow::Result<()> {
        // The `none` line matches the branch without the `value` group.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="^(?:none|(?P<value>\w+))$">
none
red
# </block>
# <block name="b">
red
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_with_several_groups_and_a_swapped_value_returns_a_violation() -> anyhow::Result<()> {
        // The values alone agree: each side holds 1 and 2. Only `red` and `blue` hold them the other
        // way round.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
red = 1
blue = 2
# </block>
# <block name="b" same-as-pattern="(?P<name>\w+): (?P<value>\d+)">
red: 2
blue: 1
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.ends_with(
                r#": missing: [{name: "red", value: "2"}, {name: "blue", value: "1"}]; missing from target: [{name: "red", value: "1"}, {name: "blue", value: "2"}]"#
            ),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn pattern_with_groups_in_a_different_order_returns_no_violations() -> anyhow::Result<()> {
        // Groups match by name, not by their place in the pattern, so the target can write the
        // value first.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
red = 1
blue = 2
# </block>
# <block name="b" same-as-pattern="(?P<value>\d+) is (?P<name>\w+)">
2 is blue
1 is red
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn patterns_with_different_groups_return_a_violation() -> anyhow::Result<()> {
        // Records with different groups are never equal, so the message says that instead of
        // listing both sides.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
red = 1
# </block>
# <block name="b" same-as-pattern="(?P<value>\d+)">
red: 1
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with("same-as-pattern groups differ: name, value != value"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn pattern_with_another_group_not_in_the_match_skips_the_match() -> anyhow::Result<()> {
        // The `3` line matches without the `name` group.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="^(?:(?P<name>\w+) = )?(?P<value>\d+)$">
red = 1
3
# </block>
# <block name="b" same-as-pattern="(?P<name>\w+): (?P<value>\d+)">
red: 1
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn pattern_matching_nothing_on_both_sides_returns_a_violation() -> anyhow::Result<()> {
        // Neither block contains a digit, so the pattern extracts no records on either side.
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:langs\" same-as-pattern=\"[0-9]+\">\ngo\nrust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"langs\" same-as-pattern=\"[0-9]+\">)\n\nrust\ngo\n\n[//]: # (</block>)",
            ),
        ]);
        assert_eq!(validator(&[]).validate(&context)?.violations.len(), 1);
        Ok(())
    }

    #[test]
    fn pattern_matching_nothing_in_the_block_returns_a_violation() -> anyhow::Result<()> {
        // An empty list is a subset of any list, so `subset` would pass whatever the target holds.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-mode="subset" same-as-pattern="id=(?P<value>\d+)">
ids = 1, 2
# </block>
# <block name="b" same-as-pattern="id=(?P<value>\d+)">
id=1
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with("disagrees with a.py:b: this block has no values"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn pattern_matching_nothing_in_the_target_returns_a_violation() -> anyhow::Result<()> {
        // The values alone, `["1"] != []`, would not say that the target's pattern found nothing.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern="id=(?P<value>\d+)">
id=1
# </block>
# <block name="b" same-as-pattern="id=(?P<value>\d+)">
ids = 1, 2
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with("disagrees with a.py:b: the target has no values"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn set_mode_with_repeated_values_lists_each_once_in_first_seen_order() -> anyhow::Result<()> {
        // A set mismatch lists each side's unique values once in first-seen order and skips shared values.
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-pattern=\"(?P<value>[a-z]+)\">\ngamma\nshared\nbeta\ngamma\nbeta\n// </block>\n// <block name=\"b\" same-as-pattern=\"(?P<value>[a-z]+)\">\ndelta\nshared\nalpha\ndelta\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.ends_with(
                r#": missing: ["delta", "alpha"]; missing from target: ["gamma", "beta"]"#
            ),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn set_mode_with_values_missing_from_target_only_lists_missing_from_target()
    -> anyhow::Result<()> {
        // When the block has values missing from the target only, the message lists only `missing from target`.
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-mode=\"set\">\nshared\nextra2\nextra1\nextra2\n// </block>\n// <block name=\"b\">\nshared\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#": missing from target: ["extra2", "extra1"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn set_mode_with_missing_values_only_lists_missing() -> anyhow::Result<()> {
        // When the target has values missing from the block, the message lists only `missing`.
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-mode=\"set\">\nshared\n// </block>\n// <block name=\"b\">\nshared\nmissing2\nmissing1\nmissing2\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#": missing: ["missing2", "missing1"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn sequence_mode_with_reordered_values_returns_a_violation() -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.rs",
                "// <block same-as=\"b.md:l\" same-as-pattern=\"(?P<value>[a-z]+)\" same-as-mode=\"sequence\">\ngo\nrust\n// </block>",
            ),
            validation_context(
                "b.md",
                "[//]: # (<block name=\"l\" same-as-pattern=\"[a-z]+\">)\n\nrust\ngo\n\n[//]: # (</block>)",
            ),
        ]);
        assert_eq!(validator(&[]).validate(&context)?.violations.len(), 1);
        Ok(())
    }

    #[test]
    fn single_mode_with_an_extra_value_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-pattern=\"(?P<value>[0-9]+)\" same-as-mode=\"single\">\n1\n2\n// </block>\n// <block name=\"b\">\n1\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        Ok(())
    }

    #[test]
    fn single_mode_with_several_groups_and_a_different_value_returns_a_violation()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-mode="single" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
red = 1
# </block>
# <block name="b" same-as-pattern="(?P<name>\w+): (?P<value>\d+)">
red: 2
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"{name: "red", value: "1"} != {name: "red", value: "2"}"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn subset_mode_with_all_values_present_returns_no_violations() -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "test.rs",
                "// <block same-as=\"src.rs:vars\" same-as-mode=\"subset\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\nAPI_URL\n// </block>",
            ),
            validation_context(
                "src.rs",
                "// <block name=\"vars\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\nAPI_URL\n// </block>",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn subset_mode_with_a_missing_value_returns_a_violation() -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "test.rs",
                "// <block same-as=\"src.rs:vars\" same-as-mode=\"subset\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\nEXTRA\n// </block>",
            ),
            validation_context(
                "src.rs",
                "// <block name=\"vars\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\n// </block>",
            ),
        ]);
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations
            .get(&RepoPath::from_reference("test.rs")?)
            .unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        Ok(())
    }

    #[test]
    fn subset_mode_with_repeated_missing_values_lists_each_once_in_first_seen_order()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-mode=\"subset\" same-as-pattern=\"(?P<value>[a-z]+)\">\ngamma\nalpha\nbeta\ngamma\nbeta\n// </block>\n// <block name=\"b\">\nalpha\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"missing from target: ["gamma", "beta"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn subset_mode_with_a_superset_source_returns_a_violation() -> anyhow::Result<()> {
        // Subset is not symmetric: a superset on the source side fails even though the reverse
        // relation would hold.
        let context = merge_validation_contexts(vec![
            validation_context(
                "test.rs",
                "// <block same-as=\"src.rs:vars\" same-as-mode=\"subset\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\nAPI_URL\n// </block>",
            ),
            validation_context(
                "src.rs",
                "// <block name=\"vars\" same-as-pattern=\"(?P<value>[A-Z_]+)\">\nAPI_KEY\n// </block>",
            ),
        ]);
        assert_eq!(validator(&[]).validate(&context)?.violations.len(), 1);
        Ok(())
    }

    #[test]
    fn numeric_format_with_equal_values_written_differently_returns_no_violations()
    -> anyhow::Result<()> {
        let context = merge_validation_contexts(vec![
            validation_context(
                "a.yaml",
                "# <block same-as=\"b.rs:port\" same-as-pattern=\"(?P<value>[0-9]+)\" same-as-format=\"numeric\" same-as-mode=\"single\">\nport: 8080\n# </block>",
            ),
            validation_context(
                "b.rs",
                "// <block name=\"port\" same-as-pattern=\"(?P<value>[0-9.]+)\">\n8080.0\n// </block>",
            ),
        ]);
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn numeric_format_without_a_pattern_and_equal_numbers_returns_no_violations()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="numeric">
1
2
# </block>
# <block name="b">
1.0
2
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn numeric_format_with_a_non_numeric_value_returns_a_violation() -> anyhow::Result<()> {
        // A non-numeric token under `same-as-format=numeric` is a shape mismatch of the asserted
        // value, reported as a violation on the block rather than aborting the run.
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-pattern=\"(?P<value>\\w+)\" same-as-format=\"numeric\">\nabc\n// </block>\n// <block name=\"b\">\n1\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        Ok(())
    }

    #[test]
    fn numeric_format_with_integers_beyond_float_precision_returns_a_violation()
    -> anyhow::Result<()> {
        // Both identifiers round to the same floating point number, so comparing them as floats
        // would call two different ids equal.
        let context = validation_context(
            "a.py",
            "# <block same-as=\":b\" same-as-pattern=\"(?P<value>\\d+)\" same-as-format=\"numeric\" same-as-mode=\"single\">\nid = 9007199254740992\n# </block>\n# <block name=\"b\" same-as-pattern=\"(?P<value>\\d+)\">\nid = 9007199254740993\n# </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        assert!(
            file[0]
                .message
                .contains("9007199254740992 != 9007199254740993"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn numeric_format_with_values_beyond_float_range_returns_a_violation() -> anyhow::Result<()> {
        // Values this large overflow a floating point number to infinity, which makes every one of
        // them compare equal to the others.
        let context = validation_context(
            "a.py",
            "# <block same-as=\":b\" same-as-format=\"numeric\" same-as-mode=\"single\">\n1e400\n# </block>\n# <block name=\"b\">\n1e500\n# </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].code, Validator::SameAs);
        Ok(())
    }

    #[test]
    fn numeric_format_ignores_digit_separators() -> anyhow::Result<()> {
        // The same quantity spelled with and without separators, as two languages would write it.
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-format=\"numeric\" same-as-mode=\"single\">\n1_000_000\n// </block>\n// <block name=\"b\">\n1000000\n// </block>",
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn numeric_format_with_a_misplaced_digit_separator_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-format=\"numeric\" same-as-mode=\"single\">\n1_000_\n// </block>\n// <block name=\"b\">\n1000\n// </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.contains("is not a number"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn numeric_format_with_an_infinite_value_returns_a_violation() -> anyhow::Result<()> {
        // Infinity and NaN are float-specific spellings, not numbers a source file can hold, so
        // they are rejected like any other non-numeric token even when both sides spell them the
        // same way.
        let context = validation_context(
            "a.py",
            "# <block same-as=\":b\" same-as-format=\"numeric\" same-as-mode=\"single\">\ninf\n# </block>\n# <block name=\"b\">\ninf\n# </block>",
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.contains("is not a number"),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn identifier_format_with_one_name_in_different_styles_returns_no_violations()
    -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-pattern="(?P<value>\w+)," same-as-format="identifier">
PreExistingFailure,
ToolBlocked,
RetryLimit,
// </block>
// <block name="b" same-as-pattern="(?P<value>\S+)">
pre-existing-failure
TOOL_BLOCKED
retryLimit
// </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn identifier_format_with_an_acronym_returns_no_violations() -> anyhow::Result<()> {
        // A run of capitals is one word, so `HTTP` is not split letter by letter.
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-format="identifier">
HTTPServer
// </block>
// <block name="b">
http-server
// </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn identifier_format_with_words_split_differently_returns_a_violation() -> anyhow::Result<()> {
        // The same letters split into different words are different names. For example, serde
        // turns `Signin` into `signin`, so docs that say `sign-in` are wrong.
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-format="identifier">
Signin
// </block>
// <block name="b">
sign-in
// </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.contains(r#"["signin"] != ["sign_in"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn flat_format_with_one_name_in_different_styles_returns_no_violations() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-pattern="(?P<value>\w+)," same-as-format="flat">
DarkRed,
LightBlue,
PaleGreen,
// </block>
// <block name="b" same-as-pattern="(?P<value>\S+)">
darkred
light-blue
PALE_GREEN
// </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn flat_format_with_words_split_differently_returns_no_violations() -> anyhow::Result<()> {
        // Unlike `same-as-format="identifier"`, where the words break doesn't count.
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-format="flat">
Signin
// </block>
// <block name="b">
sign-in
// </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn flat_format_with_a_missing_digit_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-format="flat">
DarkRed2
// </block>
// <block name="b">
dark-red
// </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.contains(r#"["darkred2"] != ["darkred"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn flat_format_with_a_missing_accent_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            r#"// <block same-as=":b" same-as-format="flat">
CAFÉ
// </block>
// <block name="b">
cafe
// </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.contains(r#"["café"] != ["cafe"]"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn same_as_format_trims_single_and_group_entries() -> anyhow::Result<()> {
        let single = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format=" numeric ">
1.0
# </block>
# <block name="b">
1
# </block>
"#,
        );
        assert!(validator(&[]).validate(&single)?.violations.is_empty());

        let grouped = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format=" count : numeric , label : identifier " same-as-pattern="(?P<label>\w+) = (?P<count>\d+)">
redBall = 1.0
# </block>
# <block name="b" same-as-pattern="(?P<label>\w+): (?P<count>[\d.]+)">
red_ball: 1
# </block>
"#,
        );
        assert!(validator(&[]).validate(&grouped)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn one_format_with_several_groups_applies_to_every_group() -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="numeric" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
red = 1
# </block>
# <block name="b" same-as-pattern="(?P<name>\w+): (?P<value>\d+)">
red: 1
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"same-as-format=numeric but "red" is not a number"#),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn format_for_one_group_compares_the_other_groups_as_written() -> anyhow::Result<()> {
        // `1.0` reads as the number 1, but `Red` and `red` differ as written.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="value:numeric" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
Red = 1
# </block>
# <block name="b" same-as-pattern="(?P<name>\w+): (?P<value>[\d.]+)">
red: 1.0
# </block>
"#,
        );
        let violations = validator(&[]).validate(&context)?.violations;
        let file = violations.get(&RepoPath::from_reference("a.py")?).unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0].message.ends_with(
                r#": missing: [{name: "red", value: "1"}]; missing from target: [{name: "Red", value: "1"}]"#
            ),
            "unexpected message: {}",
            file[0].message
        );
        Ok(())
    }

    #[test]
    fn formats_for_several_groups_return_no_violations() -> anyhow::Result<()> {
        // A space after the comma is allowed, as it is between `same-as` targets.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="name:identifier, value:numeric" same-as-pattern="(?P<name>\w+) = (?P<value>\d+)">
RedColor = 1
# </block>
# <block name="b" same-as-pattern="(?P<name>[\w-]+): (?P<value>[\d.]+)">
red-color: 1.0
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn format_for_the_value_group_of_a_block_without_a_pattern_returns_no_violations()
    -> anyhow::Result<()> {
        // Without a pattern, each line is the one group `value`.
        let context = validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="value:numeric">
1
# </block>
# <block name="b">
1.0
# </block>
"#,
        );
        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn mode_in_capitals_is_read_like_the_lowercase_mode() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-pattern=\"(?P<value>[0-9]+)\" same-as-mode=\"SEQUENCE\">\n1\n2\n// </block>\n// <block name=\"b\">\n2\n1\n// </block>",
        );

        let violations = validator(&[]).validate(&context)?.violations;

        let file = violations.get(&RepoPath::from_reference("a.rs")?).unwrap();
        assert_eq!(file.len(), 1);
        Ok(())
    }

    #[test]
    fn mode_with_surrounding_spaces_is_trimmed() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-mode=\" set \">\n1\n2\n// </block>\n// <block name=\"b\">\n2\n1\n// </block>",
        );

        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn format_in_capitals_is_read_like_the_lowercase_format() -> anyhow::Result<()> {
        let context = validation_context(
            "a.rs",
            "// <block same-as=\":b\" same-as-pattern=\"(?P<value>[0-9.]+)\" same-as-format=\"Numeric\">\n1\n// </block>\n// <block name=\"b\">\n1.0\n// </block>",
        );

        assert!(validator(&[]).validate(&context)?.violations.is_empty());
        Ok(())
    }

    #[test]
    fn block_equal_to_a_whole_file_target_returns_no_violations() -> anyhow::Result<()> {
        // The target is a format with no grammar, so it can only be referenced as a whole file.
        let context = validation_context(
            "version.rs",
            "// <block same-as=\"VERSION\">\n1.2.3\n// </block>",
        );

        let report = validator(&[("VERSION", "1.2.3\n")]).validate(&context)?;

        assert_eq!(violation_count(&report), 0);
        Ok(())
    }

    #[test]
    fn block_differing_from_a_whole_file_target_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "version.rs",
            "// <block same-as=\"VERSION\">\n1.2.3\n// </block>",
        );

        let violations = validator(&[("VERSION", "9.9.9\n")])
            .validate(&context)?
            .violations;

        let file = violations
            .get(&RepoPath::from_reference("version.rs")?)
            .unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .starts_with("Block version.rs:(unnamed) at line 1 disagrees with VERSION:"),
            "unexpected message: {}",
            file[0].message
        );
        assert_eq!(
            file[0].data.as_ref().unwrap()["target_file"],
            serde_json::json!("VERSION")
        );
        assert!(
            file[0].data.as_ref().unwrap().get("target_name").is_none(),
            "a whole-file target has no block name"
        );
        Ok(())
    }

    #[test]
    fn same_as_pattern_selects_values_from_a_whole_file_target() -> anyhow::Result<()> {
        // The file has no block to carry a pattern of its own, so the referencing block's applies.
        let context = validation_context(
            "version.rs",
            "// <block same-as=\"package.json\" same-as-pattern=\"\\d+\\.\\d+\\.\\d+\">\nconst VERSION: &str = \"1.2.3\";\n// </block>",
        );

        let report = validator(&[(
            "package.json",
            "{\n  \"name\": \"example\",\n  \"version\": \"1.2.3\"\n}\n",
        )])
        .validate(&context)?;

        assert_eq!(violation_count(&report), 0);
        Ok(())
    }

    #[test]
    fn whole_file_target_that_is_missing_returns_an_error() {
        let context = validation_context(
            "version.rs",
            "// <block same-as=\"gone.json\">\n1.2.3\n// </block>",
        );

        assert!(validator(&[]).validate(&context).is_err());
    }

    /// The target file of the symbol reference tests.
    const PACKAGE_JSON: &str = r#"{"dependencies": {"inngest": "4.18.1"}}"#;

    #[test]
    fn symbol_with_an_equal_value_returns_no_violations() -> anyhow::Result<()> {
        let context = validation_context(
            "deps.py",
            r#"# <block same-as="package.json#/dependencies/inngest">
4.18.1
# </block>"#,
        );

        let report = validator(&[("package.json", PACKAGE_JSON)]).validate(&context)?;

        assert_eq!(violation_count(&report), 0);
        Ok(())
    }

    #[test]
    fn symbol_with_a_different_value_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "deps.py",
            r#"# <block same-as="package.json#/dependencies/inngest">
4.18.0
# </block>"#,
        );

        let violations = validator(&[("package.json", PACKAGE_JSON)])
            .validate(&context)?
            .violations;

        let file = violations
            .get(&RepoPath::from_reference("deps.py")?)
            .unwrap();
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .contains("disagrees with package.json#/dependencies/inngest:"),
            "unexpected message: {}",
            file[0].message
        );
        let data = file[0].data.as_ref().unwrap();
        assert_eq!(data["target_file"], serde_json::json!("package.json"));
        assert_eq!(
            data["target_name"],
            serde_json::json!("#/dependencies/inngest")
        );
        Ok(())
    }

    #[test]
    fn symbol_without_a_value_compares_the_text_of_its_definition() -> anyhow::Result<()> {
        // An object has no value, so the pattern reads the version out of the object's text.
        let context = validation_context(
            "deps.py",
            r#"# <block same-as="package.json#/dependencies" same-as-pattern="\d+\.\d+\.\d+">
4.18.1
# </block>"#,
        );

        let report = validator(&[("package.json", PACKAGE_JSON)]).validate(&context)?;

        assert_eq!(violation_count(&report), 0);
        Ok(())
    }

    #[test]
    fn missing_symbol_returns_a_violation_with_hints() -> anyhow::Result<()> {
        let context = validation_context(
            "deps.py",
            r#"# <block same-as="package.json#/dependencies/ingest">
4.18.1
# </block>"#,
        );

        let violations = validator(&[("package.json", PACKAGE_JSON)])
            .validate(&context)?
            .violations;

        let message = &violations[&RepoPath::from_reference("deps.py")?][0].message;
        assert!(
            message
                .ends_with("symbol not found; did you mean: /dependencies/inngest, /dependencies"),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn ambiguous_symbol_returns_a_violation_with_its_positions() -> anyhow::Result<()> {
        let context = validation_context(
            "deps.py",
            r#"# <block same-as="config.json#/v">
1
# </block>"#,
        );

        let violations = validator(&[("config.json", r#"{"v": 1, "v": 2}"#)])
            .validate(&context)?
            .violations;

        let message = &violations[&RepoPath::from_reference("deps.py")?][0].message;
        assert!(
            message.ends_with("ambiguous symbol, defined at 1:2, 1:10"),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn symbol_without_a_file_resolves_in_the_referencing_file() -> anyhow::Result<()> {
        let context = validation_context(
            "config.json",
            r##"{
  // <block same-as="#/version" same-as-pattern="\d+\.\d+\.\d+">
  "docs_version": "1.0.0",
  // </block>
  "version": "1.0.0"
}"##,
        );

        let report = validator(&[]).validate(&context)?;

        assert_eq!(violation_count(&report), 0);
        Ok(())
    }

    /// The repository of the `same-as-paths` tests: two services, one with a nested directory.
    const SERVICES: &[(&str, &str)] = &[
        ("services/auth/README.md", ""),
        ("services/billing/README.md", ""),
        ("services/billing/src/main.rs", ""),
    ];

    #[test]
    fn paths_target_with_an_unlisted_directory_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="services/*/" same-as-pattern="services/(?P<value>[a-z]+)"> -->
- [billing](services/billing)
<!-- </block> -->"#,
        );

        let violations = validator(SERVICES).validate(&context)?.violations;

        let file = &violations[&RepoPath::from_reference("README.md")?];
        assert_eq!(file.len(), 1);
        assert!(
            file[0]
                .message
                .ends_with(r#"disagrees with paths matching services/*/: missing: ["auth"]"#),
            "unexpected message: {}",
            file[0].message
        );
        let data = file[0].data.as_ref().unwrap();
        assert_eq!(data["target_paths"], serde_json::json!("services/*/"));
        assert!(
            data.get("target_file").is_none(),
            "a paths target has no file"
        );
        Ok(())
    }

    #[test]
    fn paths_target_lists_each_match_once_in_sorted_order() -> anyhow::Result<()> {
        // `services/billing/` holds two files but is listed once. `*` stops at `/`, so
        // `services/billing/src/` is not listed. The `sequence` mode shows the repeats that the
        // default mode would hide.
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="services/*/" same-as-pattern=".+" same-as-mode="sequence"> -->
services/billing/
<!-- </block> -->"#,
        );

        let violations = validator(SERVICES).validate(&context)?.violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message
                .ends_with(r#"["services/billing/"] != ["services/auth/", "services/billing/"]"#),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn paths_target_without_a_trailing_slash_lists_files() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="crates/*/AGENTS.md" same-as-pattern=".+"> -->
crates/b/AGENTS.md
<!-- </block> -->"#,
        );

        let violations = validator(&[
            ("crates/a/AGENTS.md", ""),
            ("crates/b/Cargo.toml", ""),
            ("crates/b/docs/AGENTS.md", ""),
        ])
        .validate(&context)?
        .violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message.ends_with(
                r#": missing: ["crates/a/AGENTS.md"]; missing from target: ["crates/b/AGENTS.md"]"#
            ),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn paths_target_without_glob_characters_lists_that_one_file() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="docs/INDEX.md" same-as-pattern=".+"> -->
docs/other.md
<!-- </block> -->"#,
        );

        let violations = validator(&[("docs/INDEX.md", ""), ("docs/other.md", "")])
            .validate(&context)?
            .violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message.ends_with(
                r#": missing: ["docs/INDEX.md"]; missing from target: ["docs/other.md"]"#
            ),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn paths_target_with_braces_lists_every_alternative() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="{services,workers}/*/" same-as-pattern=".+"> -->
services/auth/
<!-- </block> -->"#,
        );

        let violations = validator(&[("services/auth/x", ""), ("workers/mail/x", "")])
            .validate(&context)?
            .violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message.ends_with(r#": missing: ["workers/mail/"]"#),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn paths_target_matching_nothing_returns_a_violation() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="servces/*/" same-as-pattern=".+"> -->
services/auth/
<!-- </block> -->"#,
        );

        let violations = validator(SERVICES).validate(&context)?.violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message.ends_with("disagrees with paths matching servces/*/: no paths match"),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn paths_target_without_a_pattern_and_lines_in_another_order_returns_a_violation()
    -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="services/*/"> -->
services/billing/
services/auth/
<!-- </block> -->"#,
        );

        let violations = validator(SERVICES).validate(&context)?.violations;

        let message = &violations[&RepoPath::from_reference("README.md")?][0].message;
        assert!(
            message.ends_with(
                r#"["services/billing/", "services/auth/"] != ["services/auth/", "services/billing/"]"#
            ),
            "unexpected message: {message}"
        );
        Ok(())
    }

    #[test]
    fn block_with_same_as_and_same_as_paths_is_compared_with_both_targets() -> anyhow::Result<()> {
        let context = validation_context(
            "README.md",
            r#"<!-- <block same-as=":b" same-as-paths="services/*/" same-as-pattern=".+"> -->
services/auth/
<!-- </block> -->
<!-- <block name="b"> -->
services/billing/
<!-- </block> -->"#,
        );

        let violations = validator(SERVICES).validate(&context)?.violations;

        let messages: Vec<&str> = violations[&RepoPath::from_reference("README.md")?]
            .iter()
            .map(|violation| violation.message.as_str())
            .collect();
        assert_eq!(messages.len(), 2, "unexpected messages: {messages:?}");
        assert!(messages[0].contains("disagrees with README.md:b:"));
        assert!(messages[1].contains("disagrees with paths matching services/*/:"));
        Ok(())
    }

    #[test]
    fn blocks_with_and_without_same_as_records_a_check_for_the_examined_ones_only()
    -> anyhow::Result<()> {
        let context = validation_context(
            "example.py",
            r#"# <block name="source" same-as=":target">
alpha
# </block>
# <block name="target">
alpha
# </block>"#,
        );

        let report = validator(&[]).validate(&context)?;

        // Only the block with the `same-as` attribute is checked. The target block is not.
        assert_eq!(checked_lines(&report), vec![1]);
        assert_eq!(violation_count(&report), 0);
        Ok(())
    }
}

#[cfg(test)]
mod same_as_symbols_tests {
    use super::validate_tests::validator;
    use super::*;
    use crate::blocks::test_utils::virtual_block;
    use crate::repo_path::RepoPath;
    use crate::validators::test_utils::virtual_block_context;

    fn validate_virtual(
        files: &[(&str, &str)],
        target: &str,
        attributes: &[(&str, &str)],
    ) -> anyhow::Result<ValidationReport> {
        let block = virtual_block(target, attributes)?;
        let context = virtual_block_context(files, vec![block])?;
        validator(files).validate(&context)
    }

    fn violation_messages(report: &ValidationReport, file: &str) -> Vec<String> {
        let path = RepoPath::from_reference(file).expect("valid repo path");
        report
            .violations
            .get(&path)
            .into_iter()
            .flatten()
            .map(|violation| violation.message.clone())
            .collect()
    }

    #[test]
    fn whole_file_json_with_same_keys_and_different_values_passes() -> anyhow::Result<()> {
        // Matching leaf paths pass even when values, order, and RFC 6901 escapes match across files.
        let files = [
            (
                "locales/en.json",
                r#"{"auth": {"signIn": {"title": "Sign in"}}, "a/b": 1, "c~d": true}"#,
            ),
            (
                "locales/fr.json",
                r#"{"c~d": false, "a/b": 2, "auth": {"signIn": {"title": "Connexion"}}}"#,
            ),
        ];

        let report = validate_virtual(
            &files,
            "locales/fr.json",
            &[("same-as", "locales/en.json"), ("same-as-symbols", "paths")],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn whole_file_json_with_missing_and_extra_keys_reports_diff_style_paths() -> anyhow::Result<()>
    {
        // Set-mode mismatches list missing and extra leaf paths in diff style.
        let files = [
            (
                "locales/en.json",
                r#"{"auth": {"signIn": {"title": "Sign in"}, "signUp": {"description": "Create account"}}}"#,
            ),
            (
                "locales/fr.json",
                r#"{"auth": {"signIn": {"title": "Connexion"}, "extra": "Autre"}}"#,
            ),
        ];

        let report = validate_virtual(
            &files,
            "locales/fr.json",
            &[("same-as", "locales/en.json"), ("same-as-symbols", "paths")],
        )?;

        let messages = violation_messages(&report, "locales/fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with locales/en.json: missing: ["/auth/signUp/description"]; missing from target: ["/auth/extra"]"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn symbol_subtrees_with_different_roots_and_matching_keys_pass() -> anyhow::Result<()> {
        // Paths are relative to each side's resolved root symbol, not the file root.
        let files = [
            (
                "staging.yaml",
                "defaults:\n  db:\n    port: 5432\n    host: localhost\n",
            ),
            (
                "prod.yaml",
                "data:\n  db:\n    host: db.internal\n    port: 5433\n",
            ),
        ];

        let report = validate_virtual(
            &files,
            "staging.yaml#/defaults",
            &[("same-as", "prod.yaml#/data"), ("same-as-symbols", "paths")],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn symbol_subtree_with_missing_key_reports_relative_path() -> anyhow::Result<()> {
        // Missing keys inside a subtree are reported relative to that subtree's root.
        let files = [
            ("staging.yaml", "defaults:\n  db:\n    host: localhost\n"),
            (
                "prod.yaml",
                "data:\n  db:\n    host: db.internal\n    port: 5433\n",
            ),
        ];

        let report = validate_virtual(
            &files,
            "staging.yaml#/defaults",
            &[("same-as", "prod.yaml#/data"), ("same-as-symbols", "paths")],
        )?;

        let messages = violation_messages(&report, "staging.yaml");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(r#"disagrees with prod.yaml#/data: missing: ["/db/port"]"#),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn empty_root_mapping_reports_no_values_to_compare() -> anyhow::Result<()> {
        // An empty root mapping produces no paths and triggers the empty-side violation.
        let files = [("a.json", "{}"), ("b.json", r#"{"a": 1}"#)];

        let report = validate_virtual(
            &files,
            "a.json",
            &[("same-as", "b.json"), ("same-as-symbols", "paths")],
        )?;

        let messages = violation_messages(&report, "a.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with("disagrees with b.json: this block has no values"),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn invalid_source_root_reports_violation() -> anyhow::Result<()> {
        // An invalid source symbol root becomes a violation instead of aborting the run.
        let files = [("a.json", "[1, 2]"), ("b.json", r#"{"a": 1}"#)];

        let report = validate_virtual(
            &files,
            "a.json",
            &[("same-as", "b.json"), ("same-as-symbols", "paths")],
        )?;

        let messages = violation_messages(&report, "a.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with("file root is a list and has no nested paths"),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn invalid_target_root_reports_violation() -> anyhow::Result<()> {
        // An invalid target symbol root becomes a violation instead of aborting the run.
        let files = [("a.json", r#"{"a": 1}"#), ("b.json", r#"{"title": "Hi"}"#)];

        let report = validate_virtual(
            &files,
            "a.json",
            &[("same-as", "b.json#/title"), ("same-as-symbols", "paths")],
        )?;

        let messages = violation_messages(&report, "a.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with("symbol is a scalar and has no nested paths"),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn sequence_mode_with_reordered_keys_reports_order_mismatch() -> anyhow::Result<()> {
        // Explicit sequence mode compares extracted paths in document order.
        let files = [
            ("a.json", r#"{"b": 1, "a": 2}"#),
            ("b.json", r#"{"a": 9, "b": 8}"#),
        ];

        let report = validate_virtual(
            &files,
            "a.json",
            &[
                ("same-as", "b.json"),
                ("same-as-symbols", "paths"),
                ("same-as-mode", "sequence"),
            ],
        )?;

        let messages = violation_messages(&report, "a.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(r#"["/b", "/a"] != ["/a", "/b"]"#),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn subset_mode_with_source_keys_in_target_passes() -> anyhow::Result<()> {
        // Explicit subset mode passes when every source path appears in the target.
        let files = [("a.json", r#"{"a": 1}"#), ("b.json", r#"{"a": 9, "b": 8}"#)];

        let report = validate_virtual(
            &files,
            "a.json",
            &[
                ("same-as", "b.json"),
                ("same-as-symbols", "paths"),
                ("same-as-mode", "subset"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn single_mode_with_two_leaf_paths_reports_count_violation() -> anyhow::Result<()> {
        // Explicit single mode reports a violation when either side has more than one path.
        let files = [
            ("a.json", r#"{"b": 1, "a": 2}"#),
            ("b.json", r#"{"a": 9, "b": 8}"#),
        ];

        let report = validate_virtual(
            &files,
            "a.json",
            &[
                ("same-as", "b.json"),
                ("same-as-symbols", "paths"),
                ("same-as-mode", "single"),
            ],
        )?;

        let messages = violation_messages(&report, "a.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0]
                .ends_with("same-as-mode=single requires exactly one value per side (got 2 and 2)"),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn unsupported_file_format_on_either_side_returns_error() {
        // A file with no grammar stops the run on either side of same-as-symbols.
        let files = [("en.json", r#"{"a": 1}"#), ("notes.txt", "hello")];
        for (source, target) in [("en.json", "notes.txt"), ("notes.txt", "en.json")] {
            let err = validate_virtual(
                &files,
                source,
                &[("same-as", target), ("same-as-symbols", "paths")],
            )
            .unwrap_err();
            let message = format!("{err:#}");
            assert!(
                message.contains("failed to read symbol paths from notes.txt"),
                "{source} -> {target}: {message}"
            );
            assert!(
                message.contains("file format is unsupported"),
                "{source} -> {target}: {message}"
            );
        }
    }

    #[test]
    fn unreadable_code_syntax_error_returns_error() {
        // An unreadable or skipped syntax error in a compared code file stops the run.
        let files = [
            ("en.json", r#"{"a": 1}"#),
            ("consts.go", "package p\n\nconst X = (1\n"),
        ];
        let err = validate_virtual(
            &files,
            "en.json",
            &[("same-as", "consts.go"), ("same-as-symbols", "paths")],
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("failed to read symbol paths from consts.go"),
            "{err:#}"
        );
    }

    #[test]
    fn pattern_skips_unmatched_paths_and_passes() -> anyhow::Result<()> {
        // Paths that do not match `same-as-pattern` are ignored on both sides.
        let files = [
            (
                "en.json",
                r#"{"auth": {"signIn": "in", "signUp": "up"}, "meta": {"version": 1}}"#,
            ),
            (
                "fr.json",
                r#"{"auth": {"signIn": "connexion", "signUp": "inscription"}}"#,
            ),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/auth/.+"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn pattern_reports_only_matching_missing_paths() -> anyhow::Result<()> {
        // Missing paths still fail when they match `same-as-pattern`, while unmatched keys are ignored.
        let files = [
            (
                "en.json",
                r#"{"auth": {"signIn": "in", "signUp": "up"}, "meta": {"version": 1}}"#,
            ),
            (
                "fr.json",
                r#"{"auth": {"signIn": "connexion"}, "other": 2}"#,
            ),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/auth/.+"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(r#"disagrees with en.json: missing: ["/auth/signUp"]"#),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn pattern_with_named_group_compares_captured_values() -> anyhow::Result<()> {
        // Named capture groups in `same-as-pattern` extract the part of each path to compare.
        let files = [
            ("v1.json", r#"{"v1": {"auth": {"title": "in"}}}"#),
            ("v2.json", r#"{"v2": {"auth": {"title": "in2"}}}"#),
        ];

        let report = validate_virtual(
            &files,
            "v2.json",
            &[
                ("same-as", "v1.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/(?:v1|v2)/(?P<value>.+)$"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn pattern_matching_no_paths_reports_no_values_to_compare() -> anyhow::Result<()> {
        // A `same-as-pattern` that matches no leaf path reports an empty comparison side.
        let files = [
            ("en.json", r#"{"auth": {"signIn": "in"}}"#),
            ("fr.json", r#"{"auth": {"signIn": "connexion"}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/missing/.+"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with("disagrees with en.json: neither side has values"),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn pattern_in_sequence_mode_preserves_document_order() -> anyhow::Result<()> {
        // Under `same-as-mode="sequence"`, paths kept by `same-as-pattern` stay in document order.
        let files = [
            ("en.json", r#"{"meta": 1, "auth": {"a": 1, "b": 2}}"#),
            ("fr.json", r#"{"auth": {"b": 2, "a": 1}, "other": 2}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/auth/.+"),
                ("same-as-mode", "sequence"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with en.json: ["/auth/b", "/auth/a"] != ["/auth/a", "/auth/b"]"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn identifier_format_matches_different_segment_casings() -> anyhow::Result<()> {
        // `same-as-format="identifier"` normalizes each path segment to snake_case while keeping `/` intact.
        let files = [
            ("en.json", r#"{"auth": {"signIn": {"title": "Sign in"}}}"#),
            (
                "fr.json",
                r#"{"auth": {"sign_in": {"title": "Connexion"}}}"#,
            ),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "identifier"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn identifier_format_keeps_nesting_boundaries_distinct() -> anyhow::Result<()> {
        // `/a/b_c` and `/a_b/c` stay distinct under `identifier` because segments format separately.
        let files = [
            ("en.json", r#"{"a": {"b_c": 1}}"#),
            ("fr.json", r#"{"a_b": {"c": 1}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "identifier"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with en.json: missing: ["/a/b_c"]; missing from target: ["/a_b/c"]"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn flat_format_matches_different_segment_punctuation_and_casing() -> anyhow::Result<()> {
        // `same-as-format="flat"` strips non-alphanumeric characters and lowercases each segment independently.
        let files = [
            ("en.json", r#"{"auth": {"Sign-In": {"title": "Sign in"}}}"#),
            ("fr.json", r#"{"auth": {"signin": {"title": "Connexion"}}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "flat"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn flat_format_keeps_nesting_boundaries_distinct() -> anyhow::Result<()> {
        // `/a/b_c` and `/a_b/c` stay distinct under `flat` because `/` separators remain intact.
        let files = [
            ("en.json", r#"{"a": {"b_c": 1}}"#),
            ("fr.json", r#"{"a_b": {"c": 1}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "flat"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with en.json: missing: ["/a/bc"]; missing from target: ["/ab/c"]"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn numeric_format_normalizes_each_numeric_segment() -> anyhow::Result<()> {
        // `same-as-format="numeric"` normalizes every numeric path segment independently.
        let files = [
            ("en.json", r#"{"1": {"2": "two"}}"#),
            ("fr.json", r#"{"01": {"2.0": "deux"}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "numeric"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn numeric_format_with_non_numeric_segment_reports_violation() -> anyhow::Result<()> {
        // A non-numeric segment in a path fails under `same-as-format="numeric"`.
        let files = [
            ("en.json", r#"{"1": {"2": "two"}}"#),
            ("fr.json", r#"{"auth": {"1": "one"}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "numeric"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with en.json: same-as-format=numeric but "auth" is not a number"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }

    #[test]
    fn pattern_and_per_group_format_matches_equivalent_captures() -> anyhow::Result<()> {
        // Named groups captured from a symbol path are formatted by their per-group rules.
        let files = [
            ("en.json", r#"{"v1": {"auth": {"sign_in": "in"}}}"#),
            ("fr.json", r#"{"v01": {"auth": {"signIn": "connexion"}}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/v(?P<ver>\d+)/(?P<key>.+)$"),
                ("same-as-format", "ver:numeric, key:identifier"),
            ],
        )?;

        assert!(report.violations.is_empty(), "{:?}", report.violations);
        Ok(())
    }

    #[test]
    fn pattern_and_per_group_format_keeps_captured_path_nesting_distinct() -> anyhow::Result<()> {
        // Per-group formatting on a captured subpath preserves `/` nesting boundaries.
        let files = [
            ("en.json", r#"{"v1": {"a_b": {"c": 1}}}"#),
            ("fr.json", r#"{"v01": {"a": {"b_c": 1}}}"#),
        ];

        let report = validate_virtual(
            &files,
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/v(?P<ver>\d+)/(?P<key>.+)$"),
                ("same-as-format", "ver:numeric, key:identifier"),
            ],
        )?;

        let messages = violation_messages(&report, "fr.json");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].ends_with(
                r#"disagrees with en.json: missing: [{key: "a_b/c", ver: "1"}]; missing from target: [{key: "a/b_c", ver: "1"}]"#
            ),
            "unexpected message: {}",
            messages[0]
        );
        Ok(())
    }
}

#[cfg(test)]
mod trace_tests {
    use super::validate_tests::validator;
    use crate::blocks::test_utils::virtual_block;
    use crate::repo_path::RepoPath;
    use crate::validators::SyncValidator;
    use crate::validators::test_utils::{
        trace_json, validation_context, virtual_block_context, with_traces,
    };
    use serde_json::json;

    #[test]
    fn block_with_a_pattern_records_each_match_with_its_line() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-pattern='"(?P<value>[a-z]+)"'>
x = "red"
y = "blue"
# </block>
# <block name="b" same-as-pattern='"(?P<value>[a-z]+)"'>
"blue", "red"
# </block>
"#,
        ));

        let report = validator(&[]).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "red" }, "line": 2, "match": "\"red\"" },
                    { "groups": { "value": "blue" }, "line": 3, "match": "\"blue\"" }
                ],
                "targets": [
                    {
                        "records": [
                            { "groups": { "value": "blue" }, "line": 6, "match": "\"blue\"" },
                            { "groups": { "value": "red" }, "line": 6, "match": "\"red\"" }
                        ],
                        "reason": null,
                        "target": "a.py:b"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn block_without_a_pattern_records_each_line_and_the_sequence_mode() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as=":b">
red

  blue
# </block>
# <block name="b">
red
blue
# </block>
"#,
        ));

        let report = validator(&[]).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "sequence",
                "records": [
                    { "groups": { "value": "red" }, "line": 2, "match": "red" },
                    { "groups": { "value": "blue" }, "line": 4, "match": "blue" }
                ],
                "targets": [
                    {
                        "records": [
                            { "groups": { "value": "red" }, "line": 7, "match": "red" },
                            { "groups": { "value": "blue" }, "line": 8, "match": "blue" }
                        ],
                        "reason": null,
                        "target": "a.py:b"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn targets_record_the_reason_of_their_violation_in_the_order_same_as_lists_them()
    -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as=":b, :c">
red
# </block>
# <block name="b">
red
# </block>
# <block name="c">
blue
# </block>
"#,
        ));

        let report = validator(&[]).validate(&context)?;

        let violation = &report.violations[&RepoPath::from_reference("a.py")?][0];
        let reason = &violation.data.as_ref().unwrap()["reason"];
        let targets = &trace_json(&report)["targets"];
        assert_eq!(
            [&targets[0]["target"], &targets[0]["reason"]],
            [&json!("a.py:b"), &json!(null)]
        );
        assert_eq!(
            [&targets[1]["target"], &targets[1]["reason"]],
            [&json!("a.py:c"), reason]
        );
        Ok(())
    }

    #[test]
    fn format_records_the_groups_after_formatting_and_the_match_as_written() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="identifier">
DarkRed
# </block>
# <block name="b">
dark-red
# </block>
"#,
        ));

        let report = validator(&[]).validate(&context)?;

        let trace = trace_json(&report);
        assert_eq!(
            trace["records"],
            json!([{ "groups": { "value": "dark_red" }, "line": 2, "match": "DarkRed" }])
        );
        assert_eq!(
            trace["targets"][0]["records"],
            json!([{ "groups": { "value": "dark_red" }, "line": 5, "match": "dark-red" }])
        );
        Ok(())
    }

    #[test]
    fn symbol_target_records_the_lines_of_its_file() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as="doc.md#/Colors" same-as-pattern="[a-z]+$">
red
blue
# </block>
"#,
        ));

        let report = validator(&[("doc.md", "# Colors\n\n- red\n- blue\n")]).validate(&context)?;

        assert_eq!(
            trace_json(&report)["targets"][0]["records"],
            json!([
                { "groups": { "value": "red" }, "line": 3, "match": "red" },
                { "groups": { "value": "blue" }, "line": 4, "match": "blue" }
            ])
        );
        Ok(())
    }

    #[test]
    fn whole_file_target_records_the_lines_of_the_file() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as="colors.txt" same-as-pattern="[a-z]+">
red
blue
# </block>
"#,
        ));

        let report = validator(&[("colors.txt", "\nred\nblue\n")]).validate(&context)?;

        assert_eq!(
            trace_json(&report)["targets"][0]["records"],
            json!([
                { "groups": { "value": "red" }, "line": 2, "match": "red" },
                { "groups": { "value": "blue" }, "line": 3, "match": "blue" }
            ])
        );
        Ok(())
    }

    #[test]
    fn paths_target_records_the_matched_paths_and_records_without_lines() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "README.md",
            r#"<!-- <block same-as-paths="services/*/" same-as-pattern="services/(?P<value>[a-z]+)"> -->
- [auth](services/auth)
<!-- </block> -->
"#,
        ));

        let report = validator(&[("services/auth/a.rs", ""), ("services/billing/a.rs", "")])
            .validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "paths": {
                    "glob": "services/*/",
                    "matched": ["services/auth/", "services/billing/"],
                    "records": [
                        { "groups": { "value": "auth" }, "match": "services/auth" },
                        { "groups": { "value": "billing" }, "match": "services/billing" }
                    ],
                    "reason": "missing: [\"billing\"]"
                },
                "records": [
                    { "groups": { "value": "auth" }, "line": 2, "match": "services/auth" }
                ],
                "targets": []
            })
        );
        Ok(())
    }

    #[test]
    fn missing_target_records_no_records_and_the_reason() -> anyhow::Result<()> {
        let source = "# <block same-as=\":nope\">\nred\n# </block>\n";
        let context = with_traces(validation_context("a.py", source));

        let report = validator(&[("a.py", source)]).validate(&context)?;

        assert_eq!(
            trace_json(&report)["targets"],
            json!([{ "records": null, "reason": "target block not found", "target": "a.py:nope" }])
        );
        Ok(())
    }

    #[test]
    fn block_whose_value_fails_the_format_records_no_records() -> anyhow::Result<()> {
        let context = with_traces(validation_context(
            "a.py",
            r#"# <block same-as=":b" same-as-format="numeric">
ten
# </block>
# <block name="b">
10
# </block>
"#,
        ));

        let report = validator(&[]).validate(&context)?;

        let trace = trace_json(&report);
        assert_eq!(trace["records"], json!(null));
        assert_eq!(
            trace["targets"][0]["reason"],
            json!("same-as-format=numeric but \"ten\" is not a number")
        );
        Ok(())
    }

    #[test]
    fn context_without_traces_requested_records_no_trace() -> anyhow::Result<()> {
        let context = validation_context(
            "a.py",
            "# <block same-as=\":b\">\nred\n# </block>\n# <block name=\"b\">\nred\n# </block>\n",
        );

        let report = validator(&[]).validate(&context)?;

        assert_eq!(report.traces, []);
        Ok(())
    }

    #[test]
    fn same_as_symbols_records_leaf_paths_with_lines_and_set_mode() -> anyhow::Result<()> {
        // Traces for same-as-symbols record extracted leaf paths with their line numbers and set mode.
        let files = [
            (
                "fr.json",
                "{\n  \"auth\": {\n    \"signIn\": { \"title\": \"Connexion\" }\n  }\n}\n",
            ),
            (
                "en.json",
                "{\n  \"auth\": {\n    \"signIn\": { \"title\": \"Sign in\" },\n    \"signUp\": { \"title\": \"Sign up\" }\n  }\n}\n",
            ),
        ];
        let block = virtual_block(
            "fr.json",
            &[("same-as", "en.json"), ("same-as-symbols", "paths")],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "/auth/signIn/title" }, "line": 3, "match": "/auth/signIn/title" }
                ],
                "symbol_paths": ["/auth/signIn/title"],
                "targets": [
                    {
                        "records": [
                            { "groups": { "value": "/auth/signIn/title" }, "line": 3, "match": "/auth/signIn/title" },
                            { "groups": { "value": "/auth/signUp/title" }, "line": 4, "match": "/auth/signUp/title" }
                        ],
                        "reason": "missing: [\"/auth/signUp/title\"]",
                        "symbol_paths": ["/auth/signIn/title", "/auth/signUp/title"],
                        "target": "en.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_pattern_and_format_traces_filtered_formatted_paths()
    -> anyhow::Result<()> {
        let files = [
            (
                "fr.json",
                "{\n  \"auth\": {\n    \"sign_in\": { \"title\": \"Connexion\" }\n  },\n  \"meta\": { \"v\": 1 }\n}\n",
            ),
            (
                "en.json",
                "{\n  \"auth\": {\n    \"signIn\": { \"title\": \"Sign in\" }\n  },\n  \"meta\": { \"version\": 1 }\n}\n",
            ),
        ];
        let block = virtual_block(
            "fr.json",
            &[
                ("same-as", "en.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"^/auth/.+"),
                ("same-as-format", "identifier"),
            ],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "/auth/sign_in/title" }, "line": 3, "match": "/auth/sign_in/title" }
                ],
                "symbol_paths": ["/auth/sign_in/title", "/meta/v"],
                "targets": [
                    {
                        "records": [
                            { "groups": { "value": "/auth/sign_in/title" }, "line": 3, "match": "/auth/signIn/title" }
                        ],
                        "reason": null,
                        "symbol_paths": ["/auth/signIn/title", "/meta/version"],
                        "target": "en.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn minified_json_same_as_symbols_traces_line_one_for_every_leaf() -> anyhow::Result<()> {
        let files = [
            (
                "fr.json",
                r#"{"auth":{"signIn":{"title":"Connexion"},"signUp":{"title":"Inscription"}}}"#,
            ),
            (
                "en.json",
                r#"{"auth":{"signIn":{"title":"Sign in"},"signUp":{"title":"Sign up"}}}"#,
            ),
        ];
        let block = virtual_block(
            "fr.json",
            &[("same-as", "en.json"), ("same-as-symbols", "paths")],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "/auth/signIn/title" }, "line": 1, "match": "/auth/signIn/title" },
                    { "groups": { "value": "/auth/signUp/title" }, "line": 1, "match": "/auth/signUp/title" }
                ],
                "symbol_paths": ["/auth/signIn/title", "/auth/signUp/title"],
                "targets": [
                    {
                        "records": [
                            { "groups": { "value": "/auth/signIn/title" }, "line": 1, "match": "/auth/signIn/title" },
                            { "groups": { "value": "/auth/signUp/title" }, "line": 1, "match": "/auth/signUp/title" }
                        ],
                        "reason": null,
                        "symbol_paths": ["/auth/signIn/title", "/auth/signUp/title"],
                        "target": "en.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_non_matching_pattern_traces_raw_symbol_paths() -> anyhow::Result<()> {
        let files = [
            ("README.md", "# Colors\n\nSupported: `red`, `blue`.\n"),
            ("colors.json", "{\"red\": 1, \"blue\": 2}\n"),
        ];
        let block = virtual_block(
            "README.md",
            &[
                ("same-as", "colors.json"),
                ("same-as-symbols", "paths"),
                ("same-as-pattern", r"`(?P<value>\w+)`"),
            ],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [],
                "symbol_paths": ["/Colors"],
                "targets": [
                    {
                        "reason": "neither side has values",
                        "records": [],
                        "symbol_paths": ["/red", "/blue"],
                        "target": "colors.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_format_error_traces_raw_symbol_paths() -> anyhow::Result<()> {
        let files = [("a.json", "{\"red\": 1}\n"), ("b.json", "{\"blue\": 2}\n")];
        let block = virtual_block(
            "a.json",
            &[
                ("same-as", "b.json"),
                ("same-as-symbols", "paths"),
                ("same-as-format", "numeric"),
            ],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": null,
                "symbol_paths": ["/red"],
                "targets": [
                    {
                        "reason": "same-as-format=numeric but \"red\" is not a number",
                        "records": null,
                        "symbol_paths": ["/blue"],
                        "target": "b.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_unextractable_target_omits_target_symbol_paths() -> anyhow::Result<()> {
        let files = [("a.json", "{\"red\": 1}\n"), ("b.json", "[1, 2]\n")];
        let block = virtual_block(
            "a.json",
            &[("same-as", "b.json"), ("same-as-symbols", "paths")],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "/red" }, "line": 1, "match": "/red" }
                ],
                "symbol_paths": ["/red"],
                "targets": [
                    {
                        "reason": "file root is a list and has no nested paths",
                        "records": null,
                        "target": "b.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_unextractable_source_omits_source_symbol_paths() -> anyhow::Result<()> {
        let files = [("a.json", "[1, 2]\n"), ("b.json", "{\"red\": 1}\n")];
        let block = virtual_block(
            "a.json",
            &[("same-as", "b.json"), ("same-as-symbols", "paths")],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": null,
                "targets": [
                    {
                        "reason": "file root is a list and has no nested paths",
                        "records": [
                            { "groups": { "value": "/red" }, "line": 1, "match": "/red" }
                        ],
                        "symbol_paths": ["/red"],
                        "target": "b.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_with_empty_root_object_traces_empty_symbol_paths() -> anyhow::Result<()> {
        let files = [("a.json", "{}\n"), ("b.json", "{\"red\": 1}\n")];
        let block = virtual_block(
            "a.json",
            &[("same-as", "b.json"), ("same-as-symbols", "paths")],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [],
                "symbol_paths": [],
                "targets": [
                    {
                        "reason": "this block has no values",
                        "records": [
                            { "groups": { "value": "/red" }, "line": 1, "match": "/red" }
                        ],
                        "symbol_paths": ["/red"],
                        "target": "b.json"
                    }
                ]
            })
        );
        Ok(())
    }

    #[test]
    fn same_as_symbols_subtree_target_traces_relative_symbol_paths() -> anyhow::Result<()> {
        let files = [
            (
                "fr.json",
                "{\n  \"auth\": {\n    \"signIn\": { \"title\": \"Connexion\" }\n  }\n}\n",
            ),
            (
                "en.json",
                "{\n  \"messages\": {\n    \"signIn\": { \"title\": \"Sign in\" }\n  }\n}\n",
            ),
        ];
        let block = virtual_block(
            "fr.json#/auth",
            &[
                ("same-as", "en.json#/messages"),
                ("same-as-symbols", "paths"),
            ],
        )?;
        let context = with_traces(virtual_block_context(&files, vec![block])?);

        let report = validator(&files).validate(&context)?;

        assert_eq!(
            trace_json(&report),
            json!({
                "mode": "set",
                "records": [
                    { "groups": { "value": "/signIn/title" }, "line": 3, "match": "/signIn/title" }
                ],
                "symbol_paths": ["/signIn/title"],
                "targets": [
                    {
                        "reason": null,
                        "records": [
                            { "groups": { "value": "/signIn/title" }, "line": 3, "match": "/signIn/title" }
                        ],
                        "symbol_paths": ["/signIn/title"],
                        "target": "en.json#/messages"
                    }
                ]
            })
        );
        Ok(())
    }
}
