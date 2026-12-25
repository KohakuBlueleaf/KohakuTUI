//! Where everything is in full screen. A layout is a tree of rows and columns with areas as
//! leaves (`parse` reads the application's, `chat` makes the one there is without it); `solve`
//! turns it into a rectangle for each area and the lines between them, for one window.

mod chat;
mod divide;
mod parse;
mod solve;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use ratatui::layout::Rect;

use crate::proto::NodeId;

pub(crate) use chat::{chat, LOOSE, MIN_MAIN};
pub(crate) use solve::{solve, Contents, Window};

/// How much of its row or column a part takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Size {
    Cells(u16),
    /// Of the whole row or column.
    Part(f64),
    /// Of what the others leave.
    Share(f64),
    /// What is in it.
    Content,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Limit {
    Cells(u16),
    Part(f64),
}

/// What is between the parts of a row or column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Divider {
    None,
    Line,
    /// A line that moves with the pointer where a size beside it is fixed.
    Drag,
}

/// An area in the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Leaf {
    pub id: NodeId,
    pub title: Option<String>,
    /// Stays at the end while content is added; None: as what it shows does by itself.
    pub follow: Option<bool>,
    /// Blank lines between its children.
    pub gap: usize,
    /// It stands beside what is read: pages, find and the like go to that, also while this one
    /// has the keys.
    pub aside: bool,
}

impl Leaf {
    pub fn new(id: NodeId) -> Self {
        Leaf { id, title: None, follow: None, gap: 0, aside: false }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shape {
    Area(Leaf),
    Row(Vec<Item>, Divider),
    Column(Vec<Item>, Divider),
    /// One of them: the one that had the keys last.
    OneOf(Vec<Item>),
    /// The layout of a chat.
    Chat,
}

/// A part of the tree, with its size along the row or column it is in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub shape: Shape,
    pub size: Size,
    pub min: Option<u16>,
    pub max: Vec<Limit>,
    /// The least columns and rows of the window it is there with.
    pub from: (u16, u16),
    /// It can be closed to a strip, by the user or for lack of room.
    pub folds: bool,
    pub folded: bool,
}

impl Item {
    pub fn new(shape: Shape) -> Self {
        Item {
            shape,
            size: Size::Share(1.0),
            min: None,
            max: Vec::new(),
            from: (0, 0),
            folds: false,
            folded: false,
        }
    }

    pub fn area(id: NodeId) -> Self {
        Item::new(Shape::Area(Leaf::new(id)))
    }

    pub fn sized(self, size: Size) -> Self {
        Item { size, ..self }
    }

    /// The areas in it, in layout order.
    pub fn leaves(&self) -> Vec<NodeId> {
        match &self.shape {
            Shape::Area(leaf) => vec![leaf.id],
            Shape::Row(kids, _) | Shape::Column(kids, _) | Shape::OneOf(kids) => {
                kids.iter().flat_map(Item::leaves).collect()
            }
            Shape::Chat => Vec::new(),
        }
    }

    pub fn has(&self, id: NodeId) -> bool {
        self.leaves().contains(&id)
    }

    /// The parts that fold and have area `id` in them, under the keys they fold under.
    fn folding(&self, id: NodeId) -> Vec<Key> {
        let mut out = Vec::new();
        if self.folds && self.has(id) {
            out.push(self.key());
        }
        if let Shape::Row(kids, _) | Shape::Column(kids, _) | Shape::OneOf(kids) = &self.shape {
            out.extend(kids.iter().flat_map(|k| k.folding(id)));
        }
        out
    }

    /// What its size and whether it is closed are kept under.
    fn key(&self) -> Key {
        let first = self.leaves().first().copied().unwrap_or(0);
        Key { first, depth: self.depth(), size: self.size }
    }

    /// How many rows and columns there are around its first area.
    fn depth(&self) -> usize {
        match &self.shape {
            Shape::Row(kids, _) | Shape::Column(kids, _) | Shape::OneOf(kids) => {
                1 + kids.first().map_or(0, Item::depth)
            }
            _ => 0,
        }
    }

    /// Itself with every `Chat` in it replaced by `chat`.
    pub fn with_chat(&self, chat: &Item) -> Item {
        let kids = |list: &[Item]| list.iter().map(|k| k.with_chat(chat)).collect();
        let shape = match &self.shape {
            Shape::Chat => chat.shape.clone(),
            Shape::Area(leaf) => Shape::Area(leaf.clone()),
            Shape::Row(list, d) => Shape::Row(kids(list), *d),
            Shape::Column(list, d) => Shape::Column(kids(list), *d),
            Shape::OneOf(list) => Shape::OneOf(kids(list)),
        };
        Item { shape, ..self.clone() }
    }

