//! What changed in the documents, areas and panes, which nodes move with time and which take keys,
//! noted as it happens, so that no frame goes over all of a long document.

use std::collections::VecDeque;

use super::{Model, AREAS, BOTTOM, LIVE, OVERLAYS, TRANSCRIPT};
use crate::proto::NodeId;

/// A view that is further behind than this looks at every node once.
const KEPT: usize = 4096;

/// One change in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// The document's child `id`, or something in it.
    Node { doc: NodeId, id: NodeId },
    /// Which children the document has from place `from` on.
    Order { doc: NodeId, from: usize },
}

/// The newest changes, and how many there were before them.
#[derive(Debug, Default)]
pub(crate) struct Changes {
    list: VecDeque<Change>,
    before: u64,
}

impl Changes {
    fn push(&mut self, change: Change) {
        if self.list.len() == KEPT {
            self.list.pop_front();
            self.before += 1;
        }
        self.list.push_back(change);
    }

    /// The place after the newest change, to ask `since` later.
    pub fn now(&self) -> u64 {
        self.before + self.list.len() as u64
    }

    /// The changes from place `at` on; None when some of them are not kept any more.
    pub fn since(&self, at: u64) -> Option<impl Iterator<Item = Change> + '_> {
        let skip = at.checked_sub(self.before)?;
        Some(self.list.iter().skip(skip as usize).copied())
    }
}

impl Model {
    pub(crate) fn changes(&self) -> &Changes {
        &self.changes
    }

    /// The child of document `doc` that `id` is or is in.
    pub(crate) fn entry_of(&self, doc: NodeId, id: NodeId) -> Option<NodeId> {
        let mut cur = id;
        loop {
            let parent = self.node(cur)?.parent;
            if parent == doc {
                return Some(cur);
            }
            cur = parent;
        }
    }

    pub(super) fn note(&mut self, change: Change) {
        self.changes.push(change);
    }

    /// The next version of a node: no two changes have the same one.
    pub(super) fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Notes whether node `id` moves with time from now on, and whether it takes keys.
    pub(super) fn note_node(&mut self, id: NodeId) {
        let open = self.node(id).filter(|n| !n.sealed);
        let moves = open.is_some_and(|n| n.comp.animating());
        let takes = open.is_some_and(|n| n.comp.focusable());
        for (list, on) in [(&mut self.moving, moves), (&mut self.inputs, takes)] {
            if on {
                list.insert(id);
            } else {
                list.remove(&id);
            }
        }
    }

    /// The open nodes in `top` (or itself) that take keys, in the order of the tree.
    pub(crate) fn inputs_in(&self, top: NodeId) -> Vec<NodeId> {
        let within = self.inputs.iter().copied();
        let mut found: Vec<NodeId> = within.filter(|id| self.is_within(*id, top)).collect();
        if found.len() > 1 {
            found.sort_by_cached_key(|id| self.way_to(top, *id));
        }
        found
    }

    /// The place of each node on the way from `top` down to `id` among its siblings.
    fn way_to(&self, top: NodeId, id: NodeId) -> Vec<usize> {
        let mut way = Vec::new();
        let mut cur = id;
        while let Some(parent) = self.node(cur).filter(|_| cur != top).map(|n| n.parent) {
            let place = self.children(parent).iter().position(|c| *c == cur);
            way.push(place.unwrap_or(usize::MAX));
            cur = parent;
        }
        way.reverse();
        way
    }

    /// The open nodes that change with time (spinners, elapsed time).
    pub(crate) fn moving(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.moving.iter().copied()
    }

    /// Whether anything the screen shows in either mode changes with time.
    pub(crate) fn animating(&self) -> bool {
        self.moving().any(|id| {
            matches!(self.region_of(id), Some(LIVE | OVERLAYS | BOTTOM))
                || self
                    .area_of(id)
                    .is_some_and(|area| area == TRANSCRIPT || self.is_within(area, AREAS))
        })
    }
}
