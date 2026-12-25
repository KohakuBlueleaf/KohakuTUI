//! The layout of a chat: the head row above everything, the panes at the sides, and between
//! them the transcript over the live rows and the input.

use super::{Divider, Item, Leaf, Shape, Size};
use crate::model::{Model, BOTTOM, HEAD, LIVE, PANELS, TRANSCRIPT};
use crate::proto::NodeId;
use crate::widgets::Pane;

/// The transcript keeps at least this many columns.
pub(crate) const MIN_MAIN: u16 = 30;
/// Panel content that is not a pane is one area.
pub(crate) const LOOSE: NodeId = PANELS;

/// The layout of a chat for a window of `columns`, with the panes there are now.
pub(crate) fn chat(m: &Model, columns: u16) -> Item {
    let content = |id| Item::area(id).sized(Size::Content);
    let talk = vec![Item::area(TRANSCRIPT), content(LIVE), content(BOTTOM)];
    let talk = Item::new(Shape::Column(talk, Divider::None));

    let pane_of = |id: &NodeId| m.comp_as::<Pane>(*id).map(|p| (*id, p));
    let kids = m.children(PANELS);
    let panes: Vec<(NodeId, &Pane)> = kids
        .iter()
        .filter_map(pane_of)
        .filter(|(_, p)| !p.hidden)
        .collect();
    let middle = if panes.is_empty() {
        let loose = columns >= 60 && kids.iter().any(|id| pane_of(id).is_none());
        let side = Size::Cells((columns / 3).clamp(24, 60));
        let side = loose.then(|| Item::area(LOOSE).sized(side));
        Shape::Row([talk].into_iter().chain(side).collect(), Divider::None)
    } else {
        let mut row = Vec::new();
        let on = |left: bool| {
            let there = panes.iter().filter(move |(_, p)| p.side_left == left);
            there.map(|(id, p)| pane(*id, p, columns))
        };
        row.extend(on(true));
        row.push(talk);
        row.extend(on(false));
        Shape::Row(row, Divider::Drag)
    };
    let all = vec![content(HEAD), Item::new(middle)];
    Item::new(Shape::Column(all, Divider::None))
}

/// A pane, at most half the window wide.
fn pane(id: NodeId, p: &Pane, columns: u16) -> Item {
    let most = (columns / 2).max(p.min as u16);
    let leaf = Leaf { title: p.title.clone(), aside: true, ..Leaf::new(id) };
    Item {
        size: Size::Cells((p.width as u16).min(most)),
        folds: true,
        folded: p.collapsed,
        ..Item::new(Shape::Area(leaf))
    }
}
