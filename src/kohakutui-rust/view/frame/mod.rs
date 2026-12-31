//! One frame of the full screen: the layout is solved for the window (`fixed` knows how large
//! the regions around the transcript are), then come the lines between the areas (`lines`),
//! what is in each of them, and the top overlay over it all.

mod fixed;
mod lines;

pub(crate) use lines::titled;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Widget};

use super::about;
use super::doc::{self, Asked, Keep, Manner};
use super::inline::{docked_overlay, edge_of, region, BLURRED_HINT};
use super::keys::input_target;
use super::notices::Notices;
use super::place::{self, solve, Leaf, Place, Window, LOOSE};
use super::render::node_lines;
use super::select::{self, Surface};
use super::{rows, Reveal, ViewState};
use crate::model::{Model, BOTTOM, HEAD, LIVE, PANELS, TRANSCRIPT};
use crate::proto::NodeId;
use crate::text::{clip, source, theme};
use crate::widgets::{Ctx, Pane};
use fixed::Fixed;

/// Lines that belong to no node, as a surface's text.
fn whole<'a>(lines: &'a [Line<'static>]) -> select::Whole<'a> {
    select::Whole { lines, starts: Vec::new() }
}

pub(crate) fn draw_lines(buf: &mut Buffer, area: Rect, lines: &[Line<'static>]) {
    // rows past the screen (more fixed rows than it is tall) are not drawn
    let area = area.intersection(buf.area);
    for (i, line) in lines.iter().take(area.height as usize).enumerate() {
        buf.set_line(area.x, area.y + i as u16, line, area.width);
    }
}

/// How the view in `leaf` is drawn: a conversation follows its end, a page the application puts
/// together starts at its top, a side pane is a plain column.
pub(crate) fn manner(m: &Model, leaf: &Leaf) -> Manner {
    let talk = leaf.id == TRANSCRIPT || m.shown_in(leaf.id) != leaf.id;
    if !talk && !m.is_area(leaf.id) {
        return Manner { gap: 0, folds: false, keep: Keep::Number, notes: false };
    }
    let follow = leaf.follow.unwrap_or(talk);
    Manner {
        gap: if talk { 1 } else { leaf.gap },
        folds: true,
        keep: if follow { Keep::End } else { Keep::Place },
        notes: talk || follow,
    }
}

/// Draws the full-screen frame into `buf` (its area is the whole screen); returns the caret.
pub fn fullscreen(
    m: &Model,
    vs: &mut ViewState,
    buf: &mut Buffer,
    ctx: &Ctx,
) -> Option<(u16, u16)> {
    let area = buf.area;
    (vs.screen_width, vs.screen_height) = (area.width, area.height);
    let target = input_target(m, vs);
    vs.track_keys(m, target);
    vs.surfaces.clear();
    vs.find_caret = None;
    vs.unfinished = false;
    vs.nav = vs.nav.filter(|id| m.contains(*id));

    let size = (area.width, area.height);
    let own = vs.own_layout(m);
    let tree = own.clone().unwrap_or_else(|| place::chat(m, area.width));
    let key = vs.answer_key.as_ref().map(|(_, name)| name.clone());
    let toasts = std::mem::take(&mut vs.toasts);
    let notices = Notices { toasts: &toasts, key: key.as_deref().unwrap_or_default() };
    let keys = target.and_then(|t| m.area_of(t));
    let host = notices_in(&tree, size);
    let mut fixed = Fixed::new(m, ctx, target, size, notices, host);
    fixed.expand_all = vs.expand_all;
    fixed.views = std::mem::take(&mut vs.views);
    let window = Window {
        size,
        changed: &vs.changed,
        recent: &vs.recent,
        keys: keys.filter(|_| own.is_some()),
    };
    let placed = solve(&tree, area, window, &mut fixed);
    vs.views = std::mem::take(&mut fixed.views);
    if let Some(find) = vs.find.as_mut().filter(|f| !placed.shows(f.area)) {
        // what it looked through is not on the screen any more
        find.area = Some(find.area)
            .filter(|a| m.contains(*a))
            .unwrap_or(TRANSCRIPT);
    }

    lines::backgrounds(m, buf, &placed);
    lines::bars(m, buf, &placed, keys);
    vs.placed = placed;
    let reveal = vs.reveal(target);
    let (bring, reveal) = match vs.revealing.take() {
        Some(id) => (Some(id), Reveal::Row),
        None => (target, reveal),
    };
    vs.drawn.clear();
    (vs.head_area, vs.bottom_area) = (Rect::default(), Rect::default());
    let mut frame = Frame { m, buf, ctx, bring, reveal, cursor: None, inside: Rect::default() };
    for place in vs.placed.areas.clone() {
        if place.strip {
            lines::strip(frame.buf, &vs.placed, &place);
            continue;
        }
        lines::title(frame.buf, &vs.placed, &place, keys);
        frame.area(vs, &mut fixed, &place);
    }
    frame.about(vs, &mut fixed);
    if host.is_none() {
        frame.floating(vs, &mut fixed, area);
    }

    let (mut cursor, inside) = (frame.cursor, frame.inside);
    vs.overlay_hit = None;
    if let Some(top) = m.top_overlay() {
        let focused = target == Some(top);
        if docked_overlay(m) == Some(top) && vs.placed.shows(BOTTOM) {
            vs.overlay_hit = Some((top, inside.y as i32, inside.x, inside.width, inside.height));
        } else {
            let (modal_cursor, inner) = modal(m, vs, top, buf, ctx, focused);
            vs.overlay_hit = Some((top, inner.y as i32, inner.x, inner.width, inner.height));
            if focused {
                cursor = modal_cursor;
            }
        }
    }
    drop(fixed);
    // a copy made while drawing says so on the next frame
    let new = std::mem::replace(&mut vs.toasts, toasts);
    vs.toasts.extend(new);
    // what was selected is not on screen any more (a closed dialog, a hidden pane)
    if !select::drawn_now(vs) {
        select::clear(vs);
    }
    // keys go to the find bar while it is open (unless a dialog has them)
    if vs.find.is_some() && m.top_overlay().is_none() {
        cursor = vs.find_caret;
    }
    cursor.filter(|(x, y)| *x < area.right() && *y < area.bottom())
}

/// The area that toasts and held dialogs are told in: the live rows when they are in one column
/// with the transcript, else the transcript, else none (they stand over the last rows).
fn notices_in(tree: &place::Item, size: (u16, u16)) -> Option<NodeId> {
    fn together(item: &place::Item) -> bool {
        match &item.shape {
            place::Shape::Column(kids, _) => {
                let has = |id| {
                    kids.iter()
                        .any(|k| matches!(&k.shape, place::Shape::Area(l) if l.id == id))
                };
                (has(LIVE) && has(TRANSCRIPT)) || kids.iter().any(together)
            }
            place::Shape::Row(kids, _) | place::Shape::OneOf(kids) => kids.iter().any(together),
            _ => false,
        }
    }
    let there = tree.there(size)?;
    if together(&there) {
        return Some(LIVE);
    }
    there.has(TRANSCRIPT).then_some(TRANSCRIPT)
}

struct Frame<'a> {
    m: &'a Model,
    buf: &'a mut Buffer,
    ctx: &'a Ctx,
    bring: Option<NodeId>,
    reveal: Reveal,
    cursor: Option<(u16, u16)>,
    /// What is in the frame of a docked dialog.
    inside: Rect,
}

impl Frame<'_> {
    /// What is in one area.
    fn area(&mut self, vs: &mut ViewState, fixed: &mut Fixed, place: &Place) {
        let (m, inner) = (self.m, place.inner);
        match place.leaf.id {
            HEAD => {
                let head = fixed.get(HEAD, inner.width, false);
                draw_lines(self.buf, inner, &head.lines);
                vs.head_rows = rows::visible_rows(&head.rows, 0, inner.height as usize, inner.y);
                vs.head_area = inner;
            }
            LIVE => {
                let lines = fixed.live(inner.width, inner.height);
                draw_lines(self.buf, inner, &lines);
                select::paint(vs, Surface::Notes, &mut whole(&lines), inner, 0, self.buf);
            }
            BOTTOM => self.bottom(vs, fixed, inner),
            LOOSE => self.loose(vs, inner),
            id => {
                if inner.width == 0 {
                    return;
                }
                let mut main = inner;
                if id == TRANSCRIPT && fixed.host == Some(TRANSCRIPT) {
                    let told = fixed.told(inner.width);
                    let n = (told.len() as u16).min(inner.height);
                    main.height -= n;
                    let at = Rect::new(inner.x, main.bottom(), inner.width, n);
                    draw_lines(self.buf, at, &told);
                    select::paint(vs, Surface::Notes, &mut whole(&told), at, 0, self.buf);
                }
                let doc = m.shown_in(id);
                vs.drawn.push((id, doc));
                let asked = Asked {
                    area: id,
                    doc,
                    main,
                    manner: manner(m, &place.leaf),
                    ctx: self.ctx,
                    bring: self.bring,
                    reveal: self.reveal,
                };
                let caret = doc::draw(m, vs, self.buf, asked);
                if m.is_area(id) {
                    self.cursor = self.cursor.or(caret);
                }
            }
        }
    }

    /// The input region, or the dialog docked in its place.
    fn bottom(&mut self, vs: &mut ViewState, fixed: &mut Fixed, area: Rect) {
        let above = vs.placed.areas.iter().any(|p| {
            p.leaf.id == BOTTOM
                && vs
                    .placed
                    .bars
                    .iter()
                    .any(|b| b.flat && b.at.y + 1 == p.all.y && b.at.x <= p.all.x)
        });
        let bottom = fixed.get(BOTTOM, area.width, above);
        draw_lines(self.buf, area, &bottom.lines);
        select::paint(vs, Surface::Bottom, &mut whole(&bottom.lines), area, 0, self.buf);
        let skip = u16::from(bottom.gap && !bottom.rows.is_empty());
        let room = bottom.lines.len().saturating_sub(usize::from(skip));
        vs.bottom_rows = rows::visible_rows(&bottom.rows, 0, room, area.y + skip);
        vs.bottom_area = area;
        let (top, rows) = (u16::from(bottom.gap) + 1, bottom.lines.len() as u16);
        self.inside = Rect::new(
            area.x + 2,
            area.y + top,
            area.width.saturating_sub(4),
            rows.saturating_sub(top + 1),
        );
        if let Some((r, c)) = bottom.cursor {
            self.cursor = Some((area.x + c, area.y + r));
        }
    }

    /// Writes into the upper line of a docked dialog's box what it is about, when none of the
    /// areas that are drawn shows it.
    fn about(&mut self, vs: &ViewState, fixed: &mut Fixed) {
        let Some(top) = docked_overlay(self.m).filter(|_| vs.placed.shows(BOTTOM)) else {
            return;
        };
        let live = vs.placed.area(LIVE).filter(|p| !p.strip).map(|p| p.inner);
        let (begins, rows) = live.map_or((None, 0), |at| {
            let live = fixed.get(LIVE, at.width, false);
            (live.told_at, live.lines.len().min(usize::from(at.height)))
        });
        if about::in_sight(self.m, vs, top, begins, rows) {
            return;
        }
        let edge = edge_of(input_target(self.m, vs) == Some(top));
        if let Some(line) = about::edge(self.m, top, vs.bottom_area.width, edge) {
            let row = self.inside.y.saturating_sub(1);
            let at = Rect { y: row, height: 1, ..vs.bottom_area };
            draw_lines(self.buf, at, &[line]);
        }
    }

    /// Panel content that is not in a pane.
    fn loose(&mut self, vs: &mut ViewState, pane: Rect) {
        let inner = pane.width.saturating_sub(2);
        let mut sink = None;
        let mut lines = Vec::new();
        let kids = self.m.children(PANELS).iter();
        let loose = kids.filter(|id| self.m.comp_as::<Pane>(**id).is_none());
        for (i, &p) in loose.enumerate() {
            if i > 0 {
                lines.push(Line::default());
            }
            lines.extend(node_lines(self.m, p, inner, self.ctx, None, &mut sink));
        }
        for y in 0..pane.height {
            self.buf.set_string(pane.x, pane.y + y, "│", theme::muted());
        }
        let content = Rect::new(pane.x + 2, pane.y, inner, pane.height);
        draw_lines(self.buf, content, &lines);
        select::paint(vs, Surface::Panel, &mut whole(&lines), content, 0, self.buf);
    }

    /// Notices where neither the transcript nor the live rows are on the screen: over the last
    /// rows above the input.
    fn floating(&mut self, vs: &mut ViewState, fixed: &mut Fixed, area: Rect) {
        let lines = fixed.told(area.width.saturating_sub(2));
        let end = match vs.placed.area(BOTTOM) {
            Some(p) if !p.strip => p.all.y,
            _ => area.bottom(),
        };
        let n = (lines.len() as u16).min(end - area.y);
        let at = Rect::new(area.x + 1, end - n, area.width.saturating_sub(2), n);
        Clear.render(at, self.buf);
        self.buf.set_style(at, theme::inked(theme::layer("raised")));
        draw_lines(self.buf, at, &lines);
        for y in at.y..at.bottom() {
            select::covered_row(vs, y);
        }
    }
}

