//! Resolves symbol paths (including `~[key=value]` filters and typo hints) over a [`Symbols`] tree.

use super::path::{FilterCondition, Segment, SymbolPath};
use super::tree::{Node, Symbol, Symbols, Unreadable};
use std::collections::HashSet;

/// The most hints a path that does not resolve gets.
const MAX_HINTS: usize = 3;

/// How alike a path has to be to the one that does not resolve to be a hint, as a normalized edit
/// distance from 0 (nothing in common) to 1 (identical).
const MIN_HINT_SIMILARITY: f64 = 0.6;

/// Why a symbol path did not resolve to exactly one symbol.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResolveError<'a> {
    /// No symbol has the path. `hints` holds the paths that resemble it, the most alike first.
    NotFound { hints: Vec<SymbolPath> },
    /// Several symbols have the path. `candidates` holds every one of them, in document order.
    AmbiguousSymbol { candidates: Vec<&'a Symbol> },
    /// `path`, the path before a filter as the reference wrote it, does not exist.
    MissingParent { path: SymbolPath },
    /// `filter`, a filter in the path, matches no child.
    UnmatchedFilter { filter: Segment },
    /// `filter`, a filter in the path, matches several children. `keys` holds each child's first
    /// matching key for the filter's first condition, in document order.
    AmbiguousFilter {
        filter: Segment,
        keys: Vec<&'a Symbol>,
    },
    /// The path starts with a name whose definition or value blockwatch can't read reliably.
    Unreadable(Unreadable<'a>),
}

impl ResolveError<'_> {
    /// Why the path did not resolve, as a short phrase such as
    /// `symbol not found; did you mean: /version`. The phrase does not include the path itself.
    ///
    /// `source` is the text of the file the symbols come from. It places each ambiguous candidate,
    /// and each key an ambiguous filter matched, at its line and column.
    pub(crate) fn reason(&self, source: &str) -> String {
        match self {
            Self::NotFound { hints } if hints.is_empty() => "symbol not found".to_string(),
            Self::NotFound { hints } => {
                let hints: Vec<String> = hints.iter().map(ToString::to_string).collect();
                format!("symbol not found; did you mean: {}", hints.join(", "))
            }
            Self::AmbiguousSymbol { candidates } => {
                format!(
                    "ambiguous symbol, defined at {}",
                    positions(candidates, source)
                )
            }
            Self::MissingParent { path } => format!("{path} not found"),
            Self::UnmatchedFilter { filter } => format!("no item matches {filter}"),
            Self::AmbiguousFilter { filter, keys } => {
                format!(
                    "{} items match {filter}, at {}",
                    keys.len(),
                    positions(keys, source)
                )
            }
            Self::Unreadable(unreadable) => unreadable.to_string(),
        }
    }
}

/// Where each of `symbols` is first written in `source`, as `line:column`, joined with `, `.
fn positions(symbols: &[&Symbol], source: &str) -> String {
    // Symbols can share a path and a line, so only a line and a column tell them apart. Where a
    // symbol is first written is enough for that.
    let positions: Vec<String> = symbols
        .iter()
        .map(|symbol| {
            let ranges = symbol.position_ranges(source);
            let start = &ranges.first().expect("a symbol is written somewhere").start;
            format!("{}:{}", start.line, start.character)
        })
        .collect();
    positions.join(", ")
}

impl Symbols {
    /// Finds the one symbol at `path`.
    ///
    /// A filter in `path`, such as `~[name=blue]`, stands for the one child of the path before it
    /// whose `name` key holds the value `blue`. A child is a list item or a map entry. A string
    /// value matches without its quotes, and any other value as written. When several children
    /// share a path, such as two `ingress` blocks in HCL, the rest of the path looks only inside
    /// the one that the filter picked.
    ///
    /// When no symbol has `path`, the hints are the paths that resemble it: those at least 60%
    /// alike by edit distance, and those that end in the same segment. When `path` has a filter,
    /// they are only paths under the child that the last filter matched, and they keep every
    /// filter as written.
    ///
    /// # Errors
    /// Returns [`ResolveError::Unreadable`] when `path` is an unreadable path, or one of its
    /// segments is a word the parser skipped. So does a filter that leads to an unreadable path,
    /// or whose key is unreadable in one of the children. Returns [`ResolveError::NotFound`] when
    /// no symbol matches `path`, and [`ResolveError::AmbiguousSymbol`] when several symbols match
    /// `path`. Returns [`ResolveError::MissingParent`] when the path before a filter does not
    /// exist, [`ResolveError::UnmatchedFilter`] when a filter matches no child, and
    /// [`ResolveError::AmbiguousFilter`] when it matches several.
    pub(crate) fn resolve(&self, path: &SymbolPath) -> Result<&Symbol, ResolveError<'_>> {
        let (node, _) = self.resolve_node(path)?;
        Ok(node
            .symbol()
            .expect("resolve_node returns a node with a defined symbol"))
    }

    /// Resolves `path` to its single tree [`Node`] and concrete [`SymbolPath`] (with filters
    /// replaced by the segments they matched).
    pub(super) fn resolve_node(
        &self,
        path: &SymbolPath,
    ) -> Result<(&Node, SymbolPath), ResolveError<'_>> {
        if let Some(unreadable) = self.unreadable_reason(path) {
            return Err(ResolveError::Unreadable(unreadable));
        }

        let mut resolved = path.clone();
        let mut frontier: Vec<&Node> = vec![self.root()];
        let mut last_filter: Option<(usize, Vec<&Node>)> = None;

        for (index, segment) in path.segments().iter().enumerate() {
            match segment {
                Segment::Key(name) => {
                    frontier = frontier
                        .into_iter()
                        .flat_map(|node| node.named(self, name))
                        .collect();
                }
                Segment::Filter(conditions) => {
                    let parent_segments = &resolved.segments()[..index];
                    if let Some(unreadable) =
                        unreadable_child_key(self, parent_segments, conditions)
                    {
                        return Err(ResolveError::Unreadable(unreadable));
                    }
                    // Report a missing parent before blaming the filter, so a typo earlier in the
                    // path does not point at the filter value.
                    if index > 0 && frontier.is_empty() {
                        return Err(ResolveError::MissingParent {
                            path: path.prefix(index),
                        });
                    }
                    let mut matches = matching_children(self, &frontier, conditions);
                    match matches.as_mut_slice() {
                        [] => {
                            return Err(ResolveError::UnmatchedFilter {
                                filter: segment.clone(),
                            });
                        }
                        [(_, parent, child)] => {
                            let child_segment = child.segment().to_string();
                            resolved =
                                resolved.with_segment(index, Segment::Key(child_segment.clone()));
                            frontier = expand_matched_child(self, parent, child);
                            last_filter = Some((index, frontier.clone()));
                        }
                        many => {
                            many.sort_by_key(|(key, _, _)| key.start_byte());
                            let keys = many.iter().map(|(key, _, _)| *key).collect();
                            return Err(ResolveError::AmbiguousFilter {
                                filter: segment.clone(),
                                keys,
                            });
                        }
                    }
                }
            }
        }

        // An unreadable item has no symbol in the tree, so a filter may have landed on its path.
        if let Some(reason) = self.unreadable.get(&resolved) {
            return Err(ResolveError::Unreadable(Unreadable { reason }));
        }

        let defined: Vec<(&Node, &Symbol)> = frontier
            .into_iter()
            .filter_map(|node| node.symbol().map(|sym| (node, sym)))
            .collect();
        match defined.as_slice() {
            [] => Err(ResolveError::NotFound {
                hints: path_hints(self, last_filter.as_ref(), path),
            }),
            [(node, _)] => Ok((*node, resolved)),
            many => {
                let mut candidates: Vec<&Symbol> = many.iter().map(|(_, sym)| *sym).collect();
                candidates.sort_by_key(|sym| sym.start_byte());
                Err(ResolveError::AmbiguousSymbol { candidates })
            }
        }
    }

    /// Finds every symbol at `path`, in document order.
    ///
    /// A filter in `path` that matches several children looks for the rest of the path under each
    /// of them. Returns an empty list when no symbol matches `path`.
    ///
    /// # Errors
    /// Returns [`Unreadable`] when `path` is unreadable, a segment of `path` is a word the parser
    /// skipped, a filter compares an unreadable key, or a matched child leads to an unreadable
    /// path.
    pub(crate) fn resolve_all(&self, path: &SymbolPath) -> Result<Vec<&Symbol>, Unreadable<'_>> {
        if let Some(unreadable) = self.unreadable_reason(path) {
            return Err(unreadable);
        }

        // Each node the walk has reached, with the path to it, filters swapped for the segments
        // they matched.
        let mut branches: Vec<(&Node, Vec<Segment>)> = vec![(self.root(), Vec::new())];
        for segment in path.segments() {
            branches = match segment {
                Segment::Key(name) => self.children_named(branches, name)?,
                Segment::Filter(conditions) => self.matching_branches(branches, conditions)?,
            };
            if branches.is_empty() {
                return Ok(Vec::new());
            }
        }
        // Distinct nodes hold distinct symbols.
        let mut found: Vec<&Symbol> = branches
            .into_iter()
            .filter_map(|(node, _)| node.symbol())
            .collect();
        found.sort_by_key(|symbol| symbol.start_byte());
        Ok(found)
    }

    /// The children named `name` of each node in `branches`, each with the path to it.
    ///
    /// # Errors
    /// Returns [`Unreadable`] when the path to such a child is unreadable.
    fn children_named<'a>(
        &'a self,
        branches: Vec<(&'a Node, Vec<Segment>)>,
        name: &str,
    ) -> Result<Vec<(&'a Node, Vec<Segment>)>, Unreadable<'a>> {
        let mut next = Vec::new();
        let mut seen = HashSet::new();
        for (node, mut prefix) in branches {
            prefix.push(Segment::Key(name.to_string()));
            self.ensure_readable(&prefix)?;
            next.extend(
                node.named(self, name)
                    .filter(|child| seen.insert(std::ptr::from_ref(*child)))
                    .map(|child| (child, prefix.clone())),
            );
        }
        Ok(next)
    }

    /// The children of each node in `branches` that match every one of `conditions`, each with
    /// the path to it.
    ///
    /// # Errors
    /// Returns [`Unreadable`] when a condition compares an unreadable key, or the path to a
    /// matched child is unreadable.
    fn matching_branches<'a>(
        &'a self,
        branches: Vec<(&'a Node, Vec<Segment>)>,
        conditions: &[FilterCondition],
    ) -> Result<Vec<(&'a Node, Vec<Segment>)>, Unreadable<'a>> {
        let mut next = Vec::new();
        let mut seen = HashSet::new();
        for (parent, prefix) in branches {
            if let Some(unreadable) = unreadable_child_key(self, &prefix, conditions) {
                return Err(unreadable);
            }
            let matched = parent
                .children(self)
                .filter(|child| child_matches_all(self, child, conditions).is_some());
            for child in matched {
                let child_prefix = [
                    prefix.as_slice(),
                    &[Segment::Key(child.segment().to_string())],
                ]
                .concat();
                self.ensure_readable(&child_prefix)?;
                next.extend(
                    expand_matched_child(self, parent, child)
                        .into_iter()
                        .filter(|node| seen.insert(std::ptr::from_ref(*node)))
                        .map(|node| (node, child_prefix.clone())),
                );
            }
        }
        Ok(next)
    }

    /// Fails when the path made of `segments` is unreadable.
    ///
    /// # Errors
    /// Returns [`Unreadable`] with the reason of that path.
    fn ensure_readable(&self, segments: &[Segment]) -> Result<(), Unreadable<'_>> {
        if self.unreadable.is_empty() {
            return Ok(());
        }
        let path = SymbolPath::from_parsed_segments(segments.to_vec());
        match self.unreadable.get(&path) {
            Some(reason) => Err(Unreadable { reason }),
            None => Ok(()),
        }
    }
}

