//! Extracts relative leaf symbol paths from a [`Symbols`] tree.

use super::path::{Segment, SymbolPath};
use super::resolve::ResolveError;
use super::tree::{Node, Symbols, Unreadable};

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
            SymbolRoot::File => {
                // The text that the parser skipped could define a name that no node has, so the
                // leaf paths could miss it.
                let skipped = || {
                    self.skipped
                        .iter()
                        .min_by_key(|(name, _)| *name)
                        .map(|(_, reason)| Unreadable { reason })
                };
                if let Some(unreadable) = self.first_unreadable_under(self.root()).or_else(skipped)
                {
                    return Err(LeafPathsError::Unreadable(unreadable));
                }
                if self.root().is_sequence() {
                    return Err(LeafPathsError::RootIsSequence);
                }
                Ok(collect_leaves(self, self.root()))
            }
            SymbolRoot::Symbol(root_path) => {
                let target = self.resolve_container_node(root_path)?;
                if let Some(unreadable) = self.first_unreadable_under(target) {
                    return Err(LeafPathsError::Unreadable(unreadable));
                }
                if !target.has_children() && target.symbol().is_some_and(|sym| sym.value.is_some())
                {
                    return Err(LeafPathsError::TargetIsScalar);
                }
                Ok(collect_leaves(self, target))
            }
        }
    }

    /// Resolves `root_path` to a node that is not a list.
    fn resolve_container_node(&self, root_path: &SymbolPath) -> Result<&Node, LeafPathsError<'_>> {
        let node = match self.resolve_node(root_path) {
            Ok(node) => node,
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
        if node.is_sequence() {
            return Err(LeafPathsError::TargetIsSequence);
        }
        Ok(node)
    }

    /// The first node under `root`, in tree pre-order, that is unreadable or whose segment is a
    /// word the parser skipped, as the reason to report.
    fn first_unreadable_under<'a>(&'a self, root: &'a Node) -> Option<Unreadable<'a>> {
        let mut stack: Vec<&Node> = root.children(self).rev().collect();
        while let Some(node) = stack.pop() {
            let skipped = || {
                self.skipped
                    .get(node.segment())
                    .map(|reason| Unreadable { reason })
            };
            if let Some(unreadable) = node.unreadable().or_else(skipped) {
                return Some(unreadable);
            }
            stack.extend(node.children(self).rev());
        }
        None
    }
}

/// Collects leaf paths strictly under `root`, stopping recursion at sequence nodes and keeping
/// empty containers as leaves.
fn collect_leaves(symbols: &Symbols, root: &Node) -> Vec<LeafPath> {
    let mut leaves = Vec::new();
    let mut prefix: Vec<Segment> = Vec::new();
    let mut stack: Vec<(usize, &Node)> = root
        .children(symbols)
        .rev()
        .map(|child| (0, child))
        .collect();

    while let Some((depth, node)) = stack.pop() {
        prefix.truncate(depth);
        prefix.push(Segment::Key(node.segment().to_string()));
        if node.is_sequence() || !node.has_children() {
            if let Some(sym) = node.symbol() {
                leaves.push(LeafPath {
                    path: SymbolPath::from_parsed_segments(prefix.clone()),
                    start_byte: sym.start_byte(),
                });
            }
        } else {
            let next_depth = prefix.len();
            stack.extend(
                node.children(symbols)
                    .rev()
                    .map(|child| (next_depth, child)),
            );
        }
    }

    if !leaves.is_sorted_by_key(|leaf| leaf.start_byte) {
        leaves.sort_by_key(|leaf| leaf.start_byte);
    }
    leaves
}

#[cfg(test)]
mod tests {
    use super::super::tree::test_utils::{Spec, symbols_from_specs};
    use super::super::tree::{ScalarValue, Symbol};
    use super::*;
    use std::collections::HashMap;
    use std::ops::Range;

    fn path(path_text: &str) -> SymbolPath {
        SymbolPath::parse(path_text).expect("the path is valid")
    }

    fn symbols_from(specs: impl IntoIterator<Item = Spec>) -> Symbols {
        symbols_from_specs(specs, [], HashMap::new(), false)
    }

    fn container(path: SymbolPath, start: usize) -> Spec {
        Spec {
            path,
            symbol: Symbol::new(start..start + 1, None),
            is_sequence: false,
        }
    }

    fn element(path_text: &str, range: Range<usize>) -> Spec {
        Spec {
            path: path(path_text),
            symbol: Symbol::new(range, None),
            is_sequence: false,
        }
    }

    fn sequence(path_text: &str, start: usize) -> Spec {
        sequence_range(path_text, start..start + 1)
    }

    fn sequence_range(path_text: &str, range: Range<usize>) -> Spec {
        Spec {
            path: path(path_text),
            symbol: Symbol::new(range, None),
            is_sequence: true,
        }
    }

