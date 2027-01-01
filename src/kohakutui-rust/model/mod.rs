//! Retained document: the regions, the node tree, seal state and scrollback flush state
//! (design §5). The model enforces the invariants that keep scrollback append-only.

mod apply;
mod changes;
#[cfg(test)]
mod tests;
mod tree;

use std::collections::{HashMap, HashSet};

use thiserror::Error;

use crate::proto::{NodeId, ProtoError};
use crate::widgets::{Component, WidgetError};

pub(crate) use changes::Change;
use changes::Changes;

/// Finished output, written to scrollback in inline mode.
pub const TRANSCRIPT: NodeId = 1;
/// Spinners, progress and docked widgets under the open transcript cells.
pub const LIVE: NodeId = 2;
/// Composer and footer, always at the bottom.
pub const BOTTOM: NodeId = 3;
/// Side panes in full-screen mode.
pub const PANELS: NodeId = 4;
/// Modal stack; the last child that is not held takes input.
pub const OVERLAYS: NodeId = 5;
/// Further transcripts ("documents", one per conversation): never drawn as a region; the shown
/// document takes the transcript's place (see `Model::doc`).
pub const DOCS: NodeId = 6;
/// Full screen only: a row above the transcript (a tab strip).
pub const HEAD: NodeId = 7;
/// Full screen only: the areas an application names in a layout of its own.
pub const AREAS: NodeId = 8;
/// Region ids, in layout order.
pub const REGIONS: [NodeId; 8] = [
    TRANSCRIPT, LIVE, BOTTOM, PANELS, OVERLAYS, DOCS, HEAD, AREAS,
];
/// Ids below this are reserved for the engine.
pub const FIRST_FREE: NodeId = 16;

/// What a docked dialog is about (the `about` and `about_node` props, which every kind takes):
/// a few words, and the node that shows it.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub text: String,
    pub node: Option<NodeId>,
}

/// One node of the document.
pub struct Node {
    pub id: NodeId,
    pub parent: NodeId,
    pub children: Vec<NodeId>,
    pub comp: Box<dyn Component>,
    pub sealed: bool,
    /// Not laid out, drawn or focused (the `hidden` prop, which every kind takes).
    pub hidden: bool,
    /// The layer the node sits on: a theme role or colour (the `background` prop, which every
    /// kind takes).
    pub background: Option<String>,
    /// What it is about, as a docked dialog.
    pub about: About,
    /// Another one after every change to the node or a descendant.
    pub version: u64,
}

/// How much of a transcript cell is in scrollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlushState {
    /// The header and the streaming body up to source byte `src_off` are in scrollback.
    Partial { src_off: usize },
    /// The whole cell is in scrollback.
    Full,
}

/// The beginning of a document that is in scrollback for good.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Written {
    /// How many of its children, all of them whole.
    pub nodes: usize,
    /// A folded cell since the last message of the user said how to open it.
    pub hinted: bool,
}

/// The node tree plus per-cell flush state.
pub struct Model {
    nodes: HashMap<NodeId, Node>,
    flush: HashMap<NodeId, FlushState>,
    /// By document.
    written: HashMap<NodeId, Written>,
    /// Foldable nodes the user opened (or closed under expand-all): view state, kept here so
    /// every level of the tree renders it.
    open: HashSet<NodeId>,
    /// Overlays that arrived unasked, oldest first; true while one waits for the answer key.
    held: Vec<(NodeId, bool)>,
    /// The events each overlay is over with; none once it is over.
    once: HashMap<NodeId, Option<Vec<String>>>,
    /// Overlays that the input at hand passes by: nobody saw them when it was made.
    passed: Vec<NodeId>,
    /// The document shown as the transcript: `TRANSCRIPT` or a child of `DOCS`.
    shown: NodeId,
    /// The documents shown in other areas, by area; an area without one shows its own children.
    shown_in: HashMap<NodeId, NodeId>,
    changes: Changes,
    /// The version given last.
    clock: u64,
    /// Open nodes that change with time.
    moving: HashSet<NodeId>,
    /// The open nodes that take keys.
    inputs: HashSet<NodeId>,
    /// The nodes that show the keys which work now.
    hints: HashSet<NodeId>,
}

/// An op the model refuses; the engine reports it as `Event::Error`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    #[error("no node {0}")]
    Unknown(NodeId),
    #[error("node {0} already exists")]
    Duplicate(NodeId),
    #[error("node {0} is reserved")]
    Reserved(NodeId),
    #[error("node {0} is sealed")]
    Sealed(NodeId),
    #[error("node {0} cannot hold children")]
    NotContainer(NodeId),
    #[error("node {0} or its position is already in scrollback")]
    Frozen(NodeId),
    #[error("node {0} is not a document")]
    NotDocument(NodeId),
    #[error("node {0} is not an area")]
    NotArea(NodeId),
    #[error("node {0} is not an overlay")]
    NotOverlay(NodeId),
    #[error("node {0} cannot move under itself")]
    Cycle(NodeId),
    #[error("{0} is not a tree op")]
    NotTreeOp(&'static str),
    #[error(transparent)]
    Widget(#[from] WidgetError),
    #[error(transparent)]
    Proto(#[from] ProtoError),
}