/// Expands `child` when it is an unattached phantom scope (such as a Swift `extension` over a
/// type defined in `#if`/`#else` branches) so all siblings sharing `child`'s name under `parent`
/// stay in scope.
fn expand_matched_child<'a>(
    symbols: &'a Symbols,
    parent: &'a Node,
    child: &'a Node,
) -> Vec<&'a Node> {
    if child.symbol().is_none()
        && parent
            .named(symbols, child.segment())
            .any(|sibling| sibling.symbol().is_some())
    {
        parent.named(symbols, child.segment()).collect()
    } else {
        vec![child]
    }
}

/// Every `(first_matched_key, parent, child)` across `parents` where `child` satisfies every
/// condition in `conditions`.
fn matching_children<'a>(
    symbols: &'a Symbols,
    parents: &[&'a Node],
    conditions: &[FilterCondition],
) -> Vec<(&'a Symbol, &'a Node, &'a Node)> {
    let mut matched = Vec::new();
    for &parent in parents {
        for child in parent.children(symbols) {
            if let Some(first_key) = child_matches_all(symbols, child, conditions) {
                matched.push((first_key, parent, child));
            }
        }
    }
    matched
}

/// Returns the first matched key [`Symbol`] for the first condition in `conditions` when `child`
/// satisfies every condition in `conditions`.
fn child_matches_all<'a>(
    symbols: &'a Symbols,
    child: &'a Node,
    conditions: &[FilterCondition],
) -> Option<&'a Symbol> {
    let first = conditions
        .first()
        .expect("a filter has at least one condition");
    let first_key = first_matching_key(symbols, child, first)?;
    conditions[1..]
        .iter()
        .all(|condition| first_matching_key(symbols, child, condition).is_some())
        .then_some(first_key)
}

/// Earliest [`Symbol`] inside `child` at `condition.key_path` whose scalar value equals
/// `condition.value`.
fn first_matching_key<'a>(
    symbols: &'a Symbols,
    child: &'a Node,
    condition: &FilterCondition,
) -> Option<&'a Symbol> {
    let mut frontier = vec![child];
    for step in &condition.key_path {
        frontier = frontier
            .into_iter()
            .flat_map(|node| node.named(symbols, step))
            .collect();
        if frontier.is_empty() {
            return None;
        }
    }
    frontier
        .into_iter()
        .filter_map(Node::symbol)
        .filter(|sym| {
            sym.value
                .as_ref()
                .is_some_and(|held| held.text == condition.value)
        })
        .min_by_key(|sym| sym.start_byte())
}

/// Why a child of `parent` has an unreadable path at or above any condition's `key_path`, if any.
fn unreadable_child_key<'a>(
    symbols: &'a Symbols,
    parent: &[Segment],
    conditions: &[FilterCondition],
) -> Option<Unreadable<'a>> {
    if symbols.unreadable.is_empty() {
        return None;
    }
    // An unreadable path has no symbol, so the child it belongs to can't be told apart. Its
    // key could hold a condition's value too.
    conditions.iter().find_map(|condition| {
        symbols
            .unreadable
            .iter()
            .find(|(unreadable, _)| {
                is_unreadable_child_key(unreadable, parent, &condition.key_path)
            })
            .map(|(_, reason)| Unreadable { reason })
    })
}

/// Whether `path` is at or above `key_path` inside a child of `parent`, such as
/// `/items/0/metadata` or `/items/0/metadata/name` for `parent` `/items` and `key_path`
/// `["metadata", "name"]`.
fn is_unreadable_child_key(path: &SymbolPath, parent: &[Segment], key_path: &[String]) -> bool {
    let segments = path.segments();
    let Some(rest) = segments.get(parent.len() + 1..) else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= key_path.len()
        && segments.starts_with(parent)
        && segments_match_keys(rest, key_path)
}

