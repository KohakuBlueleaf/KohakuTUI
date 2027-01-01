//! Applying tree ops, with the seal and flush rules of design §5.1.
//!
//! A sealed node takes no new children, updates, appends or focus. A cell with any of it in
//! scrollback takes only appends (its stream goes on): it cannot be updated, moved or removed,
//! and nothing can be created or moved into the transcript at or before it, so scrollback stays
//! append-only and in order.

use super::{About, Model, ModelError, Node, AREAS, DOCS, FIRST_FREE, OVERLAYS, REGIONS};
use crate::proto::value::{display, get};
use crate::proto::{NodeId, Op, Value};
use crate::widgets::build;

/// The `hidden` prop when the props set it: a bool, or null for the default (shown).
fn hidden_prop(props: &Value) -> Option<bool> {
    let v = get(props, "hidden")?;
    if v.is_nil() {
        return Some(false);
    }
    v.as_bool()
}

/// Sets `field` from the `background` prop when the props name it: null or empty is none.
fn update_background(props: &Value, field: &mut Option<String>) {
    if let Some(v) = get(props, "background") {
        *field = Some(display(v)).filter(|name| !name.is_empty());
    }
}

/// Sets `about` from the `about` and `about_node` props when the props name them: null is none.
fn update_about(props: &Value, about: &mut About) {
    if let Some(v) = get(props, "about") {
        about.text = display(v).split_whitespace().collect::<Vec<_>>().join(" ");
    }
    if let Some(v) = get(props, "about_node") {
        about.node = v.as_u64();
    }
}

impl Model {
    /// Applies one tree op. Control ops (mode, bindings, notify) are the engine's.
    pub fn apply(&mut self, op: Op) -> Result<NodeId, ModelError> {
        match op {
            Op::Create { id, kind, props, parent, index } => {
                if id < FIRST_FREE {
                    return Err(ModelError::Reserved(id));
                }
                if self.contains(id) {
                    return Err(ModelError::Duplicate(id));
                }
                self.check_target(parent, index)?;
                // documents live in DOCS, areas in AREAS, and those two hold nothing else
                if (parent == DOCS) != (kind == "document") || (parent == AREAS) != (kind == "area")
                {
                    return Err(ModelError::NotContainer(parent));
                }

                let comp = build(&kind, &props)?;
                let mut background = None;
                update_background(&props, &mut background);
                let mut about = About::default();
                update_about(&props, &mut about);
                let version = self.tick();
                self.insert(Node {
                    id,
                    parent,
                    children: Vec::new(),
                    comp,
                    sealed: false,
                    hidden: hidden_prop(&props).unwrap_or(false),
                    background,
                    about,
                    version,
                });
                if kind == "hints" {
                    self.hints.insert(id);
                }
                self.note_node(id);
                self.attach(id, parent, index);
                Ok(id)
            }
            Op::Update { id, props } => {
                // a prop change could rewrite lines already printed above the viewport
                if self.in_scrollback(id) {
                    return Err(ModelError::Frozen(id));
                }
                let node = self.open_node(id)?;
                node.comp.update(&props)?;
                if let Some(hidden) = hidden_prop(&props) {
                    node.hidden = hidden;
                }
                update_background(&props, &mut node.background);
                update_about(&props, &mut node.about);
                self.bump(id);
                Ok(id)
            }
            Op::Append { id, data } => {
                self.open_node(id)?.comp.append(&data)?;
                self.bump(id);
                Ok(id)
            }
            Op::Remove { id } => {
                self.check_movable(id)?;
                self.detach(id);
                self.drop_subtree(id);
                Ok(id)
            }
            Op::Move { id, parent, index } => {
                self.check_movable(id)?;
                if [DOCS, AREAS].contains(&parent) || self.is_doc(id) || self.is_area(id) {
                    return Err(ModelError::NotContainer(parent));
                }
                if self.is_within(parent, id) {
                    return Err(ModelError::Cycle(id));
                }
                self.check_target(parent, index)?;
                self.detach(id);
                self.attach(id, parent, index);
                Ok(id)
            }
            Op::Seal { id } => {
                if !self.contains(id) {
                    return Err(ModelError::Unknown(id));
                }
                if REGIONS.contains(&id) {
                    return Err(ModelError::Reserved(id));
                }
                for n in self.subtree(id) {
                    if let Some(node) = self.node_mut(n) {
                        if !node.sealed {
                            node.sealed = true;
                            node.comp.seal();
                        }
                    }
                    self.note_node(n);
                }
                self.bump(id);
                Ok(id)
            }
            Op::Hold { id } => self.hold(id),
            Op::Once { id, on } => {
                self.check_overlay(id)?;
                self.once.insert(id, Some(on));
                Ok(id)
            }
            Op::Focus { .. } => Err(ModelError::NotTreeOp("focus")),
            Op::SetMode { .. } => Err(ModelError::NotTreeOp("set_mode")),
            Op::Bind { .. } | Op::Unbind { .. } => Err(ModelError::NotTreeOp("bind")),
            Op::Notify { .. } => Err(ModelError::NotTreeOp("notify")),
            Op::Title { .. } | Op::Alert { .. } => Err(ModelError::NotTreeOp("title")),
            Op::Suspend | Op::Resume => Err(ModelError::NotTreeOp("suspend")),
            Op::Scroll { .. } => Err(ModelError::NotTreeOp("scroll")),
            Op::Fold { .. } => Err(ModelError::NotTreeOp("fold")),
            Op::Reveal { .. } => Err(ModelError::NotTreeOp("reveal")),
            Op::Bell => Err(ModelError::NotTreeOp("bell")),
            Op::Settle { .. } => Err(ModelError::NotTreeOp("settle")),
            Op::Copy { .. } => Err(ModelError::NotTreeOp("copy")),
            Op::SetLinks { .. } => Err(ModelError::NotTreeOp("set_links")),
            Op::SetTheme { .. } => Err(ModelError::NotTreeOp("set_theme")),
            Op::SetWords { .. } => Err(ModelError::NotTreeOp("set_words")),
            Op::ShowDoc { .. } => Err(ModelError::NotTreeOp("show_doc")),
            Op::Layout { .. } => Err(ModelError::NotTreeOp("layout")),
            Op::Commands { .. } | Op::Flags { .. } => Err(ModelError::NotTreeOp("commands")),
            Op::TakeKey | Op::TakeCommand { .. } => Err(ModelError::NotTreeOp("take")),
        }
    }

