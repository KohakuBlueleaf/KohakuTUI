//! Nodes to lines: generic containers stack their children; cells indent theirs under a header.
//!
//! A cell splits into a prefix (header and leading children), an optional streaming body (its last
//! `markdown` child when `stream_flush` is set) and a trailer, so the flusher can write the body
//! into scrollback line by line before the cell seals.

use ratatui::text::{Line, Span};

use crate::model::{Model, Written};
use crate::proto::NodeId;
use crate::text::words::{fill, word};
use crate::text::{clip, display_width, source, theme, MdLine};
use crate::widgets::{Cell, Columns, Ctx, Markdown, Role, Stack};

/// An input control, or the node that is looked for, as drawn: its lines, and the columns it was given.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drawn {
    pub id: NodeId,
    pub row: usize,
    pub rows: usize,
    pub x: u16,
    pub width: u16,
}

pub(crate) type Controls = Vec<Drawn>;

thread_local! {
    /// While collecting (full screen), the input controls drawn, relative to the lines of the
    /// call that is collecting. Callers that place lines
    /// shift what was pushed while they drew them (`shift_since`).
    static CONTROLS: std::cell::RefCell<Option<Controls>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `draw` collecting the positions of the input controls it draws.
pub(crate) fn collect_controls<T>(draw: impl FnOnce() -> T) -> (T, Controls) {
    let outer = CONTROLS.with(|c| c.replace(Some(Vec::new())));
    let out = draw();
    let got = CONTROLS.with(|c| c.replace(outer)).unwrap_or_default();
    (out, got)
}

/// How many controls were collected so far (a mark for `shift_since`).
pub(crate) fn controls_mark() -> usize {
    CONTROLS.with(|c| c.borrow().as_ref().map_or(0, Vec::len))
}

/// Moves the controls collected since `mark` down `rows` and right `cols`.
pub(crate) fn shift_since(mark: usize, rows: usize, cols: u16) {
    CONTROLS.with(|c| {
        if let Some(list) = c.borrow_mut().as_mut() {
            for entry in list.iter_mut().skip(mark) {
                entry.row += rows;
                entry.x += cols;
            }
        }
    });
}

/// Drops the controls collected since `mark` (drawn where positions are not tracked).
fn drop_since(mark: usize) {
    CONTROLS.with(|c| {
        if let Some(list) = c.borrow_mut().as_mut() {
            list.truncate(mark);
        }
    });
}

/// Keeps the controls collected since `mark` within the `width` columns their part took.
fn narrow_since(mark: usize, width: u16) {
    CONTROLS.with(|c| {
        if let Some(list) = c.borrow_mut().as_mut() {
            for entry in list.iter_mut().skip(mark) {
                entry.width = entry.width.min(width);
            }
        }
    });
}

fn push_control(rows: usize, id: NodeId, width: u16) {
    CONTROLS.with(|c| {
        if let Some(list) = c.borrow_mut().as_mut() {
            list.push(Drawn { id, row: 0, rows, x: 0, width });
        }
    });
}

/// A cell's lines, split for incremental flushing.
#[derive(Default)]
pub(crate) struct CellParts {
    pub prefix: Vec<Line<'static>>,
    /// Stable body lines with their source offsets, the unstable tail, and the stable end.
    pub body: Option<(Vec<MdLine>, Vec<Line<'static>>, usize)>,
    pub trailer: Vec<Line<'static>>,
    /// Foldable headers nested inside the prefix: (line, node).
    pub heads: Vec<(usize, NodeId)>,
    /// Scroll boxes inside the prefix: (first line, height, node).
    pub scrolls: Vec<(usize, usize, NodeId)>,
}

impl CellParts {
    /// Every line, in order.
    pub fn all(self) -> Vec<Line<'static>> {
        let mut out = self.prefix;
        if let Some((stable, pending, _)) = self.body {
            out.extend(stable.into_iter().map(|l| l.line));
            out.extend(pending);
        }
        out.extend(self.trailer);
        out
    }
}

/// `lines` padded to `width` on the node's `background` layer; unchanged without one.
fn on_layer(m: &Model, id: NodeId, lines: &mut [Line<'static>], width: u16) {
    let Some(name) = m.node(id).and_then(|n| n.background.as_deref()) else {
        return;
    };
    let layer = theme::inked(theme::layer(name));
    if layer.bg.is_some() {
        for line in lines {
            *line = banded(std::mem::take(line), width as usize, layer);
        }
    }
}

/// A node's lines at `width` on its background, children included, none while it is hidden;
/// `cursor` gets the caret of `target`.
pub(crate) fn node_lines(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
    cursor: &mut Option<(u16, u16)>,
) -> Vec<Line<'static>> {
    if m.node(id).is_some_and(|n| n.hidden) {
        return Vec::new();
    }
    let lines = if m.comp_as::<Cell>(id).is_some() {
        cell_parts(m, id, width, &ctx.with_labels(0)).all()
    } else {
        let mut lines = bare_lines(m, id, width, ctx, target, cursor);
        on_layer(m, id, &mut lines, width);
        lines
    };
    if ctx.told == Some(id) && !lines.is_empty() {
        push_control(lines.len(), id, width);
    }
    lines
}

fn bare_lines(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
    cursor: &mut Option<(u16, u16)>,
) -> Vec<Line<'static>> {
    let Some(node) = m.node(id) else {
        return Vec::new();
    };

    let ctx = ctx.focused(target == Some(id));
    let mut out: Vec<Line<'static>> = node
        .comp
        .lines(width, &ctx)
        .into_iter()
        .map(|l| clip(l, width as usize))
        .collect();
    if target == Some(id) {
        *cursor = node.comp.cursor(width);
    }
    if node.comp.focusable() && !node.sealed {
        // of a container, its header
        push_control(out.len(), id, width);
    }
    if !node.comp.container() {
        return out;
    }

    let gap = m.comp_as::<Stack>(id).map_or(0, |s| s.gap);
    let header = out.len() as u16;
    let shown: Vec<NodeId> = node
        .children
        .iter()
        .enumerate()
        .filter(|(i, c)| node.comp.shows_child(*i) && !m.node(**c).is_some_and(|n| n.hidden))
        .map(|(_, c)| *c)
        .collect();
    if let Some((per_row, col_gap)) = node.comp.side_by_side() {
        let min = m.comp_as::<Columns>(id).map_or(16, |c| c.min_width);
        let child_ctx = ctx.focused(false).with_labels(0);
        let mark = controls_mark();
        let children = match m.comp_as::<Columns>(id).is_some_and(|c| c.pack) {
            true => packed(m, &shown, col_gap, width, &child_ctx, target),
            false => {
                let rule = m.comp_as::<Columns>(id).is_some_and(|c| c.rule);
                let between = match rule {
                    true => format!("{:^col_gap$}", "│"),
                    false => " ".repeat(col_gap),
                };
                side_by_side(m, &shown, per_row, &between, min, width, &child_ctx, target)
            }
        };
        shift_since(mark, out.len(), 0);
        out.extend(children);
        return out;
    }
    let mut children = Vec::new();
    let window_mark = controls_mark();
    let inset = node.comp.inset();
    let inner = width.saturating_sub(inset).max(1);
    let labels = match node.comp.aligns_labels() {
        true => shown
            .iter()
            .filter_map(|c| m.comp(*c))
            .map(|c| c.label_width())
            .max()
            .unwrap_or(0)
            .min(inner as usize / 2),
        false => 0,
    };
    for (i, child) in shown.iter().enumerate() {
        if i > 0 {
            children.extend((0..gap).map(|_| Line::default()));
        }
        let base = header + children.len() as u16;
        let mut child_cursor = None;
        let child_ctx = ctx.focused(false).with_labels(labels);
        let mark = controls_mark();
        children.extend(node_lines(m, *child, inner, &child_ctx, target, &mut child_cursor));
        shift_since(mark, base as usize, inset);
        if let Some((r, c)) = child_cursor {
            *cursor = Some((base + r, c + inset));
        }
    }
    // the caret moves with the window, and is hidden when its line was cut off
    let (start, end) = node.comp.window(children.len());
    if (start, end) != (0, children.len()) {
        // a scrolled window: its controls are reached by keys
        drop_since(window_mark);
    }
    if let Some((r, c)) = *cursor {
        if let Some(r) = usize::from(r).checked_sub(usize::from(header)) {
            *cursor = (start..end)
                .contains(&r)
                .then(|| (header + (r - start) as u16, c));
        }
    }
    out.extend(node.comp.frame_children(children, width));
    out
}

