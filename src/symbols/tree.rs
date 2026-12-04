//! Arena-backed ordered multi-tree of a file's addressable symbols.

use super::path::{Segment, SymbolPath};
use crate::position::{LineIndex, Position};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;

/// An addressable element of a source file, such as a JSON key, an array item or a Markdown
/// section.
///
/// Contains the byte ranges where the symbol is written, and its value if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Symbol {
    /// The byte ranges of the source where the symbol is written, in document order and not
    /// overlapping. Never empty. A symbol written in several places has one range for each.
    pub(crate) def_byte_ranges: Vec<Range<usize>>,
    /// The value: a scalar, or the body of a Markdown section. `None` for a container, such as a
    /// JSON object.
    pub(crate) value: Option<ScalarValue>,
}

impl Symbol {
    /// A symbol written in one contiguous `def_byte_range`, with `value` if it has one.
    pub(crate) fn new(def_byte_range: Range<usize>, value: Option<ScalarValue>) -> Self {
        Self {
            def_byte_ranges: vec![def_byte_range],
            value,
        }
    }

    /// A symbol written across `def_byte_ranges` in document order, with `value` if it has one.
    pub(crate) fn with_ranges(
        def_byte_ranges: Vec<Range<usize>>,
        value: Option<ScalarValue>,
    ) -> Self {
        Self {
            def_byte_ranges,
            value,
        }
    }

    /// The first byte offset where this symbol starts in its file.
    ///
    /// # Panics
    /// Panics if `def_byte_ranges` is empty.
    pub(super) fn start_byte(&self) -> usize {
        self.def_byte_ranges
            .first()
            .expect("a symbol is written somewhere")
            .start
    }

    /// The 1-based line and character range of each of the symbol's byte ranges in `source`,
    /// which must be the text the symbol was derived from.
    ///
    /// Takes time proportional to the length of `source`, so it suits the symbol a reference
    /// resolves to rather than every symbol a file derives.
    ///
    /// # Panics
    /// Panics if a byte range does not fit `source`.
    pub(crate) fn position_ranges(&self, source: &str) -> Vec<Range<Position>> {
        let lines = LineIndex::new(source);
        self.def_byte_ranges
            .iter()
            .map(|range| lines.range(range))
            .collect()
    }

    /// The symbol's value, or else the text of its definition in `source`, as an object has. A
    /// symbol written in several places gives the text of each, one after another, in document
    /// order. `source` must be the text the symbol was derived from.
    ///
    /// # Panics
    /// Panics if a byte range does not fit `source`.
    pub(crate) fn value_or_definition<'s>(&'s self, source: &'s str) -> Cow<'s, str> {
        match (&self.value, self.def_byte_ranges.as_slice()) {
            (Some(value), _) => Cow::Borrowed(&value.text),
            #[expect(
                clippy::string_slice,
                reason = "parsers give symbol ranges of whole characters"
            )]
            (None, [range]) => Cow::Borrowed(&source[range.clone()]),
            #[expect(
                clippy::string_slice,
                reason = "parsers give symbol ranges of whole characters"
            )]
            (None, ranges) => {
                Cow::Owned(ranges.iter().map(|range| &source[range.clone()]).collect())
            }
        }
    }
}

/// The value of a [`Symbol`]: a scalar, or the body of a Markdown section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScalarValue {
    /// The text of the value. A string has no quotes and its escapes are decoded. Anything else
    /// is kept as written.
    pub(crate) text: String,
    /// The byte range of the source where the value is written, quotes included.
    pub(crate) byte_range: Range<usize>,
}

/// A symbol path whose definition or value blockwatch can't read reliably.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreadable<'a> {
    pub(super) reason: &'a str,
}

impl fmt::Display for Unreadable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason)
    }
}

/// Handle to a [`Node`] in a [`SymbolsBuilder`] or [`Symbols`] arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NodeId(u32);

