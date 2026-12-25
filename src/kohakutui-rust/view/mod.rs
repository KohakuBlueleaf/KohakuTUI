//! View stage: turns the model into lines and frames, and turns keys into semantic events
//! (design §6.3, §6.5, §7). View state (mode, focus, scroll, toasts, which folded cells are
//! open) never reaches Python.

mod chord;
mod doc;
mod flush;
mod input;
mod layout;
mod panes;
mod render;
mod select;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::proto::{Level, Mode, NodeId};

pub use chord::Chord;
pub use flush::{flush_all, take_flushable, Backlog};
pub use input::{handle_input, handle_mouse, Outcome};
pub use layout::{fullscreen, hover_link, inline, input_target, link_hits, Screen};
pub use select::{at_edge, autoscroll, settle};

/// A transient notice shown above the bottom region.
#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub level: Level,
    pub until: Instant,
    /// About a copy: the next one takes its place.
    pub copied: bool,
    /// What it is about, for the next notice about the same.
    pub key: Option<String>,
}

/// The top line of a scrolled-up full-screen view: `offset` lines into top-level `node`, while
/// the scroll is `scroll` and `below` top-level nodes stand under that one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Anchor {
    pub node: NodeId,
    pub offset: usize,
    pub scroll: usize,
    pub below: usize,
}

/// An input control inside a cell or a container, as drawn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ControlSpot {
    pub id: NodeId,
    /// The first screen row and column it takes, and how many rows.
    pub y: u16,
    pub x: u16,
    pub rows: u16,
    pub width: u16,
    /// Its own rows scrolled out above `y`.
    pub skip: u16,
}

/// What of the focused node the frame being drawn brings into view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reveal {
    Nothing,
    /// All of it: it just got the keys.
    Node,
    /// The row a key acted on.
    Row,
}

impl ViewState {
    /// Gives node `id` the keys and brings it into view, also when it has them already;
    /// transcript navigation ends.
    pub(crate) fn focus_on(&mut self, id: NodeId) {
        self.focus = Some(id);
        self.nav = None;
        self.shown_focus = None;
    }

    /// Notes that `target` has the keys on this frame; returns what to show of it.
    pub(crate) fn reveal(&mut self, target: Option<NodeId>) -> Reveal {
        let keys = std::mem::take(&mut self.follow_keys);
        let new = self.shown_focus != target;
        self.shown_focus = target;
        match (new, keys) {
            (true, _) => Reveal::Node,
            (false, true) => Reveal::Row,
            _ => Reveal::Nothing,
        }
    }

    /// The layout of the shown document, once it was drawn in full screen.
    pub(crate) fn laid(&mut self, m: &crate::model::Model) -> Option<&mut doc::Laid> {
        self.layouts.get_mut(&m.doc())
    }

    /// Nodes are drawn otherwise from now on (another theme, language or kind of links).
    pub(crate) fn restyle(&mut self) {
        for laid in self.layouts.values_mut() {
            laid.restyle();
        }
    }

    /// Ends a text selection.
    pub(crate) fn deselect(&mut self) {
        select::clear(self);
    }

    /// Moves the per-document view state to the model's shown document, when it changed: the
    /// old one keeps its scroll for later, the new one gets its own back; navigation,
    /// selection, follow and a focus left in the old document end.
    pub(crate) fn switch_doc(&mut self, m: &crate::model::Model) {
        let now = m.doc();
        if now == self.shown {
            return;
        }
        if m.contains(self.shown) {
            self.doc_scroll.insert(self.shown, self.scroll);
        }
        self.doc_scroll.retain(|id, _| m.contains(*id));
        self.scroll = self.doc_scroll.remove(&now).unwrap_or(0);
        self.shown = now;
        self.nav = None;
        self.selection = None;
        self.hold = None;
        self.follow_top = None;
        self.anchor = None;
        self.unseen = 0;
        if self
            .focus
            .is_some_and(|f| m.doc_of(f).is_some_and(|d| d != now))
        {
            self.focus = None;
        }
    }
}