/// Children in rows of `per_row` (0: one row), each at its share of `width` and padded to it,
/// `between` two of them; the rows of one band are zipped together. Columns narrower than `min` stack instead.
#[allow(clippy::too_many_arguments)]
fn side_by_side(
    m: &Model,
    children: &[NodeId],
    per_row: usize,
    between: &str,
    min: usize,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
) -> Vec<Line<'static>> {
    let per_row = if per_row == 0 {
        children.len().max(1)
    } else {
        per_row
    };
    let w = width as usize;
    let gap = display_width(between);
    let col_w = w.saturating_sub(gap * per_row.saturating_sub(1)) / per_row;
    let mut out = Vec::new();
    if col_w < min || per_row == 1 {
        for child in children {
            let mut sink = None;
            let mark = controls_mark();
            let lines = node_lines(m, *child, width, ctx, target, &mut sink);
            shift_since(mark, out.len(), 0);
            out.extend(lines);
        }
        return out;
    }
    for (band, row) in children.chunks(per_row).enumerate() {
        if band > 0 {
            out.push(Line::default());
        }
        let cols: Vec<Vec<Line<'static>>> = row
            .iter()
            .enumerate()
            .map(|(c, child)| {
                let mut sink = None;
                let mark = controls_mark();
                let lines = node_lines(m, *child, col_w as u16, ctx, target, &mut sink);
                shift_since(mark, out.len(), ((col_w + gap) * c) as u16);
                lines.into_iter().map(source::unwrapped).collect()
            })
            .collect();
        let height = cols.iter().map(Vec::len).max().unwrap_or(0);
        for r in 0..height {
            let mut spans: Vec<Span<'static>> = Vec::new();
            for (c, col) in cols.iter().enumerate() {
                if c > 0 {
                    spans.push(Span::styled(between.to_owned(), source::decor(theme::border())));
                }
                let line = col
                    .get(r)
                    .cloned()
                    .map(|l| clip(l, col_w))
                    .unwrap_or_default();
                let used: usize = line.spans.iter().map(|s| display_width(&s.content)).sum();
                spans.extend(line.spans);
                if c + 1 < cols.len() {
                    spans.push(Span::raw(" ".repeat(col_w.saturating_sub(used))));
                }
            }
            out.push(Line::from(spans));
        }
    }
    out
}

