use super::{ResolveError, Symbol, SymbolPath, Symbols, Unreadable, is_inside};
use crate::symbols::path::Segment;
use std::borrow::Borrow;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

/// The file or symbol that a block or check targets.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Clone, Copy)]
pub(crate) enum SymbolRoot<P = SymbolPath> {
    /// The whole file.
    File,
    /// The symbol at this path in the file.
    Symbol(P),
}

impl<P> SymbolRoot<P> {
    /// Borrows the path inside [`SymbolRoot::Symbol`].
    pub(crate) fn as_ref(&self) -> SymbolRoot<&P> {
        match self {
            Self::File => SymbolRoot::File,
            Self::Symbol(path) => SymbolRoot::Symbol(path),
        }
    }
}

impl<P: Clone> SymbolRoot<&P> {
    /// Clones the path inside [`SymbolRoot::Symbol`].
    pub(crate) fn cloned(self) -> SymbolRoot<P> {
        match self {
            Self::File => SymbolRoot::File,
            Self::Symbol(path) => SymbolRoot::Symbol(path.clone()),
        }
    }
}

/// One leaf symbol path extracted relative to a file or symbol root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct LeafPath {
    /// The path relative to the root, starting with `/`.
    pub(crate) path: SymbolPath,
    /// The byte offset where the symbol starts in its file.
    pub(crate) start_byte: usize,
}

/// Why leaf symbol paths could not be extracted from a file or symbol root.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LeafPathsError<'a> {
    /// The file's root value is a list and has no nested paths.
    RootIsSequence,
    /// The target symbol is a list and has no nested paths.
    TargetIsSequence,
    /// The target symbol is a scalar and has no nested paths.
    TargetIsScalar,
    /// The target path did not resolve to one symbol.
    Resolve(ResolveError<'a>),
    /// The root or its subtree holds an unreadable path or a skipped syntax error.
    Unreadable(Unreadable<'a>),
}

impl LeafPathsError<'_> {
    /// Why leaf paths could not be extracted from the root, as a short phrase for violation
    /// messages.
    ///
    /// `source` is the text of the file the symbols come from. When resolution was ambiguous, it
    /// places each candidate or matched key at its line and column.
    pub(crate) fn reason(&self, source: &str) -> String {
        match self {
            Self::RootIsSequence => "file root is a list and has no nested paths".to_string(),
            Self::TargetIsSequence => "symbol is a list and has no nested paths".to_string(),
            Self::TargetIsScalar => "symbol is a scalar and has no nested paths".to_string(),
            Self::Resolve(error) => error.reason(source),
            Self::Unreadable(unreadable) => unreadable.to_string(),
        }
    }
}