/// Draws an overlay as a centered bordered box; returns its caret in screen coordinates and
/// the area its content was drawn in.
fn modal(
    m: &Model,
    vs: &mut ViewState,
    id: NodeId,
    buf: &mut Buffer,
    ctx: &Ctx,
    focused: bool,
) -> (Option<(u16, u16)>, Rect) {
    let area = buf.area;
    let w = area.width.saturating_sub(4).clamp(10, 78).min(area.width);
    let inner_w = w.saturating_sub(4).max(1);
    let (mut lines, cursor) = region(m, id, inner_w, ctx, focused.then_some(id));
    if !focused {
        let hint = Line::from(Span::styled(BLURRED_HINT, source::rule(theme::muted())));
        lines.push(clip(hint, inner_w as usize));
    }

    let h = (lines.len() as u16 + 2).min(area.height);
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    Clear.render(rect, buf);
    let edge = match focused {
        true => theme::accent().add_modifier(Modifier::BOLD),
        false => theme::muted(),
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(edge)
        .render(rect, buf);

    let inner = Rect::new(rect.x + 2, rect.y + 1, inner_w, h.saturating_sub(2));
    draw_lines(buf, inner, &lines);
    select::paint(vs, Surface::Overlay(id), &mut whole(&lines), inner, 0, buf);
    let cursor = cursor
        .filter(|(r, _)| *r < inner.height)
        .map(|(r, c)| (inner.x + c, inner.y + r));
    (cursor, inner)
}

/// Highlights the cells of link `id` (the one under the pointer), as a browser does on hover.
pub fn hover_link(buf: &mut Buffer, hits: &[(u16, u16, u16, u32)], id: u32) {
    for &(y, x0, x1, link) in hits {
        if link == id {
            buf.set_style(Rect::new(x0, y, x1 - x0, 1), theme::link_hover());
        }
    }
}

/// Runs of linked cells in a drawn frame, as (row, first col, end col, link id), so a click in
/// full screen can find the URL under it.
pub fn link_hits(buf: &Buffer) -> Vec<(u16, u16, u16, u32)> {
    let area = buf.area;
    let mut hits = Vec::new();
    for y in area.top()..area.bottom() {
        let mut run: Option<(u16, u32)> = None;
        for x in area.left()..=area.right() {
            let id = (x < area.right())
                .then(|| crate::text::link::id_of(Some(buf[(x, y)].underline_color)))
                .flatten();
            if run.map(|(_, r)| Some(r)) != Some(id) {
                if let Some((start, r)) = run.take() {
                    hits.push((y, start, x, r));
                }
                run = id.map(|i| (x, i));
            }
        }
    }
    hits
}
