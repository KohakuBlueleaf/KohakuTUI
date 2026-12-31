//! What scrolls in full screen: a document, an area or a side pane, laid out child by child.
//!
//! `View` is how far it is scrolled and where its parts were drawn, `Laid` where each line of it
//! is, with the lines near the view.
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

use ratatui::layout::Rect;
use ratatui::text::Line;

use super::render::Drawn;
use super::{Anchor, ControlSpot};
use crate::model::Model;
use crate::proto::NodeId;
use crate::widgets::Ctx;

pub(crate) use draw::{draw, Asked};

/// What stays where it is while the content changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Keep {
    /// The end, until the user scrolls up; then the line at the top.
    #[default]
    End,
    /// The line at the top; the beginning while that is in view.
    Place,
    /// The number of the line at the top.
    Number,
}

/// How a view is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Manner {
    /// Blank lines between its children.
    pub gap: usize,
    /// Cells open and close in it, and the wheel turns the boxes in it.
    pub folds: bool,
    pub keep: Keep,
    /// The question above stays on the first row and how much is below is said on the last one;
    /// otherwise two marks at the right show that there is more.
    pub notes: bool,
}

impl Default for Manner {
    fn default() -> Self {
        Manner { gap: 1, folds: true, keep: Keep::End, notes: true }
    }
}

/// How far a document, an area or a pane is scrolled, and what of it was drawn where.
#[derive(Debug)]
pub(crate) struct View {
    /// Lines up from the end.
    pub scroll: usize,
    /// The first line in view on the last frame; what stays with `Keep::Number`.
    pub top: usize,
    /// With `Keep::Place`: the beginning is in view and stays there.
    pub at_top: bool,
    /// Where the top of the view was on the last frame (not at an end that is followed), and
    /// messages that arrived below the view since the user scrolled up.
    pub anchor: Option<Anchor>,
    pub unseen: usize,
    /// It follows new lines but is held still for a selection: its scroll meanwhile.
    pub hold: Option<usize>,
    /// Where the top of the view was on the last frame that followed, and the number of
    /// children below that one then.
    pub follow_top: Option<(NodeId, usize, usize)>,
    /// It was on the screen before, and another one took its place.
    pub seen: bool,
    pub manner: Manner,
    pub laid: Laid,
    /// Where it was drawn on the last frame it was on.
    pub area: Rect,
    /// Its children that take clicks themselves (pages: trees, tables): (row, rows, node, first
    /// row shown).
    pub rows: Vec<(u16, u16, NodeId, u16)>,
    /// The input controls inside its cells and containers.
    pub controls: Vec<ControlSpot>,
    /// Foldable headers: (row, width, node).
    pub heads: Vec<(u16, u16, NodeId)>,
    /// Scroll boxes: (first row, height, node).
    pub boxes: Vec<(u16, u16, NodeId)>,
}

impl View {
    pub fn new(id: NodeId) -> Self {
        View {
            scroll: 0,
            top: 0,
            at_top: true,
            anchor: None,
            unseen: 0,
            hold: None,
            follow_top: None,
            seen: false,
            manner: Manner::default(),
            laid: Laid::new(id),
            area: Rect::default(),
            rows: Vec::new(),
            controls: Vec::new(),
            heads: Vec::new(),
            boxes: Vec::new(),
        }
    }

    /// The user scrolls it by `lines`.
    pub fn by(&mut self, up: bool, lines: usize) {
        if self.manner.keep == Keep::Number {
            self.top = match up {
                true => self.top.saturating_sub(lines),
                false => self.top + lines,
            };
            return;
        }
        self.at_top &= up;
        self.scroll = match up {
            true => self.scroll + lines,
            false => self.scroll.saturating_sub(lines),
        };
    }

    /// Scrolls it to its beginning or its end.
    pub fn to(&mut self, beginning: bool) {
        // the next frame brings a scroll past the beginning back to it
        const FAR: usize = usize::MAX / 2;
        self.at_top = beginning;
        self.scroll = if beginning { FAR } else { 0 };
        self.top = if beginning { 0 } else { FAR };
        self.anchor = None;
    }

    /// Whether the part of it that `node` is in began in the rows of the last frame, clear of the
    /// note about what is below; of the document itself nothing but that it is on the screen.
    pub fn began(&self, m: &Model, node: NodeId) -> bool {
        let laid = &self.laid;
        if node == laid.doc {
            return true;
        }
        let entry = m
            .entry_of(laid.doc, node)
            .and_then(|id| laid.place_of(id))
            .map(|i| &laid.entries[i]);
        let rows = usize::from(self.area.height).saturating_sub(usize::from(self.scroll > 0));
        entry.is_some_and(|e| e.shown && (self.top..self.top + rows).contains(&e.base()))
    }

    /// Another view took its place: it keeps only how far it is scrolled.
    pub fn leave(&mut self) {
        self.seen = true;
        (self.hold, self.follow_top, self.anchor) = (None, None, None);
        self.unseen = 0;
    }

    /// Lets it follow new lines again after a selection, unless the user scrolled.
    pub fn let_go(&mut self) {
        if self.hold.take() == Some(self.scroll) {
            self.scroll = 0;
            self.anchor = None;
        }
    }
}

/// One child of the document.
#[derive(Debug)]
struct Entry {
    id: NodeId,
    /// The node's version when the entry was made.
    version: u64,
    /// The first line, the blank ones above it included, and how many are shown above it.
    start: usize,
    nth: usize,
    /// How many blank lines are above its own.
    lead: usize,
    /// Its own lines.
    height: usize,
    /// The height is of an earlier state, or a guess.
    stale: bool,
    shown: bool,
    sealed: bool,
    /// Takes clicks and keys itself (a page's tree or table).
    input: bool,
    /// Kept while it is near the view.
    lines: Option<Vec<Line<'static>>>,
    /// The lines of itself as a control (of a container its header).
    own: usize,
    /// The caret, when a node in it that has the keys shows one: (line, column).
    caret: Option<(u16, u16)>,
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
        self.start + self.lead
    }

    fn end(&self) -> usize {
        self.base() + self.height
    }
}

/// What entries are drawn with.
#[derive(Debug, Clone, Copy)]
struct Look {
    width: u16,
    folds: bool,
    expand_all: bool,
    ctx: Ctx,
}

/// The layout of one document.
#[derive(Debug, Default)]
pub(crate) struct Laid {
    doc: NodeId,
    /// Blank lines between two entries.
    gap: usize,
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

    /// Every line there is, as far as it is measured.
    pub fn lines_in_all(&self) -> usize {
        self.total
    }

    /// The lines it takes at `width`.
    pub fn height(
        &mut self,
        m: &Model,
        manner: Manner,
        width: u16,
        expand_all: bool,
        ctx: &Ctx,
    ) -> usize {
        self.follow(m, manner, width, expand_all, ctx);
        self.measure_on(m, &mut measure::Budget::new(true));
        self.place();
        self.total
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