/// Children at their own width, left to right, wrapping to a new band when the next one does
/// not fit; each band is as tall as its tallest child.
fn packed(
    m: &Model,
    children: &[NodeId],
    gap: usize,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
) -> Vec<Line<'static>> {
    let w = width as usize;
    let line_w = |l: &Line<'static>| {
        l.spans
            .iter()
            .map(|s| display_width(&s.content))
            .sum::<usize>()
    };
    let mut bands: Vec<Vec<(usize, Vec<Line<'static>>)>> = vec![Vec::new()];
    // the columns taken in this band, the rows of the bands above it and its own
    let (mut used, mut above, mut tall) = (0, 0, 0);
    for child in children {
        let mut sink = None;
        let mark = controls_mark();
        let lines: Vec<_> = node_lines(m, *child, width, ctx, target, &mut sink)
            .into_iter()
            .map(source::unwrapped)
            .collect();
        let own = lines.iter().map(line_w).max().unwrap_or(0).min(w);
        let need = if used == 0 { own } else { used + gap + own };
        if need > w && used > 0 {
            bands.push(Vec::new());
            above += tall;
            (used, tall) = (own, 0);
        } else {
            used = need;
        }
        shift_since(mark, above, (used - own) as u16);
        narrow_since(mark, own as u16);
        tall = tall.max(lines.len());
        bands.last_mut().expect("a band").push((own, lines));
    }
    let mut out = Vec::new();
    for band in bands.into_iter().filter(|b| !b.is_empty()) {
        let height = band.iter().map(|(_, l)| l.len()).max().unwrap_or(0);
        for r in 0..height {
            let mut spans: Vec<Span<'static>> = Vec::new();
            for (c, (own, lines)) in band.iter().enumerate() {
                if c > 0 {
                    spans.push(Span::raw(" ".repeat(gap)));
                }
                let line = lines.get(r).cloned().unwrap_or_default();
                let pad = own.saturating_sub(line_w(&line));
                spans.extend(line.spans);
                if c + 1 < band.len() {
                    spans.push(Span::raw(" ".repeat(pad)));
                }
            }
            out.push(Line::from(spans));
        }
    }
    out
}

