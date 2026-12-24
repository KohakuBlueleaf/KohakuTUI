//! Key routing (design §7.1): ctrl+c and bound chords first, then the answer key (it opens the
//! oldest held dialog; nothing else reaches one), then the top overlay (esc closes it, or holds
//! it again), then the focused input, then the built-in keys (mode toggle, scrolling, focus
//! cycling).
//! While text is selected, ctrl+c copies it and esc does not; both end the selection and do
//! nothing else, so the next ctrl+c interrupts.
//! A character or paste the dialog does not take goes to the page's input instead, which keeps
//! the keys until a submit, tab or esc there hands them back to the dialog.
//! Mouse events exist only in full screen: the wheel scrolls, a click opens a folded cell.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};

use super::layout::{input_target, page_input};
use super::{select, ViewState};
use crate::model::{Model, BOTTOM, HEAD, LIVE, PANELS};
use crate::proto::{Event, Mode, NodeId};
use crate::widgets::{Emit, Input, Mouse, MouseAct, Stack};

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
    /// ctrl+l: draw the whole screen again.
    Repaint,
    /// ctrl+z: back to the shell until it continues the app.
    Stop,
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
    let interrupt = matches!(&input, Input::Key { code: KeyCode::Char('c'), mods, .. }
        if mods.contains(KeyModifiers::CONTROL));
    if vs.settles() && !interrupt {
        return Outcome::Nothing;
    }
    let target = input_target(m, vs);

    if let Input::Key { code, mods, .. } = &input {
        let (code, mods) = (*code, *mods);
        // selected text takes one ctrl+c (copy) or esc before anything else does; both end it
        if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
            if select::active(vs) {
                select::copy_and_end(vs);
                return Outcome::Redraw;
            }
            return Outcome::Interrupt;
        }
        if code == KeyCode::Esc && select::active(vs) {
            select::clear(vs);
            return Outcome::Redraw;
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
        if code == KeyCode::Char('l') && mods == KeyModifiers::CONTROL {
            return Outcome::Repaint;
        }
        if code == KeyCode::Char('z') && mods == KeyModifiers::CONTROL && cfg!(unix) {
            return Outcome::Stop;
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

    select::typed(vs);
    if let Some(t) = target {
        let (handled, submitted) = deliver(m, vs, t, &input, events);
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
                deliver(m, vs, page, &input, events);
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
                .filter(|id| *id != t && takes_keys(m, *id))
                .collect::<Vec<_>>();
            for other in inputs {
                if deliver(m, vs, other, &input, events).0 {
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
    // keys back to the input, when there is one on screen
    if code == KeyCode::Esc && top.is_none() {
        let away = |t: &NodeId| {
            m.doc_of(*t) == Some(m.doc()) || matches!(m.region_of(*t), Some(HEAD | PANELS))
        };
        if let Some(t) = target.filter(away) {
            let mut inputs = m.subtree(BOTTOM).into_iter();
            if let Some(back) = inputs.find(|id| *id != t && takes_keys(m, *id)) {
                vs.focus = Some(back);
                return Outcome::Redraw;
            }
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
fn deliver(
    m: &mut Model,
    vs: &mut ViewState,
    id: NodeId,
    input: &Input,
    events: &mut Vec<Event>,
) -> (bool, bool) {
    let mut emits = Vec::new();
    let handled = match m.node_mut(id) {
        Some(node) if !node.sealed => node.comp.on_input(input, &mut emits),
        _ => false,
    };
    if !handled {
        return (false, false);
    }
    vs.follow_keys = true;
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

/// One mouse event; returns whether the frame changed. In full screen a left press may start a
/// selection (`select`), and what it hit acts when it is released in place; everything else
/// acts at once.
pub fn handle_mouse(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    col: u16,
    row: u16,
    events: &mut Vec<Event>,
) -> bool {
    vs.track_overlay(m.top_overlay());
    if vs.settles() && matches!(kind, MouseEventKind::Down(_) | MouseEventKind::Up(_)) {
        return false;
    }
    if let Some(done) = select::mouse(m, vs, kind, (col, row), events) {
        return done;
    }
    act(m, vs, kind, (col, row), false, events)
}

/// The transcript header drawn at `(col, row)`.
pub(crate) fn header_at(vs: &ViewState, (col, row): (u16, u16)) -> Option<NodeId> {
    let x = vs.main_area.x;
    vs.hits
        .iter()
        .find(|(y, w, _)| *y == row && col >= x && col < x + *w)
        .map(|&(_, _, id)| id)
}

/// The link drawn at `(col, row)`.
fn link_at(vs: &ViewState, (col, row): (u16, u16)) -> Option<u32> {
    vs.link_hits
        .iter()
        .find(|(y, x0, x1, _)| *y == row && (*x0..*x1).contains(&col))
        .map(|h| h.3)
}

/// Whether a click at `at` would press something (rather than only focus the input).
pub(crate) fn pressable(m: &Model, vs: &ViewState, at: (u16, u16)) -> bool {
    m.top_overlay().is_some()
        || header_at(vs, at).is_some()
        || link_at(vs, at).is_some()
        || super::panes::control_at(m, vs, at)
}

/// What a mouse event does where it is. With a dialog open it goes to the dialog (a click there
/// also gives it the keys back), unless the press was `away` from it; otherwise, in full screen,
/// the wheel scrolls the transcript and a click on a folded cell's header opens or shuts it.
pub(crate) fn act(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    (col, row): (u16, u16),
    away: bool,
    events: &mut Vec<Event>,
) -> bool {
    const WHEEL: usize = 3;
    let press = kind == MouseEventKind::Down(MouseButton::Left);
    if let Some(url) = link_at(vs, (col, row))
        .filter(|_| press && vs.mode == Mode::Fullscreen)
        .and_then(crate::text::link::url)
    {
        events.push(Event::Link { url });
        return true;
    }
    if let Some(top) = m.top_overlay().filter(|_| !away) {
        if overlay_mouse(m, vs, top, kind, col, row, events) {
            return true;
        }
        // a middle press away from the dialog closes it as a left one does
        let middle = kind == MouseEventKind::Down(MouseButton::Middle);
        if !middle || vs.mode != Mode::Fullscreen || on_dialog(m, vs, top, col, row) {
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
    match kind {
        // the pointer tints the header it is over; redraw only when that changes
        MouseEventKind::Moved => {
            let hover = header_at(vs, (col, row));
            let link = link_at(vs, (col, row));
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
        MouseEventKind::Down(MouseButton::Left) => match header_at(vs, (col, row)) {
            // a header folds; a message with actions is picked for its keys
            Some(id) if super::render::foldable(m, id) => m.toggle_open(id),
            Some(id) => vs.nav = Some(id),
            None => return false,
        },
        _ => return false,
    }
    true
}

/// Transcript navigation in full screen: ctrl+↑ enters it on the last header; ↑↓ (j/k) move
/// between the cells it stops on, enter or space folds one or gives its first control the
/// keys, esc or any other key leaves it (the key then goes on as usual). None when the key is
/// not navigation's.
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
        (Some(id), KeyCode::Enter | KeyCode::Char(' ')) => {
            match super::render::first_control(m, id) {
                Some(control) => vs.focus_on(control),
                None => m.toggle_open(id),
            }
        }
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
pub(crate) fn on_dialog(m: &Model, vs: &ViewState, top: NodeId, col: u16, row: u16) -> bool {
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
            vs.pressed = true;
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
            let inputs = in_tab_order(m, vs.mode);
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
pub(crate) fn focusable(m: &Model, mode: Mode) -> Vec<NodeId> {
    inputs(m, mode, Model::subtree)
}

/// The same nodes in the order tab reaches them: a container with `tab_order: "newest"` gives
/// its last child first, and a document with it comes after the live region under it.
fn in_tab_order(m: &Model, mode: Mode) -> Vec<NodeId> {
    fn walk(m: &Model, id: NodeId) -> Vec<NodeId> {
        let kids = m.children(id).iter().copied();
        let newest = m.comp_as::<Stack>(id).is_some_and(|s| s.tab_newest);
        let kids: Vec<NodeId> = if newest {
            kids.rev().collect()
        } else {
            kids.collect()
        };
        let inside = kids.into_iter().flat_map(|kid| walk(m, kid));
        std::iter::once(id).chain(inside).collect()
    }
    let mut found = inputs(m, mode, walk);
    if m.comp_as::<Stack>(m.doc()).is_some_and(|s| s.tab_newest) {
        found.sort_by_key(|id| m.region_of(*id) != Some(LIVE));
    }
    found
}

/// Whether `id` can be given the keys: open, on screen and an input.
pub(crate) fn takes_keys(m: &Model, id: NodeId) -> bool {
    m.node(id).is_some_and(|n| !n.sealed && n.comp.focusable())
        && !m.ancestors_sealed(id)
        && !m.hidden(id)
}

fn inputs(m: &Model, mode: Mode, under: impl Fn(&Model, NodeId) -> Vec<NodeId>) -> Vec<NodeId> {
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
        .flat_map(|r| under(m, r))
        .filter(|id| takes_keys(m, *id))
        .collect()
}

/// Moves the keys to the next area (the document, the head row, each open pane, the input)
/// that has something to focus: its first focusable node.
fn cycle_area(m: &Model, vs: &mut ViewState, back: bool) {
    let mut areas = vec![m.doc(), LIVE, HEAD];
    areas.extend(vs.pane_hits.iter().filter(|h| !h.strip).map(|h| h.id));
    areas.push(BOTTOM);
    let inputs = in_tab_order(m, vs.mode);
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
