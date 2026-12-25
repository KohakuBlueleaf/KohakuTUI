//! What is around the areas: their layers, the lines between them, titles, and the marks that
//! close and open them.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::model::Model;
use crate::proto::NodeId;
use crate::text::{clip, display_width, theme};
use crate::view::place::{Bar, Place, Placed};

/// The layer of every area that has one, with the line that changes its size, or that of the
/// part it is in.
pub(super) fn backgrounds(m: &Model, buf: &mut Buffer, placed: &Placed) {
    let named = |id| m.node(id).and_then(|n| n.background.as_deref());
    for place in &placed.areas {
        if let Some(name) = named(place.leaf.id) {
            let layer = theme::inked(theme::layer(name));
            buf.set_style(place.all.intersection(buf.area), layer);
        }
    }
    for bar in &placed.bars {
        let Some(owner) = &bar.owner else { continue };
        let own = placed
            .areas
            .iter()
            .filter(|p| owner.leaves.contains(&p.leaf.id));
        let own: Vec<_> = own.map(|p| (p.all, named(p.leaf.id))).collect();
        let alike = own.windows(2).all(|two| two[0].1 == two[1].1);
        for (all, name) in own {
            let Some(name) = name else { continue };
            let beside = match (alike, bar.flat) {
                (true, _) => bar.at,
                (false, true) => Rect { x: all.x, width: all.width, ..bar.at },
                (false, false) => Rect { y: all.y, height: all.height, ..bar.at },
            };
            let layer = theme::inked(theme::layer(name));
            buf.set_style(beside.intersection(bar.at).intersection(buf.area), layer);
        }
    }
}

/// The lines between the areas; the one that changes the size of the area with the keys stands
/// out.
pub(super) fn bars(m: &Model, buf: &mut Buffer, placed: &Placed, keys: Option<NodeId>) {
    let screen = buf.area;
    for bar in &placed.bars {
        let owner = bar.owner.as_ref();
        let has_keys = |id: &NodeId| keys == Some(*id) || m.shown_in(*id) == keys.unwrap_or(0);
        let lit = owner.is_some_and(|o| o.leaves.iter().any(has_keys));
        let edge = if lit {
            theme::accent()
        } else {
            theme::border()
        };
        let at = bar.at.intersection(screen);
        let mark = if bar.flat { "─" } else { "│" };
        for (x, y) in cells(at) {
            buf.set_string(x, y, mark, edge);
        }
    }
    joints(buf, placed);
    for bar in placed.bars.iter().filter(|b| b.flat) {
        if let Some((title, id)) = &bar.title {
            let style = if keys == Some(*id) {
                theme::inked(theme::focus_area()).patch(theme::bold())
            } else {
                theme::bold()
            };
            // the title is text, not a part of the line it stands in
            let style = Style::default().fg(Color::Reset).patch(style);
            let mut spans = vec![Span::styled(format!(" {title} "), style)];
            if let Some(mark) = fold_mark(bar) {
                spans.insert(0, Span::styled(format!(" {mark}"), theme::muted()));
            }
            let room = usize::from(bar.at.width.saturating_sub(2));
            let line = clip(Line::from(spans), room);
            buf.set_line(bar.at.x + 1, bar.at.y, &line, room as u16);
        } else if let Some(o) = bar.owner.as_ref().filter(|o| o.strip) {
            let mark = if o.before { "▾" } else { "▴" };
            buf.set_string(bar.at.x, bar.at.y, mark, theme::accent());
        }
    }
}

/// The mark before a title in a line: whether what is below it is closed.
pub(super) fn fold_mark(bar: &Bar) -> Option<&'static str> {
    let owner = bar.owner.as_ref().filter(|o| o.folds)?;
    let own = bar.title.as_ref().is_some_and(|t| owner.leaves == [t.1]);
    own.then_some(if owner.strip { "▸" } else { "▾" })
}

