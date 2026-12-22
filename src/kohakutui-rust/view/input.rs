//! Key routing (design §7.1): ctrl+c and bound chords first, then the answer key (it opens the
//! oldest held dialog; nothing else reaches one), then the top overlay (esc closes it, or holds
//! it again), then the focused input, then the built-in keys (mode toggle, scrolling, focus
//! cycling).
//! A character or paste the dialog does not take goes to the page's input instead, which keeps
//! the keys until a submit, tab or esc there hands them back to the dialog.
//! Mouse events exist only in full screen: the wheel scrolls, a click opens a folded cell.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;

use super::layout::{input_target, page_input};
use super::{Selection, ViewState};
use crate::model::{Model, BOTTOM, HEAD, LIVE, PANELS};
use crate::proto::{Event, Mode, NodeId};
use crate::widgets::{Emit, Input, Mouse, MouseAct};

/// How long a held dialog must have been on screen before the answer key opens it, so a key
/// meant for the one before it never does.
const OFFERED_FOR: Duration = Duration::from_millis(400);

/// What the engine must do after a key, beyond the events already queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    ToggleMode,
    /// ctrl+o: open every folded cell (switching to full screen from inline).
    ExpandAll,
    Interrupt,
}

/// Routes one input; semantic events go to `events`.
pub fn handle_input(
    m: &mut Model,
    vs: &mut ViewState,
    input: Input,
    events: &mut Vec<Event>,
) -> Outcome {
    let top = m.top_overlay();
    vs.track_overlay(top);
    let target = input_target(m, vs);

    if let Input::Key { code, mods, .. } = &input {
        let (code, mods) = (*code, *mods);
        if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
            return Outcome::Interrupt;
        }
        if vs.find.is_some() && vs.mode == Mode::Fullscreen && top.is_none() {
            if let Some(outcome) = find_key(vs, code, mods) {
                return outcome;
            }
        }
        if let Some((_, action)) = vs.bindings.iter().find(|(c, _)| c.matches(code, mods)) {
            events.push(Event::Action { name: action.clone(), focus: target });
            return Outcome::Redraw;
        }
        let answers = |(c, _): &(super::Chord, String)| c.matches(code, mods);
        if vs.answer_key.as_ref().is_some_and(answers) && m.held().next().is_some() {
            if let Some((id, since)) = vs.offered.filter(|_| top.is_none()) {
                if since.elapsed() >= OFFERED_FOR && m.held().next() == Some(id) {
                    m.answer_held(id);
                }
            }
            return Outcome::Redraw;
        }
        if code == KeyCode::Char('f')
            && mods == KeyModifiers::CONTROL
            && vs.mode == Mode::Fullscreen
        {
            vs.find = Some(super::Find { editing: true, ..Default::default() });
            return Outcome::Redraw;
        }
        if code == KeyCode::Char('t') && mods == KeyModifiers::CONTROL {
            return Outcome::ToggleMode;
        }
        if code == KeyCode::Char('o') && mods == KeyModifiers::CONTROL {
            return Outcome::ExpandAll;
        }
        if let Some(outcome) = navigate(m, vs, code, mods, events) {
            return outcome;
        }
        // ctrl+end / ctrl+home jump the full-screen transcript even while an input has focus
        if vs.mode == Mode::Fullscreen && mods.contains(KeyModifiers::CONTROL) {
            match code {
                KeyCode::End => {
                    vs.scroll = 0;
                    return Outcome::Redraw;
                }
                KeyCode::Home => {
                    // the layout clamps this to the top of the transcript
                    vs.scroll = usize::MAX / 2;
                    return Outcome::Redraw;
                }
                _ => {}
            }
        }
        // panes: alt+←/→ moves the focused pane's divider; F6 / shift+F6 step between areas
        if vs.mode == Mode::Fullscreen && top.is_none() {
            if super::panes::resize_key(m, vs, target, code, mods, events) {
                return Outcome::Redraw;
            }
            if code == KeyCode::F(6) {
                cycle_area(m, vs, mods.contains(KeyModifiers::SHIFT));
                return Outcome::Redraw;
            }
        }
        if code == KeyCode::Esc {
            if let Some(top) = top.filter(|t| target == Some(*t)) {
                if m.hold_again(top) {
                    return Outcome::Redraw;
                }
                events.push(Event::Close { id: top, reason: "escape".into() });
                return Outcome::Redraw;
            }
        }
    }

    if let Some(t) = target {
        let (handled, submitted) = deliver(m, t, &input, events);
        if handled {
            if submitted && top.is_some_and(|o| o != t) {
                vs.overlay_blur = None;
            }
            return Outcome::Redraw;
        }
        // a docked dialog has replaced the input box: its keys never leave it
        let docked = super::layout::docked_overlay(m).is_some();
        if let Some(top) = top.filter(|o| *o == t && is_text(&input) && !docked) {
            if let Some(page) = page_input(m, vs) {
                vs.overlay_blur = Some(top);
                deliver(m, page, &input, events);
                return Outcome::Redraw;
            }
        }

        // ↓ that the dialog does not use leaves it for the input below
        let down = matches!(input, Input::Key { code: KeyCode::Down, .. });
        if top == Some(t) && down && !docked && page_input(m, vs).is_some() {
            vs.overlay_blur = Some(t);
            return Outcome::Redraw;
        }

        // typing on a node that takes no text (a focused button) goes to the first input that
        // does, the bottom region's first
        if top.is_none_or(|o| o != t) && is_text(&input) {
            let inputs = [BOTTOM, LIVE, PANELS]
                .into_iter()
                .flat_map(|r| m.subtree(r))
                .filter(|id| {
                    *id != t && m.node(*id).is_some_and(|n| !n.sealed && n.comp.focusable())
                })
                .collect::<Vec<_>>();
            for other in inputs {
                if deliver(m, other, &input, events).0 {
                    vs.focus = Some(other);
                    return Outcome::Redraw;
                }
            }
        }
    }

    let Input::Key { code, .. } = input else {
        return Outcome::Nothing;
    };

    // tab or esc the input did not use hands the keys back to the dialog it left
    if top.is_some_and(|o| vs.overlay_blur == Some(o))
        && matches!(code, KeyCode::Tab | KeyCode::Esc)
    {
        vs.overlay_blur = None;
        return Outcome::Redraw;
    }

    // esc on a control in the transcript (a form in a reply), the head row or a pane gives the
    // keys back to the input
    if code == KeyCode::Esc && top.is_none() {
        let away = |t: &NodeId| {
            m.doc_of(*t) == Some(m.doc()) || matches!(m.region_of(*t), Some(HEAD | PANELS))
        };
        if let Some(t) = target.filter(away) {
            let back = m.subtree(BOTTOM).into_iter().find(|id| {
                *id != t && m.node(*id).is_some_and(|n| !n.sealed && n.comp.focusable())
            });
            vs.focus = back;
            return Outcome::Redraw;
        }
    }

    // a bare esc with no dialog is the application's (e.g. interrupt the running turn)
    if code == KeyCode::Esc && top.is_none() {
        events.push(Event::Action { name: "escape".into(), focus: target });
        return Outcome::Redraw;
    }
    builtin(m, vs, code)
}