impl Symbols {
    /// Extracts leaf symbol paths in document order relative to `root`, stopping at list/array
    /// symbols and keeping empty containers as leaves.
    ///
    /// # Errors
    /// Returns [`LeafPathsError::Unreadable`] when the file or subtree holds an unreadable path
    /// or skipped syntax error. Returns another [`LeafPathsError`] variant when `root` does not
    /// resolve to a container with nested paths.
    pub(crate) fn leaf_paths(
        &self,
        root: SymbolRoot<&SymbolPath>,
    ) -> Result<Vec<LeafPath>, LeafPathsError<'_>> {
        match root {
            SymbolRoot::File => Ok(extract_leaves(self.whole_file_candidates()?, 0)),
            SymbolRoot::Symbol(root_path) => {
                let (candidates, root_depth) = self.subtree_candidates(root_path)?;
                Ok(extract_leaves(&candidates, root_depth))
            }
        }
    }

    /// Every symbol of the file when the whole file can be compared as a container.
    fn whole_file_candidates(&self) -> Result<&[Symbol], LeafPathsError<'_>> {
        if let Some(unreadable) = self.first_unreadable_in_file() {
            return Err(LeafPathsError::Unreadable(unreadable));
        }
        if self.root_is_sequence {
            return Err(LeafPathsError::RootIsSequence);
        }
        Ok(&self.symbols)
    }

    /// The symbols strictly under `root_path` and the segment depth of `root_path`.
    fn subtree_candidates(
        &self,
        root_path: &SymbolPath,
    ) -> Result<(Vec<&Symbol>, usize), LeafPathsError<'_>> {
        let root = self.resolve_container_root(root_path)?;
        let root_depth = root.path.segments().len();
        let candidates = self.descendants_of(root);
        if let Some(unreadable) = self.first_skipped_in(&candidates, root_depth) {
            return Err(LeafPathsError::Unreadable(unreadable));
        }
        if candidates.is_empty() && root.value.is_some() {
            return Err(LeafPathsError::TargetIsScalar);
        }
        Ok((candidates, root_depth))
    }

    /// Resolves `root_path` to a non-list symbol whose subtree has no unreadable paths.
    fn resolve_container_root(
        &self,
        root_path: &SymbolPath,
    ) -> Result<&Symbol, LeafPathsError<'_>> {
        let symbol = match self.resolve(root_path) {
            Ok(symbol) => symbol,
            Err(ResolveError::Unreadable(unreadable)) => {
                return Err(LeafPathsError::Unreadable(unreadable));
            }
            Err(
                error @ (ResolveError::NotFound { .. }
                | ResolveError::AmbiguousSymbol { .. }
                | ResolveError::MissingParent { .. }
                | ResolveError::UnmatchedFilter { .. }
                | ResolveError::AmbiguousFilter { .. }),
            ) => return Err(LeafPathsError::Resolve(error)),
        };
        if let Some(unreadable) = self.first_unreadable_under(&symbol.path) {
            return Err(LeafPathsError::Unreadable(unreadable));
        }
        if symbol.is_sequence {
            return Err(LeafPathsError::TargetIsSequence);
        }
        Ok(symbol)
    }

    /// Symbols strictly under `root`, scoped inside `root` when siblings share its path.
    fn descendants_of(&self, root: &Symbol) -> Vec<&Symbol> {
        let root_segments = root.path.segments();
        let shared_path = self
            .symbols
            .iter()
            .filter(|s| s.path == root.path)
            .nth(1)
            .is_some();
        self.symbols
            .iter()
            .filter(|symbol| {
                let segments = symbol.path.segments();
                segments.len() > root_segments.len()
                    && segments.starts_with(root_segments)
                    && (!shared_path || is_inside(symbol, root))
            })
            .collect()
    }

    /// The first unreadable entry or skipped word in the file, ordered deterministically by name.
    fn first_unreadable_in_file(&self) -> Option<Unreadable<'_>> {
        self.unreadable
            .iter()
            .min_by_key(|(path, _)| *path)
            .map(|(_, reason)| Unreadable { reason })
            .or_else(|| {
                self.skipped
                    .iter()
                    .min_by_key(|(name, _)| *name)
                    .map(|(_, reason)| Unreadable { reason })
            })
    }

    /// The first unreadable entry at or under `root`, ordered deterministically by path.
    fn first_unreadable_under(&self, root: &SymbolPath) -> Option<Unreadable<'_>> {
        self.unreadable
            .iter()
            .filter(|(path, _)| path.segments().starts_with(root.segments()))
            .min_by_key(|(path, _)| *path)
            .map(|(_, reason)| Unreadable { reason })
    }

    /// The first skipped word in any candidate symbol's segments after `root_depth`, in document
    /// order.
    fn first_skipped_in(
        &self,
        candidates: &[&Symbol],
        root_depth: usize,
    ) -> Option<Unreadable<'_>> {
        if self.skipped.is_empty() {
            return None;
        }
        candidates.iter().find_map(|symbol| {
            symbol.path.segments()[root_depth..]
                .iter()
                .find_map(|segment| match segment {
                    Segment::Key(name) => self.skipped.get(name),
                    Segment::Filter(_) => None,
                })
                .map(|reason| Unreadable { reason })
        })
    }
}

