//! Mouse text selection in full screen.
//!
//! A press picks a surface (a view, the input, a dialog …) and a place in its
//! text; moving selects from there, and the selection stays inside that surface. Its ends are
//! kept as places in the text (node, line, column), so scrolling, streaming and text the screen
//! does not show are all part of it. Each frame every surface is handed over with its whole text
//! (`paint`): the selected part is drawn reversed and, when a copy was asked for, read back as
//! source text (`text::source`).
//!
//! What a press hits acts on the release, and only when nothing was selected.

#[cfg(test)]
mod tests;

use std::ops::Range;
use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;

use crate::model::Model;
use crate::proto::{Event, Mode, NodeId};
use crate::text::display_width;
use crate::text::source::{self, Glyph, Row};
use crate::view::doc::{Keep, View};
use crate::view::inline::docked_overlay;
use crate::view::input::{act, header_at, on_dialog, pressable};
use crate::view::render::foldable;
use crate::view::ViewState;

/// Presses this close together at one place select a word, then a line.
const MULTI_CLICK: Duration = Duration::from_millis(400);
/// A release this soon after the press and one column away is still a click.
const SLIP: Duration = Duration::from_millis(250);
/// Lines a wheel step scrolls during a drag, and the most one autoscroll step does.
const WHEEL: usize = 3;
const FASTEST: usize = 6;

/// An area whose text is selected on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// A document, an area or a side pane.
    View(NodeId),
    /// Panel content that is not a pane.
    Panel,
    /// Notices and live rows between the transcript and the input.
    Notes,
    /// The input region, or the dialog docked in its place.
    Bottom,
    Overlay(NodeId),
}

/// The text of a surface, by line.
pub(crate) trait Text {
    fn count(&self) -> usize;
    /// Line `line` read back as source text.
    fn row(&mut self, line: usize) -> Row;
    /// The nodes with a line in `shown`, each with its first line.
    fn starts(&self, shown: Range<usize>) -> Vec<(usize, NodeId)>;
    /// The line that is number `line` in `node`, or that node's last one.
    fn line_of(&self, node: NodeId, line: usize) -> Option<usize>;
}

/// The text of a surface whose lines are all at hand, with the first line of each node.
pub(crate) struct Whole<'a> {
    pub lines: &'a [Line<'static>],
    pub starts: Vec<(usize, NodeId)>,
}

impl Text for Whole<'_> {
    fn count(&self) -> usize {
        self.lines.len()
    }

    fn row(&mut self, line: usize) -> Row {
        self.lines.get(line).map_or_else(Row::default, Row::read)
    }

    fn starts(&self, _shown: Range<usize>) -> Vec<(usize, NodeId)> {
        self.starts.clone()
    }

    fn line_of(&self, node: NodeId, line: usize) -> Option<usize> {
        let i = self.starts.iter().position(|(_, n)| *n == node)?;
        let count = self.lines.len();
        let end = self.starts.get(i + 1).map_or(count, |(at, _)| *at);
        let line = (self.starts[i].0 + line).min(end.saturating_sub(1));
        (line < count).then_some(line)
    }
}

/// A surface as drawn on the last frame.
#[derive(Debug, Clone)]
pub(crate) struct Drawn {
    surface: Surface,
    area: Rect,
    /// The first line shown, of `count`.
    top: usize,
    count: usize,
    /// The first line of each node in view, in order.
    starts: Vec<(usize, NodeId)>,
    /// Rows that show something else over the text.
    covered: Vec<u16>,
}

/// A place in a surface's text: a line of `node` (of the surface without one), and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    node: Option<NodeId>,
    line: usize,
    col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Line,
}

/// The press that may become a selection or, released in place, a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Press {
    at: (u16, u16),
    since: Instant,
    /// The dialog on top, and whether this press was away from it and closed it.
    dialog: Option<NodeId>,
    closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    surface: Surface,
    /// The surface's width: another one wraps the text elsewhere, and ends the selection.
    width: u16,
    anchor: Point,
    head: Point,
    unit: Unit,
    press: Press,
    pointer: (u16, u16),
    /// The button is down.
    held: bool,
    moved: bool,
    /// The view moved under the pointer: the next frame puts the head where it is.
    follow: bool,
    /// The next frame reads the text out.
    copy: bool,
    /// That copy was the last thing asked of it: it ends with the next frame.
    ending: bool,
}

impl Selection {
    fn visible(&self) -> bool {
        self.moved || self.unit != Unit::Char
    }
}

