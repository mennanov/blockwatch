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

/// What a [`Node`] stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum NodeKind {
    /// A symbol the file defines.
    Symbol(Symbol),
    /// A definition that blockwatch can't read reliably, with the reason to report, such as a
    /// syntax error in it.
    Unreadable(String),
    /// A path prefix with no definition of its own, such as the file root, a C# namespace, an HCL
    /// block label, or an unattached Swift `extension`.
    Scope,
}

/// One node of a [`Symbols`] tree: the file root, a definition, or a path prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Node {
    /// Decoded key segment of this node (empty at [`NodeId::ROOT`]).
    segment: String,
    kind: NodeKind,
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
        match &self.kind {
            NodeKind::Symbol(symbol) => Some(symbol),
            NodeKind::Unreadable(_) | NodeKind::Scope => None,
        }
    }

    /// Why the definition at this node can't be read reliably, if it can't.
    pub(super) fn unreadable(&self) -> Option<Unreadable<'_>> {
        match &self.kind {
            NodeKind::Unreadable(reason) => Some(Unreadable { reason }),
            NodeKind::Symbol(_) | NodeKind::Scope => None,
        }
    }

    /// Whether this node is a path prefix with no definition of its own.
    pub(super) fn is_scope(&self) -> bool {
        match self.kind {
            NodeKind::Scope => true,
            NodeKind::Symbol(_) | NodeKind::Unreadable(_) => false,
        }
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

    /// Why `path` can't be read reliably, if one of its key segments is a word the parser skipped.
    /// When `path` has no filter and its definition is unreadable too, the reason is that of the
    /// definition.
    pub(super) fn skipped_reason(&self, path: &SymbolPath) -> Option<Unreadable<'_>> {
        let skipped = path.segments().iter().find_map(|segment| match segment {
            Segment::Key(name) => self.skipped.get(name),
            // A filter stands for a list item or a map entry, not for a name the file defines.
            Segment::Filter(_) => None,
        })?;
        // A problem in the path's own definition is closer than a skipped word, so it is reported
        // first.
        let nodes = path
            .segments()
            .iter()
            .try_fold(vec![self.root()], |nodes, segment| match segment {
                Segment::Key(name) => Some(
                    nodes
                        .into_iter()
                        .flat_map(|node| node.named(self, name))
                        .collect::<Vec<_>>(),
                ),
                Segment::Filter(_) => None,
            });
        nodes
            .into_iter()
            .flatten()
            .find_map(Node::unreadable)
            .or(Some(Unreadable { reason: skipped }))
    }
}

