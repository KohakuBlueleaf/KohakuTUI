//! Key routing (design §7.1): ctrl+c and bound chords first, then the answer key (it opens the
//! oldest held dialog; nothing else reaches one), then the top overlay (esc closes it, or holds
//! it again), then the focused input, then the built-in keys (mode toggle, scrolling, focus
//! cycling).
//! While text is selected, ctrl+c copies it and esc does not; both end the selection and do
//! nothing else, so the next ctrl+c interrupts.
//! A character or paste the dialog does not take goes to the page's input instead, which keeps
//! the keys until a submit, tab or esc there hands them back to the dialog.
//! Commands of the application's table come before what has the keys, but for an open dialog,
//! which gets them first unless a command names it. Mouse events are in `mouse`, the sizes of
//! areas in `sizes`.

mod mouse;
mod sizes;

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers};

use super::commands::{Now, Own, Press};
use super::keys::{cycle_area, focusable, in_tab_order, input_target, page_input, takes_keys};
use super::{select, Chord, ViewState};
use crate::model::{Model, BOTTOM, LIVE, PANELS};
use crate::proto::{Event, Mode, NodeId};
use crate::widgets::{Emit, Input};
pub use mouse::handle_mouse;
pub(crate) use mouse::{act, header_at, on_dialog, pressable};
pub(crate) use sizes::Drag;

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

    if let (Input::Paste(text), Some(find), None) = (&input, &mut vs.find, top) {
        if vs.mode == Mode::Fullscreen {
            find.pasted(text);
            return Outcome::Redraw;
        }
    }
    if let Input::Key { code, mods, .. } = &input {
        let (code, mods) = (*code, *mods);
        if std::mem::take(&mut vs.commands.taking) {
            let key = Chord::of(code, mods).filter(|_| !interrupt);
            events.push(Event::KeyTaken { key: key.map(|k| k.to_string()) });
            return Outcome::Redraw;
        }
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
        let now = Now::new(m, vs, target);
        match vs.commands.press(&now, (code, mods)) {
            Press::Runs(name) => {
                if let Some(outcome) = run(m, vs, &name, target, events) {
                    return outcome;
                }
            }
            Press::Waits => return Outcome::Redraw,
            Press::Passes => {}
        }
        let answers = |(c, _): &(Chord, String)| c.matches(code, mods);
        let answer = vs.answer_key.as_ref().is_some_and(answers);
        let own = answer
            .then_some(Own::Answer)
            .filter(|_| m.held().next().is_some());
        if let Some(own) = own.or_else(|| vs.commands.own(code, mods)) {
            if let Some(outcome) = own_key(m, vs, own, target, events) {
                return outcome;
            }
        }
        if let Some(outcome) = navigate(m, vs, code, mods, events) {
            return outcome;
        }
        // alt+←/→ moves the line beside the area with the keys
        let full = vs.mode == Mode::Fullscreen && top.is_none();
        if full && sizes::key(m, vs, target, code, mods, events) {
            return Outcome::Redraw;
        }
        if code == KeyCode::Esc {
            if let Some(top) = top.filter(|t| target == Some(*t)) {
                if m.close(top) {
                    events.push(Event::Close { id: top, reason: "escape".into() });
                }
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
        let docked = super::inline::docked_overlay(m).is_some();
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
                .filter(|r| vs.mode == Mode::Inline || vs.shows(*r))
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

    let Input::Key { code, mods, .. } = input else {
        return Outcome::Nothing;
    };
    if top.is_some() && top == target {
        let now = Now::new(m, vs, target);
        if let Some(name) = vs.commands.after_dialog(&now, (code, mods)) {
            return run(m, vs, &name, target, events).unwrap_or(Outcome::Nothing);
        }
    }

    // tab or esc the input did not use hands the keys back to the dialog it left
    if top.is_some_and(|o| vs.overlay_blur == Some(o))
        && matches!(code, KeyCode::Tab | KeyCode::Esc)
    {
        vs.overlay_blur = None;
        return Outcome::Redraw;
    }

    // esc on a control in the transcript (a form in a reply), the head row, a pane or another
    // area gives the keys back to the input, when there is one on screen
    if code == KeyCode::Esc && top.is_none() {
        let away = |t: &NodeId| m.area_of(*t).is_some_and(|a| a != BOTTOM && a != LIVE);
        if let Some(t) = target.filter(away).filter(|_| vs.shows(BOTTOM)) {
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
    builtin(m, vs, code, target)
}

/// Does what command `name` does: the engine's own at once, any other in the application. None
/// for one of the engine's that does nothing now.
pub fn run(
    m: &mut Model,
    vs: &mut ViewState,
    name: &str,
    target: Option<NodeId>,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if let Some(own) = Own::named(name) {
        return own_key(m, vs, own, target, events);
    }
    let valid = vs.commands.valid_names(&Now::new(m, vs, target));
    events.push(Event::Command { name: name.to_owned(), focus: target, valid });
    Some(Outcome::Redraw)
}

/// What a key of the engine does; None when it does nothing now, and the key goes on.
fn own_key(
    m: &mut Model,
    vs: &mut ViewState,
    own: Own,
    target: Option<NodeId>,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    let full = vs.mode == Mode::Fullscreen;
    let top = m.top_overlay();
    match own {
        Own::Answer => {
            m.held().next()?;
            if let Some((id, since)) = vs.offered.filter(|_| top.is_none()) {
                if since.elapsed() >= OFFERED_FOR && m.held().next() == Some(id) {
                    m.answer_held(id);
                }
            }
        }
        Own::Find if full => {
            let area = vs.active(m);
            vs.find = Some(super::Find { area, editing: true, ..Default::default() });
        }
        Own::Mode => return Some(Outcome::ToggleMode),
        Own::Expand => return Some(Outcome::ExpandAll),
        Own::Redraw => return Some(Outcome::Repaint),
        Own::Suspend if cfg!(unix) => return Some(Outcome::Stop),
        Own::Pick if full && top.is_none() && vs.nav.is_none() => {
            vs.nav = vs.active_view(m).laid.last_head(m);
        }
        // also while an input has the keys
        Own::Beginning | Own::End if full => {
            vs.nav = None;
            vs.active_view(m).to(own == Own::Beginning);
        }
        Own::NextArea | Own::PreviousArea if full && top.is_none() => {
            vs.nav = None;
            cycle_area(m, vs, own == Own::PreviousArea);
        }
        Own::Help | Own::Palette => {
            let valid = vs.commands.valid_names(&Now::new(m, vs, target));
            events.push(Event::Command { name: own.name().to_owned(), focus: target, valid });
        }
        _ => return None,
    }
    Some(Outcome::Redraw)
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
    if emits.iter().any(|e| matches!(e, Emit::Close(_))) {
        m.closed(id);
    }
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

/// Navigation in full screen, which ctrl+↑ begins on the last header of the text: ↑↓ (j/k) move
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
        (None, _) => return None,
        (Some(id), KeyCode::Up | KeyCode::Char('k')) => {
            vs.nav = picked_in(m, vs, id).laid.head_before(m, id);
        }
        (Some(id), KeyCode::Down | KeyCode::Char('j')) => {
            vs.nav = picked_in(m, vs, id).laid.head_after(m, id);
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

/// The view that picked cell `id` is in.
fn picked_in<'v>(m: &Model, vs: &'v mut ViewState, id: NodeId) -> &'v mut super::doc::View {
    match m.area_of(id) {
        Some(area) => vs.view(m.shown_in(area)),
        None => vs.active_view(m),
    }
}

fn builtin(m: &Model, vs: &mut ViewState, code: KeyCode, target: Option<NodeId>) -> Outcome {
    // an area without a control has the keys itself
    let area = target.filter(|t| m.area_of(*t) == Some(*t));
    if let Some(area) = area.filter(|_| vs.mode == Mode::Fullscreen) {
        let view = vs.view(m.shown_in(area));
        match code {
            KeyCode::Up | KeyCode::Down => view.by(code == KeyCode::Up, 1),
            KeyCode::Home | KeyCode::End => view.to(code == KeyCode::Home),
            _ => return paged(m, vs, code),
        }
        return Outcome::Redraw;
    }
    paged(m, vs, code)
}

/// What is left of the keys: pages of the text, and going from input to input.
fn paged(m: &Model, vs: &mut ViewState, code: KeyCode) -> Outcome {
    const PAGE: usize = 10;
    match (code, vs.mode) {
        (KeyCode::PageUp | KeyCode::PageDown, Mode::Fullscreen) => {
            vs.active_view(m).by(code == KeyCode::PageUp, PAGE);
        }
        // ↑/↓ that the focused input did not use step between inputs in layout order
        (KeyCode::Up | KeyCode::Down, _) if m.top_overlay() == vs.overlay_blur => {
            let inputs = focusable(m, vs);
            let cur = input_target(m, vs).and_then(|t| inputs.iter().position(|i| *i == t));
            let next = match (cur, code) {
                (Some(i), KeyCode::Down) if i + 1 < inputs.len() => i + 1,
                (Some(i), KeyCode::Up) if i > 0 => i - 1,
                _ => return Outcome::Nothing,
            };
            vs.focus = Some(inputs[next]);
        }
        (KeyCode::Tab, _) | (KeyCode::BackTab, _) => {
            let inputs = in_tab_order(m, vs);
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
            find.looks_for(c);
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