    fn scalar(path_text: &str, start: usize, value: &str) -> Spec {
        let range = start..start + 1;
        Spec {
            path: path(path_text),
            symbol: Symbol::new(
                range.clone(),
                Some(ScalarValue {
                    text: value.to_string(),
                    byte_range: range,
                }),
            ),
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
        let escaped_key = SymbolPath::from_segments(vec!["a/b~c".to_string()]);
        let escaped_range = 40..41;
        let symbols = symbols_from([
            container(path("/auth"), 0),
            container(path("/auth/signIn"), 5),
            scalar("/auth/signIn/title", 10, "Sign in"),
            scalar("/auth/signIn/desc", 20, "Enter details"),
            container(path("/auth/signUp"), 30),
            Spec {
                path: escaped_key,
                symbol: Symbol::new(
                    escaped_range.clone(),
                    Some(ScalarValue {
                        text: "v".to_string(),
                        byte_range: escaped_range,
                    }),
                ),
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
        let symbols = symbols_from([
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
        let symbols = Symbols::default();
        assert_eq!(symbols.leaf_paths(SymbolRoot::File), Ok(Vec::new()));
    }

    #[test]
    fn root_sequence_leaf_paths_returns_root_is_sequence() {
        let empty_list = symbols_from_specs([], [], HashMap::new(), true);
        assert_eq!(
            empty_list.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
        assert_eq!(
            LeafPathsError::RootIsSequence.reason("[]"),
            "file root is a list and has no nested paths"
        );

        let non_empty_list = symbols_from_specs([scalar("/0", 1, "a")], [], HashMap::new(), true);
        assert_eq!(
            non_empty_list.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
    }

    #[test]
    fn symbol_subtree_leaf_paths_returns_relative_paths() {
        let symbols = symbols_from([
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
        let symbols = symbols_from([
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
        let symbols = symbols_from([container(path("/empty"), 0)]);

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/empty"))),
            Ok(Vec::new())
        );
    }

    #[test]
    fn container_with_value_and_children_leaf_paths_descends_into_children() {
        let symbols = symbols_from([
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
        let symbols = symbols_from([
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
        let symbols = symbols_from([scalar("/title", 0, "Sign in")]);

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
        let symbols = symbols_from([scalar("/title", 0, "Sign in")]);

        match symbols.leaf_paths(SymbolRoot::Symbol(&path("/nope"))) {
            Err(err @ LeafPathsError::Resolve(_)) => {
                assert!(err.reason("").contains("symbol not found"), "{err:?}");
            }
            other => panic!("expected unresolved root error, got {other:?}"),
        }
    }

    #[test]
    fn repeated_sibling_paths_leaf_paths_keeps_repeats_in_document_order() {
        let symbols = symbols_from([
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
        let symbols = symbols_from([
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
        let symbols = symbols_from_specs(
            [
                container(path("/a"), 0),
                scalar("/a/ok", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            [(container(path("/a/bad"), 6), "syntax error in a/bad")],
            HashMap::new(),
            false,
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
        let symbols = symbols_from_specs(
            [
                container(path("/a"), 0),
                scalar("/a/ok", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            [(container(path("/a/bad"), 6), "syntax error in a/bad")],
            HashMap::new(),
            false,
        );

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn unreadable_symbol_in_another_item_at_the_same_path_leaf_paths_succeeds() {
        let symbols = symbols_from_specs(
            [
                element("/items/item", 0..10),
                scalar("/items/item/name", 1, "red"),
                element("/items/item", 10..20),
                scalar("/items/item/name", 11, "blue"),
                scalar("/items/item/ok", 12, "1"),
            ],
            [(scalar("/items/item/bad", 2, "1"), "syntax error in bad")],
            HashMap::new(),
            false,
        );

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/items/~[name=blue]")))
                    .unwrap()
            ),
            vec!["/name", "/ok"]
        );
    }

    #[test]
    fn list_target_with_an_unreadable_item_leaf_paths_returns_target_is_sequence() {
        let symbols = symbols_from_specs(
            [sequence("/items", 0), scalar("/items/0", 1, "a")],
            [(scalar("/items/1", 2, "b"), "syntax error in b")],
            HashMap::new(),
            false,
        );

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/items"))),
            Err(LeafPathsError::TargetIsSequence)
        );
    }

    #[test]
    fn skipped_syntax_error_in_compared_tree_leaf_paths_returns_unreadable() {
        let symbols = symbols_from_specs(
            [
                container(path("/a"), 0),
                scalar("/a/child", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            [],
            HashMap::from([("child".to_string(), "syntax error near child".to_string())]),
            false,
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
        let symbols = symbols_from_specs(
            [
                container(path("/a"), 0),
                scalar("/a/child", 5, "1"),
                container(path("/b"), 20),
                scalar("/b/ok", 25, "2"),
            ],
            [],
            HashMap::from([("child".to_string(), "syntax error near child".to_string())]),
            false,
        );

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn mixed_mapping_and_repeated_sequences_at_same_path_leaf_paths_keeps_mapping_children() {
        let symbols = symbols_from([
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
    fn out_of_order_repeated_siblings_leaf_paths_orders_leaves_by_byte_offset() {
        let symbols = symbols_from([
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

        let leaves = symbols_from(syms).leaf_paths(SymbolRoot::File).unwrap();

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

        let leaves = symbols_from(syms).leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0].path.segments().len(), depth);
        assert_eq!(leaves[0].start_byte, depth - 1);
    }

    #[test]
    fn missing_intermediate_container_leaf_paths_still_descends_to_leaf() {
        let symbols = symbols_from([container(path("/a"), 0), scalar("/a/b/c", 5, "v")]);

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/a/b/c"]
        );
    }

    #[test]
    fn non_enclosing_repeated_parent_leaf_paths_keeps_empty_siblings_and_extension_leaf() {
        let symbols = symbols_from([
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

        let leaves = symbols_from(syms).leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 2);
        assert_eq!(leaves[0].path.to_string(), "/items");
        assert_eq!(leaves[1].path.segments().len(), depth);
    }
}
