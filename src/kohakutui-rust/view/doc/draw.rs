//! One frame of a view: which lines are in it, and what is drawn over them.

use std::ops::Range;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::measure::Budget;
use super::{Entry, Keep, Laid, Manner, View};
use crate::model::Model;
use crate::proto::NodeId;
use crate::text::source::Row;
use crate::text::words::{fill, word};
use crate::text::{display_width, theme};
use crate::view::render::first_control;
use crate::view::rows;
use crate::view::select::{self, Surface, Text};
use crate::view::{Anchor, Find, Reveal, ViewState};
use crate::widgets::{Cell, Ctx};

/// Entries this many views above and below the screen keep their lines.
const NEAR: usize = 2;

/// Which view is drawn, where, and what of it comes into view.
#[derive(Clone, Copy)]
pub(crate) struct Asked<'a> {
    /// The area it is in, and the document, or the area itself, that is shown there.
    pub area: NodeId,
    pub doc: NodeId,
    pub main: Rect,
    pub manner: Manner,
    pub ctx: &'a Ctx,
    /// The node that comes into view, as far as `reveal` says.
    pub bring: Option<NodeId>,
    pub reveal: Reveal,
}

/// Draws a view; returns the caret when a node directly in it shows one.
pub(crate) fn draw(
    m: &Model,
    vs: &mut ViewState,
    buf: &mut Buffer,
    asked: Asked,
) -> Option<(u16, u16)> {
    let mut v = vs.views.remove(&asked.doc);
    let mut v = v.take().unwrap_or_else(|| View::new(asked.doc));
    v.manner = asked.manner;
    let caret = Frame { m, vs, v: &mut v, buf, asked, main: asked.main }.draw();
    vs.unfinished |= v.laid.unfinished();
    vs.views.insert(asked.doc, v);
    caret
}

struct Frame<'a> {
    m: &'a Model,
    vs: &'a mut ViewState,
    v: &'a mut View,
    buf: &'a mut Buffer,
    asked: Asked<'a>,
    main: Rect,
}

