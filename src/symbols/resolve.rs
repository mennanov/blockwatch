//! Resolves symbol paths (including `~[key=value]` filters and typo hints) over a [`Symbols`] tree.

use super::path::{FilterCondition, Segment, SymbolPath};
use super::tree::{Node, Symbol, Symbols, Unreadable};
use crate::position::LineIndex;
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
    /// `lines` indexes the text of the file the symbols come from. It places each ambiguous
    /// candidate, and each key an ambiguous filter matched, at its line and column.
    pub(crate) fn reason(&self, lines: &LineIndex) -> String {
        match self {
            Self::NotFound { hints } if hints.is_empty() => "symbol not found".to_string(),
            Self::NotFound { hints } => {
                let hints: Vec<String> = hints.iter().map(ToString::to_string).collect();
                format!("symbol not found; did you mean: {}", hints.join(", "))
            }
            Self::AmbiguousSymbol { candidates } => {
                format!(
                    "ambiguous symbol, defined at {}",
                    positions(candidates, lines)
                )
            }
            Self::MissingParent { path } => format!("{path} not found"),
            Self::UnmatchedFilter { filter } => format!("no item matches {filter}"),
            Self::AmbiguousFilter { filter, keys } => {
                format!(
                    "{} items match {filter}, at {}",
                    keys.len(),
                    positions(keys, lines)
                )
            }
            Self::Unreadable(unreadable) => unreadable.to_string(),
        }
    }
}

