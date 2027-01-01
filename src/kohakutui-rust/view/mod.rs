//! View stage: turns the model into lines and frames, and turns keys into semantic events
//! (design §6.3, §6.5, §7). View state (mode, focus, scroll, toasts, which folded cells are
//! open) never reaches Python.

mod about;
mod chord;
mod commands;
mod doc;
mod flush;
mod frame;
mod inline;
mod input;
mod keys;
mod notices;
mod place;
mod render;
mod rows;
mod seen;
mod select;
#[cfg(test)]
mod tests;

use std::any::Any;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ratatui::layout::Rect;

use crate::model::{Model, BOTTOM, LIVE, TRANSCRIPT};
use crate::proto::{Event, Level, Mode, NodeId};
use crate::widgets::Hints;

pub use chord::Chord;
#[cfg(feature = "python")]
pub(crate) use commands::{sequence, Now, When, OWN};
pub(crate) use commands::{Command, Commands, Own};
pub use flush::{flush_all, take_flushable, Backlog};
pub use frame::{fullscreen, hover_link, link_hits};
pub use inline::{inline, Screen};
pub use input::{handle_input, handle_mouse, run, Outcome};
pub use keys::input_target;
pub(crate) use place::Layouts;
pub(crate) use seen::{take, Seen};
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

    /// Brings node `id` into view on the next frame, and of a list the row its cursor is on.
    pub(crate) fn bring(&mut self, m: &mut Model, id: NodeId) {
        if let Some(node) = m.node_mut(id) {
            node.comp.reveal();
        }
        m.bump(id);
        self.revealing = Some(id);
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

    /// The view of a document, or of an area or pane with its own children.
    pub(crate) fn view(&mut self, id: NodeId) -> &mut doc::View {
        self.views.entry(id).or_insert_with(|| doc::View::new(id))
    }

    /// The views on the last full-screen frame, each with its area or side pane.
    pub(crate) fn on_screen(&self) -> impl Iterator<Item = (NodeId, &doc::View)> {
        let kept = |(area, id): &(NodeId, NodeId)| Some((*area, self.views.get(id)?));
        self.drawn.iter().filter_map(kept)
    }

    /// The area whose text is at a place of the screen.
    pub(crate) fn area_at(&self, at: (u16, u16)) -> Option<NodeId> {
        let mut views = self.on_screen();
        let under = views.find(|(_, v)| v.area.contains(at.into()));
        under.map(|(area, _)| area)
    }

    /// Nodes are drawn otherwise from now on (another theme, language or kind of links).
    pub(crate) fn restyle(&mut self) {
        for view in self.views.values_mut() {
            view.laid.restyle();
        }
    }

    /// Gives `area` the keys, and opens it when it is closed.
    pub(crate) fn enter(&mut self, area: NodeId) {
        if let Some(key) = self
            .placed
            .area(area)
            .filter(|p| p.strip)
            .and_then(|p| p.folds.clone())
        {
            self.changed.change(&key, |held| held.folded = Some(false));
        }
        self.focus_on(area);
    }

    /// Closes what folds with `area` in every layout, or opens it.
    pub(crate) fn fold(&mut self, area: NodeId, closed: bool) {
        let keys = self.layout.as_ref().map(|l| l.folding(area));
        self.changed.fold(area, &keys.unwrap_or_default(), closed);
    }

    /// The keys that work now, for the lines that show them.
    pub(crate) fn show_hints(&self, m: &mut Model) {
        let ids: Vec<NodeId> = m.hints().collect();
        if ids.is_empty() {
            return;
        }
        let entries = self
            .commands
            .hints(&commands::Now::new(m, self, input_target(m, self)));
        for id in ids {
            let comp = m.node_mut(id).map(|n| &mut *n.comp as &mut dyn Any);
            let hints = comp.and_then(|c| c.downcast_mut::<Hints>());
            if hints.is_some_and(|h| h.show(entries.clone())) {
                m.bump(id);
            }
        }
    }

    /// The areas of an application's layout that have another size than it was told, or came
    /// or went.
    pub(crate) fn area_events(&mut self, m: &Model) -> Vec<Event> {
        if self.layout.is_none() || self.drag.is_some() {
            return Vec::new();
        }
        let ours = |id: &NodeId| *id == TRANSCRIPT || m.is_area(*id);
        let mut now = self.placed.sizes();
        now.retain(|id, _| ours(id));
        let was = std::mem::replace(&mut self.told, now);
        let by_user = std::mem::take(&mut self.by_user);
        let mut ids: Vec<NodeId> = was.keys().chain(self.told.keys()).copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|id| m.contains(*id) && was.get(id) != self.told.get(id));
        ids.into_iter()
            .map(|id| {
                let size = self.told.get(&id).copied();
                let (columns, rows, folded) = size.unwrap_or_default();
                let shown = size.is_some() && !folded;
                let all = self.placed.area(id).map(|p| p.all).filter(|_| shown);
                let (width, height) = all.map_or((0, 0), |r| (r.width, r.height));
                let by_user = by_user.contains(&id);
                Event::Area { id, columns, rows, width, height, shown, folded, by_user }
            })
            .collect()
    }

    /// Ends a text selection.
    pub(crate) fn deselect(&mut self) {
        select::clear(self);
    }

    /// The layout for the window as it is, None while the application has none of its own.
    pub(crate) fn own_layout(&self, m: &Model) -> Option<place::Item> {
        let item = self.layout.as_ref()?.at(self.screen_width)?;
        Some(item.with_chat(&place::chat(m, self.screen_width)))
    }

    /// The areas of that layout, whether shown now or behind another one; None without one: a
    /// chat has every region.
    pub(crate) fn areas(&self, m: &Model) -> Option<Vec<NodeId>> {
        if self.mode == Mode::Inline {
            return Some(vec![TRANSCRIPT, LIVE, BOTTOM]);
        }
        let there = self
            .own_layout(m)?
            .there((self.screen_width, self.screen_height));
        Some(there.map_or(Vec::new(), |t| t.leaves()))
    }

    /// Whether `area` was on the last frame; without a layout of the application every region
    /// counts as shown.
    pub(crate) fn shows(&self, area: NodeId) -> bool {
        self.layout.is_none() || self.placed.shows(area)
    }

    /// The area that keys act on which no control uses: the named one that has the keys, else
    /// the transcript, else the one that had them last. One that stands beside them comes last.
    pub(crate) fn active(&self, m: &Model) -> NodeId {
        let keys = keys::input_target(m, self).and_then(|t| m.area_of(t));
        let named = |a: &NodeId| m.is_area(*a) && self.placed.shows(*a);
        let aside = |a: NodeId| self.placed.area(a).is_some_and(|p| p.leaf.aside);
        let main = |a: &NodeId| named(a) && !aside(*a);
        if let Some(area) = keys.filter(main) {
            return area;
        }
        if self.shows(TRANSCRIPT) {
            return TRANSCRIPT;
        }
        let last = self.recent.iter().copied().find(main);
        let drawn = || self.placed.areas.iter().map(|p| p.leaf.id);
        let first = last.or_else(|| drawn().find(main));
        first.or(keys.filter(named)).unwrap_or(TRANSCRIPT)
    }

    /// The view those keys scroll.
    pub(crate) fn active_view(&mut self, m: &Model) -> &mut doc::View {
        let area = self.active(m);
        self.view(m.shown_in(area))
    }

    /// Notes which area has the keys, and where in it, when the user or the application gave
    /// them to it.
    pub(crate) fn track_keys(&mut self, m: &Model, target: Option<NodeId>) {
        let Some(target) = target.filter(|_| self.focus.is_some()) else {
            return;
        };
        let Some(area) = m.area_of(target) else {
            return;
        };
        self.recent.retain(|a| *a != area && m.contains(*a));
        self.recent.insert(0, area);
        if target != area {
            self.last_in.retain(|a, _| m.contains(*a));
            self.last_in.insert(area, target);
        }
    }

    /// Where every area shows another document than on the last frame, the old one keeps how far
    /// it is scrolled for later; navigation, selection and a focus left in it end.
    pub(crate) fn follow_docs(&mut self, m: &Model) {
        let areas: Vec<NodeId> = m.documents().map(|(area, _)| area).collect();
        let known = self.shown.keys().copied().filter(|a| !areas.contains(a));
        let gone: Vec<NodeId> = known.collect();
        for area in areas.into_iter().chain(gone) {
            let now = m.shown_in(area);
            let was = self.shown.insert(area, now).unwrap_or(area);
            if was == now {
                continue;
            }
            if let Some(view) = self.views.get_mut(&was) {
                view.leave();
            }
            let left = |id: &NodeId| m.doc_of(*id).is_some() && m.area_of(*id).is_none();
            self.nav = None;
            self.selection = None;
            self.focus = self.focus.filter(|f| !left(f));
        }
        self.shown.retain(|area, _| m.contains(*area));
        self.views.retain(|id, _| m.contains(*id));
    }
}