/// The columns of a flat line that its title and the mark before it take.
pub(crate) fn titled(bar: &Bar) -> Option<std::ops::Range<u16>> {
    let (title, _) = bar.title.as_ref()?;
    let own = display_width(title) + 2 + fold_mark(bar).map_or(0, |_| 2);
    let from = bar.at.x + 1;
    Some(from..(from + own as u16).min(bar.at.right()))
}

fn cells(r: Rect) -> impl Iterator<Item = (u16, u16)> {
    (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| (x, y)))
}

/// Joins lines where one ends at another.
fn joints(buf: &mut Buffer, placed: &Placed) {
    if !placed.bars.iter().any(|b| b.flat) {
        return;
    }
    let flat = |x: i32, y: i32| on(placed, true, x, y);
    let tall = |x: i32, y: i32| on(placed, false, x, y);
    for bar in &placed.bars {
        let r = bar.at;
        // only the cells just past the ends of a line can meet another one
        let ends = match bar.flat {
            true => [
                (i32::from(r.x) - 1, i32::from(r.y)),
                (i32::from(r.right()), i32::from(r.y)),
            ],
            false => [
                (i32::from(r.x), i32::from(r.y) - 1),
                (i32::from(r.x), i32::from(r.bottom())),
            ],
        };
        for (x, y) in ends {
            let (across, down) = (flat(x, y), tall(x, y));
            if !(across || down) {
                continue;
            }
            let near = [
                down || tall(x, y - 1),
                down || tall(x, y + 1),
                across || flat(x - 1, y),
                across || flat(x + 1, y),
            ];
            let joint = match near {
                [true, true, true, true] => "┼",
                [true, true, true, false] => "┤",
                [true, true, false, true] => "├",
                [true, false, true, true] => "┴",
                [false, true, true, true] => "┬",
                _ => continue,
            };
            buf[(x as u16, y as u16)].set_symbol(joint);
        }
    }
}

/// Whether a `flat` or an upright line is at `(x, y)`.
fn on(placed: &Placed, flat: bool, x: i32, y: i32) -> bool {
    let inside = |r: Rect| {
        (i32::from(r.x)..i32::from(r.right())).contains(&x)
            && (i32::from(r.y)..i32::from(r.bottom())).contains(&y)
    };
    placed.bars.iter().any(|b| b.flat == flat && inside(b.at))
}

/// The mark of an area that is closed.
pub(super) fn strip(buf: &mut Buffer, placed: &Placed, place: &Place) {
    let Some(bar) = place.bar.map(|i| &placed.bars[i]) else {
        if place.all.width > 0 && place.all.height > 0 {
            buf.set_string(place.all.x, place.all.y, "▸", theme::accent());
        }
        return;
    };
    let before = bar.owner.as_ref().is_some_and(|o| o.before);
    if !bar.flat {
        let mark = if before { "▸" } else { "◂" };
        buf.set_string(bar.at.x, bar.at.y, mark, theme::accent());
    }
}

/// The title row an area has to itself; it closes the area, and its mark points the way it folds.
pub(super) fn title(buf: &mut Buffer, placed: &Placed, place: &Place, keys: Option<NodeId>) {
    let (Some(y), Some(title)) = (place.title, place.leaf.title.as_ref()) else {
        return;
    };
    let all = place.all;
    let style: Style = if keys == Some(place.leaf.id) {
        theme::inked(theme::focus_area())
    } else {
        theme::bold()
    };
    buf.set_style(Rect::new(all.x, y, all.width, 1), style);
    let line = Line::from(Span::styled(format!(" {title}"), theme::bold()));
    buf.set_line(all.x, y, &line, all.width);
    if place.folds.is_none() {
        return;
    }
    let bar = place.bar.map(|i| &placed.bars[i]);
    let before = bar.is_none_or(|b| b.owner.as_ref().is_some_and(|o| o.before));
    let mark = match (bar.is_some_and(|b| b.flat), before) {
        (false, true) => "◂",
        (false, false) => "▸",
        (true, true) => "▴",
        (true, false) => "▾",
    };
    buf.set_string(all.right() - 2, y, mark, theme::muted());
}
