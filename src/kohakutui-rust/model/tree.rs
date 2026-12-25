//! Tree storage and queries: lookup, children, ancestry, flush state and attach/detach.

use std::collections::{HashMap, HashSet};

use super::{Change, Changes, FlushState, Model, Node, Written, DOCS, REGIONS, TRANSCRIPT};
use crate::proto::NodeId;
use crate::widgets::{Component, Stack};

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

impl Model {
    /// A document holding only the five empty regions.
    pub fn new() -> Self {
        let mut nodes = HashMap::new();
        for id in REGIONS {
            nodes.insert(
                id,
                Node {
                    id,
                    parent: 0,
                    children: Vec::new(),
                    comp: Box::<Stack>::default(),
                    sealed: false,
                    hidden: false,
                    background: None,
                    version: 0,
                },
            );
        }
        Model {
            nodes,
            flush: HashMap::new(),
            written: HashMap::new(),
            open: HashSet::new(),
            held: Vec::new(),
            shown: TRANSCRIPT,
            changes: Changes::default(),
            clock: 0,
            moving: HashSet::new(),
        }
    }

    /// The document shown as the transcript (drawn, flushed to scrollback, taking input).
    pub fn doc(&self) -> NodeId {
        self.shown
    }

    /// Whether `id` is a document: the transcript or a child of `DOCS`.
    pub fn is_doc(&self, id: NodeId) -> bool {
        id == TRANSCRIPT || self.nodes.get(&id).is_some_and(|n| n.parent == DOCS)
    }

    /// Shows document `id`; false when it is not one.
    pub fn show_doc(&mut self, id: NodeId) -> bool {
        if !self.is_doc(id) {
            return false;
        }
        if self.shown != id {
            self.shown = id;
            self.bump(id);
        }
        true
    }

