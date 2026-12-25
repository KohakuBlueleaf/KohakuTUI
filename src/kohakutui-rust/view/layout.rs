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

use super::panes;
use super::render::{
    cell_parts, collect_controls, first_control, fold_in, navigable, node_lines, separator, Drawn,
    FirstFold,
};
use super::select::{self, Surface};
use super::ViewState;
use super::{Anchor, Mode};
use crate::model::{FlushState, Model, BOTTOM, HEAD, LIVE, OVERLAYS, PANELS};
use crate::proto::{Level, NodeId};
use crate::text::words::{fill, word};
use crate::text::{clip, display_width, source, theme};
use crate::widgets::{Cell, Ctx, Pane, Role};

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

/// What the keys do on the cell navigation is on: "enter use · c copy · e edit".
fn nav_hint(m: &Model, id: NodeId) -> Option<String> {
    let enter = first_control(m, id).map(|_| word("enter use"));
    let actions = m.comp_as::<Cell>(id).and_then(Cell::actions_hint);
    let parts: Vec<String> = enter.into_iter().chain(actions).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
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
    let mut folds = FirstFold::default();
    for &id in m.children(m.doc()) {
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

/// Every transcript line for full screen, with the foldable headers (line, node) and scroll
/// boxes (first line, height, node) at every depth. Sealed cells are cached by width, version,
/// expand-all and the hint in them; opening a nested header bumps its ancestors' versions.
struct Transcript {
    lines: Vec<Line<'static>>,
    /// Foldable headers: (line, node).
    heads: Vec<(usize, NodeId)>,
    /// Scroll boxes: (first line, lines, node).
    scrolls: Vec<(usize, usize, NodeId)>,
    /// The first line of each user message (the sticky prompt when scrolled past it).
    prompts: Vec<usize>,
    /// Each top-level node's first line (its separator included), in order.
    bases: Vec<(NodeId, usize)>,
    /// Top-level nodes that are not cells and take input (a page's tree): (first line after
    /// the separator, lines, node).
    plain: Vec<(usize, usize, NodeId)>,
    /// Input controls inside open cells.
    controls: Vec<Drawn>,
}

fn transcript_all(m: &Model, vs: &mut ViewState, width: u16, ctx: &Ctx) -> Transcript {
    let ctx = ctx.expanded(vs.expand_all);
    // the newest folded cell says how to open it: the node of the transcript it is in, and itself
    let hint = m
        .children(m.doc())
        .iter()
        .rev()
        .find_map(|&id| Some((id, fold_in(m, id, &ctx, true)?)));
    let mut out = Vec::new();
    let mut heads = Vec::new();
    let mut scrolls = Vec::new();
    let mut prompts = Vec::new();
    let mut bases = Vec::new();
    let mut plain = Vec::new();
    let mut controls = Vec::new();
    for &id in m.children(m.doc()) {
        let Some(node) = m.node(id).filter(|n| !n.hidden) else {
            continue;
        };
        bases.push((id, out.len()));
        out.extend(separator(m, id));
        let base = out.len();
        if m.comp_as::<Cell>(id).is_some_and(|c| c.role == Role::User) {
            prompts.push(base);
        }

        let ctx = ctx.hinting(hint.filter(|h| h.0 == id).map(|h| h.1));
        let drawn_for = (width, node.version, vs.expand_all, ctx.hint);
        let cached = vs
            .cache
            .get(&id)
            .filter(|c| node.sealed && c.0 == drawn_for);
        let (lines, h, sc) = match cached {
            Some(c) => (c.1.clone(), c.2.clone(), c.3.clone()),
            None => {
                let rendered = if m.comp_as::<Cell>(id).is_some() {
                    // an open cell's controls (a form in a reply) take clicks where drawn
                    let (mut parts, found) = collect_controls(|| cell_parts(m, id, width, &ctx));
                    let placed = |d: Drawn| Drawn { row: out.len() + d.row, ..d };
                    controls.extend(found.into_iter().map(placed));
                    let mut h = std::mem::take(&mut parts.heads);
                    let sc = std::mem::take(&mut parts.scrolls);
                    if navigable(m, id) {
                        h.insert(0, (0, id));
                    }
                    (parts.all(), h, sc)
                } else {
                    // a page's own nodes draw the focus too, containers down to the control
                    let mut sink = None;
                    let (lines, found) =
                        collect_controls(|| node_lines(m, id, width, &ctx, ctx.focus, &mut sink));
                    let placed = |d: Drawn| Drawn { row: out.len() + d.row, ..d };
                    controls.extend(found.into_iter().filter(|d| d.id != id).map(placed));
                    (lines, Vec::new(), Vec::new())
                };
                if node.sealed {
                    let (l, h, sc) = &rendered;
                    let entry = (drawn_for, l.clone(), h.clone(), sc.clone());
                    vs.cache.insert(id, entry);
                }
                rendered
            }
        };
        // (only ones that take input: text and links keep the transcript's own handling)
        if m.comp_as::<Cell>(id).is_none() && node.comp.focusable() && !node.sealed {
            plain.push((base, lines.len(), id));
        }
        heads.extend(h.into_iter().map(|(i, n)| (base + i, n)));
        scrolls.extend(sc.into_iter().map(|(i, len, n)| (base + i, len, n)));
        out.extend(lines);
    }
    vs.cache.retain(|id, _| m.contains(*id));
    Transcript { lines: out, heads, scrolls, prompts, bases, plain, controls }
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

    let t = transcript_all(m, vs, main.width, ctx);
    let Transcript { lines, heads, scrolls, prompts, bases, plain, controls } = t;
    let total = lines.len();
    let h = main_h as usize;
    // follow: scrolled up, the line at the top of the view stays there whatever changes below
    // or around it (new lines, a re-wrap, a fold), until the user scrolls; messages that arrive
    // meanwhile below it are counted
    hold_still(vs, &bases, total, h);
    match vs.anchor.filter(|a| vs.scroll > 0 && vs.scroll == a.scroll) {
        Some(a) => {
            if let Some(&(_, base)) = bases.iter().find(|(id, _)| *id == a.node) {
                let top = (base + a.offset).min(total);
                // 0 would follow again, which is right only while a selection holds the view
                let least = usize::from(vs.hold.is_none());
                vs.scroll = total.saturating_sub(top + h).max(least);
            }
            vs.unseen += cells_below(&bases, a.node).map_or(0, |n| n.saturating_sub(a.below));
        }
        None if vs.scroll == 0 => vs.unseen = 0,
        None => {}
    }
    vs.anchor = None;
    // the header focused by keyboard navigation stays in view; a removed one ends navigation
    if vs
        .nav
        .is_some_and(|n| !heads.iter().any(|(_, id)| *id == n))
    {
        vs.nav = None;
    }
    if let Some(&(i, _)) = vs.nav.and_then(|n| heads.iter().find(|(_, id)| *id == n)) {
        // clear of a sticky prompt on the first row
        let above = usize::from(prompts.iter().any(|&at| at < i) && h > 2);
        let lowest = (total - i + above).saturating_sub(h);
        vs.scroll = vs
            .scroll
            .clamp(lowest, (total - i).saturating_sub(1).max(lowest));
    }
    // find: the matching lines (counted from the bottom); a jump brings the current one into
    // the middle of the view
    let found = find_lines(vs, &lines);
    if let Some(find) = vs.find.as_mut() {
        find.total = found.len();
        find.current = find.current.min(found.len().saturating_sub(1));
        if find.jump {
            find.jump = false;
            if let Some(&line) = found.get(found.len().saturating_sub(1 + find.current)) {
                vs.scroll = total.saturating_sub(line + 1 + h / 2);
                vs.nav = None;
            }
        }
    }
    // a control in the document that just got the keys, or the row a key moved to, comes into
    // view
    let reveal = vs.reveal(target);
    let spots = controls
        .iter()
        .map(|d| (d.row, d.rows, d.id))
        .chain(plain.iter().copied());
    if let Some(spot) = panes::spot(m, spots, target, reveal, h) {
        let start = total.saturating_sub(vs.scroll.min(total.saturating_sub(h)) + h);
        // clear of the "more below" note on the last row and a sticky prompt on the first
        let mut moved = panes::into_view(start, h.saturating_sub(1).max(1), spot);
        if moved == spot.0 && prompts.iter().any(|&at| at < moved) {
            moved -= 1;
        }
        if moved != start {
            vs.scroll = total.saturating_sub(moved + h);
        }
    }
    let max_scroll = total.saturating_sub(h);
    vs.scroll = vs.scroll.min(max_scroll);
    let end = total - vs.scroll;
    let start = end.saturating_sub(h);
    draw_lines(buf, main, &lines[start..end]);
    if vs.hold.is_some() {
        vs.hold = Some(vs.scroll);
    }
    let top_node = bases.iter().rev().find(|(_, b)| *b <= start);
    vs.follow_top =
        top_node.map(|&(id, base)| (id, start - base, cells_below(&bases, id).unwrap_or(0)));
    if let Some(find) = vs.find.clone() {
        let current = found
            .get(found.len().saturating_sub(1 + find.current))
            .copied();
        mark_found(buf, main, &lines, start, end, &find.query, current);
    }
    let starts = bases.iter().map(|&(id, at)| (at, id)).collect();
    select::paint(vs, Surface::Main, &lines, starts, main, start, buf);
    vs.main_area = main;
    // top-level nodes that are not cells (a page's tree or table) take clicks
    vs.doc_rows = panes::visible_rows(&plain, start, end - start, main.y);
    vs.control_rows = panes::visible_controls(&controls, start, end - start, (main.x, main.y));
    if vs.scroll > 0 {
        // the node holding the top line, and how far into it, for the next frame
        if let Some(&(node, base)) = bases.iter().rev().find(|(_, b)| *b <= start) {
            let offset = start - base;
            let below = cells_below(&bases, node).unwrap_or(0);
            vs.anchor = Some(Anchor { node, offset, scroll: vs.scroll, below });
        }
    }
    // which message holds the first and the last row of the view
    let nav_at = heads
        .iter()
        .find(|(_, id)| vs.nav == Some(*id))
        .map(|&(i, _)| i);
    let picked = |line: usize| {
        let base = |line: usize| bases.iter().rev().map(|b| b.1).find(|&b| b <= line);
        let head = heads.iter().rev().map(|h| h.0).find(|&i| i <= line);
        nav_at.is_some_and(|at| head == Some(at) && base(line) == base(at))
    };
    let covers_picked = end - start == h && h > 0 && picked(end - 1) && !picked(start);
    vs.heads = heads.iter().map(|(_, id)| *id).collect();
    vs.hits = heads
        .into_iter()
        .filter(|(i, _)| (start..end).contains(i))
        .map(|(i, id)| (main.y + (i - start) as u16, main.width, id))
        .collect();
    vs.scroll_hits = scrolls
        .into_iter()
        .filter(|(i, len, _)| *i < end && i + len > start)
        .map(|(i, len, id)| {
            let top = i.max(start);
            let bottom = (i + len).min(end);
            (main.y + (top - start) as u16, (bottom - top) as u16, id)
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
        buf.set_style(Rect::new(main.x, y, w, 1), style);
    }
    // scrolled past a prompt: the last one above the view stays on the top row
    if let Some(&at) = prompts.iter().rev().find(|&&at| at < start) {
        if main_h > 2 {
            select::cover(vs, main, main.y, buf);
            let band = theme::inked(theme::user_band());
            buf.set_style(Rect::new(main.x, main.y, main.width, 1), band);
            buf.set_line(main.x, main.y, &lines[at], main.width);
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
    }
    if let Some(find) = vs.find.as_ref().filter(|_| main_h > 0) {
        // the find bar takes the bottom row of the transcript, over the "↓ more" note
        let y = main.y + main_h - 1;
        let count = match find.total {
            0 if find.query.is_empty() => String::new(),
            0 => format!("  {}", word("no match")),
            n => format!("  {}/{n}", n - find.current),
        };
        let hint = format!("  {}", word("↑ older · ↓ newer · esc"));
        let head = format!(" {} {}", word("find:"), find.query);
        select::cover(vs, main, y, buf);
        let line = Line::from(vec![
            Span::styled(head.clone(), theme::selection()),
            Span::styled(count, theme::accent()),
            Span::styled(hint, theme::muted()),
        ]);
        buf.set_line(main.x, y, &line, main.width);
        vs.find_caret = Some((main.x + display_width(&head) as u16, y));
    } else if let Some(hint) = vs.nav.and_then(|n| nav_hint(m, n)).filter(|_| main_h > 0) {
        // a navigated message: its keys on the bottom row, or on the top one when the
        // message itself is at the bottom
        let y = if covers_picked {
            main.y
        } else {
            main.y + main_h - 1
        };
        select::cover(vs, main, y, buf);
        let line = Line::from(vec![
            Span::styled(format!(" {hint} "), theme::selection()),
            Span::styled(format!("  {}", word("↑↓ move · esc")), theme::muted()),
        ]);
        buf.set_line(main.x, y, &line, main.width);
    } else if vs.scroll > 0 && main_h > 0 {
        let text = if vs.unseen > 0 {
            format!(" {} ", fill("↓ {n} new · ctrl+end", &[("n", &vs.unseen)]))
        } else {
            format!(" {} ", fill("↓ {n} more · ctrl+end", &[("n", &vs.scroll)]))
        };
        // a mark, not a selection: the keys are elsewhere
        let style = theme::accent().add_modifier(Modifier::BOLD);
        let note = Line::from(Span::styled(text, theme::layer("raised").patch(style)));
        // on the top row instead when the bottom one holds the navigated header
        let bottom = main.y + main_h - 1;
        let covers = vs
            .hits
            .iter()
            .any(|&(y, _, id)| y == bottom && vs.nav == Some(id));
        let y = if covers { main.y } else { bottom };
        // the note's row is its own: what was drawn under it is cleared, not half covered
        select::cover(vs, main, y, buf);
        buf.set_line(main.x, y, &note, main.width);
    }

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
        select::paint(vs, Surface::Panel, &panel_lines, Vec::new(), content, 0, buf);
    }

    // under the transcript, in the chat column: toasts, the live rows, then the input
    let notes: Vec<Line<'static>> = toasts.into_iter().chain(live).collect();
    let notes_area = Rect::new(column.x, below, cw, notes.len() as u16);
    draw_lines(buf, notes_area, &notes);
    select::paint(vs, Surface::Notes, &notes, Vec::new(), notes_area, 0, buf);
    let bottom_y = below + notes.len() as u16;
    let bottom_area = Rect::new(column.x, bottom_y, cw, bottom.len() as u16);
    draw_lines(buf, bottom_area, &bottom);
    select::paint(vs, Surface::Bottom, &bottom, Vec::new(), bottom_area, 0, buf);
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

/// How many top-level nodes stand below `node`; none when it is gone.
fn cells_below(bases: &[(NodeId, usize)], node: NodeId) -> Option<usize> {
    let at = bases.iter().position(|(id, _)| *id == node)?;
    Some(bases.len() - 1 - at)
}

/// While text is being selected or stays selected, a view that follows new lines keeps its top
/// line instead (they are counted, as when the user has scrolled up), until the user scrolls.
fn hold_still(vs: &mut ViewState, bases: &[(NodeId, usize)], total: usize, height: usize) {
    match vs.hold {
        Some(at) if at != vs.scroll => vs.hold = None,
        Some(0) => {
            let Some((node, offset, seen)) = vs.follow_top else {
                return;
            };
            let base = bases.iter().find(|(id, _)| *id == node).map(|(_, b)| *b);
            let top = base.map_or(total, |b| b + offset);
            vs.scroll = total.saturating_sub(top + height);
            if vs.scroll > 0 {
                vs.unseen = cells_below(bases, node).map_or(0, |n| n.saturating_sub(seen));
                vs.hold = Some(vs.scroll);
            }
        }
        _ => {}
    }
}

/// Lines of the transcript containing the find query (case-insensitive), top to bottom.
fn find_lines(vs: &ViewState, lines: &[Line<'static>]) -> Vec<usize> {
    let Some(query) = vs.find.as_ref().map(|f| f.query.to_lowercase()) else {
        return Vec::new();
    };
    if query.is_empty() {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| crate::text::plain(l).to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect()
}

/// Highlights every match of `query` in the drawn lines; the current line's matches stronger.
fn mark_found(
    buf: &mut Buffer,
    main: Rect,
    lines: &[Line<'static>],
    start: usize,
    end: usize,
    query: &str,
    current: Option<usize>,
) {
    if query.is_empty() {
        return;
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    for (i, line) in lines.iter().enumerate().take(end).skip(start) {
        let text: Vec<char> = crate::text::plain(line).chars().collect();
        let lower: Vec<char> = text.iter().flat_map(|c| c.to_lowercase()).collect();
        if lower.len() != text.len() {
            continue; // a character whose lower case is longer: columns would not line up
        }
        let y = main.y + (i - start) as u16;
        let style = if current == Some(i) {
            theme::selection()
        } else {
            theme::user_band()
        };
        let mut at = 0;
        while at + q.len() <= lower.len() {
            if lower[at..at + q.len()] == q[..] {
                let col: String = text[..at].iter().collect();
                let hit: String = text[at..at + q.len()].iter().collect();
                let x = main.x + display_width(&col) as u16;
                let w = display_width(&hit) as u16;
                if x < main.right() {
                    let w = w.min(main.right() - x);
                    buf.set_style(Rect::new(x, y, w, 1), style);
                }
                at += q.len();
            } else {
                at += 1;
            }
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
    select::paint(vs, Surface::Overlay(id), &lines, Vec::new(), inner, 0, buf);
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
