//! One frame of the document: which lines are in view, and what is drawn over them.

use std::ops::Range;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::measure::Budget;
use super::{Entry, Laid};
use crate::model::Model;
use crate::proto::NodeId;
use crate::text::source::Row;
use crate::text::words::{fill, word};
use crate::text::{display_width, theme};
use crate::view::panes;
use crate::view::render::first_control;
use crate::view::select::{self, Surface, Text};
use crate::view::{Anchor, Reveal, ViewState};
use crate::widgets::{Cell, Ctx};

/// Entries this many views above and below the screen keep their lines.
const NEAR: usize = 2;

/// Draws the shown document into `main`. `target` has the keys, `reveal` says what of it comes
/// into view.
pub(crate) fn draw(
    m: &Model,
    vs: &mut ViewState,
    buf: &mut Buffer,
    main: Rect,
    ctx: &Ctx,
    (target, reveal): (Option<NodeId>, Reveal),
) {
    vs.layouts.retain(|id, _| m.contains(*id));
    let doc = m.doc();
    let mut laid = vs.layouts.remove(&doc).unwrap_or_else(|| Laid::new(doc));
    Frame { m, vs, buf, main, laid: &mut laid }.draw(ctx, target, reveal);
    vs.unfinished = laid.unfinished();
    vs.layouts.insert(doc, laid);
}

struct Frame<'a> {
    m: &'a Model,
    vs: &'a mut ViewState,
    buf: &'a mut Buffer,
    main: Rect,
    laid: &'a mut Laid,
}

