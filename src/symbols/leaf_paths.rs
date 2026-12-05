//! Extracts relative leaf symbol paths from a [`Symbols`] tree.

use super::path::{Segment, SymbolPath};
use super::resolve::ResolveError;
use super::tree::{Node, Symbols, Unreadable};
use crate::position::LineIndex;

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
    /// `lines` indexes the text of the file the symbols come from. When resolution was ambiguous,
    /// it places each candidate or matched key at its line and column.
    pub(crate) fn reason(&self, lines: &LineIndex) -> String {
        match self {
            Self::RootIsSequence => "file root is a list and has no nested paths".to_string(),
            Self::TargetIsSequence => "symbol is a list and has no nested paths".to_string(),
            Self::TargetIsScalar => "symbol is a scalar and has no nested paths".to_string(),
            Self::Resolve(error) => error.reason(lines),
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
    use super::super::tree::test_utils::{element, key, value};
    use super::super::tree::{NodeId, SymbolsBuilder};
    use super::*;
    use std::collections::HashMap;

    fn path(path_text: &str) -> SymbolPath {
        SymbolPath::parse(path_text).expect("the path is valid")
    }

    fn leaf_strings(leaves: Vec<LeafPath>) -> Vec<String> {
        leaves
            .into_iter()
            .map(|leaf| leaf.path.to_string())
            .collect()
    }

    #[test]
    fn whole_file_nested_mapping_leaf_paths_returns_only_leaves_in_document_order() {
        let mut tree = SymbolsBuilder::new();
        let auth = tree.add_symbol(NodeId::ROOT, "auth", key(0));
        let sign_in = tree.add_symbol(auth, "signIn", key(5));
        tree.add_symbol(sign_in, "title", value(10, "Sign in"));
        tree.add_symbol(sign_in, "desc", value(20, "Enter details"));
        tree.add_symbol(auth, "signUp", key(30));
        tree.add_symbol(NodeId::ROOT, "a/b~c", value(40, "v"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let allowed_ips = tree.add_sequence(NodeId::ROOT, "allowed_ips", 0..1);
        tree.add_symbol(allowed_ips, "0", value(1, "10.0.0.1"));
        tree.add_symbol(allowed_ips, "1", value(2, "10.0.0.2"));
        let services = tree.add_sequence(NodeId::ROOT, "services", 10..11);
        let service = tree.add_symbol(services, "0", key(11));
        tree.add_symbol(service, "name", value(12, "web"));
        tree.add_symbol(NodeId::ROOT, "port", value(20, "8080"));
        let symbols = tree.build();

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
        let empty_list = SymbolsBuilder::with_sequence_root().build();
        assert_eq!(
            empty_list.leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
        assert_eq!(
            LeafPathsError::RootIsSequence.reason(&LineIndex::new("[]")),
            "file root is a list and has no nested paths"
        );

        let mut non_empty_list = SymbolsBuilder::with_sequence_root();
        non_empty_list.add_symbol(NodeId::ROOT, "0", value(1, "a"));
        assert_eq!(
            non_empty_list.build().leaf_paths(SymbolRoot::File),
            Err(LeafPathsError::RootIsSequence)
        );
    }

    #[test]
    fn symbol_subtree_leaf_paths_returns_relative_paths() {
        let mut tree = SymbolsBuilder::new();
        let data = tree.add_symbol(NodeId::ROOT, "data", key(0));
        let db = tree.add_symbol(data, "db", key(1));
        tree.add_symbol(db, "host", value(2, "localhost"));
        let tags = tree.add_sequence(data, "tags", 3..4);
        tree.add_symbol(tags, "0", value(4, "prod"));
        let other = tree.add_scope(NodeId::ROOT, "other");
        tree.add_symbol(other, "k", value(10, "v"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let services = tree.add_sequence(NodeId::ROOT, "services", 0..1);
        let service = tree.add_symbol(services, "0", key(1));
        tree.add_symbol(service, "name", value(2, "web"));
        tree.add_symbol(service, "port", value(3, "80"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "empty", key(0));
        let symbols = tree.build();

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/empty"))),
            Ok(Vec::new())
        );
    }

    #[test]
    fn container_with_value_and_children_leaf_paths_descends_into_children() {
        let mut tree = SymbolsBuilder::new();
        let messages = tree.add_symbol(NodeId::ROOT, "messages", value(0, "{ title: 'Hi' }"));
        tree.add_symbol(messages, "title", value(5, "Hi"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let allowed_ips = tree.add_sequence(NodeId::ROOT, "allowed_ips", 0..1);
        tree.add_symbol(allowed_ips, "0", value(1, "10.0.0.1"));
        tree.add_sequence(NodeId::ROOT, "empty_list", 5..6);
        let symbols = tree.build();

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/allowed_ips"))),
            Err(LeafPathsError::TargetIsSequence)
        );
        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/empty_list"))),
            Err(LeafPathsError::TargetIsSequence)
        );
        assert_eq!(
            LeafPathsError::TargetIsSequence.reason(&LineIndex::new("")),
            "symbol is a list and has no nested paths"
        );
    }

    /// A tree with only the scalar `/title`.
    fn title_only() -> Symbols {
        let mut tree = SymbolsBuilder::new();
        tree.add_symbol(NodeId::ROOT, "title", value(0, "Sign in"));
        tree.build()
    }

    #[test]
    fn scalar_target_leaf_paths_returns_target_is_scalar() {
        let symbols = title_only();

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/title"))),
            Err(LeafPathsError::TargetIsScalar)
        );
        assert_eq!(
            LeafPathsError::TargetIsScalar.reason(&LineIndex::new("")),
            "symbol is a scalar and has no nested paths"
        );
    }

    #[test]
    fn missing_target_leaf_paths_returns_resolve_error() {
        let symbols = title_only();

        match symbols.leaf_paths(SymbolRoot::Symbol(&path("/nope"))) {
            Err(err @ LeafPathsError::Resolve(_)) => {
                assert!(
                    err.reason(&LineIndex::new("")).contains("symbol not found"),
                    "{err:?}"
                );
            }
            other => panic!("expected unresolved root error, got {other:?}"),
        }
    }

    #[test]
    fn repeated_sibling_paths_leaf_paths_keeps_repeats_in_document_order() {
        let mut tree = SymbolsBuilder::new();
        let http = tree.add_symbol(NodeId::ROOT, "ingress", element(0..30));
        tree.add_symbol(http, "name", value(10, "http"));
        tree.add_symbol(http, "port", value(21, "80"));
        let https = tree.add_symbol(NodeId::ROOT, "ingress", element(31..70));
        tree.add_symbol(https, "name", value(40, "https"));
        tree.add_symbol(https, "port", value(51, "443"));
        tree.add_symbol(https, "tls", value(60, "true"));
        tree.add_symbol(NodeId::ROOT, "ingress", element(71..80));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let http = tree.add_symbol(NodeId::ROOT, "ingress", element(0..30));
        tree.add_symbol(http, "name", value(10, "http"));
        tree.add_symbol(http, "port", value(21, "80"));
        let https = tree.add_symbol(NodeId::ROOT, "ingress", element(31..70));
        tree.add_symbol(https, "name", value(40, "https"));
        tree.add_symbol(https, "port", value(51, "443"));
        let symbols = tree.build();

        assert_eq!(
            leaf_strings(
                symbols
                    .leaf_paths(SymbolRoot::Symbol(&path("/~[name=http]")))
                    .unwrap()
            ),
            vec!["/name", "/port"]
        );
    }

    /// The keys `/a` and `/b`, each with a scalar `ok`, where `/a` also has an unreadable `bad`.
    fn unreadable_under_a() -> Symbols {
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_symbol(NodeId::ROOT, "a", key(0));
        tree.add_symbol(a, "ok", value(5, "1"));
        tree.add_unreadable(a, "bad", "syntax error in a/bad".to_string());
        let b = tree.add_symbol(NodeId::ROOT, "b", key(20));
        tree.add_symbol(b, "ok", value(25, "2"));
        tree.build()
    }

    #[test]
    fn unreadable_symbol_in_compared_tree_leaf_paths_returns_unreadable() {
        let symbols = unreadable_under_a();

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
        let symbols = unreadable_under_a();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn unreadable_symbol_in_another_item_at_the_same_path_leaf_paths_succeeds() {
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_scope(NodeId::ROOT, "items");
        let red = tree.add_symbol(items, "item", element(0..10));
        tree.add_symbol(red, "name", value(1, "red"));
        tree.add_unreadable(red, "bad", "syntax error in bad".to_string());
        let blue = tree.add_symbol(items, "item", element(10..20));
        tree.add_symbol(blue, "name", value(11, "blue"));
        tree.add_symbol(blue, "ok", value(12, "1"));
        let symbols = tree.build();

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
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_sequence(NodeId::ROOT, "items", 0..1);
        tree.add_symbol(items, "0", value(1, "a"));
        tree.add_unreadable(items, "1", "syntax error in b".to_string());
        let symbols = tree.build();

        assert_eq!(
            symbols.leaf_paths(SymbolRoot::Symbol(&path("/items"))),
            Err(LeafPathsError::TargetIsSequence)
        );
    }

    /// The keys `/a` and `/b`, where `/a` has the scalar `child` and the word `child` was skipped
    /// over a syntax error, and `/b` has the scalar `ok`.
    fn skipped_child_under_a() -> Symbols {
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_symbol(NodeId::ROOT, "a", key(0));
        tree.add_symbol(a, "child", value(5, "1"));
        let b = tree.add_symbol(NodeId::ROOT, "b", key(20));
        tree.add_symbol(b, "ok", value(25, "2"));
        tree.set_skipped(HashMap::from([(
            "child".to_string(),
            "syntax error near child".to_string(),
        )]));
        tree.build()
    }

    #[test]
    fn skipped_syntax_error_in_compared_tree_leaf_paths_returns_unreadable() {
        let symbols = skipped_child_under_a();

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
        let symbols = skipped_child_under_a();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::Symbol(&path("/b"))).unwrap()),
            vec!["/ok"]
        );
    }

    #[test]
    fn mixed_mapping_and_repeated_sequences_at_same_path_leaf_paths_keeps_mapping_children() {
        let mut tree = SymbolsBuilder::new();
        let mapping = tree.add_symbol(NodeId::ROOT, "foo", element(0..10));
        tree.add_symbol(mapping, "a", value(2, "1"));
        let first_list = tree.add_sequence(NodeId::ROOT, "foo", 10..20);
        tree.add_symbol(first_list, "0", value(12, "x"));
        let second_list = tree.add_sequence(NodeId::ROOT, "foo", 20..30);
        tree.add_symbol(second_list, "0", value(22, "y"));
        let symbols = tree.build();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/foo/a", "/foo", "/foo"]
        );
    }

    #[test]
    fn out_of_order_repeated_siblings_leaf_paths_orders_leaves_by_byte_offset() {
        let mut tree = SymbolsBuilder::new();
        let mapping = tree.add_symbol(NodeId::ROOT, "foo", element(20..30));
        tree.add_symbol(mapping, "a", value(22, "1"));
        let list = tree.add_sequence(NodeId::ROOT, "foo", 0..10);
        tree.add_symbol(list, "0", value(2, "x"));
        let symbols = tree.build();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/foo", "/foo/a"]
        );
    }

    #[test]
    fn many_repeated_sibling_containers_leaf_paths_extracts_all_leaves() {
        let count = 2_000;
        let mut tree = SymbolsBuilder::new();
        for i in 0..count {
            let base = i * 10;
            let item = tree.add_symbol(NodeId::ROOT, "item", element(base..base + 10));
            tree.add_symbol(item, "id", value(base + 2, "id"));
            tree.add_symbol(item, "name", value(base + 5, "name"));
        }
        let empty_base = count * 10;
        tree.add_symbol(NodeId::ROOT, "item", element(empty_base..empty_base + 5));

        let leaves = tree.build().leaf_paths(SymbolRoot::File).unwrap();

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
        let mut tree = SymbolsBuilder::new();
        let mut parent = NodeId::ROOT;
        for level in 0..depth {
            parent = tree.add_symbol(parent, "k", key(level));
        }

        let leaves = tree.build().leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 1);
        assert_eq!(leaves[0].path.segments().len(), depth);
        assert_eq!(leaves[0].start_byte, depth - 1);
    }

    #[test]
    fn missing_intermediate_container_leaf_paths_still_descends_to_leaf() {
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_symbol(NodeId::ROOT, "a", key(0));
        let b = tree.add_scope(a, "b");
        tree.add_symbol(b, "c", value(5, "v"));
        let symbols = tree.build();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/a/b/c"]
        );
    }

    #[test]
    fn non_enclosing_repeated_parent_leaf_paths_keeps_empty_siblings_and_extension_leaf() {
        let mut tree = SymbolsBuilder::new();
        let a = tree.add_symbol(NodeId::ROOT, "a", element(0..100));
        tree.add_symbol(a, "b", element(10..20));
        tree.add_symbol(a, "b", element(30..40));
        let extension = tree.add_scope(a, "b");
        tree.add_symbol(extension, "c", value(50, "v"));
        let symbols = tree.build();

        assert_eq!(
            leaf_strings(symbols.leaf_paths(SymbolRoot::File).unwrap()),
            vec!["/a/b", "/a/b", "/a/b/c"]
        );
    }

    #[test]
    fn deeply_nested_containers_with_top_level_sequence_leaf_paths_returns_both_leaves() {
        let depth = 1_000;
        let mut tree = SymbolsBuilder::new();
        let items = tree.add_sequence(NodeId::ROOT, "items", 0..1);
        tree.add_symbol(items, "0", value(1, "x"));
        let mut parent = NodeId::ROOT;
        for level in 0..depth {
            parent = tree.add_symbol(parent, "k", key(10 + level));
        }

        let leaves = tree.build().leaf_paths(SymbolRoot::File).unwrap();

        assert_eq!(leaves.len(), 2);
        assert_eq!(leaves[0].path.to_string(), "/items");
        assert_eq!(leaves[1].path.segments().len(), depth);
    }
}