/// Engine-local presentation state.
#[derive(Debug)]
pub struct ViewState {
    pub mode: Mode,
    pub focus: Option<NodeId>,
    /// Full-screen transcript scroll, in lines up from the bottom.
    pub scroll: usize,
    pub bindings: Vec<(Chord, String)>,
    pub toasts: Vec<Toast>,
    /// Full screen opens every folded cell (ctrl+o).
    pub expand_all: bool,
    /// The open dialog the user typed away from: keys go to the input until a submit, tab or
    /// esc there hands them back.
    pub overlay_blur: Option<NodeId>,
    /// The key that opens the oldest held dialog, and its name as shown.
    pub answer_key: Option<(Chord, String)>,
    /// The held dialog the announcement offers, and since when.
    pub(crate) offered: Option<(NodeId, Instant)>,
    /// The overlay that takes no key yet, for how long, and since when it is on screen.
    pub(crate) settling: Option<(NodeId, Duration, Option<Instant>)>,
    /// Where the top overlay's content was last drawn: (overlay, row, col, width, height).
    pub(crate) overlay_hit: Option<(NodeId, i32, u16, u16, u16)>,
    /// Full screen: the node that had the keys on the last frame.
    pub(crate) shown_focus: Option<NodeId>,
    /// A key was given to the focused node: the row it acts on comes into view.
    pub(crate) follow_keys: bool,
    /// The top overlay when last seen; a change clears `overlay_blur`.
    seen_top: Option<NodeId>,
    /// Foldable headers on the last full-screen frame: (row, width, node).
    pub(crate) hits: Vec<(u16, u16, NodeId)>,
    /// Scroll boxes on the last full-screen frame: (first row, height, node).
    pub(crate) scroll_hits: Vec<(u16, u16, NodeId)>,
    /// Full screen: where linked cells were drawn, as (row, first col, end col, link id).
    pub(crate) link_hits: Vec<(u16, u16, u16, u32)>,
    /// Full screen: the scroll of documents not shown now, restored when shown again.
    pub(crate) doc_scroll: std::collections::HashMap<NodeId, usize>,
    /// Full screen: panes as laid out on the last frame, and each pane's scroll (rows from top).
    pub(crate) pane_hits: Vec<panes::PaneHit>,
    pub(crate) pane_scroll: std::collections::HashMap<NodeId, usize>,
    /// A divider being dragged, and the last divider press (for double-clicks).
    pub(crate) drag: Option<panes::Drag>,
    pub(crate) divider_click: Option<(NodeId, std::time::Instant)>,
    /// The head row's children as drawn: (row, rows, node, first row shown), and its left edge.
    pub(crate) head_rows: Vec<(u16, u16, NodeId, u16)>,
    pub(crate) head_area: ratatui::layout::Rect,
    /// The bottom region as drawn in full screen (clicks focus what is under them).
    pub(crate) bottom_rows: Vec<(u16, u16, NodeId, u16)>,
    pub(crate) bottom_area: ratatui::layout::Rect,
    /// The transcript's rect on the last full-screen frame, and the rows of its top-level
    /// nodes that are not cells (pages: trees, tables), which take clicks like pane content.
    pub(crate) main_area: ratatui::layout::Rect,
    pub(crate) doc_rows: Vec<(u16, u16, NodeId, u16)>,
    /// Input controls inside the transcript's cells and containers.
    pub(crate) control_rows: Vec<ControlSpot>,
    /// The document drawn on the last frame: a change (shown, or the shown one removed) resets
    /// the per-document view state.
    pub(crate) shown: NodeId,
    /// Follow: where the top of the view was on the last frame (scrolled up), and messages
    /// that arrived below the view since the user scrolled up.
    pub(crate) anchor: Option<Anchor>,
    pub(crate) unseen: usize,
    /// The screen width on the last full-screen frame (caps pane widths).
    pub(crate) screen_width: u16,
    pub(crate) screen_height: u16,
    /// The header under the mouse pointer (full screen).
    pub(crate) hover: Option<NodeId>,
    /// The link under the pointer (full screen), drawn highlighted.
    pub(crate) link_hover: Option<u32>,
    /// The header focused in transcript navigation (ctrl+↑ in full screen); keys go to it.
    pub(crate) nav: Option<NodeId>,
    /// Full-screen text selection (see `select`), the areas it can start in as drawn on the
    /// last frame, and the last click.
    pub(crate) selection: Option<select::Selection>,
    pub(crate) surfaces: Vec<select::Drawn>,
    pub(crate) last_click: Option<select::LastClick>,
    /// The click just given to a node did something there.
    pub(crate) pressed: bool,
    /// The view follows new lines but is held still for a selection: its scroll meanwhile.
    pub(crate) hold: Option<usize>,
    /// Where the top of the view was on the last frame that followed, and the number of
    /// top-level nodes below that one then.
    pub(crate) follow_top: Option<(NodeId, usize, usize)>,
    /// Selected text waiting for the engine to put it on the clipboard.
    pub(crate) copied: Option<String>,
    /// Full screen: the layout of each document that was shown.
    pub(crate) layouts: HashMap<NodeId, doc::Laid>,
    /// The next frame lays the whole document out, however long that takes.
    pub(crate) whole: bool,
    /// The last frame left some of that to the next ones.
    pub(crate) unfinished: bool,
    /// Full screen: find in the shown document (ctrl+f).
    pub(crate) find: Option<Find>,
    /// Where the find bar's caret was drawn on the last frame.
    pub(crate) find_caret: Option<(u16, u16)>,
}