impl NodeId {
    /// The file root node, always stored at index `0`.
    pub(crate) const ROOT: Self = Self(0);

    fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).expect("symbol count fits in u32"))
    }

    fn index(self) -> usize {
        self.0 as usize
    }
}

/// One node of a [`Symbols`] tree: the file root, an addressable symbol, or a phantom path prefix
/// (such as a C# namespace, an HCL block label, or an unattached Swift `extension`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Node {
    /// Decoded key segment of this node (empty at [`NodeId::ROOT`]).
    segment: String,
    /// The node that holds this one, or `None` for [`NodeId::ROOT`].
    parent: Option<NodeId>,
    /// Addressable symbol at this node, or `None` for the file root and phantom path prefixes.
    symbol: Option<Symbol>,
    /// Whether this node is a list/array container whose children are positional items.
    is_sequence: bool,
    /// Direct child nodes in document order.
    children: Vec<NodeId>,
}

impl Node {
    /// This node's decoded key segment (empty at the file root).
    pub(super) fn segment(&self) -> &str {
        &self.segment
    }

    /// The addressable [`Symbol`] at this node, if it defines one.
    pub(super) fn symbol(&self) -> Option<&Symbol> {
        self.symbol.as_ref()
    }

    /// Whether this node is a list/array container.
    pub(super) fn is_sequence(&self) -> bool {
        self.is_sequence
    }

    /// Whether this node has any child nodes.
    pub(super) fn has_children(&self) -> bool {
        !self.children.is_empty()
    }

    /// Direct child nodes in document order.
    pub(super) fn children<'a>(
        &'a self,
        symbols: &'a Symbols,
    ) -> impl DoubleEndedIterator<Item = &'a Self> + ExactSizeIterator {
        self.children.iter().map(|&id| symbols.node(id))
    }

    /// Direct child nodes whose segment equals `name`, in document order.
    pub(super) fn named<'a>(
        &'a self,
        symbols: &'a Symbols,
        name: &str,
    ) -> impl Iterator<Item = &'a Self> {
        self.children(symbols)
            .filter(move |child| child.segment == name)
    }
}

/// The symbols of one file as an ordered multi-tree, together with the names a reference must not
/// resolve in it.
#[derive(Debug)]
pub(crate) struct Symbols {
    nodes: Vec<Node>,
    /// Paths whose definition or value blockwatch can't read reliably, each with the reason to
    /// report, such as a syntax error in the definition.
    pub(crate) unreadable: HashMap<SymbolPath, String>,
    /// Words in the text that the parser had to skip, each with the reason to report. Every path
    /// with one of them as a key segment is unreadable.
    pub(crate) skipped: HashMap<String, String>,
}

impl Default for Symbols {
    fn default() -> Self {
        SymbolsBuilder::new().build()
    }
}

impl Symbols {
    /// The file root node.
    pub(super) fn root(&self) -> &Node {
        self.nodes
            .first()
            .expect("a symbol tree always has a root node")
    }

    /// The node at `id`.
    pub(super) fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    /// Every addressable symbol in the file with its rooted [`SymbolPath`], in document order.
    pub(crate) fn entries(&self) -> Vec<(SymbolPath, &Symbol)> {
        self.entries_at_or_under(self.root(), &[])
    }