/// Gives `input` to node `id`; returns (handled, it submitted).
fn deliver(m: &mut Model, id: NodeId, input: &Input, events: &mut Vec<Event>) -> (bool, bool) {
    let mut emits = Vec::new();
    let handled = match m.node_mut(id) {
        Some(node) if !node.sealed => node.comp.on_input(input, &mut emits),
        _ => false,
    };
    if !handled {
        return (false, false);
    }
    let submitted = emits.iter().any(|e| matches!(e, Emit::Submit(_)));
    events.extend(emits.into_iter().map(|e| to_event(id, e)));
    m.bump(id);
    (true, submitted)
}

/// Typing: a paste or a character without ctrl.
fn is_text(input: &Input) -> bool {
    match input {
        Input::Paste(_) => true,
        Input::Key { code: KeyCode::Char(_), mods, .. } => !mods.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

/// One mouse event; returns whether the frame changed. With a dialog open it goes to the dialog
/// (a click there also gives it the keys back); otherwise, in full screen, the wheel scrolls the
/// transcript and a click on a folded cell's header opens or shuts it.
pub fn handle_mouse(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    col: u16,
    row: u16,
    events: &mut Vec<Event>,
) -> bool {
    const WHEEL: usize = 3;
    vs.track_overlay(m.top_overlay());
    if let Some(top) = m.top_overlay() {
        if overlay_mouse(m, vs, top, kind, col, row, events) {
            return true;
        }
        // a press away from the dialog closes it (as esc would) and goes on to what it hit,
        // so a dialog never holds the rest of the screen hostage
        let press = matches!(kind, MouseEventKind::Down(MouseButton::Left | MouseButton::Middle));
        if !press || vs.mode != Mode::Fullscreen || on_dialog(m, vs, top, col, row) {
            return false;
        }
        if !m.hold_again(top) {
            events.push(Event::Close { id: top, reason: "escape".into() });
        }
        vs.overlay_blur = None;
    }
    if vs.mode != Mode::Fullscreen {
        return false;
    }
    if let Some(done) = super::panes::mouse(m, vs, kind, col, row, events) {
        return done;
    }
    let header_at = |vs: &ViewState| {
        let x = vs.main_area.x;
        vs.hits
            .iter()
            .find(|(y, w, _)| *y == row && col >= x && col < x + *w)
            .map(|&(_, _, id)| id)
    };
    match kind {
        // the pointer tints the header it is over; redraw only when that changes
        MouseEventKind::Moved => {
            let hover = header_at(vs);
            let link = vs
                .link_hits
                .iter()
                .find(|(y, x0, x1, _)| *y == row && (*x0..*x1).contains(&col))
                .map(|h| h.3);
            if hover == vs.hover && link == vs.link_hover {
                return false;
            }
            vs.hover = hover;
            vs.link_hover = link;
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let up = kind == MouseEventKind::ScrollUp;
            // over a scroll box the wheel scrolls the box, elsewhere the transcript
            let boxed = vs
                .scroll_hits
                .iter()
                .find(|(y, h, _)| row >= *y && row < y + h)
                .map(|&(y, _, id)| (y, id));
            if let Some((y, id)) = boxed {
                let act = if up {
                    MouseAct::ScrollUp
                } else {
                    MouseAct::ScrollDown
                };
                let mouse = Mouse { act, row: row - y, col, width: 0 };
                let mut emits = Vec::new();
                let moved = m
                    .node_mut(id)
                    .is_some_and(|n| n.comp.on_mouse(&mouse, &mut emits));
                if moved {
                    m.bump(id);
                    return true;
                }
            }
            if up {
                vs.scroll += WHEEL;
            } else {
                vs.scroll = vs.scroll.saturating_sub(WHEEL);
            }
        }
        // a press starts a possible selection (and toggles a header); a drag selects; the
        // release copies what was selected
        MouseEventKind::Down(MouseButton::Left) => {
            // only a visible selection needs a redraw when the press clears it
            let had = vs.selection.take().is_some_and(|s| s.anchor != s.head);
            vs.selection = Some(Selection::new((col, row), selection_bounds(m, vs, col, row)));
            match header_at(vs) {
                // a header folds; a message with actions is picked for its keys
                Some(id) if super::render::foldable(m, id) => m.toggle_open(id),
                Some(id) => vs.nav = Some(id),
                None => return had,
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            let Some(sel) = vs.selection.as_mut().filter(|s| !s.done) else {
                return false;
            };
            let head = sel.clamp((col, row));
            if sel.head == head {
                return false;
            }
            sel.head = head;
        }
        MouseEventKind::Up(MouseButton::Left) => {
            let Some(sel) = vs.selection.as_mut() else {
                return false;
            };
            if sel.anchor == sel.head {
                // a plain click: nothing selected; on a link it reports the URL
                vs.selection = None;
                let hit = vs
                    .link_hits
                    .iter()
                    .find(|(y, x0, x1, _)| *y == row && (*x0..*x1).contains(&col));
                if let Some(url) = hit.and_then(|h| crate::text::link::url(h.3)) {
                    events.push(Event::Link { url });
                }
                return false;
            }
            sel.head = sel.clamp((col, row));
            sel.done = true;
        }
        _ => return false,
    }
    true
}

/// Transcript navigation in full screen: ctrl+↑ enters it on the last header; ↑↓ (j/k) move
/// between foldable headers, enter or space toggles one, esc or any other key leaves it (the
/// key then goes on as usual). None when the key is not navigation's.
fn navigate(
    m: &mut Model,
    vs: &mut ViewState,
    code: KeyCode,
    mods: KeyModifiers,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if vs.mode != Mode::Fullscreen || m.top_overlay().is_some() {
        vs.nav = None;
        return None;
    }
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let at = vs.nav.and_then(|n| vs.heads.iter().position(|h| *h == n));
    // a navigated cell's own keys first (copy, edit, retry)
    if let (Some(id), KeyCode::Char(c)) = (vs.nav, code) {
        let action = m
            .comp_as::<crate::widgets::Cell>(id)
            .and_then(|cell| cell.actions.iter().find(|(k, _, _)| *k == c))
            .map(|(_, _, value)| value.clone());
        if let Some(name) = action.filter(|_| !ctrl) {
            events.push(Event::Action { name, focus: Some(id) });
            return Some(Outcome::Redraw);
        }
    }
    match (vs.nav, code) {
        (None, KeyCode::Up) if ctrl => vs.nav = vs.heads.last().copied(),
        (None, _) => return None,
        (Some(_), KeyCode::Up | KeyCode::Char('k')) => {
            let i = at.map_or(vs.heads.len().saturating_sub(1), |i| i.saturating_sub(1));
            vs.nav = vs.heads.get(i).copied();
        }
        (Some(_), KeyCode::Down | KeyCode::Char('j')) => {
            let i = at.map_or(0, |i| (i + 1).min(vs.heads.len().saturating_sub(1)));
            vs.nav = vs.heads.get(i).copied();
        }
        (Some(id), KeyCode::Enter | KeyCode::Char(' ')) => m.toggle_open(id),
        (Some(_), KeyCode::Esc) => vs.nav = None,
        (Some(_), _) => {
            vs.nav = None;
            return None;
        }
    }
    Some(Outcome::Redraw)
}

/// Whether a press lands on the dialog's box (its frame included) or, docked, anywhere in the
/// input area it took over.
fn on_dialog(m: &Model, vs: &ViewState, top: NodeId, col: u16, row: u16) -> bool {
    if super::layout::docked_overlay(m) == Some(top) {
        let b = vs.bottom_area;
        if col >= b.x && col < b.x + b.width && row >= b.y && row < b.y + b.height {
            return true;
        }
    }
    let Some((_, y, x, w, h)) = vs.overlay_hit.filter(|hit| hit.0 == top) else {
        // not drawn yet: nothing to tell, keep it
        return true;
    };
    let (row, col) = (i32::from(row), i32::from(col));
    let (x, w) = (i32::from(x), i32::from(w));
    row >= y - 2 && row < y + i32::from(h) + 2 && col >= x - 2 && col < x + w + 2
}

fn overlay_mouse(
    m: &mut Model,
    vs: &mut ViewState,
    top: NodeId,
    kind: MouseEventKind,
    col: u16,
    row: u16,
    events: &mut Vec<Event>,
) -> bool {
    let Some((_, y, x, w, h)) = vs.overlay_hit.filter(|hit| hit.0 == top) else {
        return false;
    };
    let act = match kind {
        MouseEventKind::Down(MouseButton::Left) => MouseAct::Click,
        MouseEventKind::ScrollUp => MouseAct::ScrollUp,
        MouseEventKind::ScrollDown => MouseAct::ScrollDown,
        _ => return false,
    };
    // only the dialog's own content counts: a click on the input below keeps its keys there
    let r = i32::from(row) - y;
    if r < 0 || r >= i32::from(h) || col < x || col >= x.saturating_add(w) {
        return false;
    }

    vs.overlay_blur = None;
    let mouse = Mouse { act, row: r as u16, col: col - x, width: w };
    let mut emits = Vec::new();
    if let Some(node) = m.node_mut(top).filter(|n| !n.sealed) {
        if node.comp.on_mouse(&mouse, &mut emits) {
            m.bump(top);
        }
    }
    events.extend(emits.into_iter().map(|e| to_event(top, e)));
    true
}

fn builtin(m: &Model, vs: &mut ViewState, code: KeyCode) -> Outcome {
    const PAGE: usize = 10;
    match (code, vs.mode) {
        (KeyCode::PageUp, Mode::Fullscreen) => vs.scroll += PAGE,
        (KeyCode::PageDown, Mode::Fullscreen) => vs.scroll = vs.scroll.saturating_sub(PAGE),
        // ↑/↓ that the focused input did not use step between inputs in layout order
        (KeyCode::Up | KeyCode::Down, _) if m.top_overlay() == vs.overlay_blur => {
            let inputs = focusable(m, vs.mode);
            let cur = input_target(m, vs).and_then(|t| inputs.iter().position(|i| *i == t));
            let next = match (cur, code) {
                (Some(i), KeyCode::Down) if i + 1 < inputs.len() => i + 1,
                (Some(i), KeyCode::Up) if i > 0 => i - 1,
                _ => return Outcome::Nothing,
            };
            vs.focus = Some(inputs[next]);
        }
        (KeyCode::Tab, _) | (KeyCode::BackTab, _) => {
            let inputs = focusable(m, vs.mode);
            if inputs.is_empty() {
                return Outcome::Nothing;
            }
            let cur = vs.focus.and_then(|f| inputs.iter().position(|i| *i == f));
            let n = inputs.len();
            let next = match (cur, code) {
                (Some(i), KeyCode::BackTab) => (i + n - 1) % n,
                (Some(i), _) => (i + 1) % n,
                (None, _) => 0,
            };
            vs.focus = Some(inputs[next]);
        }
        _ => return Outcome::Nothing,
    }
    Outcome::Redraw
}

/// Every open focusable node in layout order: controls in the shown document's open cells
/// (forms in a reply that is still live), the live region, then, in full screen, the head
/// row and the panes, and the bottom region.
/// The area a selection pressed at `(col, row)` stays in: the open dialog, a pane's content (its
/// divider left out), the input region, or the transcript; the whole screen otherwise.
pub(crate) fn selection_bounds(m: &Model, vs: &ViewState, col: u16, row: u16) -> Rect {
    let inside = |r: Rect| col >= r.x && col < r.right() && row >= r.y && row < r.bottom();
    if let Some((_, top, x, w, h)) = vs.overlay_hit {
        let r = Rect::new(x, top.max(0) as u16, w, h);
        if inside(r) {
            return r;
        }
    }
    for hit in vs.pane_hits.iter().filter(|h| !h.strip) {
        if inside(hit.area) {
            return hit.content();
        }
    }
    // a boxed input: inside its border
    let boxed = vs.bottom_rows.iter().find(|(y, h, id, _)| {
        row >= *y
            && row < y + h
            && m.comp_as::<crate::widgets::Composer>(*id)
                .is_some_and(|c| c.boxed)
    });
    if let Some(&(y, h, _, first)) = boxed {
        let a = vs.bottom_area;
        // the top border is the node's first row (unless scrolled off), the bottom its last
        let top = if first == 0 { y + 1 } else { y };
        let r = Rect::new(a.x + 2, top, a.width.saturating_sub(4), (y + h).saturating_sub(top + 1));
        if inside(r) {
            return r;
        }
    }
    [vs.bottom_area, vs.main_area]
        .into_iter()
        .find(|r| inside(*r))
        // (a literal: `Rect::new` would shrink it to fit u16 cells)
        .unwrap_or(Rect { x: 0, y: 0, width: u16::MAX, height: u16::MAX })
}

pub(crate) fn focusable(m: &Model, mode: Mode) -> Vec<NodeId> {
    let full = mode == Mode::Fullscreen;
    let regions = [
        Some(m.doc()),
        Some(LIVE),
        full.then_some(HEAD),
        full.then_some(PANELS),
    ];
    regions
        .into_iter()
        .flatten()
        .chain([BOTTOM])
        .flat_map(|r| m.subtree(r))
        .filter(|id| m.node(*id).is_some_and(|n| !n.sealed && n.comp.focusable()))
        .filter(|id| !m.ancestors_sealed(*id) && !m.hidden(*id))
        .collect()
}

/// Moves the keys to the next area (the document, the head row, each open pane, the input)
/// that has something to focus: its first focusable node.
fn cycle_area(m: &Model, vs: &mut ViewState, back: bool) {
    let mut areas = vec![m.doc(), LIVE, HEAD];
    areas.extend(vs.pane_hits.iter().filter(|h| !h.strip).map(|h| h.id));
    areas.push(BOTTOM);
    let inputs = focusable(m, vs.mode);
    let firsts: Vec<(NodeId, NodeId)> = areas
        .iter()
        .filter_map(|&a| inputs.iter().find(|i| m.is_within(**i, a)).map(|&i| (a, i)))
        .collect();
    if firsts.is_empty() {
        return;
    }
    let cur = input_target(m, vs);
    let at = firsts
        .iter()
        .position(|(a, _)| cur.is_some_and(|t| m.is_within(t, *a)));
    let n = firsts.len();
    let next = match (at, back) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, _) => 0,
    };
    vs.focus = Some(firsts[next].1);
}

/// Keys while find is open: typing narrows, enter / ↑ go to the older match, shift+enter / ↓
/// to the newer one, esc closes. Other keys (ctrl chords, pages) pass through.
fn find_key(vs: &mut ViewState, code: KeyCode, mods: KeyModifiers) -> Option<Outcome> {
    let find = vs.find.as_mut()?;
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    match code {
        KeyCode::Esc => {
            vs.find = None;
        }
        KeyCode::Char('f') if ctrl => {
            find.jump = true;
        }
        KeyCode::Enter if mods.contains(KeyModifiers::SHIFT) => {
            find.current = find.current.saturating_sub(1);
            find.jump = true;
        }
        KeyCode::Enter | KeyCode::Up => {
            if find.current + 1 < find.total {
                find.current += 1;
            }
            find.jump = true;
        }
        KeyCode::Down => {
            find.current = find.current.saturating_sub(1);
            find.jump = true;
        }
        KeyCode::Backspace => {
            find.query.pop();
            find.current = 0;
            find.jump = true;
        }
        KeyCode::Char(c) if !ctrl => {
            find.query.push(c);
            find.current = 0;
            find.jump = true;
        }
        _ => return None,
    }
    Some(Outcome::Redraw)
}

pub(crate) fn to_event(id: NodeId, e: Emit) -> Event {
    match e {
        Emit::Submit(value) => Event::Submit { id, value },
        Emit::Change(value) => Event::Change { id, value },
        Emit::Select { index, value } => Event::Select { id, index, value },
        Emit::Close(reason) => Event::Close { id, reason },
    }
}