    /// The document a node is in, None outside every document.
    pub fn doc_of(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            if self.is_doc(cur) {
                return Some(cur);
            }
            cur = self.nodes.get(&cur).filter(|n| n.parent != 0)?.parent;
        }
    }

    /// Whether the user toggled this foldable node (opened it, or closed it under expand-all).
    pub fn is_open(&self, id: NodeId) -> bool {
        self.open.contains(&id)
    }

    /// Drops every toggle (ctrl+o starts from expand-all alone).
    pub fn clear_open(&mut self) {
        for id in std::mem::take(&mut self.open) {
            self.bump(id);
        }
    }

    /// Flips the node's toggle; its version (and its ancestors') moves so caches redraw it.
    pub fn toggle_open(&mut self, id: NodeId) {
        if !self.nodes.contains_key(&id) {
            return;
        }
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
        self.bump(id);
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// Children of `id`, empty for an unknown node.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.nodes.get(&id).map_or(&[], |n| n.children.as_slice())
    }

    pub fn comp(&self, id: NodeId) -> Option<&dyn Component> {
        self.nodes.get(&id).map(|n| n.comp.as_ref())
    }

    /// Typed access to a node's component.
    pub fn comp_as<T: 'static>(&self, id: NodeId) -> Option<&T> {
        self.comp(id)?.as_any().downcast_ref::<T>()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() == REGIONS.len()
    }

    /// Whether `ancestor` is `id` or above it.
    pub fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut cur = id;
        loop {
            if cur == ancestor {
                return true;
            }
            match self.nodes.get(&cur) {
                Some(n) if n.parent != 0 => cur = n.parent,
                _ => return false,
            }
        }
    }

    /// The children of `id` that are drawn, in order.
    pub fn shown(&self, id: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        let kids = self.children(id).iter().copied();
        kids.filter(|c| self.node(*c).is_some_and(|n| !n.hidden))
    }

    /// Whether `id` is not drawn: it or an ancestor is `hidden`, or it sits in a pane its
    /// container does not draw (a tab that is not open).
    pub fn hidden(&self, id: NodeId) -> bool {
        let mut cur = id;
        while let Some(n) = self.nodes.get(&cur) {
            if n.hidden {
                return true;
            }
            let Some(parent) = self.nodes.get(&n.parent) else {
                return false;
            };
            if let Some(i) = parent.children.iter().position(|c| *c == cur) {
                if !parent.comp.shows_child(i) {
                    return true;
                }
            }
            cur = n.parent;
        }
        false
    }

    /// Whether any ancestor of `id` is sealed (its controls are then static).
    pub fn ancestors_sealed(&self, id: NodeId) -> bool {
        let mut cur = self.nodes.get(&id).map_or(0, |n| n.parent);
        while let Some(n) = self.nodes.get(&cur) {
            if n.sealed {
                return true;
            }
            cur = n.parent;
        }
        false
    }

    /// The region a node lives in, None for an unknown node.
    pub fn region_of(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            let n = self.nodes.get(&cur)?;
            if n.parent == 0 {
                return Some(cur);
            }
            cur = n.parent;
        }
    }

    pub fn flush_state(&self, id: NodeId) -> Option<FlushState> {
        self.flush.get(&id).copied()
    }

    pub fn set_flush(&mut self, id: NodeId, state: FlushState) {
        self.flush.insert(id, state);
    }

    /// What of the shown document is in scrollback for good.
    pub(crate) fn written(&self) -> Written {
        self.written.get(&self.shown).copied().unwrap_or_default()
    }

    pub(crate) fn set_written(&mut self, written: Written) {
        self.written.insert(self.shown, written);
    }

    /// The nodes of the shown document that are not in scrollback for good, in order.
    pub(crate) fn unwritten(&self) -> &[NodeId] {
        let nodes = self.written().nodes;
        self.children(self.shown).get(nodes..).unwrap_or_default()
    }

    /// Whether `id` or an ancestor has any of it in scrollback.
    pub fn in_scrollback(&self, id: NodeId) -> bool {
        let mut cur = id;
        loop {
            if self.flush.contains_key(&cur) {
                return true;
            }
            match self.nodes.get(&cur) {
                Some(n) if n.parent != 0 => cur = n.parent,
                _ => return false,
            }
        }
    }

    /// Leading cells of document `doc` with anything in scrollback: positions before this are
    /// frozen.
    pub fn frozen_len(&self, doc: NodeId) -> usize {
        let whole = self.written.get(&doc).map_or(0, |w| w.nodes);
        let after = self.children(doc).iter().skip(whole);
        whole + after.take_while(|id| self.flush.contains_key(id)).count()
    }

    /// Gives `id` and every ancestor another version, so what was drawn of them is drawn anew.
    pub(crate) fn bump(&mut self, id: NodeId) {
        let version = self.tick();
        self.note_motion(id);
        let (mut cur, mut below) = (id, None);
        while let Some(n) = self.nodes.get_mut(&cur) {
            n.version = version;
            let parent = n.parent;
            if let Some(child) = below.filter(|_| self.is_doc(cur)) {
                self.note(Change::Node { doc: cur, id: child });
            }
            if parent == 0 {
                break;
            }
            (cur, below) = (parent, Some(cur));
        }
    }

    pub(crate) fn attach(&mut self, id: NodeId, parent: NodeId, index: Option<usize>) {
        if let Some(p) = self.nodes.get_mut(&parent) {
            let at = index.unwrap_or(p.children.len()).min(p.children.len());
            p.children.insert(at, id);
            if self.is_doc(parent) {
                self.note(Change::Order { doc: parent, from: at });
                self.note(Change::Node { doc: parent, id });
            }
        }
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = parent;
        }
        self.bump(parent);
    }

    pub(crate) fn detach(&mut self, id: NodeId) {
        let Some(parent) = self.nodes.get(&id).map(|n| n.parent) else {
            return;
        };
        if let Some(p) = self.nodes.get_mut(&parent) {
            let at = p.children.iter().position(|c| *c == id);
            p.children.retain(|c| *c != id);
            if let Some(from) = at.filter(|_| self.is_doc(parent)) {
                self.note(Change::Order { doc: parent, from });
            }
        }
        self.bump(parent);
    }

    pub(crate) fn insert(&mut self, node: Node) {
        self.nodes.insert(node.id, node);
    }

    /// Drops a node and its whole subtree, flush state included.
    pub(crate) fn drop_subtree(&mut self, id: NodeId) {
        if self.is_within(self.shown, id) {
            self.shown = TRANSCRIPT;
        }
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(n) = self.nodes.remove(&cur) {
                stack.extend(n.children);
            }
            self.flush.remove(&cur);
            self.written.remove(&cur);
            self.open.remove(&cur);
            self.moving.remove(&cur);
            self.held.retain(|(id, _)| *id != cur);
        }
    }

    /// Every node under `id`, `id` first, in render order.
    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            out.push(cur);
            stack.extend(self.children(cur).iter().rev());
        }
        out
    }
}