/// A cell on its background, split into prefix, streaming body and trailer.
pub(crate) fn cell_parts(m: &Model, id: NodeId, width: u16, ctx: &Ctx) -> CellParts {
    let mut parts = bare_cell(m, id, width, ctx);
    on_layer(m, id, &mut parts.prefix, width);
    if let Some((stable, pending, _)) = &mut parts.body {
        for l in stable {
            on_layer(m, id, std::slice::from_mut(&mut l.line), width);
        }
        on_layer(m, id, pending, width);
    }
    on_layer(m, id, &mut parts.trailer, width);
    parts
}

fn bare_cell(m: &Model, id: NodeId, width: u16, ctx: &Ctx) -> CellParts {
    let (Some(cell), Some(node)) = (m.comp_as::<Cell>(id), m.node(id)) else {
        return CellParts::default();
    };
    if node.hidden {
        return CellParts::default();
    }
    if cell.batch > 0 {
        return batch_parts(m, id, cell, width, ctx);
    }
    if cell.folded(ctx, m.is_open(id)) {
        let hint = ctx.hint == Some(id);
        let mut prefix = cell.header(width, ctx, Some(true), hint);
        prefix.extend(cell.summary_lines(width, node.sealed, hint));
        return CellParts { prefix, ..CellParts::default() };
    }

    let indent = cell.indent();
    let inner = width.saturating_sub(indent as u16).max(1);

    // the last child streams into scrollback only when the cell opts in and it is markdown
    let body_id = node
        .children
        .last()
        .copied()
        .filter(|c| cell.stream_flush && m.comp_as::<Markdown>(*c).is_some())
        .filter(|c| m.node(*c).is_some_and(|n| !n.hidden));

    let mut prefix = cell.header(width, ctx, cell.foldable().then_some(false), false);
    let mut heads = Vec::new();
    let mut scrolls = Vec::new();
    for child in m.shown(id).filter(|c| Some(*c) != body_id) {
        let base = prefix.len();
        let mark = controls_mark();
        let (lines, h, sc) = child_lines(m, child, inner, ctx);
        shift_since(mark, base, indent as u16);
        heads.extend(h.into_iter().map(|(i, n)| (base + i, n)));
        scrolls.extend(sc.into_iter().map(|(i, len, n)| (base + i, len, n)));
        prefix.extend(indented(lines, indent, cell.body_style()));
    }

    let body = body_id.and_then(|b| m.comp_as::<Markdown>(b)).map(|md| {
        let stable = md
            .stable(inner)
            .into_iter()
            .map(|l| MdLine { src: l.src, line: indent_line(l.line, indent) })
            .collect();
        let pending = indented(md.pending(inner), indent, Default::default());
        (stable, pending, md.stable_end())
    });

    let mut parts = CellParts {
        prefix,
        body,
        trailer: if node.sealed {
            cell.trailer_lines(width)
        } else {
            Vec::new()
        },
        heads,
        scrolls,
    };

    // without a title row, the icon replaces the indent of the cell's first line
    if cell.title.is_none() && indent >= 2 {
        if let Some(icon) = cell.icon_span(ctx) {
            let first = match &mut parts.body {
                _ if !parts.prefix.is_empty() => parts.prefix.first_mut(),
                Some((stable, pending, _)) => match stable.first_mut() {
                    Some(l) => Some(&mut l.line),
                    None => pending.first_mut(),
                },
                None => None,
            };
            if let Some(line) = first {
                if let Some(lead) = line.spans.first_mut() {
                    *lead = source::blank(indent.saturating_sub(2));
                }
                let mark = source::decor(Default::default());
                line.spans.insert(1, icon.patch_style(mark));
                line.spans.insert(2, source::blank(1));
            }
        }
    }

    // the user's own messages sit on a full-width band so they stand out in the history
    if cell.role == Role::User {
        let band = theme::inked(theme::user_band());
        if band.bg.is_some() {
            for line in &mut parts.prefix {
                *line = banded(std::mem::take(line), width as usize, band);
            }
        }
    }
    parts
}