/// Where each of `symbols` is first written in the text of `lines`, as `line:column`, joined
/// with `, `.
fn positions(symbols: &[&Symbol], lines: &LineIndex) -> String {
    // Symbols can share a path and a line, so only a line and a column tell them apart. Where a
    // symbol is first written is enough for that.
    let positions: Vec<String> = symbols
        .iter()
        .map(|symbol| {
            let start = lines.position(symbol.start_byte());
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
    /// Returns [`ResolveError::Unreadable`] when `path` leads to an unreadable definition, or one
    /// of its segments is a word the parser skipped and not only a scope, such as a namespace. So
    /// does a filter whose key is unreadable in one of the children. Returns
    /// [`ResolveError::NotFound`] when no symbol matches `path`, and
    /// [`ResolveError::AmbiguousSymbol`] when several symbols match `path`. Returns
    /// [`ResolveError::MissingParent`] when the path before a filter does not exist,
    /// [`ResolveError::UnmatchedFilter`] when a filter matches no child, and
    /// [`ResolveError::AmbiguousFilter`] when it matches several.
    pub(crate) fn resolve(&self, path: &SymbolPath) -> Result<&Symbol, ResolveError<'_>> {
        Ok(self
            .resolve_node(path)?
            .symbol()
            .expect("resolve_node returns a node with a defined symbol"))
    }

    /// Resolves `path` to the one [`Node`] that holds its symbol, as [`Self::resolve`] does.
    pub(super) fn resolve_node(&self, path: &SymbolPath) -> Result<&Node, ResolveError<'_>> {
        if let Some(unreadable) = self.skipped_reason(path) {
            return Err(ResolveError::Unreadable(unreadable));
        }

        let mut frontier: Vec<&Node> = vec![self.root()];
        let mut last_filter: Option<(usize, Vec<&Node>)> = None;

        for (index, segment) in path.segments().iter().enumerate() {
            match segment {
                Segment::Key(name) => frontier = self.named_children(&frontier, name),
                Segment::Filter(conditions) => {
                    // Report a missing parent before blaming the filter, so a typo earlier in the
                    // path does not point at the filter value.
                    if index > 0 && frontier.is_empty() {
                        return Err(ResolveError::MissingParent {
                            path: path.prefix(index),
                        });
                    }
                    let mut matches = matching_children(self, &frontier, conditions)
                        .map_err(ResolveError::Unreadable)?;
                    match matches.as_mut_slice() {
                        [] => {
                            return Err(ResolveError::UnmatchedFilter {
                                filter: segment.clone(),
                            });
                        }
                        [(_, parent, child)] => {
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

        // An unreadable definition has no symbol, so the path would resolve to another definition
        // at it, or not be found.
        if let Some(unreadable) = frontier.iter().find_map(|node| node.unreadable()) {
            return Err(ResolveError::Unreadable(unreadable));
        }

        let defined: Vec<(&Node, &Symbol)> = frontier
            .into_iter()
            .filter_map(|node| node.symbol().map(|sym| (node, sym)))
            .collect();
        match defined.as_slice() {
            [] => Err(ResolveError::NotFound {
                hints: path_hints(self, last_filter.as_ref(), path),
            }),
            [(node, _)] => Ok(*node),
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
    /// Returns [`Unreadable`] when `path` leads to an unreadable definition, a segment of `path` is
    /// a word the parser skipped and not only a scope, or a filter compares an unreadable key.
    pub(crate) fn resolve_all(&self, path: &SymbolPath) -> Result<Vec<&Symbol>, Unreadable<'_>> {
        if let Some(unreadable) = self.skipped_reason(path) {
            return Err(unreadable);
        }

        let mut nodes: Vec<&Node> = vec![self.root()];
        for segment in path.segments() {
            nodes = match segment {
                Segment::Key(name) => self.named_children(&nodes, name),
                Segment::Filter(conditions) => {
                    // Matched children with one name can expand to the same siblings.
                    let mut seen = HashSet::new();
                    matching_children(self, &nodes, conditions)?
                        .into_iter()
                        .flat_map(|(_, parent, child)| expand_matched_child(self, parent, child))
                        .filter(|node| seen.insert(std::ptr::from_ref(*node)))
                        .collect()
                }
            };
        }
        if let Some(unreadable) = nodes.iter().find_map(|node| node.unreadable()) {
            return Err(unreadable);
        }
        let mut found: Vec<&Symbol> = nodes.into_iter().filter_map(Node::symbol).collect();
        found.sort_by_key(|symbol| symbol.start_byte());
        Ok(found)
    }
}

/// Expands `child` when it is a scope with no definition of its own (such as a Swift `extension`
/// over a type defined in `#if`/`#else` branches) so all siblings sharing `child`'s name under
/// `parent` stay in scope.
fn expand_matched_child<'a>(
    symbols: &'a Symbols,
    parent: &'a Node,
    child: &'a Node,
) -> Vec<&'a Node> {
    if child.is_scope()
        && parent
            .named(symbols, child.segment())
            .any(|sibling| !sibling.is_scope())
    {
        parent.named(symbols, child.segment()).collect()
    } else {
        vec![child]
    }
}

/// Every `(first_matched_key, parent, child)` across `parents` where `child` satisfies every
/// condition in `conditions`.
///
/// # Errors
/// Returns [`Unreadable`] when a node on the way to a key that a condition compares is unreadable
/// in any child, matched or not.
fn matching_children<'a>(
    symbols: &'a Symbols,
    parents: &[&'a Node],
    conditions: &[FilterCondition],
) -> Result<Vec<(&'a Symbol, &'a Node, &'a Node)>, Unreadable<'a>> {
    let mut matched = Vec::new();
    for &parent in parents {
        for child in parent.children(symbols) {
            if let Some(first_key) = child_matches_all(symbols, child, conditions)? {
                matched.push((first_key, parent, child));
            }
        }
    }
    Ok(matched)
}

/// The first key of `child` that matches the first of `conditions`, when `child` matches every
/// one of them.
///
/// # Errors
/// Returns [`Unreadable`] when a node on the way to a key that a condition compares is unreadable.
fn child_matches_all<'a>(
    symbols: &'a Symbols,
    child: &'a Node,
    conditions: &[FilterCondition],
) -> Result<Option<&'a Symbol>, Unreadable<'a>> {
    // An unreadable node has no symbol, so it could hold the value that a condition looks for.
    // So every condition is checked, even after one does not match.
    let keys = conditions
        .iter()
        .map(|condition| first_matching_key(symbols, child, condition))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(keys
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .map(|keys| *keys.first().expect("a filter has at least one condition")))
}

/// Earliest [`Symbol`] inside `child` at `condition.key_path` whose scalar value equals
/// `condition.value`.
///
/// # Errors
/// Returns [`Unreadable`] when a node on the way to the key is unreadable.
fn first_matching_key<'a>(
    symbols: &'a Symbols,
    child: &'a Node,
    condition: &FilterCondition,
) -> Result<Option<&'a Symbol>, Unreadable<'a>> {
    let mut frontier = vec![child];
    for step in &condition.key_path {
        frontier = symbols.named_children(&frontier, step);
        if let Some(unreadable) = frontier.iter().find_map(|node| node.unreadable()) {
            return Err(unreadable);
        }
    }
    Ok(frontier
        .into_iter()
        .filter_map(Node::symbol)
        .filter(|sym| {
            sym.value
                .as_ref()
                .is_some_and(|held| held.text == condition.value)
        })
        .min_by_key(|sym| sym.start_byte()))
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
    use super::super::tree::test_utils::{element, key, value};
    use super::super::tree::{NodeId, SymbolsBuilder};
    use super::*;
    use std::collections::HashMap;
    use std::ops::Range;

    fn path(path: &str) -> SymbolPath {
        SymbolPath::parse(path).expect("the path is valid")
    }

    /// The symbols of one item of the list that `named_items` builds.
    struct ListItem {
        name: Symbol,
        content: Symbol,
    }

    /// The symbols of the list `/items`, with one item for each of `names`, and the symbols of
    /// each item in the same order.
    fn named_items<const N: usize>(names: [&str; N]) -> (Symbols, [ListItem; N]) {
        let items: [ListItem; N] = std::array::from_fn(|index| ListItem {
            name: value(2 * index, names[index]),
            content: key(2 * index + 1),
        });
        let mut tree = SymbolsBuilder::new();
        let list = tree.add_scope(NodeId::ROOT, "items");
        for (index, item) in items.iter().enumerate() {
            let entry = tree.add_scope(list, index.to_string());
            tree.add_symbol(entry, "name", item.name.clone());
            tree.add_symbol(entry, "content", item.content.clone());
        }
        (tree.build(), items)
    }

    #[test]
    fn path_of_one_symbol_returns_that_symbol() {
        let b = key(1);
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_scope(NodeId::ROOT, "a");
        tree.add_symbol(a, "b", key(0));
        tree.add_symbol(NodeId::ROOT, "b", b.clone());
        let symbols = tree.build();

        assert_eq!(symbols.resolve(&path("/b")), Ok(&b));
    }

    #[test]
    fn path_of_several_symbols_returns_every_one_as_ambiguous() {
        let first = key(0);
        let second = key(2);
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "v", first.clone());
        tree.add_symbol(NodeId::ROOT, "w", key(1));
        tree.add_symbol(NodeId::ROOT, "v", second.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/v")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&first, &second]
            })
        );
    }

    /// The symbols `/a`, `/a/b`, `/a/c`, `/b` and `/bc`, with an unreadable `/a/c` next to the
    /// readable one and `b` skipped, and the symbols of `/a` and `/bc`.
    fn symbols_with_unreadable_names() -> (Symbols, [Symbol; 2]) {
        let (a_symbol, bc) = (key(0), key(4));
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_symbol(NodeId::ROOT, "a", a_symbol.clone());
        tree.add_symbol(a, "b", key(1));
        tree.add_symbol(a, "c", key(2));
        tree.add_unreadable(a, "c", "syntax error in c".to_string());
        tree.add_symbol(NodeId::ROOT, "b", key(3));
        tree.add_symbol(NodeId::ROOT, "bc", bc.clone());
        tree.set_skipped(HashMap::from([(
            "b".to_string(),
            "syntax error near b".to_string(),
        )]));
        (tree.build(), [a_symbol, bc])
    }

    #[test]
    fn unreadable_path_returns_its_reason_even_when_a_symbol_has_it() {
        let (symbols, _) = symbols_with_unreadable_names();

        let error = symbols.resolve(&path("/a/c")).unwrap_err();

        assert_eq!(error.reason(&LineIndex::new("")), "syntax error in c");
    }

    #[test]
    fn path_around_an_unreadable_path_resolves() {
        let (symbols, [a, _]) = symbols_with_unreadable_names();

        assert_eq!(symbols.resolve(&path("/a")), Ok(&a));
    }

    #[test]
    fn path_under_an_unreadable_path_resolves() {
        let member = key(1);
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_unreadable(NodeId::ROOT, "a", "syntax error in a".to_string());
        tree.add_symbol(a, "b", member.clone());
        let symbols = tree.build();

        assert_eq!(symbols.resolve(&path("/a/b")), Ok(&member));
    }

    #[test]
    fn skipped_word_returns_its_reason_even_when_a_symbol_has_it() {
        let (symbols, _) = symbols_with_unreadable_names();

        let error = symbols.resolve(&path("/b")).unwrap_err();

        assert_eq!(error.reason(&LineIndex::new("")), "syntax error near b");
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

    /// The scope `/app`, such as a namespace, with `/app/x` and `/app/y`, and two symbols `/Shape`
    /// with a scope of the same name, such as a Swift type in two `#if` branches and its extension,
    /// with `/Shape/area`. The words `app`, `y`, `Shape` and `lost` were skipped. Also returns the
    /// symbol of `/app/x`.
    fn symbols_with_skipped_scope_names() -> (Symbols, Symbol) {
        let x = key(0);
        let mut tree = SymbolsBuilder::new();
        let app = tree.add_scope(NodeId::ROOT, "app");
        tree.add_symbol(app, "x", x.clone());
        tree.add_symbol(app, "y", key(1));
        tree.add_symbol(NodeId::ROOT, "Shape", key(2));
        tree.add_symbol(NodeId::ROOT, "Shape", key(3));
        let extension = tree.add_scope(NodeId::ROOT, "Shape");
        tree.add_symbol(extension, "area", key(4));
        tree.set_skipped(
            ["app", "y", "Shape", "lost"]
                .map(|word| (word.to_string(), format!("syntax error near {word}")))
                .into(),
        );
        (tree.build(), x)
    }

    #[test]
    fn path_under_a_scope_with_a_skipped_name_resolves() {
        // The skipped text could open the scope again, but it doesn't hold the word `x`.
        let (symbols, x) = symbols_with_skipped_scope_names();

        assert_eq!(symbols.resolve(&path("/app/x")), Ok(&x));
        assert_eq!(symbols.resolve_all(&path("/app/x")), Ok(vec![&x]));
    }

    #[test]
    fn path_that_the_skipped_text_could_define_returns_its_reason() {
        let (symbols, _) = symbols_with_skipped_scope_names();

        for (skipped, reason) in [
            ("/app", "syntax error near app"),
            ("/app/y", "syntax error near y"),
            ("/Shape/area", "syntax error near Shape"),
            ("/Shape/y", "syntax error near Shape"),
            ("/lost/x", "syntax error near lost"),
            ("/~[x=1]/app/x", "syntax error near app"),
        ] {
            assert_eq!(
                symbols.resolve(&path(skipped)),
                Err(ResolveError::Unreadable(Unreadable { reason })),
                "{skipped}"
            );
        }
    }

    #[test]
    fn name_that_starts_with_a_skipped_word_resolves() {
        let (symbols, [_, bc]) = symbols_with_unreadable_names();

        assert_eq!(symbols.resolve(&path("/bc")), Ok(&bc));
    }

    #[test]
    fn misspelled_path_returns_the_alike_paths_as_hints() {
        // `/description` is 50% alike, below the floor.
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "description", key(0));
        tree.add_symbol(NodeId::ROOT, "version", key(1));
        tree.add_symbol(NodeId::ROOT, "name", key(2));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/verison")),
            Err(ResolveError::NotFound {
                hints: vec![path("/version")]
            })
        );
    }

    #[test]
    fn path_with_an_unescaped_slash_returns_the_escaped_path_as_a_hint() {
        let mut tree = SymbolsBuilder::new();
        let dependencies = tree.add_scope(NodeId::ROOT, "dependencies");
        tree.add_symbol(dependencies, "@types/node", key(0));
        tree.add_symbol(NodeId::ROOT, "name", key(1));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let network = tree.add_scope(NodeId::ROOT, "network");
        let services = tree.add_scope(network, "services");
        tree.add_symbol(services, "RetryConfig", key(0));
        tree.add_symbol(services, "timeout", key(1));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "time", key(0));
        tree.add_symbol(NodeId::ROOT, "timeout_ms", key(1));
        tree.add_symbol(NodeId::ROOT, "timeouts", key(2));
        tree.add_symbol(NodeId::ROOT, "timeout_s", key(3));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "abXY", key(0));
        tree.add_symbol(NodeId::ROOT, "aXYZ", key(1));
        let symbols = tree.build();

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
            Ok(&blue.content)
        );
    }

    #[test]
    fn filter_matching_several_children_returns_their_keys_as_ambiguous() {
        let (symbols, [first_blue, _red, second_blue]) = named_items(["blue", "red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Err(ResolveError::AmbiguousFilter {
                filter: filter(&["name"], "blue"),
                keys: vec![&first_blue.name, &second_blue.name]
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
        let mut empty_parent = SymbolsBuilder::new();
        empty_parent.add_symbol(NodeId::ROOT, "items", key(0));
        assert_eq!(
            empty_parent
                .build()
                .resolve(&path("/items/~[name=blue]/content")),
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
        let mut only_first_has_items = SymbolsBuilder::new();
        let groups = only_first_has_items.add_scope(NodeId::ROOT, "groups");
        let first = only_first_has_items.add_symbol(groups, "group", element(0..10));
        only_first_has_items.add_symbol(first, "name", value(1, "first"));
        let items = only_first_has_items.add_symbol(first, "items", element(2..10));
        let item = only_first_has_items.add_scope(items, "item");
        only_first_has_items.add_symbol(item, "name", value(3, "blue"));
        let second = only_first_has_items.add_symbol(groups, "group", element(10..20));
        only_first_has_items.add_symbol(second, "name", value(11, "second"));
        assert_eq!(
            only_first_has_items
                .build()
                .resolve(&path("/groups/~[name=second]/items/~[name=blue]")),
            Err(ResolveError::MissingParent {
                path: path("/groups/~[name=second]/items"),
            })
        );
    }

    /// The list `/groups` with one group named `first`, whose list `items` holds one item named
    /// `blue` with a `content`.
    fn first_group_with_a_blue_item() -> Symbols {
        let mut tree = SymbolsBuilder::new();
        let groups = tree.add_scope(NodeId::ROOT, "groups");
        let group = tree.add_scope(groups, "0");
        tree.add_symbol(group, "name", value(0, "first"));
        let items = tree.add_scope(group, "items");
        let item = tree.add_scope(items, "0");
        tree.add_symbol(item, "name", value(1, "blue"));
        tree.add_symbol(item, "content", key(2));
        tree.build()
    }

    #[test]
    fn path_with_two_filters_returns_the_first_unmatched_filter() {
        let symbols = first_group_with_a_blue_item();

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
        let second_content = key(5);
        let mut tree = SymbolsBuilder::new();
        let groups = tree.add_scope(NodeId::ROOT, "groups");
        let first = tree.add_scope(groups, "0");
        tree.add_symbol(first, "name", value(0, "first"));
        let first_items = tree.add_scope(first, "items");
        let first_item = tree.add_scope(first_items, "0");
        tree.add_symbol(first_item, "name", value(1, "blue"));
        tree.add_symbol(first_item, "content", key(2));
        let second = tree.add_scope(groups, "1");
        tree.add_symbol(second, "name", value(3, "second"));
        let second_items = tree.add_scope(second, "items");
        let second_item = tree.add_scope(second_items, "0");
        tree.add_symbol(second_item, "name", value(4, "blue"));
        tree.add_symbol(second_item, "content", second_content.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=blue]/content")),
            Ok(&second_content)
        );
    }

    #[test]
    fn filter_at_the_root_selects_a_list_item() {
        // The file is a list, so no key comes before the filter.
        let blue = key(2);
        let mut tree = SymbolsBuilder::new();
        let red_item = tree.add_symbol(NodeId::ROOT, "0", key(0));
        tree.add_symbol(red_item, "name", value(1, "red"));
        let blue_item = tree.add_symbol(NodeId::ROOT, "1", blue.clone());
        tree.add_symbol(blue_item, "name", value(3, "blue"));
        let symbols = tree.build();

        assert_eq!(symbols.resolve(&path("/~[name=blue]")), Ok(&blue));
    }

    #[test]
    fn filter_selects_an_entry_of_a_map() {
        // `b` is a key of a map, not a position in a list.
        let blue = key(2);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let a = tree.add_symbol(items, "a", key(0));
        tree.add_symbol(a, "name", value(1, "red"));
        let b = tree.add_symbol(items, "b", blue.clone());
        tree.add_symbol(b, "name", value(3, "blue"));
        let symbols = tree.build();

        assert_eq!(symbols.resolve(&path("/items/~[name=blue]")), Ok(&blue));
    }

    #[test]
    fn filter_ignores_a_value_deeper_inside_the_key() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let item = tree.add_symbol(items, "0", key(0));
        let name = tree.add_symbol(item, "name", key(1));
        tree.add_symbol(name, "first", value(2, "blue"));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]")),
            Err(ResolveError::UnmatchedFilter {
                filter: filter(&["name"], "blue"),
            })
        );
    }

    #[test]
    fn filter_ignores_another_key_that_holds_the_value() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let item = tree.add_symbol(items, "0", key(0));
        tree.add_symbol(item, "color", value(1, "blue"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let item = tree.add_scope(items, "0");
        tree.add_symbol(item, "kind", value(0, "Service"));
        tree.add_symbol(item, "name", key(1));
        tree.add_symbol(item, "content", key(2));
        let symbols = tree.build();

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
        let symbols = first_group_with_a_blue_item();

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

    /// The symbols of one `item` that shares its path with other items.
    struct ItemAtOnePath {
        element: Symbol,
        name: Symbol,
        content: Symbol,
    }

    impl ItemAtOnePath {
        /// An item written at `range`, whose `name` holds `name`.
        fn new(range: Range<usize>, name: &str) -> Self {
            Self {
                name: value(range.start + 1, name),
                content: key(range.start + 2),
                element: element(range),
            }
        }

        /// Adds this item to `tree` under `parent`.
        fn add_to(&self, tree: &mut SymbolsBuilder, parent: NodeId) {
            let item = tree.add_symbol(parent, "item", self.element.clone());
            tree.add_symbol(item, "name", self.name.clone());
            tree.add_symbol(item, "content", self.content.clone());
        }
    }

    /// The symbols of the list `/items`, with an item at `/items/item` for each of `names`, and
    /// the symbols of each item in the same order.
    fn items_at_one_path<const N: usize>(names: [&str; N]) -> (Symbols, [ItemAtOnePath; N]) {
        let items: [ItemAtOnePath; N] = std::array::from_fn(|index| {
            let start = 10 * index;
            ItemAtOnePath::new(start..start + 10, names[index])
        });
        let mut tree = SymbolsBuilder::new();
        let list = tree.add_scope(NodeId::ROOT, "items");
        for item in &items {
            item.add_to(&mut tree, list);
        }
        (tree.build(), items)
    }

    #[test]
    fn filter_over_items_at_one_path_returns_the_symbol_under_the_picked_item() {
        let (symbols, [_red, blue]) = items_at_one_path(["red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content)
        );
    }

    #[test]
    fn filter_at_the_end_over_items_at_one_path_returns_the_picked_item() {
        // `blue` starts right where `red` ends.
        let (symbols, [red, _blue]) = items_at_one_path(["red", "blue"]);

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]")),
            Ok(&red.element)
        );
    }

    #[test]
    fn filter_over_items_at_one_path_then_key_of_another_item_returns_not_found() {
        // Only `red` has `content`, and the hints come only from `blue`.
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_symbol(red, "content", key(2));
        let blue = tree.add_symbol(items, "item", element(10..20));
        tree.add_symbol(blue, "name", value(11, "blue"));
        let symbols = tree.build();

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

    /// The symbols of one group that shares its path with other groups.
    struct GroupAtOnePath {
        name: Symbol,
        item: ItemAtOnePath,
    }

    /// The symbols of the list `/groups`, with a group at `/groups/group` for each pair of a group
    /// name and the name of the one item in its `items`, and the symbols of each group in the
    /// same order.
    fn groups_at_one_path<const N: usize>(
        groups: [(&str, &str); N],
    ) -> (Symbols, [GroupAtOnePath; N]) {
        let groups: [GroupAtOnePath; N] = std::array::from_fn(|index| {
            let (group_name, item_name) = groups[index];
            let start = 10 * index;
            GroupAtOnePath {
                name: value(start + 1, group_name),
                item: ItemAtOnePath::new(start + 3..start + 10, item_name),
            }
        });
        let mut tree = SymbolsBuilder::new();
        let list = tree.add_scope(NodeId::ROOT, "groups");
        for (index, group) in groups.iter().enumerate() {
            let start = 10 * index;
            let id = tree.add_symbol(list, "group", element(start..start + 10));
            tree.add_symbol(id, "name", group.name.clone());
            let items = tree.add_symbol(id, "items", element(start + 2..start + 10));
            group.item.add_to(&mut tree, items);
        }
        (tree.build(), groups)
    }

    #[test]
    fn second_filter_over_groups_at_one_path_looks_only_inside_the_first_pick() {
        let (symbols, [_first, second]) =
            groups_at_one_path([("first", "blue"), ("second", "blue")]);

        assert_eq!(
            symbols.resolve(&path("/groups/~[name=second]/items/~[name=blue]/content")),
            Ok(&second.item.content)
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
                keys: vec![&first.item.name, &second.item.name]
            })
        );
    }

    #[test]
    fn filter_under_a_parent_at_one_path_picks_among_the_items_of_every_copy() {
        // The groups have no key that tells them apart, so the filter can't pick a group first.
        let (symbols, [_red, blue]) = groups_at_one_path([("same", "red"), ("same", "blue")]);

        assert_eq!(
            symbols.resolve(&path("/groups/group/items/~[name=blue]/content")),
            Ok(&blue.item.content)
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
        let extra = key(20);
        let mut tree = SymbolsBuilder::new();
        let config = tree.add_symbol(NodeId::ROOT, "Config", element(0..10));
        tree.add_symbol(config, "name", value(1, "blue"));
        let extension = tree.add_scope(NodeId::ROOT, "Config");
        tree.add_symbol(extension, "extra", extra.clone());
        let symbols = tree.build();

        assert_eq!(symbols.resolve(&path("/~[name=blue]/extra")), Ok(&extra));
    }

    #[test]
    fn filter_over_items_at_one_path_with_the_key_outside_them_returns_them_as_ambiguous() {
        // A type defined twice, such as in two branches of an `#if`, and a Swift extension of it
        // outside both copies.
        let first = element(0..10);
        let second = element(10..20);
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "Config", first.clone());
        tree.add_symbol(NodeId::ROOT, "Config", second.clone());
        let extension = tree.add_scope(NodeId::ROOT, "Config");
        tree.add_symbol(extension, "name", value(30, "blue"));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/~[name=blue]")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&first, &second]
            })
        );
    }

    #[test]
    fn second_filter_with_key_outside_inner_siblings_keeps_the_outer_pick() {
        // When an outer filter already narrowed to one sibling, an inner filter whose matched key
        // sits outside two inner siblings stays inside the outer sibling instead of widening to
        // other outer copies.
        let inner_a = element(22..26);
        let inner_b = element(26..30);
        let mut tree = SymbolsBuilder::new();
        let first = tree.add_symbol(NodeId::ROOT, "Outer", element(0..20));
        tree.add_symbol(first, "name", value(1, "first"));
        tree.add_symbol(first, "Inner", element(2..6));
        let second = tree.add_symbol(NodeId::ROOT, "Outer", element(20..40));
        tree.add_symbol(second, "name", value(21, "second"));
        tree.add_symbol(second, "Inner", inner_a.clone());
        tree.add_symbol(second, "Inner", inner_b.clone());
        let extension = tree.add_scope(second, "Inner");
        tree.add_symbol(extension, "name", value(35, "blue"));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/~[name=second]/~[name=blue]")),
            Err(ResolveError::AmbiguousSymbol {
                candidates: vec![&inner_a, &inner_b]
            })
        );
    }

    #[test]
    fn filter_that_picks_an_unreadable_item_returns_its_reason() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_unreadable(items, "item", "can't decode".to_string());
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_symbol(red, "content", key(2));
        ItemAtOnePath::new(10..20, "blue").add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_then_an_unreadable_key_of_the_picked_item_returns_its_reason() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_unreadable(red, "content", "can't decode".to_string());
        ItemAtOnePath::new(10..20, "blue").add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]/content")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_then_a_key_unreadable_only_in_another_item_resolves() {
        let blue = ItemAtOnePath::new(10..20, "blue");
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_unreadable(red, "content", "can't decode".to_string());
        blue.add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content)
        );
    }

    #[test]
    fn filter_that_picks_an_unreadable_item_then_its_readable_key_resolves() {
        let red_content = key(2);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_unreadable(items, "item", "can't decode".to_string());
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_symbol(red, "content", red_content.clone());
        ItemAtOnePath::new(10..20, "blue").add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]/content")),
            Ok(&red_content)
        );
    }

    #[test]
    fn filter_that_picks_an_extension_of_unreadable_definitions_returns_their_reason() {
        // A type defined twice, such as in two branches of an `#if`, and a Swift extension of it
        // outside both copies.
        let mut tree = SymbolsBuilder::new();
        tree.add_unreadable(NodeId::ROOT, "Config", "syntax error in Config".to_string());
        tree.add_unreadable(NodeId::ROOT, "Config", "syntax error in Config".to_string());
        let extension = tree.add_scope(NodeId::ROOT, "Config");
        tree.add_symbol(extension, "name", value(30, "blue"));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/~[name=blue]")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "syntax error in Config"
            }))
        );
    }

    #[test]
    fn filter_over_items_with_an_unreadable_key_returns_its_reason() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let first = tree.add_symbol(items, "item", element(0..10));
        tree.add_unreadable(first, "name", "can't decode".to_string());
        tree.add_symbol(first, "content", key(2));
        ItemAtOnePath::new(10..20, "red").add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=red]/content")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn filter_with_unreadable_keys_only_outside_its_children_resolves() {
        let blue = ItemAtOnePath::new(10..20, "blue");
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        let red_content = tree.add_symbol(red, "content", key(2));
        tree.add_unreadable(red_content, "name", "can't decode".to_string());
        blue.add_to(&mut tree, items);
        tree.add_unreadable(items, "name", "can't decode".to_string());
        let other = tree.add_scope(NodeId::ROOT, "other");
        let other_item = tree.add_scope(other, "item");
        tree.add_unreadable(other_item, "name", "can't decode".to_string());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[name=blue]/content")),
            Ok(&blue.content)
        );
    }

    #[test]
    fn duplicate_keys_on_one_line_reason_lists_each_line_and_column() {
        let source = r#"{"v": 1, "v": 2}"#;
        let first = key(1);
        let second = key(9);
        let error = ResolveError::AmbiguousSymbol {
            candidates: vec![&first, &second],
        };

        assert_eq!(
            error.reason(&LineIndex::new(source)),
            "ambiguous symbol, defined at 1:2, 1:10"
        );
    }

    #[test]
    fn ambiguous_filter_reason_counts_the_children_and_lists_where_each_key_is() {
        let source = "- name: blue\n- name: blue\n";
        let first = key(2);
        let second = key(15);
        let error = ResolveError::AmbiguousFilter {
            filter: filter(&["name"], "blue"),
            keys: vec![&first, &second],
        };

        assert_eq!(
            error.reason(&LineIndex::new(source)),
            "2 items match ~[name=blue], at 1:3, 2:3"
        );
    }

    #[test]
    fn unmatched_filter_reason_shows_the_filter() {
        let single = ResolveError::UnmatchedFilter {
            filter: filter(&["name"], "blue"),
        };
        assert_eq!(
            single.reason(&LineIndex::new("")),
            "no item matches ~[name=blue]"
        );

        let compound = ResolveError::UnmatchedFilter {
            filter: compound_filter(&[(&["kind"], "Rollout"), (&["metadata", "name"], "a/b")]),
        };
        assert_eq!(
            compound.reason(&LineIndex::new("")),
            "no item matches ~[kind=Rollout][metadata/name=a~1b]"
        );
    }

    #[test]
    fn missing_parent_reason_shows_the_parent_path() {
        let top = ResolveError::MissingParent {
            path: path("/itms"),
        };
        assert_eq!(top.reason(&LineIndex::new("")), "/itms not found");

        let nested = ResolveError::MissingParent {
            path: path("/groups/~[name=first]/itms"),
        };
        assert_eq!(
            nested.reason(&LineIndex::new("")),
            "/groups/~[name=first]/itms not found"
        );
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
            error.reason(&LineIndex::new("")),
            "symbol not found; did you mean: /dependencies/@types~1node, /dependencies/zod"
        );
    }

    #[test]
    fn missing_path_without_hints_reason_says_only_that() {
        let error = ResolveError::NotFound { hints: vec![] };

        assert_eq!(error.reason(&LineIndex::new("")), "symbol not found");
    }

    #[test]
    fn resolve_all_returns_every_symbol_at_a_path_or_empty_when_missing() {
        let first = key(0);
        let second = key(2);
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "v", first.clone());
        tree.add_symbol(NodeId::ROOT, "w", key(1));
        tree.add_symbol(NodeId::ROOT, "v", second.clone());
        let symbols = tree.build();

        assert_eq!(symbols.resolve_all(&path("/v")), Ok(vec![&first, &second]));
        assert_eq!(symbols.resolve_all(&path("/missing")), Ok(vec![]));
    }

    #[test]
    fn resolve_all_with_filter_matching_several_children_returns_symbols_under_each() {
        let first_content = key(1);
        let third_content = key(5);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let first = tree.add_scope(items, "0");
        tree.add_symbol(first, "name", value(0, "a"));
        tree.add_symbol(first, "content", first_content.clone());
        let second = tree.add_scope(items, "1");
        tree.add_symbol(second, "name", value(2, "a"));
        let third = tree.add_scope(items, "2");
        tree.add_symbol(third, "name", value(4, "a"));
        tree.add_symbol(third, "content", third_content.clone());
        let fourth = tree.add_scope(items, "3");
        tree.add_symbol(fourth, "name", value(6, "b"));
        tree.add_symbol(fourth, "content", key(7));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=a]/content")),
            Ok(vec![&first_content, &third_content])
        );
        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=c]/content")),
            Ok(vec![])
        );
    }

    #[test]
    fn resolve_all_with_filter_over_items_at_one_path_stays_inside_matched_items() {
        let matched_content = key(12);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let first = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(first, "name", value(1, "a"));
        let second = tree.add_symbol(items, "item", element(10..20));
        tree.add_symbol(second, "name", value(11, "a"));
        tree.add_symbol(second, "content", matched_content.clone());
        let third = tree.add_symbol(items, "item", element(20..30));
        tree.add_symbol(third, "name", value(21, "b"));
        tree.add_symbol(third, "content", key(22));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=a]/content")),
            Ok(vec![&matched_content])
        );
        let mut with_extra = SymbolsBuilder::new();
        let items = with_extra.add_scope(NodeId::ROOT, "items");
        let first = with_extra.add_symbol(items, "item", element(0..10));
        with_extra.add_symbol(first, "name", value(1, "a"));
        let second = with_extra.add_symbol(items, "item", element(10..20));
        with_extra.add_symbol(second, "name", value(11, "a"));
        let third = with_extra.add_symbol(items, "item", element(20..30));
        with_extra.add_symbol(third, "name", value(21, "b"));
        with_extra.add_symbol(third, "extra", key(22));
        assert_eq!(
            with_extra
                .build()
                .resolve_all(&path("/items/~[name=a]/extra")),
            Ok(vec![])
        );
    }

    #[test]
    fn resolve_all_with_two_filters_collects_symbols_from_every_matched_branch() {
        let first = key(2);
        let second = key(7);
        let mut tree = SymbolsBuilder::new();
        let groups = tree.add_scope(NodeId::ROOT, "groups");
        let first_group = tree.add_scope(groups, "0");
        tree.add_symbol(first_group, "name", value(0, "g"));
        let first_items = tree.add_scope(first_group, "items");
        let first_item = tree.add_scope(first_items, "0");
        tree.add_symbol(first_item, "name", value(1, "x"));
        tree.add_symbol(first_item, "content", first.clone());
        let second_group = tree.add_scope(groups, "1");
        tree.add_symbol(second_group, "name", value(3, "g"));
        let second_items = tree.add_scope(second_group, "items");
        let other_item = tree.add_scope(second_items, "0");
        tree.add_symbol(other_item, "name", value(4, "y"));
        tree.add_symbol(other_item, "content", key(5));
        let second_item = tree.add_scope(second_items, "1");
        tree.add_symbol(second_item, "name", value(6, "x"));
        tree.add_symbol(second_item, "content", second.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/groups/~[name=g]/items/~[name=x]/content")),
            Ok(vec![&first, &second])
        );
    }

    #[test]
    fn resolve_all_counts_an_item_with_duplicate_matching_keys_once() {
        let content = key(3);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let item = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(item, "tag", value(1, "a"));
        tree.add_symbol(item, "tag", value(2, "a"));
        tree.add_symbol(item, "content", content.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/items/~[tag=a]/content")),
            Ok(vec![&content])
        );
    }

    #[test]
    fn resolve_all_returns_matched_symbols_in_document_order() {
        let a_content = key(0);
        let b_content = key(2);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let a = tree.add_scope(items, "a");
        tree.add_symbol(a, "content", a_content.clone());
        tree.add_symbol(a, "name", value(3, "x"));
        let b = tree.add_scope(items, "b");
        tree.add_symbol(b, "name", value(1, "x"));
        tree.add_symbol(b, "content", b_content.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=x]/content")),
            Ok(vec![&a_content, &b_content])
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

        let mut unreadable_key = SymbolsBuilder::new();
        let items = unreadable_key.add_scope(NodeId::ROOT, "items");
        let first = unreadable_key.add_symbol(items, "item", element(0..10));
        unreadable_key.add_unreadable(first, "name", "can't decode".to_string());
        unreadable_key.add_symbol(first, "content", key(2));
        ItemAtOnePath::new(10..20, "red").add_to(&mut unreadable_key, items);
        assert_eq!(
            unreadable_key
                .build()
                .resolve_all(&path("/items/~[name=red]/content")),
            Err(Unreadable {
                reason: "can't decode"
            })
        );

        let mut unreadable_target = SymbolsBuilder::new();
        let items = unreadable_target.add_scope(NodeId::ROOT, "items");
        let first = unreadable_target.add_symbol(items, "item", element(0..10));
        unreadable_target.add_symbol(first, "name", value(1, "red"));
        unreadable_target.add_unreadable(first, "content", "can't decode".to_string());
        ItemAtOnePath::new(10..20, "red").add_to(&mut unreadable_target, items);
        assert_eq!(
            unreadable_target
                .build()
                .resolve_all(&path("/items/~[name=red]/content")),
            Err(Unreadable {
                reason: "can't decode"
            })
        );
    }

    #[test]
    fn resolve_all_under_an_unreadable_path_returns_the_symbols_there() {
        let member = key(1);
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_unreadable(NodeId::ROOT, "a", "syntax error in a".to_string());
        tree.add_symbol(a, "b", member.clone());
        let symbols = tree.build();

        assert_eq!(symbols.resolve_all(&path("/a/b")), Ok(vec![&member]));
    }

    #[test]
    fn resolve_all_with_a_key_unreadable_only_in_another_item_returns_the_picked_item_symbol() {
        let blue = ItemAtOnePath::new(10..20, "blue");
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_unreadable(red, "content", "can't decode".to_string());
        blue.add_to(&mut tree, items);
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/items/~[name=blue]/content")),
            Ok(vec![&blue.content])
        );
    }

    #[test]
    fn resolve_all_with_a_filter_that_matches_a_type_and_its_extension_returns_each_symbol_once() {
        // A type defined twice, such as in two branches of an `#if`, and a Swift extension of it
        // outside both copies. The filter matches the first copy and the extension.
        let first = element(0..10);
        let second = element(10..20);
        let mut tree = SymbolsBuilder::new();
        let config = tree.add_symbol(NodeId::ROOT, "Config", first.clone());
        tree.add_symbol(config, "name", value(1, "blue"));
        tree.add_symbol(NodeId::ROOT, "Config", second.clone());
        let extension = tree.add_scope(NodeId::ROOT, "Config");
        tree.add_symbol(extension, "name", value(30, "blue"));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve_all(&path("/~[name=blue]")),
            Ok(vec![&first, &second])
        );
    }

    #[test]
    fn nested_filter_key_returns_the_symbol_under_the_matching_child() {
        let api_spec = key(5);
        let web_kind = key(6);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let first = tree.add_scope(items, "0");
        tree.add_symbol(first, "name", value(0, "api"));
        let extra = tree.add_scope(first, "extra");
        let extra_metadata = tree.add_scope(extra, "metadata");
        tree.add_symbol(extra_metadata, "name", value(1, "api"));
        let first_metadata = tree.add_scope(first, "metadata");
        let first_name = tree.add_scope(first_metadata, "name");
        tree.add_symbol(first_name, "sub", value(2, "api"));
        let second = tree.add_scope(items, "1");
        let second_metadata = tree.add_scope(second, "metadata");
        tree.add_symbol(second_metadata, "name", value(3, "api"));
        let spec = tree.add_scope(second, "spec");
        let containers = tree.add_scope(spec, "containers");
        let container = tree.add_scope(containers, "0");
        tree.add_symbol(container, "name", value(4, "web"));
        tree.add_symbol(spec, "replicas", api_spec.clone());
        tree.add_symbol(second, "kind", web_kind.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=api]/spec/replicas")),
            Ok(&api_spec)
        );
        assert_eq!(
            symbols.resolve(&path("/items/~[spec/containers/0/name=web]/kind")),
            Ok(&web_kind)
        );

        let root_spec = key(3);
        let mut root_tree = SymbolsBuilder::new();
        let other = root_tree.add_scope(NodeId::ROOT, "0");
        let other_metadata = root_tree.add_scope(other, "metadata");
        root_tree.add_symbol(other_metadata, "name", value(0, "other"));
        root_tree.add_symbol(other, "spec", key(1));
        let api = root_tree.add_scope(NodeId::ROOT, "1");
        let api_metadata = root_tree.add_scope(api, "metadata");
        root_tree.add_symbol(api_metadata, "name", value(2, "api"));
        root_tree.add_symbol(api, "spec", root_spec.clone());
        assert_eq!(
            root_tree
                .build()
                .resolve(&path("/~[metadata/name=api]/spec")),
            Ok(&root_spec)
        );
    }

    #[test]
    fn nested_filter_key_matching_several_children_returns_their_keys_as_ambiguous() {
        let source = "- metadata:\n    name: api\n- metadata:\n    name: api\n";
        let first = value(16, "api");
        let second = value(42, "api");
        let mut tree = SymbolsBuilder::new();
        let first_item = tree.add_scope(NodeId::ROOT, "0");
        let first_metadata = tree.add_scope(first_item, "metadata");
        tree.add_symbol(first_metadata, "name", first.clone());
        tree.add_symbol(first_item, "spec", key(25));
        let second_item = tree.add_scope(NodeId::ROOT, "1");
        let second_metadata = tree.add_scope(second_item, "metadata");
        tree.add_symbol(second_metadata, "name", second.clone());
        tree.add_symbol(second_item, "spec", key(51));
        let symbols = tree.build();

        let error = symbols
            .resolve(&path("/~[metadata/name=api]/spec"))
            .unwrap_err();
        assert_eq!(
            error,
            ResolveError::AmbiguousFilter {
                filter: filter(&["metadata", "name"], "api"),
                keys: vec![&first, &second],
            }
        );
        assert_eq!(
            error.reason(&LineIndex::new(source)),
            "2 items match ~[metadata/name=api], at 2:5, 4:5"
        );
    }

    #[test]
    fn filter_matching_duplicate_keys_inside_one_item_counts_the_item_once() {
        let content = key(3);
        let mut one_item = SymbolsBuilder::new();
        let items = one_item.add_scope(NodeId::ROOT, "items");
        let item = one_item.add_scope(items, "0");
        let metadata = one_item.add_scope(item, "metadata");
        one_item.add_symbol(metadata, "name", value(1, "api"));
        one_item.add_symbol(metadata, "name", value(2, "api"));
        one_item.add_symbol(item, "content", content.clone());
        assert_eq!(
            one_item
                .build()
                .resolve(&path("/items/~[metadata/name=api]/content")),
            Ok(&content)
        );

        let first_key = value(1, "api");
        let second_key = value(4, "api");
        let mut two_items = SymbolsBuilder::new();
        let items = two_items.add_scope(NodeId::ROOT, "items");
        let first = two_items.add_scope(items, "0");
        let first_metadata = two_items.add_scope(first, "metadata");
        two_items.add_symbol(first_metadata, "name", first_key.clone());
        two_items.add_symbol(first_metadata, "name", value(2, "api"));
        two_items.add_symbol(first, "content", key(3));
        let second = two_items.add_scope(items, "1");
        let second_metadata = two_items.add_scope(second, "metadata");
        two_items.add_symbol(second_metadata, "name", second_key.clone());
        two_items.add_symbol(second, "content", key(5));
        assert_eq!(
            two_items
                .build()
                .resolve(&path("/items/~[metadata/name=api]/content")),
            Err(ResolveError::AmbiguousFilter {
                filter: filter(&["metadata", "name"], "api"),
                keys: vec![&first_key, &second_key],
            })
        );

        let sibling_content = key(5);
        let mut siblings = SymbolsBuilder::new();
        let items = siblings.add_scope(NodeId::ROOT, "items");
        let first = siblings.add_symbol(items, "item", element(0..10));
        let first_tag = siblings.add_scope(first, "tag");
        siblings.add_symbol(first_tag, "name", value(1, "api"));
        siblings.add_symbol(first_tag, "name", value(2, "api"));
        siblings.add_symbol(first, "content", sibling_content.clone());
        let second = siblings.add_symbol(items, "item", element(10..20));
        let second_tag = siblings.add_scope(second, "tag");
        siblings.add_symbol(second_tag, "name", value(11, "other"));
        siblings.add_symbol(second, "content", key(12));
        assert_eq!(
            siblings
                .build()
                .resolve(&path("/items/~[tag/name=api]/content")),
            Ok(&sibling_content)
        );
    }

    #[test]
    fn nested_filter_key_over_items_at_one_path_stays_inside_the_picked_item() {
        let blue_spec = key(12);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        let red_metadata = tree.add_scope(red, "metadata");
        tree.add_symbol(red_metadata, "name", value(1, "red"));
        tree.add_symbol(red, "spec", key(2));
        tree.add_symbol(red, "only_red", key(3));
        let blue = tree.add_symbol(items, "item", element(10..20));
        let blue_metadata = tree.add_scope(blue, "metadata");
        tree.add_symbol(blue_metadata, "name", value(11, "blue"));
        tree.add_symbol(blue, "spec", blue_spec.clone());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Ok(&blue_spec)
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
    fn nested_filter_key_unreadable_in_another_child_returns_its_reason() {
        // The red item could hold a second `metadata/name` that is `blue`.
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_scope(items, "0");
        let red_metadata = tree.add_scope(red, "metadata");
        tree.add_symbol(red_metadata, "name", value(1, "red"));
        tree.add_unreadable(red_metadata, "name", "can't decode".to_string());
        tree.add_symbol(red, "spec", key(2));
        let blue = tree.add_scope(items, "1");
        let blue_metadata = tree.add_scope(blue, "metadata");
        tree.add_symbol(blue_metadata, "name", value(4, "blue"));
        tree.add_symbol(blue, "spec", key(5));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn nested_filter_key_under_an_unreadable_parent_in_another_child_returns_its_reason() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_scope(items, "0");
        let red_metadata = tree.add_unreadable(red, "metadata", "can't decode".to_string());
        tree.add_symbol(red_metadata, "name", value(1, "red"));
        tree.add_symbol(red, "spec", key(2));
        let blue = tree.add_scope(items, "1");
        let blue_metadata = tree.add_scope(blue, "metadata");
        tree.add_symbol(blue_metadata, "name", value(4, "blue"));
        tree.add_symbol(blue, "spec", key(5));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn nested_filter_with_unreadable_paths_off_its_key_path_resolves() {
        let blue_spec = key(5);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_scope(items, "0");
        let red_metadata = tree.add_scope(red, "metadata");
        let red_name = tree.add_symbol(red_metadata, "name", value(1, "red"));
        tree.add_unreadable(red_name, "sub", "can't decode".to_string());
        let red_other = tree.add_scope(red, "other");
        tree.add_unreadable(red_other, "metadata", "can't decode".to_string());
        tree.add_symbol(red, "spec", key(2));
        let blue = tree.add_scope(items, "1");
        let blue_metadata = tree.add_scope(blue, "metadata");
        tree.add_symbol(blue_metadata, "name", value(4, "blue"));
        tree.add_symbol(blue, "spec", blue_spec.clone());
        let items_metadata = tree.add_unreadable(items, "metadata", "can't decode".to_string());
        tree.add_unreadable(items_metadata, "name", "can't decode".to_string());
        let other = tree.add_scope(NodeId::ROOT, "other");
        let other_item = tree.add_scope(other, "0");
        let other_metadata = tree.add_scope(other_item, "metadata");
        tree.add_unreadable(other_metadata, "name", "can't decode".to_string());
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[metadata/name=blue]/spec")),
            Ok(&blue_spec)
        );
    }

    #[test]
    fn resolve_all_with_nested_filter_key_returns_symbols_under_each_matched_child() {
        let specs: [Symbol; 3] = std::array::from_fn(|index| key(10 * index + 2));
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        for (index, (name, spec)) in ["api", "api", "other"].iter().zip(&specs).enumerate() {
            let start = 10 * index;
            let item = tree.add_symbol(items, "item", element(start..start + 10));
            let metadata = tree.add_scope(item, "metadata");
            tree.add_symbol(metadata, "name", value(start + 1, name));
            tree.add_symbol(item, "spec", spec.clone());
        }
        let symbols = tree.build();
        let [first_spec, second_spec, _] = &specs;

        assert_eq!(
            symbols.resolve_all(&path("/items/~[metadata/name=api]/spec")),
            Ok(vec![first_spec, second_spec])
        );
    }

    #[test]
    fn compound_filter_picks_the_item_matching_every_condition() {
        let rollout_replicas = key(7);
        let mut tree = SymbolsBuilder::new();
        let service = tree.add_scope(NodeId::ROOT, "0");
        tree.add_symbol(service, "kind", value(0, "Service"));
        let service_metadata = tree.add_scope(service, "metadata");
        let service_name = tree.add_symbol(service_metadata, "name", value(1, "api"));
        tree.add_symbol(service_name, "sub", value(2, "worker"));
        let service_spec = tree.add_scope(service, "spec");
        tree.add_symbol(service_spec, "replicas", key(3));
        let rollout = tree.add_scope(NodeId::ROOT, "1");
        tree.add_symbol(rollout, "kind", value(4, "Rollout"));
        let rollout_metadata = tree.add_scope(rollout, "metadata");
        tree.add_symbol(rollout_metadata, "name", value(5, "api"));
        tree.add_symbol(rollout_metadata, "namespace", value(6, "prod"));
        let rollout_spec = tree.add_scope(rollout, "spec");
        tree.add_symbol(rollout_spec, "replicas", rollout_replicas.clone());
        let worker = tree.add_scope(NodeId::ROOT, "2");
        tree.add_symbol(worker, "kind", value(8, "Rollout"));
        let worker_metadata = tree.add_scope(worker, "metadata");
        tree.add_symbol(worker_metadata, "name", value(9, "worker"));
        let worker_spec = tree.add_scope(worker, "spec");
        tree.add_symbol(worker_spec, "replicas", key(10));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/~[kind=Rollout][metadata/name=api]/spec/replicas")),
            Ok(&rollout_replicas)
        );
        assert_eq!(
            symbols.resolve(&path(
                "/~[kind=Rollout][metadata/name=api][metadata/namespace=prod]/spec/replicas"
            )),
            Ok(&rollout_replicas)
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

    /// The list `/project/dependencies`, with a `dependency` for each pair of a `groupId` and an
    /// `artifactId`, each 20 bytes wide and with its `version` 3 bytes in.
    fn dependencies(items: &[(&str, &str)]) -> Symbols {
        let mut tree = SymbolsBuilder::new();
        let project = tree.add_scope(NodeId::ROOT, "project");
        let list = tree.add_scope(project, "dependencies");
        for (index, (group, artifact)) in items.iter().enumerate() {
            let start = 20 * index;
            let item = tree.add_symbol(list, "dependency", element(start..start + 20));
            tree.add_symbol(item, "groupId", value(start + 1, group));
            tree.add_symbol(item, "artifactId", value(start + 2, artifact));
            tree.add_symbol(item, "version", key(start + 3));
        }
        tree.build()
    }

    #[test]
    fn compound_filter_over_items_at_one_path_requires_all_conditions_in_the_same_item() {
        let two_items = [("com.google", "gson"), ("org.junit", "guava")];
        assert_eq!(
            dependencies(&two_items).resolve(&path(
                "/project/dependencies/~[groupId=com.google][artifactId=guava]/version"
            )),
            Err(ResolveError::UnmatchedFilter {
                filter: compound_filter(&[
                    (&["groupId"], "com.google"),
                    (&["artifactId"], "guava"),
                ]),
            })
        );

        let three_items = [
            ("com.google", "gson"),
            ("org.junit", "guava"),
            ("com.google", "guava"),
        ];
        assert_eq!(
            dependencies(&three_items).resolve(&path(
                "/project/dependencies/~[groupId=com.google][artifactId=guava]/version"
            )),
            Ok(&key(43))
        );
    }

    #[test]
    fn compound_filter_matching_duplicate_keys_inside_one_item_counts_the_item_once() {
        let content = key(5);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let first = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(first, "kind", value(1, "Service"));
        tree.add_symbol(first, "kind", value(2, "Service"));
        let first_tag = tree.add_scope(first, "tag");
        tree.add_symbol(first_tag, "name", value(3, "api"));
        tree.add_symbol(first_tag, "name", value(4, "api"));
        tree.add_symbol(first, "content", content.clone());
        let second = tree.add_symbol(items, "item", element(10..20));
        tree.add_symbol(second, "kind", value(11, "Service"));
        let second_tag = tree.add_scope(second, "tag");
        tree.add_symbol(second_tag, "name", value(12, "other"));
        tree.add_symbol(second, "content", key(13));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[kind=Service][tag/name=api]/content")),
            Ok(&content)
        );
    }

    #[test]
    fn compound_filter_with_repeated_key_matches_item_holding_both_values() {
        let both_version = key(3);
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let both = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(both, "tag", value(1, "a"));
        tree.add_symbol(both, "tag", value(2, "b"));
        tree.add_symbol(both, "version", both_version.clone());
        let other = tree.add_symbol(items, "item", element(10..20));
        tree.add_symbol(other, "tag", value(11, "a"));
        tree.add_symbol(other, "tag", value(12, "c"));
        tree.add_symbol(other, "version", key(13));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[tag=a][tag=b]/version")),
            Ok(&both_version)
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
        // Where each item's `kind`, `metadata/namespace` and `spec` start, and its namespace.
        let items = [
            (2, 32, 45, "prod"),
            (50, 76, 85, "staging"),
            (101, 118, 130, "prod"),
            (149, 166, 178, "prod"),
        ];
        let kinds = items.map(|(kind_start, ..)| value(kind_start, "Service"));
        let mut tree = SymbolsBuilder::new();
        for (index, ((_, namespace_start, spec_start, namespace), kind)) in
            items.iter().zip(&kinds).enumerate()
        {
            let item = tree.add_scope(NodeId::ROOT, index.to_string());
            tree.add_symbol(item, "kind", kind.clone());
            let metadata = tree.add_scope(item, "metadata");
            tree.add_symbol(metadata, "namespace", value(*namespace_start, namespace));
            tree.add_symbol(item, "spec", key(*spec_start));
        }
        let symbols = tree.build();
        let [first_kind, _, third_kind, fourth_kind] = &kinds;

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
                keys: vec![first_kind, third_kind, fourth_kind],
            }
        );
        assert_eq!(
            error.reason(&LineIndex::new(source)),
            "3 items match ~[kind=Service][metadata/namespace=prod], at 1:3, 7:3, 10:3"
        );
    }

    #[test]
    fn compound_filter_key_unreadable_in_another_child_returns_its_reason() {
        // The `Service` item could hold a second `metadata/name`, and the filter compares every
        // condition in every item.
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let service = tree.add_scope(items, "0");
        tree.add_symbol(service, "kind", value(0, "Service"));
        let service_metadata = tree.add_scope(service, "metadata");
        tree.add_symbol(service_metadata, "name", value(1, "api"));
        tree.add_unreadable(service_metadata, "name", "can't decode".to_string());
        tree.add_symbol(service, "spec", key(2));
        let rollout = tree.add_scope(items, "1");
        tree.add_symbol(rollout, "kind", value(3, "Rollout"));
        let rollout_metadata = tree.add_scope(rollout, "metadata");
        tree.add_symbol(rollout_metadata, "name", value(4, "api"));
        tree.add_symbol(rollout, "spec", key(5));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[kind=Rollout][metadata/name=api]/spec")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn compound_filter_key_under_an_unreadable_parent_in_another_child_returns_its_reason() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let service = tree.add_scope(items, "0");
        tree.add_symbol(service, "kind", value(0, "Service"));
        let service_metadata = tree.add_unreadable(service, "metadata", "can't decode".to_string());
        tree.add_symbol(service_metadata, "name", value(1, "api"));
        tree.add_symbol(service, "spec", key(2));
        let rollout = tree.add_scope(items, "1");
        tree.add_symbol(rollout, "kind", value(3, "Rollout"));
        let rollout_metadata = tree.add_scope(rollout, "metadata");
        tree.add_symbol(rollout_metadata, "name", value(4, "api"));
        tree.add_symbol(rollout, "spec", key(5));
        let symbols = tree.build();

        assert_eq!(
            symbols.resolve(&path("/items/~[kind=Rollout][metadata/name=api]/spec")),
            Err(ResolveError::Unreadable(Unreadable {
                reason: "can't decode"
            }))
        );
    }

    #[test]
    fn resolve_all_with_compound_filter_returns_symbols_under_each_matching_item() {
        let specs: [Symbol; 3] = std::array::from_fn(|index| key(10 * index + 3));
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        for (index, (namespace, spec)) in ["prod", "staging", "prod"].iter().zip(&specs).enumerate()
        {
            let start = 10 * index;
            let item = tree.add_symbol(items, "item", element(start..start + 10));
            tree.add_symbol(item, "kind", value(start + 1, "Service"));
            let metadata = tree.add_scope(item, "metadata");
            tree.add_symbol(metadata, "namespace", value(start + 2, namespace));
            tree.add_symbol(item, "spec", spec.clone());
        }
        let symbols = tree.build();
        let [first, _, second] = &specs;

        assert_eq!(
            symbols.resolve_all(&path(
                "/items/~[kind=Service][metadata/namespace=prod]/spec"
            )),
            Ok(vec![first, second])
        );
    }
}