    /// The node, if it exists and is not sealed.
    fn open_node(&mut self, id: NodeId) -> Result<&mut Node, ModelError> {
        let node = self.node_mut(id).ok_or(ModelError::Unknown(id))?;
        if node.sealed {
            return Err(ModelError::Sealed(id));
        }
        Ok(node)
    }

    /// Whether a child may be placed under `parent` at `index`.
    fn check_target(&self, parent: NodeId, index: Option<usize>) -> Result<(), ModelError> {
        let p = self.node(parent).ok_or(ModelError::Unknown(parent))?;
        if !p.comp.container() {
            return Err(ModelError::NotContainer(parent));
        }
        if p.sealed {
            return Err(ModelError::Sealed(parent));
        }
        if self.in_scrollback(parent) {
            return Err(ModelError::Frozen(parent));
        }

        // a document insert must land after every cell already (partly) in scrollback
        if self.is_doc(parent) {
            if let Some(i) = index {
                if i < self.frozen_len(parent) {
                    return Err(ModelError::Frozen(parent));
                }
            }
        }
        Ok(())
    }

    /// Whether `id` may be moved or removed.
    fn check_movable(&self, id: NodeId) -> Result<(), ModelError> {
        if REGIONS.contains(&id) {
            return Err(ModelError::Reserved(id));
        }
        if !self.contains(id) {
            return Err(ModelError::Unknown(id));
        }
        if self.in_scrollback(id) {
            return Err(ModelError::Frozen(id));
        }
        Ok(())
    }

    /// The overlay that takes input: the last child of the overlay region that is open and
    /// that the input at hand does not pass by.
    pub fn top_overlay(&self) -> Option<NodeId> {
        self.children(OVERLAYS)
            .iter()
            .rfind(|id| self.is_open_overlay(**id) && !self.passed.contains(id))
            .copied()
    }

    /// Whether overlay `id` is there, and neither held nor over.
    fn is_open_overlay(&self, id: NodeId) -> bool {
        self.children(OVERLAYS).contains(&id)
            && !self.held.contains(&(id, true))
            && self.once.get(&id) != Some(&None)
    }

    /// Has the input at hand pass by every overlay over `seen`, the top one when it was made.
    /// One that is gone since gives its place to what is on top now.
    pub(crate) fn pass_by(&mut self, seen: Option<NodeId>) {
        let at = match seen {
            Some(id) if !self.is_open_overlay(id) => return,
            Some(id) => self.children(OVERLAYS).iter().position(|c| *c == id),
            None => None,
        };
        let over = at.map_or(0, |at| at + 1);
        self.passed = self.children(OVERLAYS)[over..].to_vec();
    }

    /// The next input passes by nothing.
    pub(crate) fn pass_by_none(&mut self) {
        self.passed.clear();
    }

    /// Overlay `id` raised the event `kind`: that may be the one it is over with.
    pub(crate) fn raised(&mut self, id: NodeId, kind: &str) {
        if let Some(on) = self.once.get_mut(&id) {
            if on.as_ref().is_some_and(|on| on.iter().any(|k| k == kind)) {
                *on = None;
            }
        }
    }

    fn check_overlay(&self, id: NodeId) -> Result<(), ModelError> {
        if !self.contains(id) {
            return Err(ModelError::Unknown(id));
        }
        if !self.children(OVERLAYS).contains(&id) {
            return Err(ModelError::NotOverlay(id));
        }
        Ok(())
    }

    /// Holds overlay `id`: it takes no input until `answer_held`.
    fn hold(&mut self, id: NodeId) -> Result<NodeId, ModelError> {
        self.check_overlay(id)?;
        if !self.held.iter().any(|(h, _)| *h == id) {
            self.held.push((id, true));
        }
        Ok(id)
    }

    /// The overlays still waiting for the answer key, oldest first.
    pub fn held(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.held
            .iter()
            .filter(|(_, waiting)| *waiting)
            .map(|(id, _)| *id)
    }

    /// Lets a held overlay take input, over the others.
    pub(crate) fn answer_held(&mut self, id: NodeId) {
        if let Some(h) = self.held.iter_mut().find(|(h, _)| *h == id) {
            h.1 = false;
            self.detach(id);
            self.attach(id, OVERLAYS, None);
        }
    }

    /// Holds an overlay again that `answer_held` opened, behind the others; false for one that
    /// was never held.
    pub(crate) fn hold_again(&mut self, id: NodeId) -> bool {
        let Some(at) = self.held.iter().position(|(h, _)| *h == id) else {
            return false;
        };
        self.held.remove(at);
        self.held.push((id, true));
        true
    }
}