/// Extracts leaf paths from `candidates` relative to `root_depth`, stopping at list/array symbols
/// and keeping empty containers as leaves.
fn extract_leaves<S: Borrow<Symbol>>(candidates: &[S], root_depth: usize) -> Vec<LeafPath> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut by_path: HashMap<&[Segment], Siblings<'_>> = HashMap::with_capacity(candidates.len());
    let mut seq_depths = BTreeSet::new();
    for (index, item) in candidates.iter().enumerate() {
        let symbol = item.borrow();
        let segments = symbol.path.segments();
        if symbol.is_sequence {
            seq_depths.insert(segments.len());
        }
        by_path
            .entry(segments)
            .and_modify(|siblings| siblings.push(symbol, index))
            .or_insert(Siblings::One(symbol, index));
    }

    let mut not_leaf = vec![false; candidates.len()];
    for (index, item) in candidates.iter().enumerate() {
        let symbol = item.borrow();
        if !seq_depths.is_empty() && is_under_sequence(symbol, candidates, &by_path, &seq_depths) {
            not_leaf[index] = true;
            continue;
        }
        mark_ancestors(symbol, root_depth, &by_path, &mut not_leaf);
    }

    candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| !not_leaf[*index])
        .map(|(_, item)| {
            let symbol = item.borrow();
            LeafPath {
                path: symbol.path.suffix(root_depth),
                start_byte: symbol_start(symbol),
            }
        })
        .collect()
}

/// First byte offset where `symbol` starts in its file.
fn symbol_start(symbol: &Symbol) -> usize {
    symbol
        .def_byte_ranges
        .first()
        .expect("a symbol is written somewhere")
        .start
}

/// Byte spans of symbols that share a path, fast-pathed with binary search when disjoint and in
/// document order, with a linear scan fallback otherwise.
struct SiblingSpans {
    spans: Vec<(Range<usize>, usize)>,
    disjoint_sorted: bool,
}

impl SiblingSpans {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            disjoint_sorted: true,
        }
    }

    fn push(&mut self, symbol: &Symbol, index: usize) {
        for range in &symbol.def_byte_ranges {
            if let Some((prev, _)) = self.spans.last()
                && prev.end > range.start
            {
                self.disjoint_sorted = false;
            }
            self.spans.push((range.clone(), index));
        }
    }

    /// Calls `visit` with the candidate index of every span containing `start`.
    fn for_each_enclosing(&self, start: usize, mut visit: impl FnMut(usize)) {
        if self.disjoint_sorted {
            let pos = self
                .spans
                .partition_point(|(range, _)| range.start <= start);
            if let Some(index) = pos.checked_sub(1) {
                let (range, anc_index) = &self.spans[index];
                if range.contains(&start) {
                    visit(*anc_index);
                }
            }
            return;
        }
        for (range, anc_index) in &self.spans {
            if range.contains(&start) {
                visit(*anc_index);
            }
        }
    }
}

/// All symbols at one path: a single symbol (tracked directly without allocation) or multiple
/// siblings indexed by their byte spans.
enum Siblings<'a> {
    One(&'a Symbol, usize),
    Many(SiblingSpans),
}

impl<'a> Siblings<'a> {
    fn push(&mut self, symbol: &'a Symbol, index: usize) {
        match self {
            Self::One(first_sym, first_index) => {
                let mut spans = SiblingSpans::new();
                spans.push(first_sym, *first_index);
                spans.push(symbol, index);
                *self = Self::Many(spans);
            }
            Self::Many(spans) => spans.push(symbol, index),
        }
    }
}

/// Whether `symbol` is nested under any sequence ancestor in `by_path`.
fn is_under_sequence<S: Borrow<Symbol>>(
    symbol: &Symbol,
    candidates: &[S],
    by_path: &HashMap<&[Segment], Siblings<'_>>,
    seq_depths: &BTreeSet<usize>,
) -> bool {
    let start = symbol_start(symbol);
    let segments = symbol.path.segments();
    seq_depths
        .iter()
        .copied()
        .take_while(|&len| len < segments.len())
        .any(|len| {
            let Some(ancestors) = by_path.get(&segments[..len]) else {
                return false;
            };
            match ancestors {
                Siblings::One(_, anc_index) => candidates[*anc_index].borrow().is_sequence,
                Siblings::Many(spans) => {
                    let mut under_sequence = false;
                    spans.for_each_enclosing(start, |anc_index| {
                        if candidates[anc_index].borrow().is_sequence {
                            under_sequence = true;
                        }
                    });
                    under_sequence
                }
            }
        })
}