/// Whether every segment of `segments` is `Segment::Key` matching the corresponding entry in
/// `keys`.
fn segments_match_keys(segments: &[Segment], keys: &[String]) -> bool {
    segments
        .iter()
        .zip(keys)
        .all(|(segment, expected)| match segment {
            Segment::Key(name) => name == expected,
            Segment::Filter(_) => false,
        })
}

/// The paths to suggest when no symbol matches `path`. The most alike come first.
///
/// When `path` has a filter (`last_filter`), hints come only from paths at or under the matched
/// child, written with every filter of `path`. Otherwise they come from all of `symbols`.
fn path_hints(
    symbols: &Symbols,
    last_filter: Option<&(usize, Vec<&Node>)>,
    path: &SymbolPath,
) -> Vec<SymbolPath> {
    match last_filter {
        None => {
            let all_paths: Vec<SymbolPath> =
                symbols.entries().into_iter().map(|(p, _)| p).collect();
            hints(&all_paths, path)
        }
        Some((last, matched_nodes)) => {
            let prefix = &path.segments()[..=*last];
            let mut seen = HashSet::new();
            let mut candidates = Vec::new();
            for &node in matched_nodes {
                for (candidate, _) in symbols.entries_at_or_under(node, prefix) {
                    if seen.insert(candidate.clone()) {
                        candidates.push(candidate);
                    }
                }
            }
            hints(&candidates, path)
        }
    }
}

/// The paths among `candidates` that resemble `path`, the most alike first: those at least
/// [`MIN_HINT_SIMILARITY`] alike, as a normalized edit distance, and those that end in the same
/// segment.
fn hints<'p>(
    candidates: impl IntoIterator<Item = &'p SymbolPath>,
    path: &SymbolPath,
) -> Vec<SymbolPath> {
    // The paths are compared as written, escapes included, so that a `/` left unescaped in a key
    // reads as a small difference.
    let written = path.to_string();
    let mut alike: Vec<(f64, &SymbolPath)> = candidates
        .into_iter()
        .map(|candidate| {
            let similarity = strsim::normalized_levenshtein(&written, &candidate.to_string());
            (similarity, candidate)
        })
        .filter(|(similarity, candidate)| {
            *similarity >= MIN_HINT_SIMILARITY
                || candidate.segments().last() == path.segments().last()
        })
        .collect();
    alike.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    alike
        .into_iter()
        .take(MAX_HINTS)
        .map(|(_, candidate)| candidate.clone())
        .collect()
}

#[cfg(test)]
mod resolve_tests {
    use super::super::path::test_utils::{compound_filter, filter};
    use super::super::tree::ScalarValue;
    use super::super::tree::test_utils::{Spec, symbols_from_specs};
    use super::*;
    use std::collections::HashMap;
    use std::ops::Range;

    fn path(path: &str) -> SymbolPath {
        SymbolPath::parse(path).expect("the path is valid")
    }

    fn symbols_from(specs: impl IntoIterator<Item = Spec>) -> Symbols {
        symbols_from_specs(specs, HashMap::new(), HashMap::new(), false)
    }

    fn symbols_with_unreadable_map(
        specs: impl IntoIterator<Item = Spec>,
        unreadable: HashMap<SymbolPath, String>,
    ) -> Symbols {
        symbols_from_specs(specs, unreadable, HashMap::new(), false)
    }

    /// A symbol spec at `path` whose definition starts at `start`.
    fn symbol(path_text: &str, start: usize) -> Spec {
        Spec {
            path: path(path_text),
            symbol: Symbol::new(start..start + 1, None),
            is_sequence: false,
        }
    }

    /// A symbol spec at `path` written at `range`, so that it holds the symbols written inside
    /// `range`.
    fn element(path_text: &str, range: Range<usize>) -> Spec {
        Spec {
            path: path(path_text),
            symbol: Symbol::new(range, None),
            is_sequence: false,
        }
    }

    /// A symbol spec at `path` that holds the scalar `value`.
    fn scalar(path_text: &str, start: usize, value: &str) -> Spec {
        Spec {
            path: path(path_text),
            symbol: Symbol::new(
                start..start + 1,
                Some(ScalarValue {
                    text: value.to_string(),
                    byte_range: start..start + 1,
                }),
            ),
            is_sequence: false,
        }
    }

    /// The symbols of one item of the list that `named_items` builds.
    struct ListItem {
        name: Spec,
        content: Spec,
    }

    /// The symbols of the list `/items`, with one item for each of `names`, and the symbols of
    /// each item in the same order.
    fn named_items<const N: usize>(names: [&str; N]) -> (Symbols, [ListItem; N]) {
        let items: [ListItem; N] = std::array::from_fn(|index| ListItem {
            name: scalar(&format!("/items/{index}/name"), 2 * index, names[index]),
            content: symbol(&format!("/items/{index}/content"), 2 * index + 1),
        });
        let specs = items
            .iter()
            .flat_map(|item| [item.name.clone(), item.content.clone()])
            .collect::<Vec<Spec>>();
        (symbols_from(specs), items)
    }

    #[test]
    fn path_of_one_symbol_returns_that_symbol() {
        let b = symbol("/b", 1);
        let symbols = symbols_from([symbol("/a/b", 0), b.clone()]);

        assert_eq!(symbols.resolve(&path("/b")), Ok(&b.symbol));
    }