impl Frame<'_> {
    fn draw(&mut self) -> Option<(u16, u16)> {
        let pin = self.catch_up();
        let pin = self.aim(pin);
        let view = self.settle(pin);
        let nav = self.nav().and_then(|n| self.v.laid.head(self.m, n));

        self.text(&view);
        self.targets(&view);
        self.notes(&view, nav);

        let h = usize::from(self.main.height);
        let near = view.start.saturating_sub(h * NEAR)..view.end + h * NEAR;
        let asked = self.asked_above(view.start).map(|(_, i)| i);
        self.v.laid.release(self.m, near, asked);
        self.caret(&view)
    }

    /// The end of the view stays where it is while the user has not scrolled.
    fn follows(&self) -> bool {
        self.v.manner.keep == Keep::End
    }

    /// The picked cell, when it is in this view.
    fn nav(&self) -> Option<NodeId> {
        self.vs.nav.filter(|n| self.m.is_within(*n, self.asked.doc))
    }

    /// Find, when it looks through this view.
    fn find(&self) -> Option<&Find> {
        self.vs.find.as_ref().filter(|f| f.area == self.asked.area)
    }

    /// The question that stands over line `line`, where views show it.
    fn asked_above(&self, line: usize) -> Option<(usize, usize)> {
        let laid = self.v.manner.notes.then_some(&self.v.laid)?;
        laid.asked_above(line)
    }

    /// Follows the model, measures and searches. A view that is scrolled up stays where it is
    /// over what changed; returns the entry that holds it.
    fn catch_up(&mut self) -> Option<usize> {
        let (m, ask, follows) = (self.m, self.asked, self.follows());
        let query = self.find().map(|f| f.query.clone());
        let copies = select::copies(self.vs, Surface::View(ask.doc));
        let whole = self.vs.whole || copies || ask.manner.keep == Keep::Number;
        let expand_all = self.vs.expand_all;
        let v = &mut *self.v;
        let held = v.anchor.filter(|_| !follows || v.scroll > 0);
        let held = held.map(|a| a.node);
        let before = held
            .and_then(|id| v.laid.place_of(id))
            .map(|i| v.laid.to_end(i));

        v.laid
            .follow(m, ask.manner, self.main.width, expand_all, ask.ctx);
        v.laid.find(query.as_deref());
        let mut budget = Budget::new(whole);
        v.laid.measure_on(m, &mut budget);
        v.laid.find_on(m, &mut budget);
        v.laid.place();

        let i = held.and_then(|id| v.laid.place_of(id))?;
        if v.anchor.is_some_and(|a| a.scroll != v.scroll) {
            // the user scrolled: from where the view was, not from where it is after the changes
            v.anchor = None;
            if let Some(before) = before {
                v.scroll = shifted(v.scroll, before, v.laid.to_end(i), follows);
            }
        }
        Some(i)
    }

    /// Decides where the view goes: its scroll, and the entry whose place on screen stays
    /// whatever is measured from here on.
    fn aim(&mut self, held: Option<usize>) -> Option<usize> {
        let (m, follows) = (self.m, self.follows());
        let (target, reveal) = (self.asked.bring, self.asked.reveal);
        let h = usize::from(self.main.height);
        let mut pin = held;
        // follow: scrolled up, the line at the top of the view stays there whatever changes
        // below or around it (new lines, a re-wrap, a fold), until the user scrolls; messages
        // that arrive meanwhile below it are counted
        if let Some(i) = hold_still(self.v, h) {
            pin = Some(i);
        }
        let v = &mut *self.v;
        let line = match v.manner.keep {
            Keep::Number => Some(v.top),
            Keep::Place if v.at_top => Some(0),
            _ => None,
        };
        if let Some(line) = line {
            v.scroll = v.laid.total.saturating_sub(line.saturating_add(h));
        }
        let fixed = line.map(|_| v.scroll);
        let away = !follows || v.scroll > 0;
        match v.anchor.filter(|a| away && v.scroll == a.scroll) {
            Some(a) => {
                if let Some(i) = v.laid.place_of(a.node) {
                    let top = (v.laid.entries[i].start + a.offset).min(v.laid.total);
                    // 0 would follow again, which is right only while a selection holds the view
                    let least = usize::from(follows && v.hold.is_none());
                    v.scroll = v.laid.total.saturating_sub(top + h).max(least);
                    v.unseen += v.laid.below(i).saturating_sub(a.below);
                    pin = Some(i);
                }
            }
            None if v.scroll == 0 => v.unseen = 0,
            None => {}
        }
        v.anchor = None;

        // the header focused by keyboard navigation stays in view; a removed one ends navigation
        let picked = self.nav();
        let nav = picked.and_then(|n| self.v.laid.head(m, n));
        self.v.laid.place();
        match nav {
            Some((i, at)) => {
                let line = self.v.laid.entries[i].base() + at;
                // clear of a sticky prompt on the first row
                let above = usize::from(self.asked_above(line).is_some() && h > 2);
                let below = self.v.laid.total - line;
                let lowest = (below + above).saturating_sub(h);
                let highest = below.saturating_sub(1).max(lowest);
                let scroll = self.v.scroll.clamp(lowest, highest);
                if scroll != self.v.scroll {
                    (self.v.scroll, pin) = (scroll, Some(i));
                }
            }
            None if picked.is_some() => self.vs.nav = None,
            None => {}
        }

        // find: a jump brings the current match into the middle of the view
        let v = &mut *self.v;
        let area = self.asked.area;
        let total = v.laid.matches();
        if let Some(find) = self.vs.find.as_mut().filter(|f| f.area == area) {
            find.total = total;
            find.current = find.current.min(total.saturating_sub(1));
            if find.jump && (total > 0 || !v.laid.unfinished()) {
                find.jump = false;
                if let Some((i, at)) = v.laid.match_at(find.current) {
                    let line = v.laid.entries[i].base() + at;
                    v.scroll = v.laid.total.saturating_sub(line + 1 + h / 2);
                    self.vs.nav = None;
                    pin = Some(i);
                }
            }
        }

        // a control in the document that just got the keys, or the row a key moved to, comes
        // into view
        let spot = target
            .filter(|_| reveal != Reveal::Nothing)
            .and_then(|t| v.laid.spot(m, t, v.manner.folds));
        v.laid.place();
        let spot = spot.map(|(i, row, rows)| (i, v.laid.entries[i].base() + row, rows));
        let lines = spot
            .into_iter()
            .zip(target)
            .map(|((_, at, len), t)| (at, len, t));
        if let Some(line) = rows::spot(m, lines, target, reveal, h) {
            let total = v.laid.total;
            let start = total.saturating_sub(v.scroll.min(total.saturating_sub(h)) + h);
            // clear of the "more below" note on the last row and a sticky prompt on the first
            let notes = v.manner.notes;
            let room = if notes { h.saturating_sub(1).max(1) } else { h };
            let mut to = rows::into_view(start, room, line);
            if notes && to == line.0 && v.laid.asked_above(to).is_some() {
                to -= 1;
            }
            if to != start {
                v.scroll = total.saturating_sub(to + h);
                pin = spot.map(|s| s.0);
            }
        }
        v.at_top &= fixed == Some(v.scroll);
        pin
    }

    /// Draws the entries in view for their lines, until the heights they turn out to have
    /// leave it where it is.
    fn settle(&mut self, pin: Option<usize>) -> Range<usize> {
        let (m, follows) = (self.m, self.follows());
        let h = usize::from(self.main.height);
        let view = loop {
            let at_top = self.v.manner.keep == Keep::Place && self.v.at_top;
            let total = self.v.laid.total;
            if at_top {
                self.v.scroll = total;
            }
            let scroll = self.v.scroll.min(total.saturating_sub(h));
            let end = total - scroll;
            let view = end.saturating_sub(h)..end;
            let before = pin.map(|i| self.v.laid.to_end(i));

            let asked = self.asked_above(view.start);
            let v = &mut *self.v;
            let mut moved = false;
            for i in v.laid.within(&view) {
                moved |= v.laid.entries[i].shown && v.laid.ensure(m, i, true);
            }
            if let Some((_, i)) = asked {
                moved |= v.laid.ensure(m, i, true);
            }
            if !moved {
                v.scroll = scroll;
                break view;
            }
            v.laid.place();
            if let (Some(i), Some(before)) = (pin, before) {
                if v.scroll > 0 || !follows {
                    v.scroll = shifted(v.scroll, before, v.laid.to_end(i), follows);
                }
            }
        };

        let v = &mut *self.v;
        if v.hold.is_some() {
            v.hold = Some(v.scroll);
        }
        (v.top, v.at_top) = (view.start, view.start == 0);
        // the entry holding the top line, and how far into it, for the next frame
        let top = v.laid.entry_at(view.start).map(|i| {
            let e = &v.laid.entries[i];
            (e.id, view.start - e.start, v.laid.below(i))
        });
        v.follow_top = top;
        let anchored = match v.manner.keep {
            Keep::End => v.scroll > 0,
            Keep::Place => !v.at_top,
            Keep::Number => false,
        };
        if let Some((node, offset, below)) = top.filter(|_| anchored) {
            v.anchor = Some(Anchor { node, offset, scroll: v.scroll, below });
        }
        view
    }

    /// The lines in view, with what find found in them and what is selected.
    fn text(&mut self, view: &Range<usize>) {
        let main = self.main.intersection(self.buf.area);
        let find = self.find().filter(|f| !f.query.is_empty());
        let current = find.and_then(|f| self.v.laid.match_at(f.current));
        let current = current.map(|(i, at)| self.v.laid.entries[i].base() + at);
        let query: Option<Vec<char>> = find.map(|f| f.query.to_lowercase().chars().collect());
        for (i, line) in self.v.laid.lines(view) {
            let y = main.y + (i - view.start) as u16;
            if y >= main.bottom() {
                break;
            }
            self.buf.set_line(main.x, y, line, main.width);
            if let Some(query) = &query {
                mark_found(self.buf, main, y, line, query, current == Some(i));
            }
        }
        let had = self.vs.selection.is_some();
        let mut text = Lines { m: self.m, laid: &mut self.v.laid, far: None };
        let surface = Surface::View(self.asked.doc);
        select::paint(self.vs, surface, &mut text, self.main, view.start, self.buf);
        if had && self.vs.selection.is_none() {
            self.v.let_go();
        }
    }

    /// Where the pointer finds what in the lines in view.
    fn targets(&mut self, view: &Range<usize>) {
        let (v, main) = (&mut *self.v, self.main);
        let laid = &v.laid;
        let entries = laid.within(view);
        let row = |line: usize| main.y + (line - view.start) as u16;

        v.area = main;
        // top-level nodes that are not cells (a page's tree or table) take clicks
        let inputs = laid.shown(&entries).filter(|e| e.input);
        let inputs: Vec<_> = inputs.map(|e| (e.base(), e.height, e.id)).collect();
        v.rows = rows::visible_rows(&inputs, view.start, view.len(), main.y);
        let controls: Vec<_> = laid.shown(&entries).flat_map(Laid::controls).collect();
        v.controls = rows::visible_controls(&controls, view.start, view.len(), (main.x, main.y));

        v.heads = laid
            .shown(&entries)
            .flat_map(|e| e.heads.iter().map(|&(at, id)| (e.base() + at, id)))
            .filter(|(line, _)| view.contains(line))
            .map(|(line, id)| (row(line), main.width, id))
            .collect();
        v.boxes = laid
            .shown(&entries)
            .flat_map(|e| {
                e.scrolls
                    .iter()
                    .map(|&(at, len, id)| (e.base() + at, len, id))
            })
            .filter(|(at, len, _)| *at < view.end && at + len > view.start)
            .map(|(at, len, id)| {
                let top = at.max(view.start);
                (row(top), ((at + len).min(view.end) - top) as u16, id)
            })
            .collect();

        // the header under the pointer is tinted, the navigated one highlighted
        for &(y, w, id) in &v.heads {
            let style = if self.vs.nav == Some(id) {
                theme::selection()
            } else if self.vs.hover == Some(id) {
                theme::user_band()
            } else {
                continue;
            };
            self.buf.set_style(Rect::new(main.x, y, w, 1), style);
        }
    }

    /// Clears row `y` for something that stands over the text.
    fn cover(&mut self, y: u16) {
        select::cover(self.vs, Surface::View(self.asked.doc), self.main, y, self.buf);
    }

    /// The rows that stand over the document: the question above, find, the keys of a picked
    /// message, how much is below.
    fn notes(&mut self, view: &Range<usize>, nav: Option<(usize, usize)>) {
        let (m, main) = (self.m, self.main);
        if main.height == 0 {
            return;
        }
        let bottom = main.bottom() - 1;

        // scrolled past a prompt: the last one above the view stays on the top row
        let asked = self.asked_above(view.start).filter(|_| main.height > 2);
        if let Some((_, i)) = asked {
            self.cover(main.y);
            let band = theme::inked(theme::user_band());
            let row = Rect::new(main.x, main.y, main.width, 1);
            self.buf.set_style(row, band);
            let v = &mut *self.v;
            if let Some(line) = v.laid.entries[i].lines.iter().flatten().next() {
                self.buf.set_line(main.x, main.y, line, main.width);
            }
            v.heads.retain(|&(y, _, _)| y != main.y);
            // a scroll box under the sticky row starts one row lower
            v.boxes = std::mem::take(&mut v.boxes)
                .into_iter()
                .filter_map(|(y, rows, id)| match y == main.y {
                    true => (rows > 1).then_some((y + 1, rows - 1, id)),
                    false => Some((y, rows, id)),
                })
                .collect();
        }
        if !self.v.manner.notes {
            // the column beside the text is free for these
            let (x, more) = (main.right(), view.end < self.v.laid.total);
            if view.start > 0 {
                self.buf.set_string(x, main.y, "↑", theme::faint());
            }
            if more {
                self.buf.set_string(x, bottom, "↓", theme::faint());
            }
        }

        let picked = self.nav().and_then(|n| nav_hint(m, n));
        if let Some(find) = self.find().cloned() {
            // the find bar takes the bottom row of the transcript, over the "↓ more" note
            let count = match find.total {
                0 if find.query.is_empty() => String::new(),
                0 => format!("  {}", word("no match")),
                n => format!("  {}/{n}", n - find.current),
            };
            let hint = format!("  {}", word("↑ older · ↓ newer · esc"));
            let head = format!(" {} {}", word("find:"), find.query);
            self.cover(bottom);
            let line = Line::from(vec![
                Span::styled(head.clone(), theme::selection()),
                Span::styled(count, theme::accent()),
                Span::styled(hint, theme::muted()),
            ]);
            self.buf.set_line(main.x, bottom, &line, main.width);
            self.vs.find_caret = Some((main.x + display_width(&head) as u16, bottom));
        } else if let Some(hint) = picked {
            // a navigated message: its keys on the bottom row, or on the top one when the
            // message itself is at the bottom
            let laid = &self.v.laid;
            let picked = |line| nav.is_some_and(|nav| laid.head_over(line) == Some(nav));
            let covers = view.len() == usize::from(main.height)
                && picked(view.end - 1)
                && !picked(view.start);
            let y = if covers { main.y } else { bottom };
            self.cover(y);
            let line = Line::from(vec![
                Span::styled(format!(" {hint} "), theme::selection()),
                Span::styled(format!("  {}", word("↑↓ move · esc")), theme::muted()),
            ]);
            self.buf.set_line(main.x, y, &line, main.width);
        } else if self.v.scroll > 0 && self.v.manner.notes {
            let (unseen, below) = (self.v.unseen, self.v.scroll);
            let text = if unseen > 0 {
                format!(" {} ", fill("↓ {n} new · ctrl+end", &[("n", &unseen)]))
            } else {
                format!(" {} ", fill("↓ {n} more · ctrl+end", &[("n", &below)]))
            };
            // a mark, not a selection: the keys are elsewhere
            let style = theme::accent().add_modifier(Modifier::BOLD);
            let note = Line::from(Span::styled(text, theme::layer("raised").patch(style)));
            // on the top row instead when the bottom one holds the navigated header
            let nav = self.vs.nav;
            let on = |&(y, _, id): &(u16, u16, NodeId)| y == bottom && nav == Some(id);
            let y = if self.v.heads.iter().any(on) {
                main.y
            } else {
                bottom
            };
            // the note's row is its own: what was drawn under it is cleared, not half covered
            self.cover(y);
            self.buf.set_line(main.x, y, &note, main.width);
        }
    }

    /// Where the caret of the node with the keys is on the screen.
    fn caret(&self, view: &Range<usize>) -> Option<(u16, u16)> {
        let entries = self.v.laid.within(view);
        let mut found = self.v.laid.shown(&entries);
        let (line, x) = found.find_map(|e| {
            let (row, x) = e.caret?;
            Some((e.base() + usize::from(row), x))
        })?;
        let row = (line - view.start.min(line)) as u16;
        view.contains(&line)
            .then_some((self.main.x + x, self.main.y + row))
    }
}