    /// Every addressable symbol at or under `start`, prefixed with `prefix`, in document order.
    pub(super) fn entries_at_or_under<'a>(
        &'a self,
        start: &'a Node,
        prefix: &[Segment],
    ) -> Vec<(SymbolPath, &'a Symbol)> {
        let mut out = Vec::new();
        let mut segments = prefix.to_vec();
        if !segments.is_empty()
            && let Some(sym) = start.symbol()
        {
            out.push((SymbolPath::from_parsed_segments(segments.clone()), sym));
        }
        let base_depth = segments.len();
        let mut stack: Vec<(usize, &'a Node)> = start
            .children(self)
            .rev()
            .map(|child| (base_depth, child))
            .collect();
        while let Some((depth, node)) = stack.pop() {
            segments.truncate(depth);
            segments.push(Segment::Key(node.segment().to_string()));
            if let Some(sym) = node.symbol() {
                out.push((SymbolPath::from_parsed_segments(segments.clone()), sym));
            }
            let child_depth = segments.len();
            stack.extend(node.children(self).rev().map(|child| (child_depth, child)));
        }
        if !out.is_sorted_by_key(|(_, sym)| sym.start_byte()) {
            out.sort_by_key(|(_, sym)| sym.start_byte());
        }
        out
    }

    /// Why `path` itself cannot be read reliably, if it is unreadable or one of its key segments
    /// is a word the parser skipped.
    pub(super) fn unreadable_reason(&self, path: &SymbolPath) -> Option<Unreadable<'_>> {
        if self.unreadable.is_empty() && self.skipped.is_empty() {
            return None;
        }
        // A problem in the path's own definition is closer than a skipped word, so it is reported
        // first.
        self.unreadable
            .get(path)
            .or_else(|| {
                path.segments().iter().find_map(|segment| match segment {
                    Segment::Key(name) => self.skipped.get(name),
                    // A filter stands for a list item or a map entry, not for a name the file
                    // defines.
                    Segment::Filter(_) => None,
                })
            })
            .map(|reason| Unreadable { reason })
    }
}

/// Builds a file's [`Symbols`] tree incrementally without cloning ancestor paths onto each node.
pub(crate) struct SymbolsBuilder {
    nodes: Vec<Node>,
    unreadable: HashMap<SymbolPath, String>,
    skipped: HashMap<String, String>,
}

impl Default for SymbolsBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl SymbolsBuilder {
    /// Starts an empty symbol tree whose root is a key/member container (not a list).
    pub(crate) fn new() -> Self {
        Self::with_root(false)
    }

    /// Starts an empty symbol tree whose root value is a list or array, such as a top-level JSON
    /// array or single-document YAML sequence.
    pub(crate) fn with_sequence_root() -> Self {
        Self::with_root(true)
    }

    fn with_root(is_sequence: bool) -> Self {
        Self {
            nodes: vec![Node {
                segment: String::new(),
                parent: None,
                symbol: None,
                is_sequence,
                children: Vec::new(),
            }],
            unreadable: HashMap::new(),
            skipped: HashMap::new(),
        }
    }

    /// Adds a non-sequence `symbol` at `segment` under `parent`, returning its [`NodeId`].
    pub(crate) fn add_symbol(
        &mut self,
        parent: NodeId,
        segment: impl Into<String>,
        symbol: Symbol,
    ) -> NodeId {
        self.push_node(parent, segment.into(), Some(symbol), false)
    }

    /// Adds a list/array symbol written at `def_byte_range` under `parent`, returning its
    /// [`NodeId`].
    pub(crate) fn add_sequence(
        &mut self,
        parent: NodeId,
        segment: impl Into<String>,
        def_byte_range: Range<usize>,
    ) -> NodeId {
        self.push_node(
            parent,
            segment.into(),
            Some(Symbol::new(def_byte_range, None)),
            true,
        )
    }

    /// Adds a list/array symbol under `parent` whose byte ranges will be filled in with
    /// [`Self::set_ranges`] once its entries have been walked.
    pub(crate) fn add_empty_sequence(
        &mut self,
        parent: NodeId,
        segment: impl Into<String>,
    ) -> NodeId {
        self.push_node(
            parent,
            segment.into(),
            Some(Symbol::with_ranges(Vec::new(), None)),
            true,
        )
    }

    /// Adds a phantom container scope (`symbol: None`) under `parent`, returning its [`NodeId`].
    pub(crate) fn add_scope(&mut self, parent: NodeId, segment: impl Into<String>) -> NodeId {
        self.push_node(parent, segment.into(), None, false)
    }

