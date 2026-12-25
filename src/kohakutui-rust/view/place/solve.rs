//! From a layout and a window to rectangles: columns from the outside in, then rows, which may
//! depend on what is in an area at the columns it got.

use ratatui::layout::Rect;

use super::divide::{divide, Part, Want};
use super::{
    Bar, Changed, Divider, Held, Item, Key, Leaf, Limit, Owner, Place, Placed, Shape, Size, LOOSE,
    MIN_MAIN,
};
use crate::model::{BOTTOM, HEAD, LIVE, TRANSCRIPT};
use crate::proto::NodeId;

/// The least the user can drag an area to that names no least itself.
const LEAST_COLUMNS: u16 = 6;
const LEAST_ROWS: u16 = 1;

/// How large what is in an area is.
pub(crate) trait Contents {
    /// The rows it takes at `columns`; `under_line`: a line is right above it.
    fn rows(&mut self, leaf: &Leaf, columns: u16, under_line: bool) -> u16;
    /// The columns it takes when it may have `most`.
    fn columns(&mut self, leaf: &Leaf, most: u16) -> u16;
}

/// The line that changes the size of an area, and the key it folds under.
#[derive(Debug, Clone, Default)]
struct Own {
    bar: Option<usize>,
    folds: Option<Key>,
}

/// What a layout is solved for.
pub(crate) struct Window<'a> {
    pub size: (u16, u16),
    pub changed: &'a Changed,
    /// Areas, the one that had the keys last first.
    pub recent: &'a [NodeId],
    /// The area that has them now: it is the last one folded for lack of room.
    pub keys: Option<NodeId>,
}

/// Where a line runs directly beside a part, and whether the one above it has its title.
#[derive(Debug, Clone, Copy, Default)]
struct Beside {
    left: bool,
    right: bool,
    above: bool,
    titled: bool,
}

/// Lays `tree` out in `area`.
pub(crate) fn solve(
    tree: &Item,
    area: Rect,
    window: Window,
    contents: &mut dyn Contents,
) -> Placed {
    let mut solver = Solver { window, contents, out: Placed::default() };
    if let Some(tree) = tree.there(solver.window.size) {
        solver.place(&tree, area, Beside::default(), Own::default());
    }
    solver.out
}

/// Areas of a chat, which fill what they get; every other one keeps a column free at each side.
fn plain(id: NodeId) -> bool {
    [TRANSCRIPT, LIVE, BOTTOM, HEAD, LOOSE].contains(&id)
}

/// How many rows and columns there are around the first area of `item`.
fn depth(item: &Item) -> usize {
    match &item.shape {
        Shape::Row(kids, _) | Shape::Column(kids, _) | Shape::OneOf(kids) => {
            1 + kids.first().map_or(0, depth)
        }
        _ => 0,
    }
}

fn title(item: &Item) -> Option<(&String, NodeId)> {
    match &item.shape {
        Shape::Area(leaf) => leaf.title.as_ref().map(|t| (t, leaf.id)),
        _ => None,
    }
}

/// The columns of an area's content in `columns`.
fn inner_columns(leaf: &Leaf, columns: u16, beside: Beside) -> u16 {
    match plain(leaf.id) {
        true => columns.saturating_sub(u16::from(beside.left) + u16::from(beside.right)),
        false => columns.saturating_sub(2),
    }
}

/// The least columns, or rows, a part with a share takes.
fn least(item: &Item, flat: bool, beside: Beside) -> u16 {
    match &item.shape {
        Shape::Area(leaf) if leaf.id == TRANSCRIPT => match flat {
            true => 0,
            false => MIN_MAIN + u16::from(beside.left) + u16::from(beside.right),
        },
        Shape::Area(leaf) => match flat || plain(leaf.id) {
            true => 1,
            false => 3,
        },
        Shape::Row(kids, d) | Shape::Column(kids, d)
            if flat == matches!(item.shape, Shape::Column(..)) =>
        {
            let last = kids.len() - 1;
            let line = *d != Divider::None;
            let kid = |(i, k): (usize, &Item)| {
                let left = if i == 0 { beside.left } else { line };
                let right = if i == last { beside.right } else { line };
                match (k.size, k.min) {
                    (Size::Content, _) => 0,
                    (_, Some(n)) | (Size::Cells(n), None) => n,
                    _ => least(k, flat, Beside { left, right, ..beside }),
                }
            };
            let lines = if line { last as u16 } else { 0 };
            kids.iter().enumerate().map(kid).sum::<u16>() + lines
        }
        Shape::Row(kids, _) | Shape::Column(kids, _) | Shape::OneOf(kids) => kids
            .iter()
            .map(|k| least(k, flat, beside))
            .max()
            .unwrap_or(0),
        Shape::Chat => 0,
    }
}