/// Builds a file's [`Symbols`] tree incrementally without cloning ancestor paths onto each node.
pub(crate) struct SymbolsBuilder {
    nodes: Vec<Node>,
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
                kind: NodeKind::Scope,
                is_sequence,
                children: Vec::new(),
            }],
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
        self.push_node(parent, segment.into(), NodeKind::Symbol(symbol), false)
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
            NodeKind::Symbol(Symbol::new(def_byte_range, None)),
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
            NodeKind::Symbol(Symbol::with_ranges(Vec::new(), None)),
            true,
        )
    }

    /// Adds a path prefix with no definition of its own under `parent`, returning its [`NodeId`].
    pub(crate) fn add_scope(&mut self, parent: NodeId, segment: impl Into<String>) -> NodeId {
        self.push_node(parent, segment.into(), NodeKind::Scope, false)
    }

    /// Sets the [`Symbol`] of `id` once its closing span and value are known (as in Markdown
    /// sections).
    pub(crate) fn set_symbol(&mut self, id: NodeId, symbol: Symbol) {
        self.nodes[id.index()].kind = NodeKind::Symbol(symbol);
    }

    /// Replaces `def_byte_ranges` on `id`'s symbol once its full body has been walked.
    ///
    /// # Panics
    /// Panics if `id` has no symbol.
    pub(crate) fn set_ranges(&mut self, id: NodeId, def_byte_ranges: Vec<Range<usize>>) {
        match &mut self.nodes[id.index()].kind {
            NodeKind::Symbol(symbol) => symbol.def_byte_ranges = def_byte_ranges,
            NodeKind::Unreadable(_) | NodeKind::Scope => {
                panic!("set_ranges requires a symbol node")
            }
        }
    }

    /// Adds a definition at `segment` under `parent` that blockwatch can't read reliably, with
    /// `reason` to report, and returns its [`NodeId`]. Its members can still go under it.
    pub(crate) fn add_unreadable(
        &mut self,
        parent: NodeId,
        segment: impl Into<String>,
        reason: String,
    ) -> NodeId {
        self.push_node(parent, segment.into(), NodeKind::Unreadable(reason), false)
    }

    /// Sets the map of words from skipped syntax errors.
    pub(crate) fn set_skipped(&mut self, skipped: HashMap<String, String>) {
        self.skipped = skipped;
    }

    fn push_node(
        &mut self,
        parent: NodeId,
        segment: String,
        kind: NodeKind,
        is_sequence: bool,
    ) -> NodeId {
        let id = NodeId::from_index(self.nodes.len());
        self.nodes.push(Node {
            segment,
            kind,
            is_sequence,
            children: Vec::new(),
        });
        self.nodes[parent.index()].children.push(id);
        id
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
            first_byte[idx] = match &self.nodes[idx].kind {
                NodeKind::Symbol(sym) => sym.start_byte(),
                NodeKind::Unreadable(_) | NodeKind::Scope => self.nodes[idx]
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
            skipped: self.skipped,
        }
    }

    /// Removes the scopes whose subtrees hold no definitions.
    fn prune_empty_phantoms(&mut self) {
        for id in reachable_post_order(&self.nodes) {
            let mut children = std::mem::take(&mut self.nodes[id.index()].children);
            children.retain(|&child| {
                let node = &self.nodes[child.index()];
                match node.kind {
                    NodeKind::Symbol(_) | NodeKind::Unreadable(_) => true,
                    NodeKind::Scope => !node.children.is_empty(),
                }
            });
            self.nodes[id.index()].children = children;
        }
    }

    /// Merges scopes with the siblings that share their segment, top-down:
    /// - into the single definition, readable or not, when exactly one sibling is a definition;
    /// - into a single shared scope otherwise (for namespaces, HCL prefixes, or Swift extensions
    ///   over multiply-defined `#if`/`#else` types).
    fn merge_phantom_scopes(&mut self) {
        let mut stack = vec![NodeId::ROOT];
        while let Some(id) = stack.pop() {
            let has_phantom = self.nodes[id.index()]
                .children
                .iter()
                .any(|&child| self.nodes[child.index()].is_scope());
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
            match node.kind {
                NodeKind::Symbol(_) | NodeKind::Unreadable(_) => entry.0.push(child),
                NodeKind::Scope => entry.1.push(child),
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

    /// Builds [`Symbols`] from flat test [`Spec`]s and from `unreadable` specs, each with the
    /// reason to report for it. When several specs share an ancestor's path, a spec goes under the
    /// one whose ranges hold the spec's start.
    pub(in crate::symbols) fn symbols_from_specs(
        specs: impl IntoIterator<Item = Spec>,
        unreadable: impl IntoIterator<Item = (Spec, &'static str)>,
        skipped: HashMap<String, String>,
        sequence_root: bool,
    ) -> Symbols {
        let mut sorted: Vec<(Spec, Option<&str>)> = specs
            .into_iter()
            .map(|spec| (spec, None))
            .chain(
                unreadable
                    .into_iter()
                    .map(|(spec, reason)| (spec, Some(reason))),
            )
            .collect();
        sorted.sort_by_key(|(spec, _)| spec.path.segments().len());

        let mut builder = if sequence_root {
            SymbolsBuilder::with_sequence_root()
        } else {
            SymbolsBuilder::new()
        };
        // Where each node that a spec added is written, to find the parent of a deeper spec.
        let mut ranges: HashMap<NodeId, Vec<Range<usize>>> = HashMap::new();

        for (spec, reason) in sorted {
            let segments = spec.path.segments();
            let (leaf, ancestors) = segments
                .split_last()
                .expect("a symbol path has at least one segment");
            let start = spec.symbol.start_byte();
            let mut parent = NodeId::ROOT;
            for seg in ancestors {
                parent = select_or_create_ancestor(&mut builder, &ranges, parent, key(seg), start);
            }
            let leaf_name = key(leaf).to_string();
            let spec_ranges = spec.symbol.def_byte_ranges.clone();
            let id = match reason {
                Some(reason) => builder.add_unreadable(parent, leaf_name, reason.to_string()),
                None if spec.is_sequence => {
                    let id = builder.add_empty_sequence(parent, leaf_name);
                    builder.set_ranges(id, spec.symbol.def_byte_ranges);
                    id
                }
                None => builder.add_symbol(parent, leaf_name, spec.symbol),
            };
            ranges.insert(id, spec_ranges);
        }

        builder.set_skipped(skipped);
        builder.build()
    }

    /// The name in `segment`, which a test path writes as a key.
    fn key(segment: &Segment) -> &str {
        match segment {
            Segment::Key(name) => name,
            Segment::Filter(_) => panic!("test symbol path cannot contain a filter"),
        }
    }

    /// The child named `name` of `parent` that a spec written at `start` goes under: the only one
    /// that a spec added, the one of several whose `ranges` hold `start`, or else a scope.
    fn select_or_create_ancestor(
        builder: &mut SymbolsBuilder,
        ranges: &HashMap<NodeId, Vec<Range<usize>>>,
        parent: NodeId,
        name: &str,
        start: usize,
    ) -> NodeId {
        let matching: Vec<NodeId> = builder.nodes[parent.index()]
            .children
            .iter()
            .copied()
            .filter(|&child| builder.nodes[child.index()].segment == name)
            .collect();
        let added: Vec<(NodeId, &Vec<Range<usize>>)> = matching
            .iter()
            .filter_map(|child| ranges.get(child).map(|child_ranges| (*child, child_ranges)))
            .collect();
        match added.as_slice() {
            [(only, _)] => *only,
            many => many
                .iter()
                .find(|(_, child_ranges)| child_ranges.iter().any(|range| range.contains(&start)))
                .map(|(child, _)| *child)
                .or_else(|| {
                    matching
                        .iter()
                        .copied()
                        .find(|child| !ranges.contains_key(child))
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

    #[test]
    fn scope_next_to_one_unreadable_definition_merges_into_it_and_keeps_it_unreadable() {
        let mut builder = SymbolsBuilder::new();
        let extension = builder.add_scope(NodeId::ROOT, "Config");
        builder.add_symbol(extension, "early", Symbol::new(0..5, None));
        let definition = builder.add_unreadable(NodeId::ROOT, "Config", "syntax error".to_string());
        builder.add_symbol(definition, "inside", Symbol::new(15..25, None));

        let symbols = builder.build();
        let configs: Vec<&Node> = symbols.root().named(&symbols, "Config").collect();

        let [config] = configs.as_slice() else {
            panic!("expected one Config node, got {configs:?}");
        };
        assert_eq!(
            config.unreadable(),
            Some(Unreadable {
                reason: "syntax error"
            })
        );
        let members: Vec<&str> = config.children(&symbols).map(Node::segment).collect();
        assert_eq!(members, ["early", "inside"]);
    }
}