/// Engine-local presentation state.
#[derive(Debug)]
pub struct ViewState {
    pub mode: Mode,
    pub focus: Option<NodeId>,
    pub bindings: Vec<(Chord, String)>,
    /// The table of commands, with the flags their conditions name.
    pub(crate) commands: Commands,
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
    /// The node the application wants to be seen on the next frame.
    pub(crate) revealing: Option<NodeId>,
    /// The top overlay when last seen; a change clears `overlay_blur`.
    seen_top: Option<NodeId>,
    /// What of the overlays the user has seen.
    pub(crate) seen: Seen,
    /// The application's layouts of the full screen; None: the one of a chat.
    pub(crate) layout: Option<Layouts>,
    /// What the user made of the sizes in them.
    pub(crate) changed: place::Changed,
    /// Where everything was on the last full-screen frame.
    pub(crate) placed: place::Placed,
    /// Areas, the one that had the keys last first, and what had them in each.
    pub(crate) recent: Vec<NodeId>,
    pub(crate) last_in: HashMap<NodeId, NodeId>,
    /// Areas the user resized, folded or opened since the last frame, and what the application
    /// was told of each: (columns, rows, folded).
    pub(crate) by_user: Vec<NodeId>,
    pub(crate) told: HashMap<NodeId, (u16, u16, bool)>,
    /// Every document, area and pane that was drawn, and what each area showed.
    pub(crate) views: HashMap<NodeId, doc::View>,
    pub(crate) shown: HashMap<NodeId, NodeId>,
    /// The views on the last full-screen frame: (area, document or the area itself).
    pub(crate) drawn: Vec<(NodeId, NodeId)>,
    /// Full screen: where linked cells were drawn, as (row, first col, end col, link id).
    pub(crate) link_hits: Vec<(u16, u16, u16, u32)>,
    /// A line between two areas being dragged, and the last press on one (for double-clicks).
    pub(crate) drag: Option<input::Drag>,
    pub(crate) divider_click: Option<(NodeId, Instant)>,
    /// The head row's children as drawn: (row, rows, node, first row shown), and its left edge.
    pub(crate) head_rows: Vec<(u16, u16, NodeId, u16)>,
    pub(crate) head_area: Rect,
    /// The bottom region as drawn in full screen (clicks focus what is under them).
    pub(crate) bottom_rows: Vec<(u16, u16, NodeId, u16)>,
    pub(crate) bottom_area: Rect,
    /// The screen size on the last full-screen frame.
    pub(crate) screen_width: u16,
    pub(crate) screen_height: u16,
    /// The header under the mouse pointer (full screen).
    pub(crate) hover: Option<NodeId>,
    /// The link under the pointer (full screen), drawn highlighted.
    pub(crate) link_hover: Option<u32>,
    /// The header focused in navigation (ctrl+↑ in full screen); keys go to it.
    pub(crate) nav: Option<NodeId>,
    /// Full-screen text selection (see `select`), the areas it can start in as drawn on the
    /// last frame, and the last click.
    pub(crate) selection: Option<select::Selection>,
    pub(crate) surfaces: Vec<select::Drawn>,
    pub(crate) last_click: Option<select::LastClick>,
    /// The click just given to a node did something there.
    pub(crate) pressed: bool,
    /// Selected text waiting for the engine to put it on the clipboard.
    pub(crate) copied: Option<String>,
    /// The next frame lays every view out as a whole, however long that takes.
    pub(crate) whole: bool,
    /// The last frame left some of that to the next ones.
    pub(crate) unfinished: bool,
    /// Full screen: find (ctrl+f).
    pub(crate) find: Option<Find>,
    /// Where the find bar's caret was drawn on the last frame.
    pub(crate) find_caret: Option<(u16, u16)>,
}