    /// Sets the [`Symbol`] of `id` once its closing span and value are known (as in Markdown
    /// sections).
    pub(crate) fn set_symbol(&mut self, id: NodeId, symbol: Symbol) {
        self.nodes[id.index()].symbol = Some(symbol);
    }

    /// Replaces `def_byte_ranges` on `id`'s symbol once its full body has been walked.
    ///
    /// # Panics
    /// Panics if `id` has no symbol.
    pub(crate) fn set_ranges(&mut self, id: NodeId, def_byte_ranges: Vec<Range<usize>>) {
        self.nodes[id.index()]
            .symbol
            .as_mut()
            .expect("set_ranges requires a symbol node")
            .def_byte_ranges = def_byte_ranges;
    }

    /// Marks `segment` under `parent` as unreadable with `reason` (keeping the first reason if
    /// already marked).
    pub(crate) fn add_unreadable(
        &mut self,
        parent: NodeId,
        segment: impl Into<String>,
        reason: String,
    ) {
        let path = self.path_of_child(parent, segment.into());
        self.unreadable.entry(path).or_insert(reason);
    }

    /// Sets the map of words from skipped syntax errors.
    pub(crate) fn set_skipped(&mut self, skipped: HashMap<String, String>) {
        self.skipped = skipped;
    }

    fn push_node(
        &mut self,
        parent: NodeId,
        segment: String,
        symbol: Option<Symbol>,
        is_sequence: bool,
    ) -> NodeId {
        let id = NodeId::from_index(self.nodes.len());
        self.nodes.push(Node {
            segment,
            parent: Some(parent),
            symbol,
            is_sequence,
            children: Vec::new(),
        });
        self.nodes[parent.index()].children.push(id);
        id
    }

    /// Reconstructs the [`SymbolPath`] of `segment` under `parent` by walking `parent` links.
    fn path_of_child(&self, mut current: NodeId, segment: String) -> SymbolPath {
        let mut segments = vec![segment];
        while let Some(parent) = self.nodes[current.index()].parent {
            segments.push(self.nodes[current.index()].segment.clone());
            current = parent;
        }
        segments.reverse();
        SymbolPath::from_segments(segments)
    }

    /// Finalizes phantom scopes, child document ordering, and per-node name indexes into
    /// [`Symbols`].
    pub(crate) fn build(mut self) -> Symbols {
        self.prune_empty_phantoms();
        self.merge_phantom_scopes();

        let order = reachable_post_order(&self.nodes);
        let mut first_byte = vec![usize::MAX; self.nodes.len()];
        for id in order {
            let idx = id.index();
            first_byte[idx] = match &self.nodes[idx].symbol {
                Some(sym) => sym.start_byte(),
                None => self.nodes[idx]
                    .children
                    .iter()
                    .map(|&child| first_byte[child.index()])
                    .min()
                    .unwrap_or(usize::MAX),
            };
            if !self.nodes[idx]
                .children
                .is_sorted_by_key(|&child| first_byte[child.index()])
            {
                self.nodes[idx]
                    .children
                    .sort_by_key(|&child| first_byte[child.index()]);
            }
        }

        Symbols {
            nodes: self.nodes,
            unreadable: self.unreadable,
            skipped: self.skipped,
        }
    }

    /// Removes phantom nodes (`symbol: None`) whose subtrees hold no defined symbols.
    fn prune_empty_phantoms(&mut self) {
        for id in reachable_post_order(&self.nodes) {
            let mut children = std::mem::take(&mut self.nodes[id.index()].children);
            children.retain(|&child| {
                let node = &self.nodes[child.index()];
                node.symbol.is_some() || !node.children.is_empty()
            });
            self.nodes[id.index()].children = children;
        }
    }