/// The last click, for double and triple ones.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LastClick {
    at: (u16, u16),
    since: Instant,
    count: u8,
    /// It pressed something: the next one presses again instead of selecting.
    used: bool,
}

/// The line `line` of a surface as a place in it.
fn place(starts: &[(usize, NodeId)], line: usize, col: usize) -> Point {
    match starts.iter().rev().find(|(at, _)| *at <= line) {
        Some(&(at, id)) => Point { node: Some(id), line: line - at, col },
        None => Point { node: None, line, col },
    }
}

/// The surface line of a place; None when its node or line is gone.
fn line_of(text: &dyn Text, p: &Point) -> Option<usize> {
    match p.node {
        Some(id) => text.line_of(id, p.line),
        None => (p.line < text.count()).then_some(p.line),
    }
}

impl Drawn {
    /// The place under `(col, row)`, moved inside the area; past the text it is the text's end.
    fn at(&self, (col, row): (u16, u16)) -> Point {
        let a = self.area;
        let y = row.clamp(a.y, a.bottom().saturating_sub(1).max(a.y)) - a.y;
        let x = col.clamp(a.x, a.right().saturating_sub(1).max(a.x)) - a.x;
        let line = self.top + usize::from(y);
        if line >= self.count {
            return place(&self.starts, self.count.saturating_sub(1), usize::from(a.width));
        }
        place(&self.starts, line, usize::from(x))
    }

    fn contains(&self, col: u16, row: u16) -> bool {
        self.count > 0 && self.area.contains((col, row).into()) && !self.covered.contains(&row)
    }
}

fn drawn(vs: &ViewState, surface: Surface) -> Option<&Drawn> {
    vs.surfaces.iter().find(|d| d.surface == surface)
}

/// Whether text is selected (a press alone selects nothing).
pub(crate) fn active(vs: &ViewState) -> bool {
    vs.selection.is_some_and(|s| s.visible() && !s.ending)
}

/// Whether the surface the selection is in was drawn on this frame (true without one).
pub(crate) fn drawn_now(vs: &ViewState) -> bool {
    vs.selection
        .is_none_or(|s| vs.surfaces.iter().any(|d| d.surface == s.surface))
}

/// Whether the next frame reads the selected text of `surface` out.
pub(crate) fn copies(vs: &ViewState, surface: Surface) -> bool {
    vs.selection.is_some_and(|s| s.copy && s.surface == surface)
}

/// Asks the next frame to copy the selected text again, and ends the selection.
pub(crate) fn copy_and_end(vs: &mut ViewState) {
    if let Some(sel) = vs.selection.as_mut() {
        (sel.held, sel.copy, sel.ending) = (false, true, true);
    }
}

/// Ends a selection of the input region's text, which is about to change.
pub(crate) fn typed(vs: &mut ViewState) {
    if vs.selection.is_some_and(|s| s.surface == Surface::Bottom) {
        clear(vs);
    }
}

/// Ends the selection; views it kept from following do again, unless the user scrolled.
pub(crate) fn clear(vs: &mut ViewState) {
    vs.selection = None;
    follow(vs);
}

/// Lets the views held after a click follow again, once no second click can come; true when one
/// moved. The text stays under the pointer until then.
pub fn settle(vs: &mut ViewState) -> bool {
    let waiting = |c: LastClick| c.since.elapsed() <= MULTI_CLICK;
    let held = vs.views.values().any(|v| v.hold.is_some());
    if vs.selection.is_some() || !held || vs.last_click.is_some_and(waiting) {
        return false;
    }
    follow(vs);
    true
}

fn follow(vs: &mut ViewState) {
    vs.views.values_mut().for_each(View::let_go);
}

/// A mouse event of a selection: a press that may start one, or anything while the button is
/// down. None: not its business.
pub(crate) fn mouse(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    at: (u16, u16),
    events: &mut Vec<Event>,
) -> Option<bool> {
    if vs.mode != Mode::Fullscreen {
        return None;
    }
    if kind == MouseEventKind::Down(MouseButton::Left) {
        // a divider still held here lost its release
        vs.drag = None;
        return Some(press(m, vs, at, events));
    }
    let sel = vs.selection.filter(|s| s.held)?;
    match kind {
        MouseEventKind::Drag(MouseButton::Left) => Some(drag(vs, at)),
        MouseEventKind::Up(MouseButton::Left) => {
            drag(vs, at);
            Some(release(m, vs, events))
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            Some(scroll(vs, sel.surface, kind == MouseEventKind::ScrollUp, WHEEL))
        }
        // moving without a button: the release was lost, outside the window
        MouseEventKind::Moved => {
            match vs.selection.as_mut().filter(|s| s.visible()) {
                Some(s) => (s.held, s.copy) = (false, true),
                None => clear(vs),
            }
            Some(true)
        }
        _ => None,
    }
}