impl Frame<'_> {
    fn draw(&mut self, ctx: &Ctx, target: Option<NodeId>, reveal: Reveal) {
        let pin = self.catch_up(ctx);
        let pin = self.aim(pin, target, reveal);
        let view = self.settle(pin);
        let nav = self.vs.nav.and_then(|n| self.laid.head(self.m, n));

        self.text(&view);
        self.targets(&view);
        self.notes(&view, nav);

        let h = usize::from(self.main.height);
        let near = view.start.saturating_sub(h * NEAR)..view.end + h * NEAR;
        let asked = self.laid.asked_above(view.start).map(|(_, i)| i);
        self.laid.release(self.m, near, asked);
    }

    /// Follows the model, measures and searches. A view that is scrolled up stays where it is
    /// over what changed; returns the entry that holds it.
    fn catch_up(&mut self, ctx: &Ctx) -> Option<usize> {
        let (m, vs, laid) = (self.m, &mut *self.vs, &mut *self.laid);
        let held = vs.anchor.filter(|_| vs.scroll > 0).map(|a| a.node);
        let before = held
            .and_then(|id| laid.place_of(id))
            .map(|i| laid.to_end(i));

        laid.follow(m, self.main.width, vs.expand_all, ctx);
        laid.find(vs.find.as_ref().map(|f| f.query.as_str()));
        let mut budget = Budget::new(vs.whole || select::copies(vs, Surface::Main));
        laid.measure_on(m, &mut budget);
        laid.find_on(m, &mut budget);
        laid.place();

        let i = held.and_then(|id| laid.place_of(id))?;
        if vs.anchor.is_some_and(|a| a.scroll != vs.scroll) {
            // the user scrolled: from where the view was, not from where it is after the changes
            vs.anchor = None;
            if let Some(before) = before {
                vs.scroll = shifted(vs.scroll, before, laid.to_end(i));
            }
        }
        Some(i)
    }

    /// Decides where the view goes: `vs.scroll`, and the entry whose place on screen stays
    /// whatever is measured from here on.
    fn aim(
        &mut self,
        held: Option<usize>,
        target: Option<NodeId>,
        reveal: Reveal,
    ) -> Option<usize> {
        let (m, vs, laid) = (self.m, &mut *self.vs, &mut *self.laid);
        let h = usize::from(self.main.height);
        let mut pin = held;
        // follow: scrolled up, the line at the top of the view stays there whatever changes
        // below or around it (new lines, a re-wrap, a fold), until the user scrolls; messages
        // that arrive meanwhile below it are counted
        if let Some(i) = hold_still(vs, laid, h) {
            pin = Some(i);
        }
        match vs.anchor.filter(|a| vs.scroll > 0 && vs.scroll == a.scroll) {
            Some(a) => {
                if let Some(i) = laid.place_of(a.node) {
                    let top = (laid.entries[i].start + a.offset).min(laid.total);
                    // 0 would follow again, which is right only while a selection holds the view
                    let least = usize::from(vs.hold.is_none());
                    vs.scroll = laid.total.saturating_sub(top + h).max(least);
                    vs.unseen += laid.below(i).saturating_sub(a.below);
                    pin = Some(i);
                }
            }
            None if vs.scroll == 0 => vs.unseen = 0,
            None => {}
        }
        vs.anchor = None;

        // the header focused by keyboard navigation stays in view; a removed one ends navigation
        let nav = vs.nav.and_then(|n| laid.head(m, n));
        laid.place();
        match nav {
            Some((i, at)) => {
                let line = laid.entries[i].base() + at;
                // clear of a sticky prompt on the first row
                let above = usize::from(laid.asked_above(line).is_some() && h > 2);
                let lowest = (laid.total - line + above).saturating_sub(h);
                let highest = (laid.total - line).saturating_sub(1).max(lowest);
                let scroll = vs.scroll.clamp(lowest, highest);
                if scroll != vs.scroll {
                    (vs.scroll, pin) = (scroll, Some(i));
                }
            }
            None => vs.nav = None,
        }

        // find: a jump brings the current match into the middle of the view
        let total = laid.matches();
        if let Some(find) = vs.find.as_mut() {
            find.total = total;
            find.current = find.current.min(total.saturating_sub(1));
            if find.jump && (total > 0 || !laid.unfinished()) {
                find.jump = false;
                if let Some((i, at)) = laid.match_at(find.current) {
                    let line = laid.entries[i].base() + at;
                    vs.scroll = laid.total.saturating_sub(line + 1 + h / 2);
                    vs.nav = None;
                    pin = Some(i);
                }
            }
        }

        // a control in the document that just got the keys, or the row a key moved to, comes
        // into view
        let spot = target
            .filter(|_| reveal != Reveal::Nothing)
            .and_then(|t| laid.spot(m, t));
        laid.place();
        let spot = spot.map(|(i, row, rows)| (i, laid.entries[i].base() + row, rows));
        let lines = spot
            .into_iter()
            .zip(target)
            .map(|((_, at, len), t)| (at, len, t));
        if let Some(line) = panes::spot(m, lines, target, reveal, h) {
            let total = laid.total;
            let start = total.saturating_sub(vs.scroll.min(total.saturating_sub(h)) + h);
            // clear of the "more below" note on the last row and a sticky prompt on the first
            let mut to = panes::into_view(start, h.saturating_sub(1).max(1), line);
            if to == line.0 && laid.asked_above(to).is_some() {
                to -= 1;
            }
            if to != start {
                vs.scroll = total.saturating_sub(to + h);
                pin = spot.map(|s| s.0);
            }
        }
        pin
    }

    /// Draws the entries in view for their lines, until the heights they turn out to have
    /// leave it where it is.
    fn settle(&mut self, pin: Option<usize>) -> Range<usize> {
        let (m, vs, laid) = (self.m, &mut *self.vs, &mut *self.laid);
        let h = usize::from(self.main.height);
        let view = loop {
            let total = laid.total;
            let scroll = vs.scroll.min(total.saturating_sub(h));
            let end = total - scroll;
            let view = end.saturating_sub(h)..end;
            let before = pin.map(|i| laid.to_end(i));

            let mut moved = false;
            for i in laid.within(&view) {
                moved |= laid.entries[i].shown && laid.ensure(m, i, true);
            }
            if let Some((_, i)) = laid.asked_above(view.start) {
                moved |= laid.ensure(m, i, true);
            }
            if !moved {
                vs.scroll = scroll;
                break view;
            }
            laid.place();
            if let (Some(i), Some(before)) = (pin, before) {
                if vs.scroll > 0 {
                    vs.scroll = shifted(vs.scroll, before, laid.to_end(i));
                }
            }
        };

        if vs.hold.is_some() {
            vs.hold = Some(vs.scroll);
        }
        // the entry holding the top line, and how far into it, for the next frame
        let top = laid.entry_at(view.start).map(|i| {
            let e = &laid.entries[i];
            (e.id, view.start - e.start, laid.below(i))
        });
        vs.follow_top = top;
        if let Some((node, offset, below)) = top.filter(|_| vs.scroll > 0) {
            vs.anchor = Some(Anchor { node, offset, scroll: vs.scroll, below });
        }
        view
    }

    /// The lines in view, with what find found in them and what is selected.
    fn text(&mut self, view: &Range<usize>) {
        let main = self.main.intersection(self.buf.area);
        let find = self.vs.find.as_ref().filter(|f| !f.query.is_empty());
        let current = find.and_then(|f| self.laid.match_at(f.current));
        let current = current.map(|(i, at)| self.laid.entries[i].base() + at);
        let query: Option<Vec<char>> = find.map(|f| f.query.to_lowercase().chars().collect());
        for (i, line) in self.laid.lines(view) {
            let y = main.y + (i - view.start) as u16;
            if y >= main.bottom() {
                break;
            }
            self.buf.set_line(main.x, y, line, main.width);
            if let Some(query) = &query {
                mark_found(self.buf, main, y, line, query, current == Some(i));
            }
        }
        let mut text = Lines { m: self.m, laid: self.laid, far: None };
        select::paint(self.vs, Surface::Main, &mut text, self.main, view.start, self.buf);
    }

    /// Where the pointer finds what in the lines in view.
    fn targets(&mut self, view: &Range<usize>) {
        let (vs, laid, main) = (&mut *self.vs, &*self.laid, self.main);
        let entries = laid.within(view);
        let row = |line: usize| main.y + (line - view.start) as u16;

        vs.main_area = main;
        // top-level nodes that are not cells (a page's tree or table) take clicks
        let inputs = laid.shown(&entries).filter(|e| e.input);
        let inputs: Vec<_> = inputs.map(|e| (e.base(), e.height, e.id)).collect();
        vs.doc_rows = panes::visible_rows(&inputs, view.start, view.len(), main.y);
        let controls: Vec<_> = laid.shown(&entries).flat_map(Laid::controls).collect();
        vs.control_rows =
            panes::visible_controls(&controls, view.start, view.len(), (main.x, main.y));

        vs.hits = laid
            .shown(&entries)
            .flat_map(|e| e.heads.iter().map(|&(at, id)| (e.base() + at, id)))
            .filter(|(line, _)| view.contains(line))
            .map(|(line, id)| (row(line), main.width, id))
            .collect();
        vs.scroll_hits = laid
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
        for &(y, w, id) in &vs.hits {
            let style = if vs.nav == Some(id) {
                theme::selection()
            } else if vs.hover == Some(id) {
                theme::user_band()
            } else {
                continue;
            };
            self.buf.set_style(Rect::new(main.x, y, w, 1), style);
        }
    }

    /// The rows that stand over the document: the question above, find, the keys of a picked
    /// message, how much is below.
    fn notes(&mut self, view: &Range<usize>, nav: Option<(usize, usize)>) {
        let (m, vs, laid, main) = (self.m, &mut *self.vs, &*self.laid, self.main);
        if main.height == 0 {
            return;
        }
        let bottom = main.bottom() - 1;

        // scrolled past a prompt: the last one above the view stays on the top row
        if let Some((_, i)) = laid.asked_above(view.start).filter(|_| main.height > 2) {
            select::cover(vs, main, main.y, self.buf);
            let band = theme::inked(theme::user_band());
            self.buf
                .set_style(Rect::new(main.x, main.y, main.width, 1), band);
            if let Some(line) = laid.entries[i].lines.iter().flatten().next() {
                self.buf.set_line(main.x, main.y, line, main.width);
            }
            vs.hits.retain(|&(y, _, _)| y != main.y);
            // a scroll box under the sticky row starts one row lower
            vs.scroll_hits = std::mem::take(&mut vs.scroll_hits)
                .into_iter()
                .filter_map(|(y, rows, id)| match y == main.y {
                    true => (rows > 1).then_some((y + 1, rows - 1, id)),
                    false => Some((y, rows, id)),
                })
                .collect();
        }

        if let Some(find) = vs.find.as_ref() {
            // the find bar takes the bottom row of the transcript, over the "↓ more" note
            let count = match find.total {
                0 if find.query.is_empty() => String::new(),
                0 => format!("  {}", word("no match")),
                n => format!("  {}/{n}", n - find.current),
            };
            let hint = format!("  {}", word("↑ older · ↓ newer · esc"));
            let head = format!(" {} {}", word("find:"), find.query);
            select::cover(vs, main, bottom, self.buf);
            let line = Line::from(vec![
                Span::styled(head.clone(), theme::selection()),
                Span::styled(count, theme::accent()),
                Span::styled(hint, theme::muted()),
            ]);
            self.buf.set_line(main.x, bottom, &line, main.width);
            vs.find_caret = Some((main.x + display_width(&head) as u16, bottom));
        } else if let Some(hint) = vs.nav.and_then(|n| nav_hint(m, n)) {
            // a navigated message: its keys on the bottom row, or on the top one when the
            // message itself is at the bottom
            let picked = |line| nav.is_some_and(|nav| laid.head_over(line) == Some(nav));
            let covers = view.len() == usize::from(main.height)
                && picked(view.end - 1)
                && !picked(view.start);
            let y = if covers { main.y } else { bottom };
            select::cover(vs, main, y, self.buf);
            let line = Line::from(vec![
                Span::styled(format!(" {hint} "), theme::selection()),
                Span::styled(format!("  {}", word("↑↓ move · esc")), theme::muted()),
            ]);
            self.buf.set_line(main.x, y, &line, main.width);
        } else if vs.scroll > 0 {
            let text = if vs.unseen > 0 {
                format!(" {} ", fill("↓ {n} new · ctrl+end", &[("n", &vs.unseen)]))
            } else {
                format!(" {} ", fill("↓ {n} more · ctrl+end", &[("n", &vs.scroll)]))
            };
            // a mark, not a selection: the keys are elsewhere
            let style = theme::accent().add_modifier(Modifier::BOLD);
            let note = Line::from(Span::styled(text, theme::layer("raised").patch(style)));
            // on the top row instead when the bottom one holds the navigated header
            let covers = vs
                .hits
                .iter()
                .any(|&(y, _, id)| y == bottom && vs.nav == Some(id));
            let y = if covers { main.y } else { bottom };
            // the note's row is its own: what was drawn under it is cleared, not half covered
            select::cover(vs, main, y, self.buf);
            self.buf.set_line(main.x, y, &note, main.width);
        }
    }
}