    /// What of it is there in a window of `columns` x `rows`, whether shown or behind another
    /// one of a `OneOf`.
    pub fn there(&self, window: (u16, u16)) -> Option<Item> {
        if window.0 < self.from.0 || window.1 < self.from.1 {
            return None;
        }
        let kids = |list: &[Item]| -> Option<Vec<Item>> {
            let kids: Vec<Item> = list.iter().filter_map(|k| k.there(window)).collect();
            (!kids.is_empty()).then_some(kids)
        };
        let shape = match &self.shape {
            Shape::Row(list, d) => Shape::Row(kids(list)?, *d),
            Shape::Column(list, d) => Shape::Column(kids(list)?, *d),
            Shape::OneOf(list) => Shape::OneOf(kids(list)?),
            other => other.clone(),
        };
        Some(Item { shape, ..self.clone() })
    }
}

/// The layouts of an application, by the least columns of the window each is for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Layouts(Vec<(u16, Item)>);

impl Layouts {
    /// The one for a window of `columns`.
    pub fn at(&self, columns: u16) -> Option<&Item> {
        let fitting = self.0.iter().rev().find(|(from, _)| *from <= columns);
        fitting.or(self.0.first()).map(|(_, item)| item)
    }

    /// The parts that close with area `id`, in every one of them.
    pub fn folding(&self, id: NodeId) -> Vec<Key> {
        self.0
            .iter()
            .flat_map(|(_, item)| item.folding(id))
            .collect()
    }
}

/// A part whose size the user can change: its first area and how many rows and columns around
/// that one it is, with the size it was declared with, so that another layout keeps its own.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Key {
    pub first: NodeId,
    depth: usize,
    size: Size,
}

/// What the user made of it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Held {
    pub size: Option<u16>,
    pub folded: Option<bool>,
}

/// Every size the user changed.
#[derive(Debug, Clone, Default)]
pub(crate) struct Changed(Vec<(Key, Held)>);

impl Changed {
    pub fn get(&self, key: &Key) -> Held {
        let own = self.0.iter().find(|(k, _)| k == key);
        own.map_or_else(Held::default, |(_, held)| *held)
    }

    /// Closes or opens `keys`, and what else is kept of area `id`.
    pub fn fold(&mut self, id: NodeId, keys: &[Key], closed: bool) {
        for key in keys {
            self.change(key, |held| held.folded = Some(closed));
        }
        let own = self.0.iter_mut().filter(|(k, _)| k.first == id);
        own.for_each(|(_, held)| held.folded = Some(closed));
    }

    pub fn change(&mut self, key: &Key, change: impl FnOnce(&mut Held)) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, held)) => change(held),
            None => {
                let mut held = Held::default();
                change(&mut held);
                self.0.push((key.clone(), held));
            }
        }
    }
}

/// An area on the screen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Place {
    pub leaf: Leaf,
    /// All of it but the lines beside it.
    pub all: Rect,
    /// Its content.
    pub inner: Rect,
    /// The row its title has to itself.
    pub title: Option<u16>,
    /// Closed to the line `bar`, or to a cell without one.
    pub strip: bool,
    /// The line that changes its size (its place in `Placed::bars`).
    pub bar: Option<usize>,
    /// It can be closed and opened under this key.
    pub folds: Option<Key>,
}

/// A line between two parts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bar {
    pub at: Rect,
    /// It lies between two rows of a column.
    pub flat: bool,
    pub owner: Option<Owner>,
    /// The title of the area below it, and whether that one is the owner.
    pub title: Option<(String, NodeId)>,
}

/// The part whose size a line changes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Owner {
    pub key: Key,
    pub leaves: Vec<NodeId>,
    /// It is left of the line or above it.
    pub before: bool,
    /// Its other end, on the screen: the first column or row in it, or the one after it.
    pub edge: u16,
    /// Its size now, and the least and the most it can have.
    pub size: u16,
    pub range: (u16, u16),
    pub strip: bool,
    pub folds: bool,
    pub drags: bool,
}

/// A layout for one window.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Placed {
    pub areas: Vec<Place>,
    pub bars: Vec<Bar>,
}

impl Placed {
    pub fn area(&self, id: NodeId) -> Option<&Place> {
        self.areas.iter().find(|p| p.leaf.id == id)
    }

    /// Whether `id` is on the screen with its content.
    pub fn shows(&self, id: NodeId) -> bool {
        self.area(id).is_some_and(|p| !p.strip)
    }

    /// The areas by id: their columns and rows, and whether they are closed.
    pub fn sizes(&self) -> HashMap<NodeId, (u16, u16, bool)> {
        let size = |p: &Place| (p.leaf.id, (p.inner.width, p.inner.height, p.strip));
        self.areas.iter().map(size).collect()
    }
}