/// Find in what an area shows: the query, whether keys go to it, and the match being shown,
/// counted from the bottom (0 = the newest), moved to on the next frame when `jump` is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Find {
    pub area: NodeId,
    pub query: String,
    pub editing: bool,
    pub current: usize,
    pub jump: bool,
    /// Matches on the last frame (shown as `current + 1 / total`).
    pub total: usize,
}

impl Find {
    /// Another character of what is looked for.
    pub fn looks_for(&mut self, c: char) {
        self.query.push(c);
        (self.current, self.jump) = (0, true);
    }

    /// A paste goes into it as its first line with something in it.
    pub fn pasted(&mut self, text: &str) {
        let line = text.lines().map(str::trim).find(|l| !l.is_empty());
        for c in line.unwrap_or_default().chars() {
            self.looks_for(if c.is_control() { ' ' } else { c });
        }
    }
}

impl ViewState {
    pub fn new(mode: Mode) -> Self {
        ViewState {
            mode,
            focus: None,
            bindings: Vec::new(),
            commands: Commands::default(),
            toasts: Vec::new(),
            expand_all: false,
            overlay_blur: None,
            answer_key: Chord::parse("f2").map(|c| (c, "f2".to_owned())),
            offered: None,
            settling: None,
            overlay_hit: None,
            shown_focus: None,
            follow_keys: false,
            revealing: None,
            seen_top: None,
            seen: Seen::new(),
            layout: None,
            changed: place::Changed::default(),
            placed: place::Placed::default(),
            recent: Vec::new(),
            last_in: HashMap::new(),
            by_user: Vec::new(),
            told: HashMap::new(),
            views: HashMap::new(),
            shown: HashMap::new(),
            drawn: Vec::new(),
            link_hits: Vec::new(),
            drag: None,
            divider_click: None,
            head_rows: Vec::new(),
            head_area: Rect::default(),
            bottom_rows: Vec::new(),
            bottom_area: Rect::default(),
            screen_width: 80,
            screen_height: 24,
            hover: None,
            link_hover: None,
            nav: None,
            selection: None,
            surfaces: Vec::new(),
            last_click: None,
            pressed: false,
            copied: None,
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
    pub(crate) fn track_held(&mut self, m: &Model, now: Instant) {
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