fn press(m: &mut Model, vs: &mut ViewState, at: (u16, u16), events: &mut Vec<Event>) -> bool {
    let (col, row) = at;
    let had = active(vs);
    vs.selection = None;
    let dialog = m.top_overlay();
    // a press away from a dialog closes it (as esc would) and goes on to what it hit, so a
    // dialog never holds the rest of the screen hostage
    let closed = dialog.is_some_and(|top| !on_dialog(m, vs, top, col, row));
    if let Some(top) = dialog.filter(|_| closed) {
        if !m.hold_again(top) {
            events.push(Event::Close { id: top, reason: "escape".into() });
        }
        vs.overlay_blur = None;
    }

    // an open dialog keeps the press to its own content
    let docked = docked_overlay(m).is_some();
    let reachable = |d: &&Drawn| match dialog.filter(|_| !closed) {
        Some(top) => d.surface == Surface::Overlay(top) || (docked && d.surface == Surface::Bottom),
        None => true,
    };
    let hit = vs
        .surfaces
        .iter()
        .filter(reachable)
        .rfind(|d| d.contains(col, row));
    let Some(hit) = hit else {
        // a tab, a divider, a pane's title: nothing to select there, it acts at once
        clear(vs);
        let used = act(m, vs, MouseEventKind::Down(MouseButton::Left), at, closed, events);
        return used || had || closed;
    };
    let now = Instant::now();
    let near = |c: &LastClick| {
        !c.used
            && now.duration_since(c.since) <= MULTI_CLICK
            && c.at.1 == row
            && c.at.0.abs_diff(col) <= 1
    };
    let count = vs.last_click.filter(near).map_or(1, |c| c.count % 3 + 1);
    let point = hit.at(at);
    vs.selection = Some(Selection {
        surface: hit.surface,
        width: hit.area.width,
        anchor: point,
        head: point,
        unit: match count {
            1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        },
        press: Press { at, since: now, dialog, closed },
        pointer: at,
        held: true,
        moved: false,
        follow: false,
        copy: false,
        ending: false,
    });
    vs.last_click = Some(LastClick { at, since: now, count, used: false });
    if count > 1 {
        vs.nav = None;
    }
    // text does not run away from under the pointer while the button is down
    for (_, id) in vs.drawn.clone() {
        let view = vs.view(id);
        if view.manner.keep == Keep::End && view.scroll == 0 && view.hold.is_none() {
            view.hold = Some(0);
        }
    }
    had || closed || count > 1
}

fn drag(vs: &mut ViewState, at: (u16, u16)) -> bool {
    let Some(mut sel) = vs.selection.filter(|s| s.held && s.pointer != at) else {
        return false;
    };
    sel.pointer = at;
    sel.moved = true;
    sel.follow = false;
    if let Some(d) = drawn(vs, sel.surface) {
        sel.head = d.at(at);
    }
    vs.selection = Some(sel);
    true
}

fn release(m: &mut Model, vs: &mut ViewState, events: &mut Vec<Event>) -> bool {
    let Some(mut sel) = vs.selection else {
        return false;
    };
    let (col, row) = sel.press.at;
    let slipped = sel.moved
        && sel.unit == Unit::Char
        && sel.press.since.elapsed() <= SLIP
        && sel.pointer.1 == row
        && sel.pointer.0.abs_diff(col) <= 1
        && pressable(m, vs, sel.press.at);
    if sel.visible() && !slipped {
        sel.held = false;
        sel.copy = true;
        vs.selection = Some(sel);
        return true;
    }

    // a click: what was pressed acts, unless a dialog came or went in between
    vs.selection = None;
    let now = m.top_overlay();
    let same = now == sel.press.dialog || (sel.press.closed && now.is_none());
    if same {
        let before = events.len();
        let folds = header_at(vs, sel.press.at).is_some_and(|id| foldable(m, id));
        vs.pressed = false;
        let press = MouseEventKind::Down(MouseButton::Left);
        act(m, vs, press, sel.press.at, sel.press.closed, events);
        if let Some(c) = vs.last_click.as_mut() {
            c.used = folds || vs.pressed || events.len() > before;
        }
    }
    if vs.last_click.is_none_or(|c| c.used) {
        follow(vs);
    }
    true
}