/// `scroll` after the lines from a place to the end went from `before` to `now`; a view that
/// `follows` its end stays away from it.
fn shifted(scroll: usize, before: usize, now: usize, follows: bool) -> usize {
    (scroll.saturating_add(now))
        .saturating_sub(before)
        .max(usize::from(follows))
}

/// What the keys do on the cell navigation is on: "enter use · c copy · e edit".
fn nav_hint(m: &Model, id: NodeId) -> Option<String> {
    let enter = first_control(m, id).map(|_| word("enter use"));
    let actions = m.comp_as::<Cell>(id).and_then(Cell::actions_hint);
    let parts: Vec<String> = enter.into_iter().chain(actions).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// While text is being selected or stays selected, a view that follows new lines keeps its top
/// line instead (they are counted, as when the user has scrolled up), until the user scrolls.
/// Returns the entry of that line.
fn hold_still(v: &mut View, height: usize) -> Option<usize> {
    let laid = &v.laid;
    match v.hold {
        Some(at) if at != v.scroll => v.hold = None,
        Some(0) => {
            let (node, offset, seen) = v.follow_top?;
            let i = laid.place_of(node);
            let top = i.map_or(laid.total, |i| laid.entries[i].start + offset);
            v.scroll = laid.total.saturating_sub(top + height);
            if v.scroll > 0 {
                v.unseen = i.map_or(0, |i| laid.below(i).saturating_sub(seen));
                v.hold = Some(v.scroll);
            }
            return i;
        }
        _ => {}
    }
    None
}

/// Highlights every match of `query` in the line drawn at row `y`, stronger on the `current`
/// one.
fn mark_found(
    buf: &mut Buffer,
    main: Rect,
    y: u16,
    line: &Line<'static>,
    query: &[char],
    current: bool,
) {
    let text: Vec<char> = crate::text::plain(line).chars().collect();
    let lower: Vec<char> = text.iter().flat_map(|c| c.to_lowercase()).collect();
    if lower.len() != text.len() {
        return; // a character whose lower case is longer: columns would not line up
    }
    let style = if current {
        theme::selection()
    } else {
        theme::user_band()
    };
    let mut at = 0;
    while at + query.len() <= lower.len() {
        if lower[at..at + query.len()] != *query {
            at += 1;
            continue;
        }
        let before: String = text[..at].iter().collect();
        let hit: String = text[at..at + query.len()].iter().collect();
        let x = main.x + display_width(&before) as u16;
        if x < main.right() {
            let w = (display_width(&hit) as u16).min(main.right() - x);
            buf.set_style(Rect::new(x, y, w, 1), style);
        }
        at += query.len();
    }
}

static BLANK: Line<'static> =
    Line { style: ratatui::style::Style::new(), alignment: None, spans: Vec::new() };

impl Laid {
    /// The lines of `view` that are drawn, with their places in the document.
    fn lines(&self, view: &Range<usize>) -> impl Iterator<Item = (usize, &Line<'static>)> {
        let view = view.clone();
        let entries = self.within(&view);
        let lines = |e: &'_ Entry| (e.start, e.base());
        self.entries[entries]
            .iter()
            .filter(|e| e.shown)
            .flat_map(move |e| {
                let (start, base) = lines(e);
                let own = e.lines.iter().flatten().enumerate();
                (start..base)
                    .map(|i| (i, &BLANK))
                    .chain(own.map(move |(i, l)| (base + i, l)))
            })
            .filter(move |(i, _)| view.contains(i))
    }

    /// The last header at or above `line` in the same entry: the entry, and its line there.
    fn head_over(&self, line: usize) -> Option<(usize, usize)> {
        let i = self.entry_at(line)?;
        let e = &self.entries[i];
        let heads = e.heads.iter().rev();
        let at = heads.map(|h| h.0).find(|at| e.base() + at <= line)?;
        Some((i, at))
    }

    /// Where control `target` was drawn: its entry, the line in it, and how many it takes
    /// (with what is in it when it is a child of the view and `all` is asked for).
    fn spot(&mut self, m: &Model, target: NodeId, all: bool) -> Option<(usize, usize, usize)> {
        let i = self.place_of(m.entry_of(self.doc, target)?)?;
        self.ensure(m, i, false);
        let e = &self.entries[i];
        if let Some(d) = e.controls.iter().find(|d| d.id == target) {
            return Some((i, d.row, d.rows));
        }
        let rows = if all { e.height } else { e.own };
        (e.input && e.id == target).then_some((i, 0, rows))
    }
}

/// The document's text for a selection, which may reach far beyond the view.
struct Lines<'a> {
    m: &'a Model,
    laid: &'a mut Laid,
    /// The entry read last that is not kept, with its lines.
    far: Option<(usize, Vec<Line<'static>>)>,
}

impl Text for Lines<'_> {
    fn count(&self) -> usize {
        self.laid.total
    }

    fn row(&mut self, line: usize) -> Row {
        let Some(i) = self.laid.entry_at(line) else {
            return Row::default();
        };
        let Some(at) = line.checked_sub(self.laid.entries[i].base()) else {
            return Row::read(&BLANK);
        };
        if self.laid.entries[i].lines.is_none() && self.far.as_ref().is_none_or(|f| f.0 != i) {
            self.laid.ensure(self.m, i, true);
            self.far = self.laid.take_lines(self.m, i).map(|lines| (i, lines));
        }
        let far = self.far.as_ref().filter(|f| f.0 == i).map(|f| &f.1);
        let lines = self.laid.entries[i].lines.as_ref().or(far);
        lines
            .and_then(|l| l.get(at))
            .map_or_else(Row::default, Row::read)
    }

    fn starts(&self, shown: Range<usize>) -> Vec<(usize, NodeId)> {
        let entries = self.laid.within(&shown);
        self.laid.shown(&entries).map(|e| (e.start, e.id)).collect()
    }

    fn line_of(&self, node: NodeId, line: usize) -> Option<usize> {
        let e = &self.laid.entries[self.laid.place_of(node)?];
        let at = (e.start + line).min(e.end().saturating_sub(1));
        (at < self.laid.total).then_some(at)
    }
}