    /// Merges phantom scopes (`symbol: None`) with matching siblings top-down:
    /// - into the single defined sibling when exactly one defined sibling shares the segment;
    /// - into a single shared phantom sibling otherwise (for namespaces, HCL prefixes, or Swift
    ///   extensions over multiply-defined `#if`/`#else` types).
    fn merge_phantom_scopes(&mut self) {
        let mut stack = vec![NodeId::ROOT];
        while let Some(id) = stack.pop() {
            let has_phantom = self.nodes[id.index()]
                .children
                .iter()
                .any(|&child| self.nodes[child.index()].symbol.is_none());
            if has_phantom {
                self.merge_children_of(id);
            }
            for &child in self.nodes[id.index()].children.iter().rev() {
                stack.push(child);
            }
        }
    }

    fn merge_children_of(&mut self, parent: NodeId) {
        let mut groups: BTreeMap<String, (Vec<NodeId>, Vec<NodeId>)> = BTreeMap::new();
        for &child in &self.nodes[parent.index()].children {
            let node = &self.nodes[child.index()];
            let entry = groups.entry(node.segment.clone()).or_default();
            if node.symbol.is_some() {
                entry.0.push(child);
            } else {
                entry.1.push(child);
            }
        }

        let mut dropped = BTreeSet::new();
        for (_, (defined, phantoms)) in groups {
            let Some(&first_phantom) = phantoms.first() else {
                continue;
            };
            let (target, sources) = if let [only_defined] = defined.as_slice() {
                (*only_defined, &phantoms[..])
            } else {
                (first_phantom, &phantoms[1..])
            };
            for &src in sources {
                let moved = std::mem::take(&mut self.nodes[src.index()].children);
                self.nodes[target.index()].children.extend(moved);
                dropped.insert(src);
            }
        }

        if !dropped.is_empty() {
            self.nodes[parent.index()]
                .children
                .retain(|child| !dropped.contains(child));
        }
    }
}

/// Reachable [`NodeId`]s from [`NodeId::ROOT`] in iterative post-order (children before parents).
fn reachable_post_order(nodes: &[Node]) -> Vec<NodeId> {
    let mut order = Vec::with_capacity(nodes.len());
    let mut stack = vec![(NodeId::ROOT, false)];
    while let Some((id, visited)) = stack.pop() {
        if visited {
            order.push(id);
            continue;
        }
        stack.push((id, true));
        for &child in nodes[id.index()].children.iter().rev() {
            stack.push((child, false));
        }
    }
    order
}

#[cfg(test)]
pub(super) mod test_utils {
    use super::*;

    /// One symbol specification for concise unit-test fixtures inside `src/symbols/`.
    #[derive(Clone)]
    pub(in crate::symbols) struct Spec {
        pub(in crate::symbols) path: SymbolPath,
        pub(in crate::symbols) symbol: Symbol,
        pub(in crate::symbols) is_sequence: bool,
    }

    /// Builds [`Symbols`] from flat test [`Spec`]s via [`SymbolsBuilder`], matching enclosing byte
    /// spans when sibling containers share a path.
    pub(in crate::symbols) fn symbols_from_specs(
        specs: impl IntoIterator<Item = Spec>,
        unreadable: HashMap<SymbolPath, String>,
        skipped: HashMap<String, String>,
        sequence_root: bool,
    ) -> Symbols {
        let mut sorted: Vec<Spec> = specs.into_iter().collect();
        sorted.sort_by_key(|spec| spec.path.segments().len());

        let mut builder = if sequence_root {
            SymbolsBuilder::with_sequence_root()
        } else {
            SymbolsBuilder::new()
        };

        for spec in sorted {
            let segments = spec.path.segments();
            let (leaf, ancestors) = segments
                .split_last()
                .expect("a symbol path has at least one segment");
            let start = spec.symbol.start_byte();
            let mut parent = NodeId::ROOT;
            for seg in ancestors {
                let name = match seg {
                    Segment::Key(name) => name.as_str(),
                    Segment::Filter(_) => panic!("test symbol path cannot contain a filter"),
                };
                parent = select_or_create_ancestor(&mut builder, parent, name, start);
            }
            let leaf_name = match leaf {
                Segment::Key(name) => name.clone(),
                Segment::Filter(_) => panic!("test symbol path cannot contain a filter"),
            };
            if spec.is_sequence {
                let id = builder.add_empty_sequence(parent, leaf_name);
                builder.set_ranges(id, spec.symbol.def_byte_ranges);
            } else {
                builder.add_symbol(parent, leaf_name, spec.symbol);
            }
        }

        builder.unreadable = unreadable;
        builder.set_skipped(skipped);
        builder.build()
    }