/// Lets go of what the nodes of sealed node `id` keep for their next drawing.
pub(crate) fn forget(m: &Model, id: NodeId) {
    for inner in m.subtree(id) {
        if let Some(comp) = m.comp(inner) {
            comp.forget();
        }
    }
}

/// Whether navigation stops on the cell: it folds, it has actions, or a control in it can be
/// used.
pub(crate) fn navigable(m: &Model, id: NodeId) -> bool {
    foldable(m, id)
        || m.comp_as::<Cell>(id).is_some_and(|c| !c.actions.is_empty())
        || first_control(m, id).is_some()
}

/// The first control of a cell that does not fold: enter in navigation gives it the keys.
pub(crate) fn first_control(m: &Model, id: NodeId) -> Option<NodeId> {
    let open = !foldable(m, id) && m.node(id).is_some_and(|n| !n.sealed);
    let mut inside = m.subtree(id).into_iter().filter(|_| open);
    inside.find(|i| super::keys::takes_keys(m, *i))
}

/// Whether a node folds: a collapsed titled cell, or a batch at its threshold.
pub(crate) fn foldable(m: &Model, id: NodeId) -> bool {
    match m.comp_as::<Cell>(id) {
        Some(c) if c.batch > 0 => m.shown(id).count() >= c.batch,
        Some(c) => c.foldable(),
        None => false,
    }
}

/// Whether a node is drawn folded.
fn is_folded(m: &Model, id: NodeId, ctx: &Ctx) -> bool {
    match m.comp_as::<Cell>(id) {
        Some(c) if c.batch > 0 => foldable(m, id) && !(ctx.expand_all ^ m.is_open(id)),
        Some(c) => c.folded(ctx, m.is_open(id)),
        None => false,
    }
}

/// The first or the last (`newest`) folded cell drawn in a node, itself included.
pub(crate) fn fold_in(m: &Model, id: NodeId, ctx: &Ctx, newest: bool) -> Option<NodeId> {
    if m.node(id).is_none_or(|n| n.hidden) {
        return None;
    }
    if is_folded(m, id, ctx) {
        return Some(id);
    }
    let mut kids = m.shown(id);
    if newest {
        return kids.rev().find_map(|k| fold_in(m, k, ctx, newest));
    }
    kids.find_map(|k| fold_in(m, k, ctx, newest))
}

/// Which folded cell says how to open it where printed lines stay (inline): the first one after
/// each message of the person. Takes the transcript's nodes in order.
pub(crate) struct FirstFold {
    said: bool,
}

