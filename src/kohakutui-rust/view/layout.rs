//! Frame composition for both modes (design §6.3, §6.5).
//!
//! Inline: the unflushed transcript tail, live region, toasts, the top overlay and the bottom
//! region, capped below the screen height so history insertion keeps a scroll region. Full
//! screen: a scrollable transcript (with panels beside it when any exist), live region, bottom
//! region, and the top overlay as a centered modal.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Widget};

use super::render::{cell_parts, node_lines, separator, FirstFold};
use super::select::{self, Surface};
use super::{doc, panes, Mode, ViewState};
use crate::model::{FlushState, Model, BOTTOM, HEAD, LIVE, OVERLAYS, PANELS};
use crate::proto::{Level, NodeId};
use crate::text::words::fill;
use crate::text::{clip, display_width, source, theme};
use crate::widgets::{Ctx, Pane};

/// The inline viewport: its lines, the caret within them, and where the top overlay's content
/// is: (overlay, row, col, width, height), the row possibly above the viewport when cut.
#[derive(Debug, Default)]
pub struct Screen {
    pub lines: Vec<Line<'static>>,
    pub cursor: Option<(u16, u16)>,
    pub overlay: Option<(NodeId, i32, u16, u16, u16)>,
}

/// The node that receives keys: the top overlay (unless the user typed away from it), else a
/// valid focus, else the first input.
pub fn input_target(m: &Model, vs: &ViewState) -> Option<NodeId> {
    let top = m.top_overlay();
    if let Some(top) = top.filter(|t| vs.overlay_blur != Some(*t)) {
        return Some(top);
    }
    page_input(m, vs).or(top)
}

/// The input outside the overlays that keys go to: a valid focus (a control in an open
/// transcript cell counts once focused), else the first input outside the transcript.
pub(crate) fn page_input(m: &Model, vs: &ViewState) -> Option<NodeId> {
    let full = vs.mode == Mode::Fullscreen;
    let open = |id: NodeId| {
        let region = m.region_of(id);
        m.node(id).is_some_and(|n| !n.sealed && n.comp.focusable())
            && region != Some(OVERLAYS)
            && (full || !matches!(region, Some(HEAD | PANELS)))
            && m.doc_of(id).is_none_or(|d| d == m.doc())
            && !m.ancestors_sealed(id)
            && !m.hidden(id)
    };
    if let Some(f) = vs.focus.filter(|f| open(*f)) {
        return Some(f);
    }
    [BOTTOM, LIVE, PANELS]
        .into_iter()
        .flat_map(|r| m.subtree(r))
        .find(|id| open(*id))
}

fn toast_lines(vs: &ViewState, width: u16) -> Vec<Line<'static>> {
    vs.toasts
        .iter()
        .map(|t| {
            let (icon, style) = match t.level {
                Level::Info => ("ℹ", theme::accent()),
                Level::Success => ("✓", theme::ok()),
                Level::Warn => ("!", theme::warn()),
                Level::Error => ("✗", theme::danger()),
            };
            let line = Line::from(vec![
                Span::styled(format!("{icon} "), style),
                Span::styled(t.text.clone(), style),
            ]);
            clip(line, width as usize)
        })
        .collect()
}

/// The announcement of held dialogs: how many wait and the key that answers, over the oldest
/// one as it will open (muted, at most `cap` rows) unless a dialog is open already.
fn held_lines(m: &Model, vs: &ViewState, width: u16, ctx: &Ctx, cap: usize) -> Vec<Line<'static>> {
    let Some(first) = m.held().next() else {
        return Vec::new();
    };
    let key = vs.answer_key.as_ref().map_or("", |(_, name)| name.as_str());
    let when = if m.top_overlay().is_some() {
        "{n} waiting · {key} to answer after this dialog"
    } else {
        "{n} waiting · {key} to answer"
    };
    let count = m.held().count();
    let head = format!("! {}", fill(when, &[("n", &count), ("key", &key)]));
    let mut out = vec![clip(
        Line::from(Span::styled(head, theme::warn())),
        width as usize,
    )];
    if m.top_overlay().is_some() {
        return out;
    }
    let (body, _) = region(m, first, width.saturating_sub(2).max(1), ctx, None);
    let more = body.len() > cap;
    let shown = if more { cap.saturating_sub(1) } else { cap };
    for line in body.into_iter().take(shown) {
        let text = crate::text::plain(&line);
        out.push(clip(
            Line::from(Span::styled(format!("  {}", text.trim_end()), theme::muted())),
            width as usize,
        ));
    }
    if more {
        out.push(Line::from(Span::styled("  …", theme::muted())));
    }
    out
}