/// `scroll` after the lines from a place to the end went from `before` to `now`.
fn shifted(scroll: usize, before: usize, now: usize) -> usize {
    (scroll.saturating_add(now)).saturating_sub(before).max(1)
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
fn hold_still(vs: &mut ViewState, laid: &Laid, height: usize) -> Option<usize> {
    match vs.hold {
        Some(at) if at != vs.scroll => vs.hold = None,
        Some(0) => {
            let (node, offset, seen) = vs.follow_top?;
            let i = laid.place_of(node);
            let top = i.map_or(laid.total, |i| laid.entries[i].start + offset);
            vs.scroll = laid.total.saturating_sub(top + height);
            if vs.scroll > 0 {
                vs.unseen = i.map_or(0, |i| laid.below(i).saturating_sub(seen));
                vs.hold = Some(vs.scroll);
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

    /// Where control `target` was drawn: its entry, the line in it, and how many it takes.
    fn spot(&mut self, m: &Model, target: NodeId) -> Option<(usize, usize, usize)> {
        let i = self.place_of(m.entry_of(self.doc, target)?)?;
        self.ensure(m, i, false);
        let e = &self.entries[i];
        if let Some(d) = e.controls.iter().find(|d| d.id == target) {
            return Some((i, d.row, d.rows));
        }
        (e.input && e.id == target).then_some((i, 0, e.height))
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