impl FirstFold {
    /// Behind what of the shown document is written.
    pub fn behind(written: Written) -> Self {
        FirstFold { said: written.hinted }
    }

    /// The same behind `nodes` written ones.
    pub fn written(&self, nodes: usize) -> Written {
        Written { nodes, hinted: self.said }
    }

    pub fn ctx(&mut self, m: &Model, id: NodeId, ctx: &Ctx) -> Ctx {
        if m.comp_as::<Cell>(id).is_some_and(|c| c.role == Role::User) {
            self.said = false;
        }
        if self.said {
            return ctx.hinting(None);
        }
        let hint = fold_in(m, id, ctx, false);
        self.said = hint.is_some();
        ctx.hinting(hint)
    }
}

/// A child's lines with the foldable headers and scroll boxes inside it (line offsets).
type ChildLines = (Vec<Line<'static>>, Vec<(usize, NodeId)>, Vec<(usize, usize, NodeId)>);

fn child_lines(m: &Model, child: NodeId, width: u16, ctx: &Ctx) -> ChildLines {
    if m.comp_as::<Cell>(child).is_some() {
        let mut parts = cell_parts(m, child, width, ctx);
        let mut heads = std::mem::take(&mut parts.heads);
        let scrolls = std::mem::take(&mut parts.scrolls);
        if navigable(m, child) {
            heads.insert(0, (0, child));
        }
        return (parts.all(), heads, scrolls);
    }
    // a control inside a cell (a form in a reply) draws as focused when it has the keys
    let mut sink = None;
    let lines = node_lines(m, child, width, ctx, ctx.focus, &mut sink);
    let scrolls = match m.comp(child).map(|c| c.kind()) {
        Some("scroll") => vec![(0, lines.len(), child)],
        _ => Vec::new(),
    };
    (lines, Vec::new(), scrolls)
}

/// A group of cells: transparent below its threshold, else one header naming the count with the
/// cell's title as the noun ("✓ 5 tool calls  read ×3, grep ×2  1 ✗ ▸", "5 items" untitled)
/// that opens to the members, each folding on its own.
fn batch_parts(m: &Model, id: NodeId, cell: &Cell, width: u16, ctx: &Ctx) -> CellParts {
    let kids: Vec<NodeId> = m.shown(id).collect();
    let mut parts = CellParts::default();
    // folded by default, like the web's batch; expand-all and the user's toggle flip it
    let open = kids.len() >= cell.batch && (ctx.expand_all ^ m.is_open(id));
    if kids.len() >= cell.batch {
        let noun = cell.title.as_deref().unwrap_or("items");
        let head = BatchHead { noun, about: cell.summary.as_deref(), folded: !open };
        parts.prefix = batch_header(m, &kids, head, width, ctx, ctx.hint == Some(id));
        if !open {
            return parts;
        }
    }

    // transparent: calls separated like transcript entries; open: indented under the header
    let indent = if kids.len() >= cell.batch { 2 } else { 0 };
    let inner = width.saturating_sub(indent as u16).max(1);
    for (i, kid) in kids.iter().enumerate() {
        if i > 0 && indent == 0 {
            parts.prefix.push(Line::default());
        }
        let base = parts.prefix.len();
        let mark = controls_mark();
        let (lines, h, sc) = child_lines(m, *kid, inner, ctx);
        shift_since(mark, base, indent as u16);
        parts
            .heads
            .extend(h.into_iter().map(|(i, n)| (base + i, n)));
        parts
            .scrolls
            .extend(sc.into_iter().map(|(i, len, n)| (base + i, len, n)));
        parts
            .prefix
            .extend(indented(lines, indent, Default::default()));
    }
    parts
}

/// What a batch's header says besides its members' statuses.
struct BatchHead<'a> {
    noun: &'a str,
    /// Stands for the member names.
    about: Option<&'a str>,
    folded: bool,
}

