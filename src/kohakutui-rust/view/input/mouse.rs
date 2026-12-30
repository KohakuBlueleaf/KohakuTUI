//! The mouse in full screen: the wheel scrolls what is under it, a click goes to the control
//! there, folds a cell, or gives an area the keys; lines and titles are in `sizes`.

use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::layout::Rect;

use super::{sizes, to_event};
use crate::model::{Model, TRANSCRIPT};
use crate::proto::{Event, Mode, NodeId};
use crate::view::doc::View;
use crate::view::inline::docked_overlay;
use crate::view::render::foldable;
use crate::view::rows::{control_in, node_at};
use crate::view::{select, ViewState};
use crate::widgets::{Mouse, MouseAct};

/// Lines a step of the wheel scrolls.
const WHEEL: usize = 3;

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

/// The foldable header drawn at `(col, row)`.
pub(crate) fn header_at(vs: &ViewState, (col, row): (u16, u16)) -> Option<NodeId> {
    vs.on_screen().find_map(|(_, view)| {
        let x = view.area.x;
        let mut heads = view.heads.iter();
        let hit = heads.find(|(y, w, _)| *y == row && (x..x + *w).contains(&col))?;
        Some(hit.2)
    })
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
        || control_at(m, vs, at)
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
    if let Some(done) = on_area(m, vs, kind, (col, row), events) {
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
            wheel(m, vs, vs.area_at((col, row)), up, (col, row), events);
        }
        MouseEventKind::Down(MouseButton::Left) => match header_at(vs, (col, row)) {
            // a header folds; a message with actions is picked for its keys
            Some(id) if foldable(m, id) => m.toggle_open(id),
            Some(id) => vs.nav = Some(id),
            // the text of an area gives it the keys
            None => match vs.area_at((col, row)) {
                Some(area) if m.is_area(area) => vs.focus_on(area),
                _ => return false,
            },
        },
        _ => return false,
    }
    true
}

