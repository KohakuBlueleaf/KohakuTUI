//! What changed in the documents and which nodes move with time, noted as it happens, so that a
//! view keeps its layout of a long document without going over all of it for every frame.

use std::collections::VecDeque;

use super::{Model, BOTTOM, LIVE, OVERLAYS};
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

    /// Notes whether node `id` moves with time from now on.
    pub(super) fn note_motion(&mut self, id: NodeId) {
        let moves = self
            .node(id)
            .is_some_and(|n| !n.sealed && n.comp.animating());
        if moves {
            self.moving.insert(id);
        } else {
            self.moving.remove(&id);
        }
    }

    /// The open nodes that change with time (spinners, elapsed time).
    pub(crate) fn moving(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.moving.iter().copied()
    }

    /// Whether anything the screen shows in either mode changes with time.
    pub(crate) fn animating(&self) -> bool {
        self.moving().any(|id| {
            matches!(self.region_of(id), Some(LIVE | OVERLAYS | BOTTOM))
                || self.entry_of(self.doc(), id).is_some()
        })
    }
}