fn batch_header(
    m: &Model,
    kids: &[NodeId],
    head: BatchHead,
    width: u16,
    ctx: &Ctx,
    hint: bool,
) -> Vec<Line<'static>> {
    let (mut running, mut errors, mut interrupted) = (0, 0, 0);
    let mut names: Vec<(String, usize)> = Vec::new();
    for kid in kids {
        let Some(c) = m.comp_as::<Cell>(*kid) else {
            continue;
        };
        match c.status.as_str() {
            "running" => running += 1,
            s if s.starts_with("waiting") => running += 1,
            "error" | "failed" => errors += 1,
            "interrupted" | "away" => interrupted += 1,
            _ => {}
        }
        let name = c.title.clone().unwrap_or_else(|| "tool".to_owned());
        match names.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => *count += 1,
            None => names.push((name, 1)),
        }
    }
    // most used first, ties in order of appearance
    names.sort_by_key(|n| std::cmp::Reverse(n.1));
    let mut summary: Vec<String> = names
        .iter()
        .take(4)
        .map(|(n, c)| {
            if *c > 1 {
                format!("{n} ×{c}")
            } else {
                n.clone()
            }
        })
        .collect();
    if names.len() > 4 {
        summary.push(fill("+{n} more", &[("n", &(names.len() - 4))]));
    }
    let about = head.about.map_or_else(|| summary.join(", "), str::to_owned);

    let icon = if running > 0 {
        Span::styled(theme::spinner(ctx.ms()), theme::tone("running"))
    } else if errors > 0 {
        Span::styled("✗", theme::danger())
    } else if interrupted > 0 {
        Span::styled("○", theme::warn())
    } else {
        Span::styled("✓", theme::ok())
    };
    let mut spans = vec![
        icon.patch_style(source::decor(Default::default())),
        source::blank(1),
        Span::styled(
            format!("{} {}", kids.len(), head.noun),
            theme::accent().add_modifier(ratatui::style::Modifier::BOLD),
        ),
        Span::styled(format!("  {about}"), theme::muted()),
    ];
    for (n, mark, style) in [
        (running, "⚙", theme::warn()),
        (errors, "✗", theme::danger()),
        (interrupted, "○", theme::warn()),
    ] {
        if n > 0 {
            spans.push(Span::styled(format!("  {n} {mark}"), style));
        }
    }
    let marker = crate::widgets::fold_marker(head.folded);
    spans.push(Span::styled(marker, source::decor(theme::muted())));
    if hint {
        spans.push(Span::styled(
            format!("  {}", word("ctrl+o expands")),
            source::decor(theme::faint()),
        ));
    }
    crate::text::wrap_spans(&spans, width as usize)
}

/// `line` padded to `width` with `band` under every span that has no background (set per span so the background
/// survives being written to scrollback).
fn banded(line: Line<'static>, width: usize, band: ratatui::style::Style) -> Line<'static> {
    let used: usize = line.spans.iter().map(|s| display_width(&s.content)).sum();
    let mut spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|s| {
            let style = band.patch(s.style);
            Span::styled(s.content, style)
        })
        .collect();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), source::decor(band)));
    }
    Line::from(spans).style(line.style)
}

/// The blank line between transcript cells: every one that is drawn but the first gets one
/// above it.
pub(crate) fn separator(m: &Model, id: NodeId) -> Vec<Line<'static>> {
    let doc = m.doc_of(id).unwrap_or(m.doc());
    let hidden = m.node(id).is_some_and(|n| n.hidden);
    match m.shown(doc).next() {
        Some(first) if first != id && !hidden => vec![Line::default()],
        _ => Vec::new(),
    }
}

fn indent_line(line: Line<'static>, indent: usize) -> Line<'static> {
    let mut spans = vec![source::blank(indent)];
    spans.extend(line.spans);
    Line::from(spans).style(line.style)
}

fn indented(
    lines: Vec<Line<'static>>,
    indent: usize,
    style: ratatui::style::Style,
) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .map(|l| indent_line(l, indent).patch_style(style))
        .collect()
}