/// Scrolls the surface under a held selection; the next frame moves its head along.
fn scroll(vs: &mut ViewState, surface: Surface, up: bool, lines: usize) -> bool {
    let Surface::View(id) = surface else {
        return false;
    };
    vs.view(id).by(up, lines);
    if let Some(sel) = vs.selection.as_mut() {
        sel.moved = true;
        sel.follow = true;
    }
    true
}

/// Which way (true: up) and how many lines a drag held at the edge of its surface scrolls it.
/// The edge row itself counts only where the pointer cannot go further.
fn edge(vs: &ViewState) -> Option<(Surface, bool, usize)> {
    let sel = vs.selection.filter(|s| s.held && s.moved)?;
    let d = drawn(vs, sel.surface)?;
    let (a, row) = (d.area, sel.pointer.1);
    let last = vs.screen_height.saturating_sub(1);
    let up = usize::from((a.y + u16::from(a.y == 0)).saturating_sub(row));
    let bottom = a.bottom().saturating_sub(u16::from(a.bottom() > last));
    let down = usize::from((row + 1).saturating_sub(bottom));
    if up > 0 && d.top > 0 {
        return Some((sel.surface, true, up.min(FASTEST)));
    }
    if down > 0 && d.top + usize::from(a.height) < d.count {
        return Some((sel.surface, false, down.min(FASTEST)));
    }
    None
}

/// Whether a drag held at an edge scrolls: the engine then calls `autoscroll` at intervals.
pub fn at_edge(vs: &ViewState) -> bool {
    edge(vs).is_some()
}

/// One step of that; returns whether the view moved.
pub fn autoscroll(vs: &mut ViewState) -> bool {
    match edge(vs) {
        Some((surface, up, lines)) => scroll(vs, surface, up, lines),
        None => false,
    }
}

/// Records the surface whose text is shown from line `top` in `area`, and draws the selection
/// in it.
pub(crate) fn paint(
    vs: &mut ViewState,
    surface: Surface,
    text: &mut dyn Text,
    area: Rect,
    top: usize,
    buf: &mut Buffer,
) {
    let area = area.intersection(buf.area);
    let starts = text.starts(top..top + usize::from(area.height));
    let hit = Drawn { surface, area, top, count: text.count(), starts, covered: Vec::new() };
    if let Some(sel) = vs.selection.filter(|s| s.surface == surface) {
        vs.selection = draw(sel, &hit, text, buf, &mut vs.copied);
        if vs.selection.is_none() {
            clear(vs);
        }
    }
    vs.surfaces.push(hit);
}

/// Clears row `y` of a view for a note drawn over it: no selection starts there.
pub(crate) fn cover(vs: &mut ViewState, surface: Surface, main: Rect, y: u16, buf: &mut Buffer) {
    for x in main.x..main.right() {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.reset();
        }
    }
    if let Some(d) = vs.surfaces.iter_mut().find(|d| d.surface == surface) {
        d.covered.push(y);
    }
}

/// No selection starts on row `y` in what is drawn so far.
pub(crate) fn covered_row(vs: &mut ViewState, y: u16) {
    vs.surfaces.iter_mut().for_each(|d| d.covered.push(y));
}

/// Draws `sel`; None when it ended, or what it covered is gone.
fn draw(
    mut sel: Selection,
    hit: &Drawn,
    text: &mut dyn Text,
    buf: &mut Buffer,
    copied: &mut Option<String>,
) -> Option<Selection> {
    if sel.width != hit.area.width {
        return None;
    }
    if sel.follow && sel.held {
        sel.head = hit.at(sel.pointer);
    }
    let find = |p: &Point| Some((line_of(text, p)?, p.col));
    let (anchor, head) = (find(&sel.anchor)?, find(&sel.head)?);
    if !sel.visible() {
        return Some(sel);
    }
    let range = covered(text, anchor, head, sel.unit);

    if std::mem::take(&mut sel.copy) {
        let rows: Vec<Row> = (range.first..=range.last).map(|i| text.row(i)).collect();
        let source = source::text(&rows, range.from, range.to);
        if source.trim().is_empty() {
            return None;
        }
        *copied = Some(source);
    }
    if sel.ending {
        return None;
    }

    let shown = hit.top..(hit.top + usize::from(hit.area.height)).min(hit.count);
    for i in shown {
        let Some((from, to)) = range.columns(i) else {
            continue;
        };
        let y = hit.area.y + (i - hit.top) as u16;
        for g in text.row(i).within(from, to) {
            for x in g.x..(g.x + g.width).min(usize::from(hit.area.width)) {
                let cell = &mut buf[(hit.area.x + x as u16, y)];
                cell.set_style(cell.style().add_modifier(Modifier::REVERSED));
            }
        }
    }
    Some(sel)
}