/// A part of a row or column being laid out.
struct Kid<'a> {
    item: &'a Item,
    part: Part,
    /// The least the user can make it.
    small: u16,
    key: Key,
    strip: bool,
    size: u16,
}

impl Kid<'_> {
    fn is_share(&self) -> bool {
        matches!(self.part.want, Want::Share(_))
    }

    fn drags(&self, divider: Divider) -> bool {
        divider == Divider::Drag && matches!(self.item.size, Size::Cells(_) | Size::Part(_))
    }
}

/// A row or column laid out: its parts, and for every line after the part `after` the part
/// whose size it changes.
struct Arranged<'a> {
    kids: Vec<Kid<'a>>,
    lines: Vec<Line>,
}

struct Line {
    after: usize,
    owner: Option<usize>,
}

impl Arranged<'_> {
    fn line_after(&self, i: usize) -> bool {
        self.lines.iter().any(|l| l.after == i)
    }

    /// The lines beside part `i` of a `flat` (column) or a row, in what is `beside` it all.
    fn beside(&self, i: usize, flat: bool, beside: Beside) -> Beside {
        let before = match i.checked_sub(1) {
            Some(b) => self.line_after(b),
            None if flat => beside.above,
            None => beside.left,
        };
        if flat {
            let titled = i > 0 && before && title(self.kids[i].item).is_some();
            return Beside { above: before, titled, ..beside };
        }
        let last = i + 1 == self.kids.len();
        let right = if last {
            beside.right
        } else {
            self.line_after(i)
        };
        Beside { left: before, right, titled: false, ..beside }
    }
}

struct Solver<'a> {
    window: Window<'a>,
    contents: &'a mut dyn Contents,
    out: Placed,
}