fn region(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
) -> (Vec<Line<'static>>, Option<(u16, u16)>) {
    let mut cursor = None;
    let lines = node_lines(m, id, width, ctx, target, &mut cursor);
    (lines, cursor)
}

/// Shown in a dialog the user typed away from.
const BLURRED_HINT: &str = "tab returns to this dialog";

/// The overlay in a rounded box like the boxed input: ╭─╮ │ … │ ╰─╯, content padded to the
/// inner width. Without the keys it is drawn muted, with a hint, and has no caret.
fn framed(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    focused: bool,
) -> (Vec<Line<'static>>, Option<(u16, u16)>) {
    let w = width.max(5) as usize;
    let inner = w - 4;
    let (mut lines, cursor) = region(m, id, inner as u16, ctx, focused.then_some(id));
    if !focused {
        lines.push(Line::from(Span::styled(BLURRED_HINT, source::rule(theme::muted()))));
    }
    let edge = if focused {
        theme::accent()
    } else {
        theme::muted()
    };
    let rule = |l: &str, r: &str| {
        let text = format!("{l}{}{r}", "─".repeat(w - 2));
        Line::from(Span::styled(text, source::rule(edge)))
    };
    let mut out = vec![rule("╭", "╮")];
    for l in lines {
        let body = clip(l, inner);
        let used: usize = body.spans.iter().map(|s| display_width(&s.content)).sum();
        let mut spans = vec![Span::styled("│ ", source::decor(edge))];
        spans.extend(body.spans);
        spans.push(Span::raw(" ".repeat(inner.saturating_sub(used))));
        spans.push(Span::styled(" │", source::decor(edge)));
        out.push(Line::from(spans));
    }
    out.push(rule("╰", "╯"));
    (out, cursor.map(|(r, c)| (r + 1, c + 2)))
}

/// Unflushed transcript lines: whole cells, or the unflushed tail of the head cell.
fn transcript_tail(m: &Model, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut folds = FirstFold::behind(m.written());
    for &id in m.unwritten() {
        let ctx = &folds.ctx(m, id, ctx);
        match m.flush_state(id) {
            Some(FlushState::Full) => {}
            Some(FlushState::Partial { src_off }) => {
                let parts = cell_parts(m, id, width, ctx);
                let (stable, pending, _) = parts.body.unwrap_or_default();
                out.extend(
                    stable
                        .into_iter()
                        .filter(|l| l.src >= src_off)
                        .map(|l| l.line),
                );
                out.extend(pending);
            }
            None => {
                out.extend(separator(m, id));
                let mut sink = None;
                out.extend(node_lines(m, id, width, ctx, None, &mut sink));
            }
        }
    }
    out
}

/// Composes the inline viewport, at most `rows - 2` lines.
pub fn inline(m: &Model, vs: &ViewState, width: u16, rows: u16, ctx: &Ctx) -> Screen {
    let max_h = rows.saturating_sub(2).max(1) as usize;
    let target = input_target(m, vs);

    // live content keeps one blank line from what is above it, scrollback included
    let mut upper = transcript_tail(m, width, ctx);
    let (live, _) = region(m, LIVE, width, ctx, None);
    if !live.is_empty() {
        upper.push(Line::default());
    }
    upper.extend(live);
    let mut toasts = held_lines(m, vs, width, ctx, max_h / 3);
    toasts.extend(toast_lines(vs, width));
    let mut told = 0;
    if !toasts.is_empty() {
        upper.push(Line::default());
        told = (toasts.len() + 1).min(max_h / 3);
    }
    upper.extend(toasts);

    // the overlay sits between the transcript and the bottom region and outranks the transcript;
    // a docked one takes the bottom region's place instead
    let docked = docked_overlay(m);
    let (mut bottom, mut bottom_cursor) = match docked {
        // its frame and the gap above it take three rows, and what is told stays in sight
        Some(top) => {
            let ctx = &ctx.within(max_h.saturating_sub(3 + told));
            framed(m, top, width, ctx, target == Some(top))
        }
        None => region(m, BOTTOM, width, ctx, target),
    };
    let (mut overlay, mut overlay_cursor) = match m.top_overlay() {
        // its frame takes two rows, and the bottom region has a gap above it
        Some(top) if docked.is_none() => {
            let taken = bottom.len() + usize::from(!bottom.is_empty()) + 2 + told;
            let ctx = &ctx.within(max_h.saturating_sub(taken));
            framed(m, top, width, ctx, target == Some(top))
        }
        _ => (Vec::new(), None),
    };
    if overlay_cursor.is_some() {
        bottom_cursor = None;
    }
    keep_gap_above(&mut bottom, &mut bottom_cursor);

    let mut bottom_cut = 0;
    if bottom.len() > max_h {
        let cut = bottom.len() - max_h;
        bottom_cut = cut;
        bottom.drain(..cut);
        bottom_cursor = bottom_cursor.and_then(|(r, c)| r.checked_sub(cut as u16).map(|r| (r, c)));
    }
    let room = max_h - bottom.len();
    let overlay_rows = overlay.len().saturating_sub(2) as u16;
    let mut overlay_cut = 0;
    if overlay.len() > room {
        let cut = overlay.len() - room;
        overlay_cut = cut;
        overlay.drain(..cut);
        overlay_cursor =
            overlay_cursor.and_then(|(r, c)| r.checked_sub(cut as u16).map(|r| (r, c)));
    }
    let room = room - overlay.len();
    if upper.len() > room {
        let cut = upper.len() - room + 1;
        upper.drain(..cut.min(upper.len()));
        if room > 0 {
            let marker = fill("⋯ {n} more lines above", &[("n", &cut)]);
            upper.insert(0, Line::from(Span::styled(marker, theme::muted())));
        }
    }

    let overlay_at = upper.len() as u16;
    let bottom_at = overlay_at + overlay.len() as u16;
    let cursor = overlay_cursor
        .map(|(r, c)| (overlay_at + r, c))
        .or(bottom_cursor.map(|(r, c)| (bottom_at + r, c)));

    let overlay_hit = match docked {
        // after the gap line and the top rule
        Some(top) => {
            let rows = bottom.len().saturating_sub(3) as u16;
            let row = bottom_at as i32 + 2 - bottom_cut as i32;
            Some((top, row, 2, width.saturating_sub(4).max(1), rows))
        }
        None => m.top_overlay().map(|top| {
            let row = overlay_at as i32 + 1 - overlay_cut as i32;
            (top, row, 2, width.saturating_sub(4).max(1), overlay_rows)
        }),
    };

    let mut lines = upper;
    lines.extend(overlay);
    lines.extend(bottom);
    Screen { lines, cursor, overlay: overlay_hit }
}