/// Find in the transcript: the query, whether keys go to it, and the match being shown,
/// counted from the bottom (0 = the newest), moved to on the next frame when `jump` is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Find {
    pub query: String,
    pub editing: bool,
    pub current: usize,
    pub jump: bool,
    /// Matches on the last frame (shown as `current + 1 / total`).
    pub total: usize,
}

impl ViewState {
    pub fn new(mode: Mode) -> Self {
        ViewState {
            mode,
            focus: None,
            scroll: 0,
            bindings: Vec::new(),
            toasts: Vec::new(),
            expand_all: false,
            overlay_blur: None,
            answer_key: Chord::parse("f2").map(|c| (c, "f2".to_owned())),
            offered: None,
            settling: None,
            overlay_hit: None,
            shown_focus: None,
            follow_keys: false,
            seen_top: None,
            hits: Vec::new(),
            scroll_hits: Vec::new(),
            link_hits: Vec::new(),
            doc_scroll: std::collections::HashMap::new(),
            pane_hits: Vec::new(),
            pane_scroll: std::collections::HashMap::new(),
            drag: None,
            divider_click: None,
            head_rows: Vec::new(),
            head_area: ratatui::layout::Rect::default(),
            bottom_rows: Vec::new(),
            bottom_area: ratatui::layout::Rect::default(),
            main_area: ratatui::layout::Rect::default(),
            doc_rows: Vec::new(),
            control_rows: Vec::new(),
            shown: crate::model::TRANSCRIPT,
            anchor: None,
            unseen: 0,
            screen_width: 80,
            screen_height: 24,
            hover: None,
            link_hover: None,
            nav: None,
            selection: None,
            surfaces: Vec::new(),
            last_click: None,
            pressed: false,
            hold: None,
            follow_top: None,
            copied: None,
            layouts: HashMap::new(),
            whole: false,
            unfinished: false,
            find: None,
            find_caret: None,
        }
    }

    /// Notes the top overlay: when it changed (opened, closed, or a child closed over it), the
    /// new top has the keys.
    pub fn track_overlay(&mut self, top: Option<NodeId>) {
        if top != self.seen_top {
            self.seen_top = top;
            self.overlay_blur = None;
        }
    }

    /// Notes which held dialog the frame being drawn at `now` offers.
    pub(crate) fn track_held(&mut self, m: &crate::model::Model, now: Instant) {
        let next = m.held().next();
        if next != self.offered.map(|(id, _)| id) {
            self.offered = next.map(|id| (id, now));
        }
    }

    /// Overlay `id` takes no input for `time` once it is on screen.
    pub fn settle(&mut self, id: NodeId, time: Duration) {
        self.settling = Some((id, time, None));
    }

    /// Notes when the settling overlay is first drawn, by the frame being drawn at `now`.
    pub(crate) fn track_settling(&mut self, now: Instant) {
        if let Some((id, _, since)) = &mut self.settling {
            if self.seen_top == Some(*id) {
                since.get_or_insert(now);
            }
        }
    }

    /// Whether the overlay on top takes no input yet.
    pub(crate) fn settles(&self) -> bool {
        self.settling.is_some_and(|(id, time, since)| {
            self.seen_top == Some(id) && since.is_none_or(|at| at.elapsed() < time)
        })
    }

    /// Shows a toast below the others, or in the place of the one with its key.
    pub fn notify(&mut self, toast: Toast) {
        let same = |t: &&mut Toast| t.key.is_some() && t.key == toast.key;
        match self.toasts.iter_mut().find(same) {
            Some(shown) => *shown = toast,
            None => self.toasts.push(toast),
        }
    }

    /// Drops expired toasts; returns whether any were dropped.
    pub fn expire_toasts(&mut self, now: Instant) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.until > now);
        self.toasts.len() != before
    }
}