impl Solver<'_> {
    /// The one of `kids` whose area had the keys last, else the first.
    fn chosen<'k>(&self, kids: &'k [Item]) -> Option<&'k Item> {
        let mut recent = self.window.recent.iter();
        let last = recent.find_map(|id| kids.iter().find(|k| k.has(*id)));
        last.or(kids.first())
    }

    /// The rows `item` takes at `columns` with all of its content.
    fn rows_of(&mut self, item: &Item, columns: u16, beside: Beside) -> u16 {
        match &item.shape {
            Shape::Area(leaf) => {
                let inner = inner_columns(leaf, columns, beside);
                let head = u16::from(leaf.title.is_some() && !beside.titled);
                self.contents.rows(leaf, inner, beside.above) + head
            }
            Shape::Row(kids, d) => {
                let all = self.row(kids, *d, columns, beside);
                let mut most = 0;
                for (i, kid) in all.kids.iter().enumerate().filter(|(_, k)| !k.strip) {
                    let beside = all.beside(i, false, beside);
                    most = most.max(self.rows_of(kid.item, kid.size, beside));
                }
                most
            }
            Shape::Column(kids, d) => {
                let mut sum: u16 = 0;
                for (i, kid) in kids.iter().enumerate() {
                    let above = if i > 0 {
                        *d != Divider::None
                    } else {
                        beside.above
                    };
                    let titled = i > 0 && above && title(kid).is_some();
                    let rows = match kid.size {
                        Size::Cells(n) => n,
                        _ => self.rows_of(kid, columns, Beside { above, titled, ..beside }),
                    };
                    let line = u16::from(i > 0 && above && rows > 0);
                    sum = sum.saturating_add(rows + line);
                }
                sum
            }
            Shape::OneOf(kids) => match self.chosen(kids) {
                Some(kid) => self.rows_of(kid, columns, beside),
                None => 0,
            },
            Shape::Chat => 0,
        }
    }

    /// The columns `item` takes with all of its content, up to `most`.
    fn columns_of(&mut self, item: &Item, most: u16) -> u16 {
        match &item.shape {
            Shape::Area(leaf) => {
                let pad = if plain(leaf.id) { 0 } else { 2 };
                let own = self.contents.columns(leaf, most.saturating_sub(pad)) + pad;
                let head = leaf.title.as_ref();
                own.max(head.map_or(0, |t| crate::text::display_width(t) as u16 + pad))
            }
            Shape::Row(kids, d) => {
                let lines = if *d == Divider::None {
                    0
                } else {
                    kids.len() - 1
                };
                let kids = kids.iter().map(|k| match k.size {
                    Size::Cells(n) => n,
                    _ => self.columns_of(k, most),
                });
                kids.sum::<u16>() + lines as u16
            }
            Shape::Column(kids, _) => {
                let kids = kids.iter().map(|k| self.columns_of(k, most));
                kids.max().unwrap_or(0)
            }
            Shape::OneOf(kids) => match self.chosen(kids) {
                Some(kid) => self.columns_of(kid, most),
                None => 0,
            },
            Shape::Chat => 0,
        }
    }

    /// How part `item` of a row or column of `total` cells takes part in it.
    fn kid<'i>(
        &mut self,
        item: &'i Item,
        total: u16,
        content: u16,
        beside: Beside,
        flat: bool,
    ) -> Kid<'i> {
        let first = item.leaves().first().copied().unwrap_or(0);
        let key = Key { first, depth: depth(item), size: item.size };
        let held = match item.size {
            Size::Cells(_) | Size::Part(_) => self.window.changed.get(&key),
            _ if item.folds => Held { size: None, ..self.window.changed.get(&key) },
            _ => Held::default(),
        };
        let part_of = |f: f64| (f64::from(total) * f) as u16;
        let limits = item.max.iter().map(|l| match l {
            Limit::Cells(n) => *n,
            Limit::Part(f) => part_of(*f),
        });
        let max = limits.min().unwrap_or(u16::MAX).max(1);
        let own = match item.size {
            Size::Cells(n) => Some(n),
            Size::Part(f) => Some(part_of(f)),
            Size::Content => Some(content),
            Size::Share(_) => None,
        };
        let part = match (own, item.size) {
            (Some(own), size) => {
                let n = held.size.unwrap_or(own).min(max);
                let least = match size {
                    Size::Content => u16::from(!flat).min(own),
                    _ => own,
                };
                let min = item.min.unwrap_or(least);
                Part { want: Want::Cells(n.max(item.min.unwrap_or(0))), min: min.min(n), max }
            }
            (None, Size::Share(share)) => {
                let min = item.min.unwrap_or_else(|| least(item, flat, beside));
                Part { want: Want::Share(share), min, max: max.max(min) }
            }
            (None, _) => Part { want: Want::Cells(0), min: 0, max },
        };
        let small = if flat { LEAST_ROWS } else { LEAST_COLUMNS };
        Kid {
            item,
            part,
            small: item.min.unwrap_or(small),
            key,
            strip: item.folds && held.folded.unwrap_or(item.folded),
            size: 0,
        }
    }

    /// A row of `total` columns.
    fn row<'k>(
        &mut self,
        kids: &'k [Item],
        divider: Divider,
        total: u16,
        beside: Beside,
    ) -> Arranged<'k> {
        let line = divider != Divider::None;
        let last = kids.len().saturating_sub(1);
        let mut list: Vec<Kid> = Vec::new();
        for (i, item) in kids.iter().enumerate() {
            let near = Beside {
                left: if i > 0 { line } else { beside.left },
                right: if i < last { line } else { beside.right },
                ..beside
            };
            let mut content = 0;
            if item.size == Size::Content {
                content = self.columns_of(item, total);
            }
            list.push(self.kid(item, total, content, near, false));
        }
        self.divided(list, divider, total, false)
    }

    /// Divides `total` columns, or rows (`flat`), among the parts of `list`.
    fn divided<'k>(
        &self,
        mut list: Vec<Kid<'k>>,
        divider: Divider,
        total: u16,
        flat: bool,
    ) -> Arranged<'k> {
        let line = divider != Divider::None;
        self.fold(&mut list, total, line);
        let lines = owners(&list, divider);
        let cells = total.saturating_sub(lines.len() as u16);

        for (i, kid) in list.iter_mut().enumerate().filter(|(_, k)| k.strip) {
            // closed to the line beside it, or to a cell of its own without one
            let own = lines.iter().any(|l| l.owner == Some(i));
            let n = u16::from(!own);
            kid.part = Part { want: Want::Cells(n), min: n, max: n };
        }
        let parts: Vec<Part> = list.iter().map(|k| k.part).collect();
        let mut giving: Vec<usize> = (0..parts.len()).collect();
        if !flat {
            giving.reverse();
        }
        let sizes = divide(cells, &parts, &giving, u16::from(!flat));
        for (kid, size) in list.iter_mut().zip(sizes) {
            kid.size = size;
        }
        Arranged { kids: list, lines }
    }

    /// Too little room for the least of every part: those that fold do so, the last one first
    /// and the one with the keys at the end; without room even for the strips they go too.
    fn fold(&self, kids: &mut Vec<Kid>, total: u16, line: bool) {
        let need = |kids: &[Kid]| -> u16 {
            let own = |k: &Kid| match k.strip {
                true => u16::from(!line),
                false => k.part.min,
            };
            let lines = if line { kids.len() - 1 } else { 0 };
            kids.iter().map(own).fold(lines as u16, u16::saturating_add)
        };
        while need(kids) > total {
            let open = |k: &Kid| k.item.folds && !k.strip;
            let keys = |k: &Kid| self.window.keys.is_some_and(|id| k.item.has(id));
            let next = kids.iter().rposition(|k| open(k) && !keys(k));
            match next.or_else(|| kids.iter().rposition(open)) {
                Some(i) => kids[i].strip = true,
                None => break,
            }
        }
        if need(kids) > total && kids.iter().any(|k| !k.strip) {
            kids.retain(|k| !k.strip);
        }
    }

    /// Puts `item` into `rect`.
    fn place(&mut self, item: &Item, rect: Rect, beside: Beside, own: Own) {
        match &item.shape {
            Shape::Area(leaf) => self.area(leaf, rect, beside, own),
            Shape::Row(kids, d) => {
                let all = self.row(kids, *d, rect.width, beside);
                self.put(all, rect, false, beside);
            }
            Shape::Column(kids, d) => {
                let all = self.column(kids, *d, rect, beside);
                self.put(all, rect, true, beside);
            }
            Shape::OneOf(kids) => {
                if let Some(kid) = self.chosen(kids).cloned() {
                    self.place(&kid, rect, beside, own);
                }
            }
            Shape::Chat => {}
        }
    }

    fn area(&mut self, leaf: &Leaf, rect: Rect, beside: Beside, own: Own) {
        let mut inner = rect;
        let titled = leaf.title.is_some() && !beside.titled && rect.height > 0 && rect.width > 2;
        if titled {
            (inner.y, inner.height) = (rect.y + 1, rect.height - 1);
        }
        inner.x += match plain(leaf.id) {
            true => u16::from(beside.left),
            false => rect.width.min(1),
        };
        inner.width = inner_columns(leaf, rect.width, beside);
        self.out.areas.push(Place {
            leaf: leaf.clone(),
            all: rect,
            inner,
            title: titled.then_some(rect.y),
            strip: false,
            bar: own.bar,
            folds: own.folds,
        });
    }

    /// A column: parts as high as their content are measured first, and go when they are empty.
    fn column<'k>(
        &mut self,
        kids: &'k [Item],
        divider: Divider,
        rect: Rect,
        beside: Beside,
    ) -> Arranged<'k> {
        let line = divider != Divider::None;
        let mut rows = Vec::new();
        let mut there: Vec<usize> = Vec::new();
        for (i, item) in kids.iter().enumerate() {
            let mut n = 0;
            if item.size == Size::Content {
                let above = if there.is_empty() { beside.above } else { line };
                let titled = !there.is_empty() && line && title(item).is_some();
                let head = u16::from(title(item).is_some() && !titled);
                n = self.rows_of(item, rect.width, Beside { above, titled, ..beside });
                if n <= head {
                    continue;
                }
            }
            rows.push(n);
            there.push(i);
        }
        let mut list: Vec<Kid> = Vec::new();
        for (&i, &n) in there.iter().zip(&rows) {
            list.push(self.kid(&kids[i], rect.height, n, beside, true));
        }
        self.divided(list, divider, rect.height, true)
    }

    /// The parts of a row or column, on the screen.
    fn put(&mut self, all: Arranged, rect: Rect, flat: bool, beside: Beside) {
        let part = |at: u16, size: u16| match flat {
            true => Rect::new(rect.x, at, rect.width, size),
            false => Rect::new(at, rect.y, size, rect.height),
        };
        let mut at = if flat { rect.y } else { rect.x };
        let mut spots = Vec::new();
        let mut lines = Vec::new();
        for (i, kid) in all.kids.iter().enumerate() {
            spots.push(at);
            at += kid.size;
            if all.line_after(i) {
                lines.push(at);
                at += 1;
            }
        }
        let cells: u16 = all.kids.iter().map(|k| k.size).sum();
        let least = |k: &Kid| if k.strip { 0 } else { k.part.min };
        let held: u16 = all.kids.iter().map(least).sum();
        let base = self.out.bars.len();
        for (line, &at) in all.lines.iter().zip(&lines) {
            let owner = line.owner.map(|i| {
                let kid = &all.kids[i];
                let before = i == line.after;
                let room = cells.saturating_sub(held - least(kid));
                Owner {
                    key: kid.key.clone(),
                    leaves: kid.item.leaves(),
                    before,
                    edge: if before {
                        spots[i]
                    } else {
                        spots[i] + kid.size
                    },
                    size: kid.size,
                    range: (kid.small, kid.part.max.min(room).max(kid.small)),
                    strip: kid.strip,
                    folds: kid.item.folds,
                    drags: kid.item.size != Size::Content && !kid.strip && !kid.is_share(),
                }
            });
            let below = all.kids.get(line.after + 1).filter(|_| flat);
            // the line under a closed area on top has its title
            let titled = below.and_then(|k| title(k.item)).or_else(|| {
                let closed = flat && line.after == 0 && all.kids[0].strip;
                closed.then(|| title(all.kids[0].item)).flatten()
            });
            self.out.bars.push(Bar {
                at: part(at, 1),
                flat,
                owner,
                title: titled.map(|(t, id)| (t.clone(), id)),
            });
        }
        for (i, kid) in all.kids.iter().enumerate() {
            let bar = all.lines.iter().position(|l| l.owner == Some(i));
            let bar = bar.map(|n| base + n);
            let folds = kid.item.folds.then(|| kid.key.clone());
            let rect = part(spots[i], kid.size);
            if !kid.strip {
                self.place(kid.item, rect, all.beside(i, flat, beside), Own { bar, folds });
                continue;
            }
            for id in kid.item.leaves() {
                let leaf = Leaf { id, title: None, follow: None, gap: 0 };
                let inner = Rect::new(rect.x, rect.y, 0, 0);
                let folds = folds.clone();
                let strip = Place { leaf, all: rect, inner, title: None, strip: true, bar, folds };
                self.out.areas.push(strip);
            }
        }
    }
}

/// The lines between `kids` and whose size each changes: of two that can be, the one farther
/// from a part that takes what is left.
fn owners(kids: &[Kid], divider: Divider) -> Vec<Line> {
    if divider == Divider::None {
        return Vec::new();
    }
    let changes = |k: &Kid| k.item.folds || k.drags(divider);
    let open = kids.iter().position(Kid::is_share);
    let mut lines: Vec<Line> = Vec::new();
    for after in 0..kids.len().saturating_sub(1) {
        let owner = match (changes(&kids[after]), changes(&kids[after + 1])) {
            (true, true) if open.is_some_and(|o| o <= after) => Some(after + 1),
            (true, _) => Some(after),
            (false, true) => Some(after + 1),
            (false, false) => None,
        };
        // a strip is one line
        let again = owner.filter(|&o| kids[o].strip && lines.iter().any(|l| l.owner == Some(o)));
        if again.is_none() {
            lines.push(Line { after, owner });
        }
    }
    lines
}
