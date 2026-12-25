//! The shown document in full screen: where each line of it is, and the lines near the view.
//!
//! Every child of the document has an entry: its height, and the headers, boxes and controls
//! in it. Lines are kept only of what is near the view; the rest is drawn again when the view,
//! a selection or find comes to it. Entries follow the model's changes, so a frame costs what
//! changed and what is on screen, not the length of the document. Heights that many entries
//! need anew at once (another width, a long history) are measured over several frames, from the
//! newest up; until then an entry counts with its last height.

mod draw;
mod find;
mod follow;
mod measure;
#[cfg(test)]
mod tests;
mod walk;

use std::collections::{HashMap, HashSet};

use ratatui::text::Line;

use super::render::Drawn;
use crate::proto::NodeId;
use crate::widgets::Ctx;

pub(crate) use draw::draw;

/// One child of the document.
#[derive(Debug)]
struct Entry {
    id: NodeId,
    /// The node's version when the entry was made.
    version: u64,
    /// The first line, the blank one above it included, and how many are shown above it.
    start: usize,
    nth: usize,
    /// Its own lines, without the blank one.
    height: usize,
    /// The height is of an earlier state, or a guess.
    stale: bool,
    shown: bool,
    sealed: bool,
    /// Takes clicks and keys itself (a page's tree or table).
    input: bool,
    /// Kept while it is near the view.
    lines: Option<Vec<Line<'static>>>,
    /// Foldable headers: (line in the entry, node).
    heads: Box<[(usize, NodeId)]>,
    /// Scroll boxes: (first line in the entry, lines, node).
    scrolls: Box<[(usize, usize, NodeId)]>,
    /// Input controls, by their line in the entry.
    controls: Box<[Drawn]>,
    /// While find is open: the text of its lines in lower case, and the ones that match.
    text: Option<Box<[String]>>,
    found: Option<Box<[usize]>>,
}

impl Entry {
    /// The first line that is its own.
    fn base(&self) -> usize {
        self.start + usize::from(self.nth > 0)
    }

    fn end(&self) -> usize {
        self.base() + self.height
    }
}

/// What entries are drawn with.
#[derive(Debug, Clone, Copy)]
struct Look {
    width: u16,
    expand_all: bool,
    ctx: Ctx,
}

/// The layout of one document.
#[derive(Debug, Default)]
pub(crate) struct Laid {
    doc: NodeId,
    /// The model's changes up to here are in the entries.
    seen: Option<u64>,
    look: Option<Look>,
    entries: Vec<Entry>,
    /// The place of each entry.
    at: HashMap<NodeId, usize>,
    total: usize,
    /// How many entries are shown.
    nodes: usize,
    /// The places of entries from this one on are out of date.
    moved: usize,
    /// How many entries are stale; all of them are before place `below`.
    stale: usize,
    below: usize,
    /// The entries that are messages of the user, and the ones with a folded cell, in order.
    asks: Vec<usize>,
    folds: Vec<usize>,
    /// The folded cell that says how to open it: the entry it is in, and itself.
    hint: Option<(NodeId, NodeId)>,
    /// The entries whose lines are kept.
    kept: HashSet<NodeId>,
    search: Option<find::Search>,
}

impl Laid {
    pub fn new(doc: NodeId) -> Self {
        Laid { doc, ..Default::default() }
    }

    /// Whether a further frame has something left to measure or to search.
    pub fn unfinished(&self) -> bool {
        self.stale > 0 || self.search.as_ref().is_some_and(|s| s.left > 0)
    }

    /// The shown entry that holds `line`.
    fn entry_at(&self, line: usize) -> Option<usize> {
        let after = self.entries.partition_point(|e| e.start <= line);
        self.entries[..after].iter().rposition(|e| e.shown)
    }

    /// How many entries are shown below entry `i`.
    fn below(&self, i: usize) -> usize {
        self.nodes.saturating_sub(self.entries[i].nth + 1)
    }

    /// The lines from the first one of entry `i` to the end of the document.
    fn to_end(&self, i: usize) -> usize {
        self.total - self.entries[i].start
    }

    /// The place of the shown entry of node `id`.
    fn place_of(&self, id: NodeId) -> Option<usize> {
        let i = *self.at.get(&id)?;
        self.entries[i].shown.then_some(i)
    }

    /// The first line of the last message of the user above `line`, and its entry.
    fn asked_above(&self, line: usize) -> Option<(usize, usize)> {
        let n = self
            .asks
            .partition_point(|&i| self.entries[i].base() < line);
        let i = *self.asks[..n].last()?;
        Some((self.entries[i].base(), i))
    }
}