    fn select_or_create_ancestor(
        builder: &mut SymbolsBuilder,
        parent: NodeId,
        name: &str,
        start: usize,
    ) -> NodeId {
        let matching: Vec<NodeId> = builder.nodes[parent.index()]
            .children
            .iter()
            .copied()
            .filter(|&cid| builder.nodes[cid.index()].segment == name)
            .collect();
        let defined: Vec<NodeId> = matching
            .iter()
            .copied()
            .filter(|&cid| builder.nodes[cid.index()].symbol.is_some())
            .collect();
        match defined.as_slice() {
            [] => matching
                .first()
                .copied()
                .unwrap_or_else(|| builder.add_scope(parent, name)),
            [only] => *only,
            many => many
                .iter()
                .copied()
                .find(|&cid| {
                    builder.nodes[cid.index()]
                        .symbol
                        .as_ref()
                        .expect("filtered to defined")
                        .def_byte_ranges
                        .iter()
                        .any(|range| range.contains(&start))
                })
                .or_else(|| {
                    matching
                        .iter()
                        .copied()
                        .find(|&cid| builder.nodes[cid.index()].symbol.is_none())
                })
                .unwrap_or_else(|| builder.add_scope(parent, name)),
        }
    }
}

#[cfg(test)]
mod symbol_tests {
    use super::*;

    /// A source whose first and third lines hold a symbol written in two places, and the symbol.
    fn symbol_written_twice() -> (&'static str, Symbol) {
        let source = "first\nunrelated\nsecond\n";
        let symbol = Symbol::with_ranges(vec![0..6, 16..23], None);
        (source, symbol)
    }

    #[test]
    fn symbol_with_several_ranges_value_or_definition_joins_their_text_in_order() {
        let (source, symbol) = symbol_written_twice();

        assert_eq!(symbol.value_or_definition(source), "first\nsecond\n");
    }

    #[test]
    fn symbol_with_several_ranges_position_ranges_returns_one_per_range() {
        let (source, symbol) = symbol_written_twice();

        assert_eq!(
            symbol.position_ranges(source),
            vec![
                Position::new(1, 1)..Position::new(2, 1),
                Position::new(3, 1)..Position::new(4, 1),
            ]
        );
    }

    #[test]
    fn phantom_extension_before_single_type_definition_merges_in_document_order() {
        let mut builder = SymbolsBuilder::new();
        let ext = builder.add_scope(NodeId::ROOT, "Config");
        builder.add_symbol(ext, "early", Symbol::new(0..5, None));
        let def = builder.add_symbol(NodeId::ROOT, "Config", Symbol::new(10..30, None));
        builder.add_symbol(def, "inside", Symbol::new(15..25, None));
        builder.add_scope(NodeId::ROOT, "EmptyExtension");

        let symbols = builder.build();
        let paths: Vec<String> = symbols
            .entries()
            .into_iter()
            .map(|(path, _)| path.to_string())
            .collect();

        assert_eq!(paths, ["/Config/early", "/Config", "/Config/inside"]);
        assert!(
            symbols
                .root()
                .named(&symbols, "EmptyExtension")
                .next()
                .is_none(),
            "empty phantom scope should be pruned"
        );
    }
}