/// The top overlay when it asks to sit where the input box is.
pub(crate) fn docked_overlay(m: &Model) -> Option<NodeId> {
    m.top_overlay()
        .filter(|t| m.node(*t).is_some_and(|n| n.comp.docked()))
}

/// The bottom region always keeps one blank line from whatever is above it.
fn keep_gap_above(bottom: &mut Vec<Line<'static>>, cursor: &mut Option<(u16, u16)>) {
    if !bottom.is_empty() {
        bottom.insert(0, Line::default());
        *cursor = cursor.map(|(r, c)| (r + 1, c));
    }
}

/// Lines that belong to no node, as a surface's text.
fn whole<'a>(lines: &'a [Line<'static>]) -> select::Whole<'a> {
    select::Whole { lines, starts: Vec::new() }
}

fn draw_lines(buf: &mut Buffer, area: Rect, lines: &[Line<'static>]) {
    // rows past the screen (more fixed rows than it is tall) are not drawn
    let area = area.intersection(buf.area);
    for (i, line) in lines.iter().take(area.height as usize).enumerate() {
        buf.set_line(area.x, area.y + i as u16, line, area.width);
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
    let target = input_target(m, vs);
    let width = area.width;
    vs.screen_width = width;
    vs.screen_height = area.height;
    vs.surfaces.clear();
    vs.find_caret = None;

    // the head row (a tab strip of pages) across the top, over everything else
    let (head, head_rows) = panes::stacked(m, HEAD, width, ctx, target);
    let head_h = head.len().min(3).min(area.height as usize / 4) as u16;
    draw_lines(buf, Rect::new(area.x, area.y, width, head_h), &head);
    vs.head_rows = panes::visible_rows(&head_rows, 0, head_h as usize, area.y);
    vs.head_area = Rect::new(area.x, area.y, width, head_h);
    let body = Rect::new(area.x, area.y + head_h, width, area.height - head_h);

    // under it panes take the full height; the chat column between them holds the
    // transcript, the toasts, the live rows and the input
    let pane_list = !panes::panes(m).is_empty();
    let (mut column, mut pane_hits) = if pane_list {
        panes::split(m, body)
    } else {
        (body, Vec::new())
    };
    // without panes, other panel content takes the right third
    // (panel content that is not a pane; a hidden pane is not laid out at all)
    let loose: Vec<NodeId> = m
        .children(PANELS)
        .iter()
        .copied()
        .filter(|&id| m.comp_as::<Pane>(id).is_none())
        .collect();
    let has_panels = !pane_list && !loose.is_empty() && width >= 60;
    let panel_w = if has_panels {
        (width / 3).clamp(24, 60)
    } else {
        0
    };
    column.width -= panel_w;
    let cw = column.width;

    // a docked overlay replaces the bottom region, framed, and may take two thirds of the screen
    let docked = docked_overlay(m);
    let (mut bottom, mut bottom_cursor, bottom_rows) = match docked {
        Some(top) => {
            let ctx = &ctx.within((area.height as usize * 2 / 3).saturating_sub(3));
            let (lines, cursor) = framed(m, top, cw, ctx, target == Some(top));
            (lines, cursor, Vec::new())
        }
        None => panes::stacked_with_cursor(m, BOTTOM, cw, ctx, target),
    };
    let (mut live, _) = region(m, LIVE, cw, ctx, None);
    live.truncate((area.height / 3) as usize);
    // the row above the input is kept for the live rows, so a spinner coming and going does
    // not move the transcript: with nothing live it is the blank gap above the input
    let gap = live.is_empty();
    if gap {
        keep_gap_above(&mut bottom, &mut bottom_cursor);
    }
    let cap = match docked {
        Some(_) => area.height as usize * 2 / 3,
        None => (area.height / 2) as usize,
    };
    bottom.truncate(cap);
    // a caret cut off with its rows is not shown
    bottom_cursor = bottom_cursor.filter(|(r, _)| (*r as usize) < bottom.len());
    // short of rows, the input keeps its own first, then the live rows, then the toasts
    let mut room = (column.height as usize).saturating_sub(bottom.len());
    live.truncate(room);
    room -= live.len();
    let mut toasts = held_lines(m, vs, cw, ctx, (area.height / 3) as usize);
    toasts.extend(toast_lines(vs, cw));
    toasts.truncate(room);
    let fixed = (bottom.len() + live.len() + toasts.len()) as u16;
    let main_h = column.height.saturating_sub(fixed);
    let main = Rect::new(column.x, column.y, cw, main_h);
    let below = column.y + main_h;

    let reveal = vs.reveal(target);
    doc::draw(m, vs, buf, main, ctx, (target, reveal));

    for hit in pane_hits.iter_mut() {
        panes::draw(m, vs, hit, buf, ctx, (target, reveal));
    }
    vs.pane_hits = pane_hits;
    if has_panels {
        let pane = Rect::new(column.x + cw, body.y, panel_w, body.height);
        let inner = pane.width.saturating_sub(2);
        let mut sink = None;
        let mut panel_lines = Vec::new();
        for (i, &p) in loose.iter().enumerate() {
            if i > 0 {
                panel_lines.push(Line::default());
            }
            panel_lines.extend(node_lines(m, p, inner, ctx, None, &mut sink));
        }
        for y in 0..pane.height {
            buf.set_string(pane.x, pane.y + y, "│", theme::muted());
        }
        let content = Rect::new(pane.x + 2, pane.y, inner, pane.height);
        draw_lines(buf, content, &panel_lines);
        select::paint(vs, Surface::Panel, &mut whole(&panel_lines), content, 0, buf);
    }

    // under the transcript, in the chat column: toasts, the live rows, then the input
    let notes: Vec<Line<'static>> = toasts.into_iter().chain(live).collect();
    let notes_area = Rect::new(column.x, below, cw, notes.len() as u16);
    draw_lines(buf, notes_area, &notes);
    select::paint(vs, Surface::Notes, &mut whole(&notes), notes_area, 0, buf);
    let bottom_y = below + notes.len() as u16;
    let bottom_area = Rect::new(column.x, bottom_y, cw, bottom.len() as u16);
    draw_lines(buf, bottom_area, &bottom);
    select::paint(vs, Surface::Bottom, &mut whole(&bottom), bottom_area, 0, buf);
    let skip = u16::from(gap && docked.is_none() && !bottom_rows.is_empty());
    let room = bottom.len().saturating_sub(skip as usize);
    vs.bottom_rows = panes::visible_rows(&bottom_rows, 0, room, bottom_y + skip);
    vs.bottom_area = bottom_area;

    let mut cursor = bottom_cursor.map(|(r, c)| (column.x + c, bottom_y + r));
    vs.overlay_hit = None;
    if let Some(top) = docked {
        let rows = bottom.len().saturating_sub(3) as u16;
        vs.overlay_hit = Some((top, bottom_y as i32 + 2, column.x + 2, cw.saturating_sub(4), rows));
    } else if let Some(top) = m.top_overlay() {
        let focused = target == Some(top);
        let (modal_cursor, inner) = modal(m, vs, top, buf, ctx, focused);
        vs.overlay_hit = Some((top, inner.y as i32, inner.x, inner.width, inner.height));
        if focused {
            cursor = modal_cursor;
        }
    }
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