/// Whether a press lands on the dialog's box (its frame included) or, docked, anywhere in the
/// input area it took over.
pub(crate) fn on_dialog(m: &Model, vs: &ViewState, top: NodeId, col: u16, row: u16) -> bool {
    if docked_overlay(m) == Some(top) {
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

/// Turns the wheel over `area`, or away from any over the text that keys scroll: the control
/// under it moves, else the scroll box there, else the text. The keys stay where they are.
fn wheel(
    m: &mut Model,
    vs: &mut ViewState,
    area: Option<NodeId>,
    up: bool,
    (col, row): (u16, u16),
    events: &mut Vec<Event>,
) {
    let area = area.unwrap_or_else(|| vs.active(m));
    let view = vs.view(m.shown_in(area));
    let width = view.area.width;
    let inside = view.area.contains((col, row).into());
    let control = inside.then(|| node_in(view, (col, row))).flatten();
    let mut boxes = view.boxes.iter();
    let boxed = boxes
        .find(|(y, h, _)| row >= *y && row < y + h)
        .map(|&(y, _, id)| (id, row - y, col));

    let act = if up {
        MouseAct::ScrollUp
    } else {
        MouseAct::ScrollDown
    };
    for (id, row, col) in [control, boxed].into_iter().flatten() {
        let mut emits = Vec::new();
        let mouse = Mouse { act, row, col, width };
        let node = m.node_mut(id);
        let moved = node.is_some_and(|n| n.comp.on_mouse(&mouse, &mut emits));
        events.extend(emits.into_iter().map(|e| to_event(id, e)));
        if moved {
            m.bump(id);
            return;
        }
    }
    vs.view(m.shown_in(area)).by(up, WHEEL);
}

/// Gives a click (or middle click) to the node under it and focuses it when it takes keys.
fn click(
    m: &mut Model,
    vs: &mut ViewState,
    at: Option<(NodeId, u16, u16)>,
    act: MouseAct,
    width: u16,
    events: &mut Vec<Event>,
) -> bool {
    let Some((id, row, col)) = at else {
        return false;
    };
    let mut emits = Vec::new();
    let Some(node) = m.node_mut(id).filter(|n| !n.sealed) else {
        return false;
    };
    let used = node
        .comp
        .on_mouse(&Mouse { act, row, col, width }, &mut emits);
    if node.comp.focusable() {
        vs.focus = Some(id);
    }
    vs.pressed |= used;
    m.bump(id);
    events.extend(emits.into_iter().map(|e| to_event(id, e)));
    used
}

/// The control at `(col, row)` in a view, else its child on that row, in their own coordinates.
fn node_in(view: &View, (col, row): (u16, u16)) -> Option<(NodeId, u16, u16)> {
    let control = control_in(&view.controls, (col, row));
    control.or_else(|| node_at(&view.rows, view.area.x, col, row))
}

/// Whether a control or a node of a view that takes clicks is at a place.
fn control_at(m: &Model, vs: &ViewState, at: (u16, u16)) -> bool {
    let takes = |id: NodeId| m.comp(id).is_some_and(|c| c.focusable());
    // a side pane is its own width, also beside the text in it
    let area = sizes::pane_at(m, vs, at).or_else(|| vs.area_at(at));
    let views = vs.on_screen().filter(|(id, _)| Some(*id) == area);
    let mut under = views.filter_map(|(_, view)| node_in(view, at));
    under.any(|(id, _, _)| takes(id))
}

/// The mouse on a line or title, a side pane, a control in a view, the input or the head row
/// (full screen, no dialog). None: nothing of these.
fn on_area(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    (col, row): (u16, u16),
    events: &mut Vec<Event>,
) -> Option<bool> {
    let left = kind == MouseEventKind::Down(MouseButton::Left);
    if let Some(done) = sizes::mouse(m, vs, kind, (col, row), events) {
        return Some(done);
    }
    let inside = |r: Rect| r.contains((col, row).into());
    // a side pane keeps the mouse to itself
    if let Some(pane) = sizes::pane_at(m, vs, (col, row)) {
        let view = vs.view(pane);
        let at = node_in(view, (col, row));
        let width = view.area.width;
        return Some(match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                click(m, vs, at, MouseAct::Click, width, events)
            }
            MouseEventKind::Down(MouseButton::Middle) => {
                click(m, vs, at, MouseAct::Middle, width, events)
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = kind == MouseEventKind::ScrollUp;
                wheel(m, vs, Some(pane), up, (col, row), events);
                true
            }
            _ => false,
        });
    }
    let under = vs.on_screen().find(|(_, v)| inside(v.area));
    if let Some((area, view)) = under {
        let width = view.area.width;
        let at = node_in(view, (col, row));
        let middle = kind == MouseEventKind::Down(MouseButton::Middle) && area != TRANSCRIPT;
        if at.is_some() && (left || middle) {
            let control = control_in(&view.controls, (col, row)).is_some();
            let act = if left {
                MouseAct::Click
            } else {
                MouseAct::Middle
            };
            return Some(click(m, vs, at, act, width, events) || control);
        }
    }
    // a click on the input (or a row under it) gives it the keys
    if inside(vs.bottom_area) {
        if !left {
            return None;
        }
        let at = node_at(&vs.bottom_rows, vs.bottom_area.x, col, row);
        let width = vs.bottom_area.width;
        return Some(click(m, vs, at, MouseAct::Click, width, events) || at.is_some());
    }
    let head = vs.head_area;
    if inside(head) {
        let act = match kind {
            MouseEventKind::Down(MouseButton::Left) => MouseAct::Click,
            MouseEventKind::Down(MouseButton::Middle) => MouseAct::Middle,
            _ => return Some(false),
        };
        // the width the head row was drawn at, so a scrolled tab strip maps the click right
        let at = node_at(&vs.head_rows, head.x, col, row);
        return Some(click(m, vs, at, act, head.width, events));
    }
    None
}