    #[test]
    fn path_of_several_symbols_returns_every_one_as_ambiguous() {
        let first = symbol("/v", 0);
        let second = symbol("/v", 2);
        let symbols = symbols_from([first.clone(), symbol("/w", 1), second.clone()]);

        assert_eq!(
            symbols.resolve(&path("/v")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&first.symbol, &second.symbol]
            })
        );
    }

    /// The symbols `/a`, `/a/b`, `/a/c`, `/b` and `/bc`, with `/a/c` unreadable and `b` skipped,
    /// and each of the symbols in that order.
    fn symbols_with_unreadable_names() -> (Symbols, [Spec; 5]) {
        let named = [
            symbol("/a", 0),
            symbol("/a/b", 1),
            symbol("/a/c", 2),
            symbol("/b", 3),
            symbol("/bc", 4),
        ];
        let symbols = symbols_from_specs(
            named.clone(),
            HashMap::from([(path("/a/c"), "syntax error in c".to_string())]),
            HashMap::from([("b".to_string(), "syntax error near b".to_string())]),
            false,
        );
        (symbols, named)
    }

    #[test]
    fn unreadable_path_returns_its_reason_even_when_a_symbol_has_it() {
        let (symbols, _) = symbols_with_unreadable_names();

        let error = symbols.resolve(&path("/a/c")).unwrap_err();

        assert_eq!(error.reason(""), "syntax error in c");
    }

    #[test]
    fn path_around_an_unreadable_path_resolves() {
        let (symbols, [a, ..]) = symbols_with_unreadable_names();

        assert_eq!(symbols.resolve(&path("/a")), Ok(&a.symbol));
    }

    #[test]
    fn skipped_word_returns_its_reason_even_when_a_symbol_has_it() {
        let (symbols, _) = symbols_with_unreadable_names();

        let error = symbols.resolve(&path("/b")).unwrap_err();

        assert_eq!(error.reason(""), "syntax error near b");
    }

    #[test]
    fn path_under_a_skipped_word_returns_its_reason() {
        let (symbols, _) = symbols_with_unreadable_names();

        assert_eq!(
            symbols.resolve(&path("/b/c")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "syntax error near b"
            }))
        );
    }

    #[test]
    fn path_that_ends_in_a_skipped_word_returns_its_reason() {
        let (symbols, _) = symbols_with_unreadable_names();

        assert_eq!(
            symbols.resolve(&path("/a/b")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "syntax error near b"
            }))
        );
    }

    #[test]
    fn name_that_starts_with_a_skipped_word_resolves() {
        let (symbols, [.., bc]) = symbols_with_unreadable_names();

        assert_eq!(symbols.resolve(&path("/bc")), Ok(&bc.symbol));
    }

    #[test]
    fn misspelled_path_returns_the_alike_paths_as_hints() {
        // `/description` is 50% alike, below the floor.
        let symbols = symbols_from([
            symbol("/description", 0),
            symbol("/version", 1),
            symbol("/name", 2),
        ]);

        assert_eq!(
            symbols.resolve(&path("/verison")),
            Err(ResolveError::NotFound {
                hints: vec![path("/version")]
            })
        );
    }

    #[test]
    fn path_with_an_unescaped_slash_returns_the_escaped_path_as_a_hint() {
        let symbols = symbols_from([symbol("/dependencies/@types~1node", 0), symbol("/name", 1)]);

        assert_eq!(
            symbols.resolve(&path("/dependencies/@types/node")),
            Err(ResolveError::NotFound {
                hints: vec![path("/dependencies/@types~1node")]
            })
        );
    }

    #[test]
    fn path_moved_deeper_returns_it_as_a_hint() {
        // Both candidates are well below the floor, and only the first ends in the same segment.
        let symbols = symbols_from([
            symbol("/network/services/RetryConfig", 0),
            symbol("/network/services/timeout", 1),
        ]);

        assert_eq!(
            symbols.resolve(&path("/RetryConfig")),
            Err(ResolveError::NotFound {
                hints: vec![path("/network/services/RetryConfig")]
            })
        );
    }

    #[test]
    fn many_alike_paths_returns_the_three_most_alike_first() {
        // 62%, 73%, 89% and 80% alike.
        let symbols = symbols_from([
            symbol("/time", 0),
            symbol("/timeout_ms", 1),
            symbol("/timeouts", 2),
            symbol("/timeout_s", 3),
        ]);

        assert_eq!(
            symbols.resolve(&path("/timeout")),
            Err(ResolveError::NotFound {
                hints: vec![path("/timeouts"), path("/timeout_s"), path("/timeout_ms")]
            })
        );
    }

    #[test]
    fn path_exactly_at_the_similarity_floor_returns_it_as_a_hint() {
        // Two of five characters differ in the first, which is 60% alike, and three in the second.
        let symbols = symbols_from([symbol("/abXY", 0), symbol("/aXYZ", 1)]);

        assert_eq!(
            symbols.resolve(&path("/abcd")),
            Err(ResolveError::NotFound {
                hints: vec![path("/abXY")]
            })
        );
    }

    #[test]
    fn filter_matching_one_child_returns_the_symbol_under_it() {
        let (symbols, [_red, blue]) = named_items(["red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content.symbol)
        );
    }

    #[test]
    fn filter_matching_several_children_returns_their_keys_as_ambiguous() {
        let (symbols, [first_blue, _red, second_blue]) = named_items(["blue", "red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Err(ResolveError::AmbiguousFilter {
                filter: filter(&["name"], "blue"),
                keys: vec![&first_blue.name.symbol, &second_blue.name.symbol]
            })
        );
    }

    #[test]
    fn filter_matching_no_child_returns_that_filter_as_unmatched() {
        let (symbols, _) = named_items(["red", "blues"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
        // An existing parent with no items and a root-level filter on an empty file still report
        // the filter, not a missing parent.
        let empty_parent = symbols_from([symbol("/items", 0)]);
        assert_eq!(
            empty_parent.resolve(&path("/items/~[name=blue]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
        assert_eq!(
            Symbols::default().resolve(&path("/~[name=blue]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
    }

    #[test]
    fn filter_under_missing_parent_returns_that_parent_as_missing() {
        let (symbols, _) = named_items(["red", "blue"]);
        assert_eq!(
            symbols.resolve(&path("/itms/~[name=red]/content")),
            Err(ResolveError::MissingParent {
                path: path("/itms"),
            })
        );

        // An earlier filter stays as written in the missing parent path.
        let (groups, _) = groups_at_one_path([("first", "blue"), ("second", "red")]);
        assert_eq!(
            groups.resolve(&path("/groups/~[name=first]/itms/~[name=blue]/content")),
            Err(ResolveError::MissingParent {
                path: path("/groups/~[name=first]/itms"),
            })
        );

        // When siblings share a path, a parent that only another sibling holds is still missing.
        let only_first_has_items = symbols_from([
            element("/groups/group", 0..10),
            scalar("/groups/group/name", 1, "first"),
            element("/groups/group/items", 2..10),
            scalar("/groups/group/items/item/name", 3, "blue"),
            element("/groups/group", 10..20),
            scalar("/groups/group/name", 11, "second"),
        ]);
        assert_eq!(
            only_first_has_items.resolve(&path("/groups/~[name=second]/items/~[name=blue]")),
            Err(ResolveError::MissingParent {
                path: path("/groups/~[name=second]/items"),
            })
        );
    }

    #[test]
    fn path_with_two_filters_returns_the_first_unmatched_filter() {
        let symbols = symbols_from([
            scalar("/groups/0/name", 0, "first"),
            scalar("/groups/0/items/0/name", 1, "blue"),
            symbol("/groups/0/items/0/content", 2),
        ]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=red]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "second"),
            })
        );
        assert_eq!(
            symbols.resolve(&path("/groups/~[name=first]/items/~[name=red]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "red"),
            })
        );
    }

    #[test]
    fn filters_in_two_segments_resolve_one_after_the_other() {
        // Both groups have an item named `blue`, so the second filter has to look only under
        // `second`.
        let second_content = symbol("/groups/1/items/0/content", 5);
        let symbols = symbols_from([
            scalar("/groups/0/name", 0, "first"),
            scalar("/groups/0/items/0/name", 1, "blue"),
            symbol("/groups/0/items/0/content", 2),
            scalar("/groups/1/name", 3, "second"),
            scalar("/groups/1/items/0/name", 4, "blue"),
            second_content.clone(),
        ]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=blue]/content")),
            Ok(&second_content.symbol)
        );
    }

    #[test]
    fn filter_at_the_root_selects_a_list_item() {
        // The file is a list, so no key comes before the filter.
        let blue = symbol("/1", 2);
        let symbols = symbols_from([
            symbol("/0", 0),
            scalar("/0/name", 1, "red"),
            blue.clone(),
            scalar("/1/name", 3, "blue"),
        ]);

        assert_eq!(symbols.resolve(&path("/~[name=blue]")), Ok(&blue.symbol));
    }

    #[test]
    fn filter_selects_an_entry_of_a_map() {
        // `b` is a key of a map, not a position in a list.
        let blue = symbol("/items/b", 2);
        let symbols = symbols_from([
            symbol("/items/a", 0),
            scalar("/items/a/name", 1, "red"),
            blue.clone(),
            scalar("/items/b/name", 3, "blue"),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]")),
            Ok(&blue.symbol)
        );
    }

    #[test]
    fn filter_ignores_a_value_deeper_inside_the_key() {
        let symbols = symbols_from([
            symbol("/items/0", 0),
            symbol("/items/0/name", 1),
            scalar("/items/0/name/first", 2, "blue"),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
    }

    #[test]
    fn filter_ignores_another_key_that_holds_the_value() {
        let symbols = symbols_from([symbol("/items/0", 0), scalar("/items/0/color", 1, "blue")]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
    }

    #[test]
    fn filter_on_a_key_without_a_value_does_not_match() {
        // A key that holds a list or a map has no scalar value, whether it is checked by the first
        // condition or a later one, even against `""`.
        let symbols = symbols_from([
            scalar("/items/0/kind", 0, "Service"),
            symbol("/items/0/name", 1),
            symbol("/items/0/content", 2),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], ""),
            })
        );
        assert_eq!(
            symbols.resolve(&path("/items/~[kind=Service][name=]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[(&["kind"], "Service"), (&["name"], "")]),
            })
        );
    }

    #[test]
    fn filter_then_missing_key_returns_hints_only_under_the_matched_child() {
        // `/items/1/content` is 88% alike to `/items/0/contents`, the path with the filter resolved,
        // but it belongs to `red`.
        let (symbols, _) = named_items(["blue", "red"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/contents")),
            Err(ResolveError::NotFound {
                hints: vec![
                    path("/items/~[name=blue]/content"),
                    path("/items/~[name=blue]/name"),
                ]
            })
        );
    }

    #[test]
    fn filters_then_missing_key_return_hints_with_every_filter_as_written() {
        let symbols = symbols_from([
            scalar("/groups/0/name", 0, "first"),
            scalar("/groups/0/items/0/name", 1, "blue"),
            symbol("/groups/0/items/0/content", 2),
        ]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=first]/items/~[name=blue]/contents")),
            Err(ResolveError::NotFound {
                hints: vec![
                    path("/groups/~[name=first]/items/~[name=blue]/content"),
                    path("/groups/~[name=first]/items/~[name=blue]/name"),
                ]
            })
        );
    }

    /// The symbols of one item that shares its path with other items.
    struct ItemAtOnePath {
        element: Spec,
        name: Spec,
        content: Spec,
    }

    impl ItemAtOnePath {
        fn new(path_text: &str, range: Range<usize>, name: &str) -> Self {
            Self {
                element: element(path_text, range.clone()),
                name: scalar(&format!("{path_text}/name"), range.start + 1, name),
                content: symbol(&format!("{path_text}/content"), range.start + 2),
            }
        }

        fn specs(&self) -> [Spec; 3] {
            [
                self.element.clone(),
                self.name.clone(),
                self.content.clone(),
            ]
        }
    }

    fn items_at_one_path<const N: usize>(names: [&str; N]) -> (Symbols, [ItemAtOnePath; N]) {
        let items: [ItemAtOnePath; N] = std::array::from_fn(|index| {
            let start = 10 * index;
            ItemAtOnePath::new("/items/item", start..start + 10, names[index])
        });
        let specs = items
            .iter()
            .flat_map(ItemAtOnePath::specs)
            .collect::<Vec<Spec>>();
        (symbols_from(specs), items)
    }

    #[test]
    fn filter_over_items_at_one_path_returns_the_symbol_under_the_picked_item() {
        let (symbols, [_red, blue]) = items_at_one_path(["red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content.symbol)
        );
    }

    #[test]
    fn filter_at_the_end_over_items_at_one_path_returns_the_picked_item() {
        // `blue` starts right where `red` ends.
        let (symbols, [red, _blue]) = items_at_one_path(["red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]")),
            Ok(&red.element.symbol)
        );
    }

    #[test]
    fn filter_over_items_at_one_path_then_key_of_another_item_returns_not_found() {
        // Only `red` has `content`, and the hints come only from `blue`.
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/name", 1, "red"),
            symbol("/items/item/content", 2),
            element("/items/item", 10..20),
            scalar("/items/item/name", 11, "blue"),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Err(ResolveError::NotFound {
                hints: vec![
                    path("/items/~[name=blue]/name"),
                    path("/items/~[name=blue]")
                ]
            })
        );
    }

    struct GroupAtOnePath {
        name: Spec,
        item: ItemAtOnePath,
    }

    fn groups_at_one_path<const N: usize>(
        groups: [(&str, &str); N],
    ) -> (Symbols, [GroupAtOnePath; N]) {
        let mut specs = Vec::new();
        let groups: [GroupAtOnePath; N] = std::array::from_fn(|index| {
            let (group_name, item_name) = groups[index];
            let start = 10 * index;
            let group = GroupAtOnePath {
                name: scalar("/groups/group/name", start + 1, group_name),
                item: ItemAtOnePath::new(
                    "/groups/group/items/item",
                    start + 3..start + 10,
                    item_name,
                ),
            };
            specs.extend([
                element("/groups/group", start..start + 10),
                group.name.clone(),
                element("/groups/group/items", start + 2..start + 10),
            ]);
            specs.extend(group.item.specs());
            group
        });
        (symbols_from(specs), groups)
    }

    #[test]
    fn second_filter_over_groups_at_one_path_looks_only_inside_the_first_pick() {
        let (symbols, [_first, second]) =
            groups_at_one_path([("first", "blue"), ("second", "blue")]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=blue]/content")),
            Ok(&second.item.content.symbol)
        );
    }

    #[test]
    fn filter_matching_under_two_groups_at_one_path_returns_their_keys_as_ambiguous() {
        let (symbols, [first, second]) =
            groups_at_one_path([("first", "blue"), ("second", "blue")]);

        assert_eq!(
            symbols.resolve(&path("/groups/group/items/~[name=blue]/content")),
            Err(ResolveError::AmbiguousFilter {
                filter: filter(&["name"], "blue"),
                keys: vec![&first.item.name.symbol, &second.item.name.symbol]
            })
        );
    }

    #[test]
    fn filter_under_a_parent_at_one_path_picks_among_the_items_of_every_copy() {
        // The groups have no key that tells them apart, so the filter can't pick a group first.
        let (symbols, [_red, blue]) = groups_at_one_path([("same", "red"), ("same", "blue")]);

        assert_eq!(
            symbols.resolve(&path("/groups/group/items/~[name=blue]/content")),
            Ok(&blue.item.content.symbol)
        );
    }

    #[test]
    fn second_filter_over_groups_at_one_path_ignores_items_outside_the_first_pick() {
        let (symbols, _) = groups_at_one_path([("first", "blue"), ("second", "red")]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=blue]/content")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
    }

    #[test]
    fn filter_over_an_item_with_its_own_path_returns_a_symbol_written_outside_it() {
        // A Swift extension adds members to a type outside the type's text. The type is the only
        // item at its path, so the filter has no other item to tell it apart from.
        let extra = symbol("/Config/extra", 20);
        let symbols = symbols_from([
            element("/Config", 0..10),
            scalar("/Config/name", 1, "blue"),
            extra.clone(),
        ]);

        assert_eq!(
            symbols.resolve(&path("/~[name=blue]/extra")),
            Ok(&extra.symbol)
        );
    }

    #[test]
    fn filter_over_items_at_one_path_with_the_key_outside_them_returns_them_as_ambiguous() {
        // A type defined twice, such as in two branches of an `#if`, and a Swift extension of it
        // outside both copies.
        let first = element("/Config", 0..10);
        let second = element("/Config", 10..20);
        let symbols = symbols_from([
            first.clone(),
            second.clone(),
            scalar("/Config/name", 30, "blue"),
        ]);

        assert_eq!(
            symbols.resolve(&path("/~[name=blue]")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&first.symbol, &second.symbol]
            })
        );
    }

    #[test]
    fn second_filter_with_key_outside_inner_siblings_keeps_the_outer_pick() {
        // When an outer filter already narrowed to one sibling, an inner filter whose matched key
        // sits outside two inner siblings stays inside the outer sibling instead of widening to
        // other outer copies.
        let inner_a = element("/Outer/Inner", 22..26);
        let inner_b = element("/Outer/Inner", 26..30);
        let symbols = symbols_from([
            element("/Outer", 0..20),
            scalar("/Outer/name", 1, "first"),
            element("/Outer/Inner", 2..6),
            element("/Outer", 20..40),
            scalar("/Outer/name", 21, "second"),
            inner_a.clone(),
            inner_b.clone(),
            scalar("/Outer/Inner/name", 35, "blue"),
        ]);

        assert_eq!(
            symbols.resolve(&path("/~[name=second]/~[name=blue]")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&inner_a.symbol, &inner_b.symbol]
            })
        );
    }

    fn with_unreadable(items: &[ItemAtOnePath], unreadable: &Spec) -> Symbols {
        let specs = items
            .iter()
            .flat_map(ItemAtOnePath::specs)
            .filter(|spec| spec.symbol != unreadable.symbol || spec.path != unreadable.path)
            .collect::<Vec<Spec>>();
        let reason = "can't decode".to_string();
        symbols_with_unreadable_map(specs, HashMap::from([(unreadable.path.clone(), reason)]))
    }

    #[test]
    fn filter_that_picks_an_unreadable_item_returns_its_reason() {
        let (_, items) = items_at_one_path(["red", "blue"]);
        let [red, _blue] = &items;
        let symbols = with_unreadable(&items, &red.element);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_then_an_unreadable_key_of_the_picked_item_returns_its_reason() {
        let (_, items) = items_at_one_path(["red", "blue"]);
        let [red, _blue] = &items;
        let symbols = with_unreadable(&items, &red.content);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]/content")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_over_items_with_an_unreadable_key_returns_its_reason() {
        let (_, items) = items_at_one_path(["red", "red"]);
        let [first, _second] = &items;
        let symbols = with_unreadable(&items, &first.name);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]/content")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_with_unreadable_keys_only_outside_its_children_resolves() {
        let (_, items) = items_at_one_path(["red", "blue"]);
        let [_red, blue] = &items;
        let unreadable = [
            "/other/item/name",
            "/items/item/content/name",
            "/items/name",
        ]
        .map(|unreadable| (path(unreadable), "can't decode".to_string()));
        let specs = items
            .iter()
            .flat_map(ItemAtOnePath::specs)
            .collect::<Vec<Spec>>();
        let symbols = symbols_with_unreadable_map(specs, HashMap::from(unreadable));

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content.symbol)
        );
    }

    #[test]
    fn duplicate_keys_on_one_line_reason_lists_each_line_and_column() {
        let source = r#"{"v": 1, "v": 2}"#;
        let first = symbol("/v", 1);
        let second = symbol("/v", 9);
        let error = ResolveError::AmbiguousSymbol {
            candidates: vec![&first.symbol, &second.symbol],
        };

        assert_eq!(
            error.reason(source),
            "ambiguous symbol, defined at 1:2, 1:10"
        );
    }

    #[test]
    fn ambiguous_filter_reason_counts_the_children_and_lists_where_each_key_is() {
        let source = "- name: blue\n- name: blue\n";
        let first = symbol("/0/name", 2);
        let second = symbol("/1/name", 15);
        let error = ResolveError::AmbiguousFilter {
            filter: filter(&["name"], "blue"),
            keys: vec![&first.symbol, &second.symbol],
        };

        assert_eq!(
            error.reason(source),
            "2 items match ~[name=blue], at 1:3, 2:3"
        );
    }

    #[test]
    fn unmatched_filter_reason_shows_the_filter() {
        let single = ResolveError::UnmatchedFilter {
            filter: filter(&["name"], "blue"),
        };
        assert_eq!(single.reason(""), "no item matches ~[name=blue]");

        let compound = ResolveError::UnmatchedFilter {
            filter: compound_filter(&[(&["kind"], "Rollout"), (&["metadata", "name"], "a/b")]),
        };
        assert_eq!(
            compound.reason(""),
            "no item matches ~[kind=Rollout][metadata/name=a~1b]"
        );
    }

    #[test]
    fn missing_parent_reason_shows_the_parent_path() {
        let top = ResolveError::MissingParent {
            path: path("/itms"),
        };
        assert_eq!(top.reason(""), "/itms not found");

        let nested = ResolveError::MissingParent {
            path: path("/groups/~[name=first]/itms"),
        };
        assert_eq!(nested.reason(""), "/groups/~[name=first]/itms not found");
    }

    #[test]
    fn missing_path_with_hints_reason_lists_them_as_written() {
        let hints = [
            path("/dependencies/@types~1node"),
            path("/dependencies/zod"),
        ];
        let error = ResolveError::NotFound {
            hints: hints.to_vec(),
        };

        assert_eq!(
            error.reason(""),
            "symbol not found; did you mean: /dependencies/@types~1node, /dependencies/zod"
        );
    }

    #[test]
    fn missing_path_without_hints_reason_says_only_that() {
        let error = ResolveError::NotFound { hints: vec![] };

        assert_eq!(error.reason(""), "symbol not found");
    }

    #[test]
    fn resolve_all_returns_every_symbol_at_a_path_or_empty_when_missing() {
        let first = symbol("/v", 0);
        let second = symbol("/v", 2);
        let symbols = symbols_from([first.clone(), symbol("/w", 1), second.clone()]);

        assert_eq!(
            symbols.resolve_all(&path("/v")),
            Ok(vec![&first.symbol, &second.symbol])
        );
        assert_eq!(symbols.resolve_all(&path("/missing")), Ok(vec![]));
    }

    #[test]
    fn resolve_all_with_filter_matching_several_children_returns_symbols_under_each() {
        let first_content = symbol("/items/0/content", 1);
        let third_content = symbol("/items/2/content", 5);
        let symbols = symbols_from([
            scalar("/items/0/name", 0, "a"),
            first_content.clone(),
            scalar("/items/1/name", 2, "a"),
            scalar("/items/2/name", 4, "a"),
            third_content.clone(),
            scalar("/items/3/name", 6, "b"),
            symbol("/items/3/content", 7),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=a]/content")),
            Ok(vec![&first_content.symbol, &third_content.symbol])
        );
        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=c]/content")),
            Ok(vec![])
        );
    }

    #[test]
    fn resolve_all_with_filter_over_items_at_one_path_stays_inside_matched_items() {
        let matched_content = symbol("/items/item/content", 12);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/name", 1, "a"),
            element("/items/item", 10..20),
            scalar("/items/item/name", 11, "a"),
            matched_content.clone(),
            element("/items/item", 20..30),
            scalar("/items/item/name", 21, "b"),
            symbol("/items/item/content", 22),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=a]/content")),
            Ok(vec![&matched_content.symbol])
        );
        let with_extra = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/name", 1, "a"),
            element("/items/item", 10..20),
            scalar("/items/item/name", 11, "a"),
            element("/items/item", 20..30),
            scalar("/items/item/name", 21, "b"),
            symbol("/items/item/extra", 22),
        ]);
        assert_eq!(
            with_extra.resolve_all(&path("/items/~[name=a]/extra")),
            Ok(vec![])
        );
    }

    #[test]
    fn resolve_all_with_two_filters_collects_symbols_from_every_matched_branch() {
        let first = symbol("/groups/0/items/0/content", 2);
        let second = symbol("/groups/1/items/1/content", 7);
        let symbols = symbols_from([
            scalar("/groups/0/name", 0, "g"),
            scalar("/groups/0/items/0/name", 1, "x"),
            first.clone(),
            scalar("/groups/1/name", 3, "g"),
            scalar("/groups/1/items/0/name", 4, "y"),
            symbol("/groups/1/items/0/content", 5),
            scalar("/groups/1/items/1/name", 6, "x"),
            second.clone(),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/groups/~[name=g]/items/~[name=x]/content")),
            Ok(vec![&first.symbol, &second.symbol])
        );
    }

    #[test]
    fn resolve_all_counts_an_item_with_duplicate_matching_keys_once() {
        let content = symbol("/items/item/content", 3);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/tag", 1, "a"),
            scalar("/items/item/tag", 2, "a"),
            content.clone(),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/items/~[tag=a]/content")),
            Ok(vec![&content.symbol])
        );
    }

    #[test]
    fn resolve_all_returns_matched_symbols_in_document_order() {
        let a_content = symbol("/items/a/content", 0);
        let b_content = symbol("/items/b/content", 2);
        let symbols = symbols_from([
            a_content.clone(),
            scalar("/items/b/name", 1, "x"),
            b_content.clone(),
            scalar("/items/a/name", 3, "x"),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=x]/content")),
            Ok(vec![&a_content.symbol, &b_content.symbol])
        );
    }

    #[test]
    fn resolve_all_returns_unreadable_reason_for_unreadable_paths_and_filter_keys() {
        let (symbols, _) = symbols_with_unreadable_names();
        assert_eq!(
            symbols.resolve_all(&path("/a/c")),
            Err(Unreadable {
                reason: "syntax error in c"
            })
        );
        assert_eq!(
            symbols.resolve_all(&path("/a/b")),
            Err(Unreadable {
                reason: "syntax error near b"
            })
        );

        let (_, items) = items_at_one_path(["red", "red"]);
        let [first, _second] = &items;
        let unreadable_key = with_unreadable(&items, &first.name);
        assert_eq!(
            unreadable_key.resolve_all(&path("/items/~[name=red]/content")),
            Err(Unreadable {
                reason: "can't decode"
            })
        );

        let unreadable_target = with_unreadable(&items, &first.content);
        assert_eq!(
            unreadable_target.resolve_all(&path("/items/~[name=red]/content")),
            Err(Unreadable {
                reason: "can't decode"
            })
        );
    }

    #[test]
    fn nested_filter_key_returns_the_symbol_under_the_matching_child() {
        let api_spec = symbol("/items/1/spec/replicas", 5);
        let web_kind = symbol("/items/1/kind", 6);
        let symbols = symbols_from([
            scalar("/items/0/name", 0, "api"),
            scalar("/items/0/extra/metadata/name", 1, "api"),
            scalar("/items/0/metadata/name/sub", 2, "api"),
            scalar("/items/1/metadata/name", 3, "api"),
            scalar("/items/1/spec/containers/0/name", 4, "web"),
            api_spec.clone(),
            web_kind.clone(),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=api]/spec/replicas")),
            Ok(&api_spec.symbol)
        );
        assert_eq!(
            symbols.resolve(&path("/items/~[spec/containers/0/name=web]/kind")),
            Ok(&web_kind.symbol)
        );

        let root_spec = symbol("/1/spec", 3);
        let root_symbols = symbols_from([
            scalar("/0/metadata/name", 0, "other"),
            symbol("/0/spec", 1),
            scalar("/1/metadata/name", 2, "api"),
            root_spec.clone(),
        ]);
        assert_eq!(
            root_symbols.resolve(&path("/~[metadata/name=api]/spec")),
            Ok(&root_spec.symbol)
        );
    }

    #[test]
    fn nested_filter_key_matching_several_children_returns_their_keys_as_ambiguous() {
        let source = "- metadata:\n    name: api\n- metadata:\n    name: api\n";
        let first = scalar("/0/metadata/name", 16, "api");
        let second = scalar("/1/metadata/name", 42, "api");
        let symbols = symbols_from([
            first.clone(),
            symbol("/0/spec", 25),
            second.clone(),
            symbol("/1/spec", 51),
        ]);

        let error = symbols
            .resolve(&path("/~[metadata/name=api]/spec"))
            .unwrap_err();
        assert_eq!(
            error,
            ResolveError::AmbiguousFilter {
                filter: filter(&["metadata", "name"], "api"),
                keys: vec![&first.symbol, &second.symbol],
            }
        );
        assert_eq!(
            error.reason(source),
            "2 items match ~[metadata/name=api], at 2:5, 4:5"
        );
    }

    #[test]
    fn filter_matching_duplicate_keys_inside_one_item_counts_the_item_once() {
        let content = symbol("/items/0/content", 3);
        let one_item = symbols_from([
            scalar("/items/0/metadata/name", 1, "api"),
            scalar("/items/0/metadata/name", 2, "api"),
            content.clone(),
        ]);
        assert_eq!(
            one_item.resolve(&path("/items/~[metadata/name=api]/content")),
            Ok(&content.symbol)
        );

        let first_key = scalar("/items/0/metadata/name", 1, "api");
        let second_key = scalar("/items/1/metadata/name", 4, "api");
        let two_items = symbols_from([
            first_key.clone(),
            scalar("/items/0/metadata/name", 2, "api"),
            symbol("/items/0/content", 3),
            second_key.clone(),
            symbol("/items/1/content", 5),
        ]);
        assert_eq!(
            two_items.resolve(&path("/items/~[metadata/name=api]/content")),
            Err(ResolveError::AmbiguousFilter {
                filter: filter(&["metadata", "name"], "api"),
                keys: vec![&first_key.symbol, &second_key.symbol],
            })
        );

        let sibling_content = symbol("/items/item/content", 5);
        let siblings = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/tag/name", 1, "api"),
            scalar("/items/item/tag/name", 2, "api"),
            sibling_content.clone(),
            element("/items/item", 10..20),
            scalar("/items/item/tag/name", 11, "other"),
            symbol("/items/item/content", 12),
        ]);
        assert_eq!(
            siblings.resolve(&path("/items/~[tag/name=api]/content")),
            Ok(&sibling_content.symbol)
        );
    }

    #[test]
    fn nested_filter_key_over_items_at_one_path_stays_inside_the_picked_item() {
        let blue_spec = symbol("/items/item/spec", 12);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/metadata/name", 1, "red"),
            symbol("/items/item/spec", 2),
            symbol("/items/item/only_red", 3),
            element("/items/item", 10..20),
            scalar("/items/item/metadata/name", 11, "blue"),
            blue_spec.clone(),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Ok(&blue_spec.symbol)
        );
        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/only_red")),
            Err(ResolveError::NotFound {
                hints: vec![
                    path("/items/~[metadata/name=blue]/spec"),
                    path("/items/~[metadata/name=blue]"),
                    path("/items/~[metadata/name=blue]/metadata/name"),
                ]
            })
        );
    }

    #[test]
    fn nested_filter_key_with_unreadable_path_at_or_above_key_returns_its_reason() {
        let blue_spec = symbol("/items/1/spec", 5);
        let base = vec![
            scalar("/items/0/metadata/name", 1, "red"),
            symbol("/items/0/spec", 2),
            scalar("/items/1/metadata/name", 4, "blue"),
            blue_spec.clone(),
        ];

        for blocking in ["/items/0/metadata/name", "/items/0/metadata"] {
            let symbols = symbols_with_unreadable_map(
                base.clone(),
                HashMap::from([(path(blocking), "can't decode".to_string())]),
            );
            assert_eq!(
                symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
                Err(ResolveError::Unreadable(Unreadable {
                    reason: "can't decode"
                })),
                "expected unreadable for {blocking}"
            );
        }

        let unrelated = [
            "/other/0/metadata/name",
            "/items/0/metadata/name/sub",
            "/items/0/other/metadata",
            "/items/metadata",
            "/items/metadata/name",
        ]
        .map(|unreadable| (path(unreadable), "can't decode".to_string()));
        let symbols = symbols_with_unreadable_map(base, HashMap::from(unrelated));
        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Ok(&blue_spec.symbol)
        );
    }

    #[test]
    fn resolve_all_with_nested_filter_key_returns_symbols_under_each_matched_child() {
        let first_spec = symbol("/items/item/spec", 2);
        let second_spec = symbol("/items/item/spec", 12);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/metadata/name", 1, "api"),
            first_spec.clone(),
            element("/items/item", 10..20),
            scalar("/items/item/metadata/name", 11, "api"),
            second_spec.clone(),
            element("/items/item", 20..30),
            scalar("/items/item/metadata/name", 21, "other"),
            symbol("/items/item/spec", 22),
        ]);

        assert_eq!(
            symbols.resolve_all(&path("/items/~[metadata/name=api]/spec")),
            Ok(vec![&first_spec.symbol, &second_spec.symbol])
        );
    }

    #[test]
    fn compound_filter_picks_the_item_matching_every_condition() {
        let rollout_replicas = symbol("/1/spec/replicas", 7);
        let symbols = symbols_from([
            scalar("/0/kind", 0, "Service"),
            scalar("/0/metadata/name", 1, "api"),
            scalar("/0/metadata/name/sub", 2, "worker"),
            symbol("/0/spec/replicas", 3),
            scalar("/1/kind", 4, "Rollout"),
            scalar("/1/metadata/name", 5, "api"),
            scalar("/1/metadata/namespace", 6, "prod"),
            rollout_replicas.clone(),
            scalar("/2/kind", 8, "Rollout"),
            scalar("/2/metadata/name", 9, "worker"),
            symbol("/2/spec/replicas", 10),
        ]);

        assert_eq!(
            symbols.resolve(&path("/~[kind=Rollout][metadata/name=api]/spec/replicas")),
            Ok(&rollout_replicas.symbol)
        );
        assert_eq!(
            symbols.resolve(&path(
                "/~[kind=Rollout][metadata/name=api][metadata/namespace=prod]/spec/replicas"
            )),
            Ok(&rollout_replicas.symbol)
        );
        assert_eq!(
            symbols.resolve(&path(
                "/~[kind=Rollout][metadata/name=api][metadata/namespace=staging]/spec/replicas"
            )),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[
                    (&["kind"], "Rollout"),
                    (&["metadata", "name"], "api"),
                    (&["metadata", "namespace"], "staging"),
                ]),
            })
        );
        assert_eq!(
            symbols.resolve(&path(
                "/~[kind=Service][metadata/name=worker]/spec/replicas"
            )),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[
                    (&["kind"], "Service"),
                    (&["metadata", "name"], "worker"),
                ]),
            })
        );
    }

    #[test]
    fn compound_filter_over_items_at_one_path_requires_all_conditions_in_the_same_item() {
        let guava_version = symbol("/project/dependencies/dependency/version", 43);
        let two_items = vec![
            element("/project/dependencies/dependency", 0..20),
            scalar("/project/dependencies/dependency/groupId", 1, "com.google"),
            scalar("/project/dependencies/dependency/artifactId", 2, "gson"),
            symbol("/project/dependencies/dependency/version", 3),
            element("/project/dependencies/dependency", 20..40),
            scalar("/project/dependencies/dependency/groupId", 21, "org.junit"),
            scalar("/project/dependencies/dependency/artifactId", 22, "guava"),
            symbol("/project/dependencies/dependency/version", 23),
        ];
        assert_eq!(
            symbols_from(two_items.clone()).resolve(&path(
                "/project/dependencies/~[groupId=com.google][artifactId=guava]/version"
            )),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[
                    (&["groupId"], "com.google"),
                    (&["artifactId"], "guava"),
                ]),
            })
        );

        let mut three_items = two_items;
        three_items.extend([
            element("/project/dependencies/dependency", 40..60),
            scalar("/project/dependencies/dependency/groupId", 41, "com.google"),
            scalar("/project/dependencies/dependency/artifactId", 42, "guava"),
            guava_version.clone(),
        ]);
        assert_eq!(
            symbols_from(three_items).resolve(&path(
                "/project/dependencies/~[groupId=com.google][artifactId=guava]/version"
            )),
            Ok(&guava_version.symbol)
        );
    }

    #[test]
    fn compound_filter_matching_duplicate_keys_inside_one_item_counts_the_item_once() {
        let content = symbol("/items/item/content", 5);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/kind", 1, "Service"),
            scalar("/items/item/kind", 2, "Service"),
            scalar("/items/item/tag/name", 3, "api"),
            scalar("/items/item/tag/name", 4, "api"),
            content.clone(),
            element("/items/item", 10..20),
            scalar("/items/item/kind", 11, "Service"),
            scalar("/items/item/tag/name", 12, "other"),
            symbol("/items/item/content", 13),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[kind=Service][tag/name=api]/content")),
            Ok(&content.symbol)
        );
    }

    #[test]
    fn compound_filter_with_repeated_key_matches_item_holding_both_values() {
        let both_version = symbol("/items/item/version", 3);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/tag", 1, "a"),
            scalar("/items/item/tag", 2, "b"),
            both_version.clone(),
            element("/items/item", 10..20),
            scalar("/items/item/tag", 11, "a"),
            scalar("/items/item/tag", 12, "c"),
            symbol("/items/item/version", 13),
        ]);

        assert_eq!(
            symbols.resolve(&path("/items/~[tag=a][tag=b]/version")),
            Ok(&both_version.symbol)
        );
        assert_eq!(
            symbols.resolve(&path("/items/~[tag=b][tag=c]/version")),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[(&["tag"], "b"), (&["tag"], "c")]),
            })
        );
    }

    #[test]
    fn compound_filter_matching_several_items_reports_the_first_conditions_key_positions() {
        let source = "\
- kind: Service
  metadata:
    namespace: prod
- kind: Service
  metadata:
    namespace: staging
- kind: Service
  metadata:
    namespace: prod
- kind: Service
  metadata:
    namespace: prod
";
        let first_kind = scalar("/0/kind", 2, "Service");
        let third_kind = scalar("/2/kind", 101, "Service");
        let fourth_kind = scalar("/3/kind", 149, "Service");
        let symbols = symbols_from([
            first_kind.clone(),
            scalar("/0/metadata/namespace", 32, "prod"),
            symbol("/0/spec", 45),
            scalar("/1/kind", 50, "Service"),
            scalar("/1/metadata/namespace", 76, "staging"),
            symbol("/1/spec", 85),
            third_kind.clone(),
            scalar("/2/metadata/namespace", 118, "prod"),
            symbol("/2/spec", 130),
            fourth_kind.clone(),
            scalar("/3/metadata/namespace", 166, "prod"),
            symbol("/3/spec", 178),
        ]);

        let error = symbols
            .resolve(&path("/~[kind=Service][metadata/namespace=prod]/spec"))
            .unwrap_err();
        assert_eq!(
            error,
            ResolveError::AmbiguousFilter {
                filter: compound_filter(&[
                    (&["kind"], "Service"),
                    (&["metadata", "namespace"], "prod"),
                ]),
                keys: vec![&first_kind.symbol, &third_kind.symbol, &fourth_kind.symbol],
            }
        );
        assert_eq!(
            error.reason(source),
            "3 items match ~[kind=Service][metadata/namespace=prod], at 1:3, 7:3, 10:3"
        );
    }

    #[test]
    fn compound_filter_with_unreadable_path_at_or_above_any_condition_key_returns_its_reason() {
        let base = vec![
            scalar("/items/0/kind", 0, "Service"),
            scalar("/items/0/metadata/name", 1, "api"),
            symbol("/items/0/spec", 2),
            scalar("/items/1/kind", 3, "Rollout"),
            scalar("/items/1/metadata/name", 4, "api"),
            symbol("/items/1/spec", 5),
        ];

        for blocking in ["/items/0/metadata/name", "/items/0/metadata"] {
            let symbols = symbols_with_unreadable_map(
                base.clone(),
                HashMap::from([(path(blocking), "can't decode".to_string())]),
            );
            assert_eq!(
                symbols.resolve(&path("/items/~[kind=Rollout][metadata/name=api]/spec")),
                Err(ResolveError::Unreadable(Unreadable {
                    reason: "can't decode"
                })),
                "expected unreadable for {blocking}"
            );
        }
    }

    #[test]
    fn resolve_all_with_compound_filter_returns_symbols_under_each_matching_item() {
        let first = symbol("/items/item/spec", 3);
        let second = symbol("/items/item/spec", 23);
        let symbols = symbols_from([
            element("/items/item", 0..10),
            scalar("/items/item/kind", 1, "Service"),
            scalar("/items/item/metadata/namespace", 2, "prod"),
            first.clone(),
            element("/items/item", 10..20),
            scalar("/items/item/kind", 11, "Service"),
            scalar("/items/item/metadata/namespace", 12, "staging"),
            symbol("/items/item/spec", 13),
            element("/items/item", 20..30),
            scalar("/items/item/kind", 21, "Service"),
            scalar("/items/item/metadata/namespace", 22, "prod"),
            second.clone(),
        ]);

        assert_eq!(
            symbols.resolve_all(&path(
                "/items/~[kind=Service][metadata/namespace=prod]/spec"
            )),
            Ok(vec![&first.symbol, &second.symbol])
        );
    }
}