/// Selected text: from column `from` of line `first` to column `to` (exclusive) of line `last`.
struct Covered {
    first: usize,
    from: usize,
    last: usize,
    to: usize,
}

impl Covered {
    /// The columns selected on line `i`.
    fn columns(&self, i: usize) -> Option<(usize, usize)> {
        let from = if i == self.first { self.from } else { 0 };
        let to = if i == self.last { self.to } else { usize::MAX };
        (self.first..=self.last).contains(&i).then_some((from, to))
    }
}

/// What a selection between two places covers, both included, in whole `unit`s.
fn covered(text: &mut dyn Text, a: (usize, usize), b: (usize, usize), unit: Unit) -> Covered {
    let mut grown = |p: (usize, usize)| match unit {
        Unit::Char => (p, (p.0, p.1 + 1)),
        Unit::Word => word(text, p).unwrap_or((p, (p.0, p.1 + 1))),
        Unit::Line => {
            let (lo, hi) = logical(text, p.0);
            ((lo, 0), (hi, usize::MAX))
        }
    };
    let ((a0, a1), (b0, b1)) = (grown(a), grown(b));
    let (start, end) = (a0.min(b0), a1.max(b1));
    Covered { first: start.0, from: start.1, last: end.0, to: end.1 }
}

/// The rows the source line drawn on row `line` was wrapped over.
fn logical(text: &mut dyn Text, line: usize) -> (usize, usize) {
    let count = text.count();
    let mut goes_on = |i: usize| text.row(i).wrapped.is_some();
    let lo = (0..line).rev().take_while(|&i| goes_on(i)).last();
    let mut hi = line;
    while hi + 1 < count && goes_on(hi) {
        hi += 1;
    }
    (lo.unwrap_or(line), hi)
}

/// What a double click takes together: a run of CJK text, or a word with the characters of
/// paths, URLs and options.
fn class(glyph: &Glyph) -> u8 {
    let c = glyph.text.chars().next().unwrap_or(' ');
    let wide = display_width(&glyph.text) > 1;
    match c {
        _ if wide && c.is_alphanumeric() => 1,
        _ if c.is_alphanumeric() || "_-./\\~:@%+#=?&$".contains(c) => 2,
        _ => 0,
    }
}

/// The word at a place, also over a wrapped line's break, as its start and exclusive end.
#[allow(clippy::type_complexity)]
fn word(text: &mut dyn Text, at: (usize, usize)) -> Option<((usize, usize), (usize, usize))> {
    let (lo, hi) = logical(text, at.0);
    // (row, glyph), None where the source has a space the wrap dropped
    let mut run: Vec<Option<(usize, Glyph)>> = Vec::new();
    for i in lo..=hi {
        let row = text.row(i);
        run.extend(row.glyphs.into_iter().map(|g| Some((i, g))));
        if row.wrapped.is_some_and(|gap| !gap.is_empty()) {
            run.push(None);
        }
    }
    let here = run.iter().position(|e| {
        e.as_ref()
            .is_some_and(|(i, g)| *i == at.0 && (g.x..g.x + g.width).contains(&at.1))
    })?;
    let of = |i: usize| run[i].as_ref().map_or(0, |(_, g)| class(g));
    let kind = of(here);
    let (mut start, mut end) = (here, here);
    if kind > 0 {
        while start > 0 && of(start - 1) == kind {
            start -= 1;
        }
        while end + 1 < run.len() && of(end + 1) == kind {
            end += 1;
        }
        // a sentence's punctuation is not part of its last word
        let closes = |i: usize| {
            run[i]
                .as_ref()
                .is_some_and(|(_, g)| ".:?".contains(g.text.as_str()))
        };
        while end > here && closes(end) {
            end -= 1;
        }
    }
    let (first, g0) = run[start].as_ref()?;
    let (last, g1) = run[end].as_ref()?;
    Some(((*first, g0.x), (*last, g1.x + g1.width)))
}