/// Marks the nearest enclosing ancestor of `symbol` above `root_depth` in `by_path` as having
/// a child.
fn mark_ancestors(
    symbol: &Symbol,
    root_depth: usize,
    by_path: &HashMap<&[Segment], Siblings<'_>>,
    has_child: &mut [bool],
) {
    let start = symbol_start(symbol);
    let segments = symbol.path.segments();
    for len in ((root_depth + 1)..segments.len()).rev() {
        let Some(ancestors) = by_path.get(&segments[..len]) else {
            continue;
        };
        let mut matched = false;
        match ancestors {
            Siblings::One(_, anc_index) => {
                has_child[*anc_index] = true;
                matched = true;
            }
            Siblings::Many(spans) => {
                spans.for_each_enclosing(start, |anc_index| {
                    has_child[anc_index] = true;
                    matched = true;
                });
            }
        }
        if matched {
            // `extract_leaves` visits every symbol, so that ancestor marks its own ancestors
            // when visited.
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::ScalarValue;
    use super::*;

    fn path(path_text: &str) -> SymbolPath {
        SymbolPath::parse(path_text).expect("the path is valid")
    }

    fn container(path: SymbolPath, start: usize) -> Symbol {
        let range = start..start + 1;
        Symbol {
            path,
            def_byte_ranges: vec![range],
            value: None,
            is_sequence: false,
        }
    }

    fn element(path_text: &str, range: Range<usize>) -> Symbol {
        Symbol {
            path: path(path_text),
            def_byte_ranges: vec![range],
            value: None,
            is_sequence: false,
        }
    }

    fn sequence(path_text: &str, start: usize) -> Symbol {
        sequence_range(path_text, start..start + 1)
    }

    fn sequence_range(path_text: &str, range: Range<usize>) -> Symbol {
        Symbol {
            path: path(path_text),
            def_byte_ranges: vec![range],
            value: None,
            is_sequence: true,
        }
    }

    fn scalar(path_text: &str, start: usize, value: &str) -> Symbol {
        let range = start..start + 1;
        Symbol {
            path: path(path_text),
            def_byte_ranges: vec![range.clone()],
            value: Some(ScalarValue {
                text: value.to_string(),
                byte_range: range,
            }),
            is_sequence: false,
        }
    }

    fn leaf_strings(leaves: Vec<LeafPath>) -> Vec<String> {
        leaves
            .into_iter()
            .map(|leaf| leaf.path.to_string())
            .collect()
    }

    #[test]
    fn whole_file_nested_mapping_leaf_paths_returns_only_leaves_in_document_order() {
        // Whole-file extraction returns leaf paths in document order, omitting intermediate containers.
        let escaped_key = SymbolPath::from_segments(vec!["a/b~c".to_string()]);
        let escaped_range = 40..41;
        let symbols = Symbols::from(vec![
            container(path("/auth"), 0),
            container(path("/auth/signIn"), 5),
            scalar("/auth/signIn/title", 10, "Sign in"),
            scalar("/auth/signIn/desc", 20, "Enter details"),
            container(path("/auth/signUp"), 30),
            Symbol {
                path: escaped_key,
                def_byte_ranges: vec![escaped_range.clone()],
                value: Some(ScalarValue {
                    text: "v".to_string(),
                    byte_range: escaped_range,
                }),
                is_sequence: false,
            },
        ]);

        let leaves = symbols
            .leaf_paths(SymbolRoot::File)
            .expect("whole file should extract");
        let actual: Vec<(String, usize)> = leaves
            .into_iter()
            .map(|leaf| (leaf.path.to_string(), leaf.start_byte))
            .collect();
        assert_eq!(
            actual,
            vec![
                ("/auth/signIn/title".to_string(), 10),
                ("/auth/signIn/desc".to_string(), 20),
                ("/auth/signUp".to_string(), 30),
                ("/a~1b~0c".to_string(), 40),
            ]
        );
    }

    #[test]
    fn sequence_inside_mapping_leaf_paths_stops_at_sequence() {
        // Descent stops at a list symbol, yielding the list's own path instead of its elements.
        let symbols = Symbols::from(vec![
            sequence("/allowed_ips", 0),
            scalar("/allowed_ips/0", 1, "10.0.0.1"),
            scalar("/allowed_ips/1", 2, "10.0.0.2"),
            sequence("/services", 10),
            container(path("/services/0"), 11),
            scalar("/services/0/name", 12, "web"),
            scalar("/port", 20, "8080"),
        ]);

        let leaves = symbols
            .leaf_paths(SymbolRoot::File)
            .expect("lists should stop");
        assert_eq!(
            leaf_strings(leaves),
            vec!["/allowed_ips", "/services", "/port"]
        );
    }

    #[test]
    fn empty_root_mapping_leaf_paths_returns_empty_list() {
        // An empty root mapping yields no paths so the caller can report an empty side.
        let symbols = Symbols::default();
        assert_eq!(symbols.leaf_paths(SymbolRoot::File), Ok(Vec::new()));
    }

    #[test]
    fn root_sequence_leaf_paths_returns_root_is_sequence() {
        // A whole-file root list has no nested paths.
        let empty_list = Symbols::with_sequence_root(Vec::new());
        assert_eq!(
            empty_list.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
        assert_eq!(
            LeafPathsError::RootIsSequence.reason("[]"),
            "file root is a list and has no nested paths"
        );

        let non_empty_list = Symbols::with_sequence_root(vec![scalar("/0", 1, "a")]);
        assert_eq!(
            non_empty_list.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
    }

    #[test]
    fn symbol_subtree_leaf_paths_returns_relative_paths() {
        // Targeting a container symbol returns leaf paths relative to that symbol.
        let symbols = Symbols::from(vec![
            container(path("/data"), 0),
            container(path("/data/db"), 1),
            scalar("/data/db/host", 2, "localhost"),
            sequence("/data/tags", 3),
            scalar("/data/tags/0", 4, "prod"),
            scalar("/other/k", 10, "v"),
        ]);

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/data")))
                    .unwrap()
            ),
            vec!["/db/host", "/tags"]
        );
    }

    #[test]
    fn targeted_sequence_element_leaf_paths_descends_into_element() {
        // Targeting one element of a list (by index or filter) returns leaf paths inside that element.
        let symbols = Symbols::from(vec![
            sequence("/services", 0),
            container(path("/services/0"), 1),
            scalar("/services/0/name", 2, "web"),
            scalar("/services/0/port", 3, "80"),
        ]);

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/services/0")))
                    .unwrap()
            ),
            vec!["/name", "/port"]
        );
        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/services/~[name=web]")))
                    .unwrap()
            ),
            vec!["/name", "/port"]
        );
    }

    #[test]
    fn empty_container_target_leaf_paths_returns_empty_list() {
        // Targeting an empty container symbol returns no leaf paths.
        let symbols = Symbols::from(vec![container(path("/empty"), 0)]);

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/empty"))),
            Ok(Vec::new())
        );
    }

    #[test]
    fn container_with_value_and_children_leaf_paths_descends_into_children() {
        // A container symbol that also holds a value (such as a Markdown section or JS object) still descends into its children.
        let symbols = Symbols::from(vec![
            scalar("/messages", 0, "{ title: 'Hi' }"),
            scalar("/messages/title", 5, "Hi"),
        ]);

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/messages")))
                    .unwrap()
            ),
            vec!["/title"]
        );
    }

    #[test]
    fn list_target_leaf_paths_returns_target_is_sequence() {
        // Targeting a list symbol reports that it has no nested paths.
        let symbols = Symbols::from(vec![
            sequence("/allowed_ips", 0),
            scalar("/allowed_ips/0", 1, "10.0.0.1"),
            sequence("/empty_list", 5),
        ]);

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/allowed_ips"))),
            Err(LeafPathsError::TargetIsSequence)
        );
        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/empty_list"))),
            Err(LeafPathsError::TargetIsSequence)
        );
        assert_eq!(
            LeafPathsError::TargetIsSequence.reason(""),
            "symbol is a list and has no nested paths"
        );
    }

    #[test]
    fn scalar_target_leaf_paths_returns_target_is_scalar() {
        // Targeting a scalar symbol reports that it has no nested paths.
        let symbols = Symbols::from(vec![scalar("/title", 0, "Sign in")]);

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/title"))),
            Err(LeafPathsError::TargetIsScalar)
        );
        assert_eq!(
            LeafPathsError::TargetIsScalar.reason(""),
            "symbol is a scalar and has no nested paths"
        );
    }

    #[test]
    fn missing_target_leaf_paths_returns_resolve_error() {
        // Targeting a path that does not exist returns the resolution error.
        let symbols = Symbols::from(vec![scalar("/title", 0, "Sign in")]);

        match symbols.leaf_paths(SymbolRoot::Symbol(&path("/nope"))) {
            Err(err @ LeafPathsError::Resolve(_)) => {
                assert!(err.reason("").contains("symbol not found"), "{err:?}");
            }
            other => panic!("expected unresolved root error, got {other:?}"),
        }
    }

    #[test]
    fn repeated_sibling_paths_leaf_paths_keeps_repeats_in_document_order() {
        // Repeated sibling paths stay separate in document order for whole-file extraction.
        let symbols = Symbols::from(vec![
            element("/ingress", 0..30),
            scalar("/ingress/name", 10, "http"),
            scalar("/ingress/port", 21, "80"),
            element("/ingress", 31..70),
            scalar("/ingress/name", 40, "https"),
            scalar("/ingress/port", 51, "443"),
            scalar("/ingress/tls", 60, "true"),
            element("/ingress", 71..80),
        ]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec![
                "/ingress/name",
                "/ingress/port",
                "/ingress/name",
                "/ingress/port",
                "/ingress/tls",
                "/ingress",
            ]
        );
    }

    #[test]
    fn filtered_repeated_sibling_leaf_paths_scopes_to_matched_sibling() {
        // Filtering among repeated siblings extracts only the matched sibling's nested paths.
        let symbols = Symbols::from(vec![
            element("/ingress", 0..30),
            scalar("/ingress/name", 10, "http"),
            scalar("/ingress/port", 21, "80"),
            element("/ingress", 31..70),
            scalar("/ingress/name", 40, "https"),
            scalar("/ingress/port", 51, "443"),
        ]);

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/~[name=http]")))
                    .unwrap()
            ),
            vec!["/name", "/port"]
        );
    }

    #[test]
    fn unreadable_symbol_in_compared_tree_leaf_paths_returns_unreadable() {
        let symbols = Symbols::with_unreadable(
            vec![
                container(path("/a"), 0),
                scalar("/a/ok", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            HashMap::from([(path("/a/bad"), "syntax error in a/bad".to_string())]),
        );

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::Unreadable(Unreadable {
                reason: "syntax error in a/bad"
            }))
        );
        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/a"))),
            Err(LeafPathsError::Unreadable(Unreadable {
                reason: "syntax error in a/bad"
            }))
        );
    }

    #[test]
    fn unreadable_symbol_in_unrelated_sibling_leaf_paths_succeeds() {
        let symbols = Symbols::with_unreadable(
            vec![
                container(path("/a"), 0),
                scalar("/a/ok", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            HashMap::from([(path("/a/bad"), "syntax error in a/bad".to_string())]),
        );

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn skipped_syntax_error_in_compared_tree_leaf_paths_returns_unreadable() {
        let symbols = Symbols::with_skipped(
            vec![
                container(path("/a"), 0),
                scalar("/a/child", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            HashMap::from([("child".to_string(), "syntax error near child".to_string())]),
        );

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::Unreadable(Unreadable {
                reason: "syntax error near child"
            }))
        );
        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/a"))),
            Err(LeafPathsError::Unreadable(Unreadable {
                reason: "syntax error near child"
            }))
        );
    }

    #[test]
    fn skipped_syntax_error_in_unrelated_sibling_leaf_paths_succeeds() {
        let symbols = Symbols::with_skipped(
            vec![
                container(path("/a"), 0),
                scalar("/a/child", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            HashMap::from([("child".to_string(), "syntax error near child".to_string())]),
        );

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn mixed_mapping_and_repeated_sequences_at_same_path_leaf_paths_keeps_mapping_children() {
        let symbols = Symbols::from(vec![
            element("/foo", 0..10),
            scalar("/foo/a", 2, "1"),
            sequence_range("/foo", 10..20),
            scalar("/foo/0", 12, "x"),
            sequence_range("/foo", 20..30),
            scalar("/foo/0", 22, "y"),
        ]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/foo/a", "/foo", "/foo"]
        );
    }

    #[test]
    fn out_of_order_repeated_siblings_leaf_paths_marks_enclosing_sibling() {
        // Non-sorted ranges exercise the linear fallback in both `mark_enclosing` and `contains`.
        let symbols = Symbols::from(vec![
            element("/foo", 20..30),
            sequence_range("/foo", 0..10),
            scalar("/foo/a", 22, "1"),
            scalar("/foo/0", 2, "x"),
        ]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/foo", "/foo/a"]
        );
    }

    #[test]
    fn many_repeated_sibling_containers_leaf_paths_extracts_all_leaves() {
        let count = 2_000;
        let mut syms = Vec::with_capacity(count * 3 + 1);
        for i in 0..count {
            let base = i * 10;
            syms.push(element("/item", base..base + 10));
            syms.push(scalar("/item/id", base + 2, "id"));
            syms.push(scalar("/item/name", base + 5, "name"));
        }
        let empty_base = count * 10;
        syms.push(element("/item", empty_base..empty_base + 5));

        let leaves = Symbols::from(syms).leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), count * 2 + 1);
        assert_eq!(
            leaves.first().expect("non-empty").path.to_string(),
            "/item/id"
        );
        assert_eq!(leaves.last().expect("non-empty").path.to_string(), "/item");
    }

    #[test]
    fn deeply_nested_containers_leaf_paths_returns_only_deepest_leaf() {
        let depth = 1_000;
        let mut syms = Vec::with_capacity(depth);
        let mut segments = Vec::with_capacity(depth);
        for level in 0..depth {
            segments.push("k".to_string());
            syms.push(container(
                SymbolPath::from_segments(segments.clone()),
                level,
            ));
        }

        let leaves = Symbols::from(syms).leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0].path.segments().len(), depth);
        assert_eq!(leaves[0].start_byte, depth - 1);
    }

    #[test]
    fn missing_intermediate_container_leaf_paths_still_marks_grandparent() {
        // Without a symbol at `/a/b`, `/a/b/c` must keep walking upward and mark `/a`.
        let symbols = Symbols::from(vec![container(path("/a"), 0), scalar("/a/b/c", 5, "v")]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/a/b/c"]
        );
    }

    #[test]
    fn non_enclosing_repeated_parent_leaf_paths_still_marks_grandparent() {
        // When no `/a/b` sibling encloses `/a/b/c`, the walk continues past `/a/b` to mark `/a`.
        let symbols = Symbols::from(vec![
            element("/a", 0..100),
            element("/a/b", 10..20),
            element("/a/b", 30..40),
            scalar("/a/b/c", 50, "v"),
        ]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/a/b", "/a/b", "/a/b/c"]
        );
    }

    #[test]
    fn deeply_nested_containers_with_top_level_sequence_leaf_paths_returns_both_leaves() {
        let depth = 1_000;
        let mut syms = Vec::with_capacity(depth + 2);
        syms.push(sequence("/items", 0));
        syms.push(scalar("/items/0", 1, "x"));
        let mut segments = Vec::with_capacity(depth);
        for level in 0..depth {
            segments.push("k".to_string());
            syms.push(container(
                SymbolPath::from_segments(segments.clone()),
                10 + level,
            ));
        }

        let leaves = Symbols::from(syms).leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 2);
        assert_eq!(leaves[0].path.to_string(), "/items");
        assert_eq!(leaves[1].path.segments().len(), depth);
    }
}
