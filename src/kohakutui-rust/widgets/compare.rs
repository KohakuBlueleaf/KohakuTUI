//! Where the entries of a list stand that are weighed against each other (`picker` with
//! `compare`): as many of them in sight at once as the room allows. Short of columns an entry
//! goes on below its row; short of rows the entries stand side by side.

use ratatui::style::Style;

use crate::text::{display_width, plain, wrap_text};

/// Columns between two entries side by side.
const GAP: usize = 3;
/// Columns a detail below its label is indented by, and the most lines it takes.
const INDENT: usize = 4;
const MOST_LINES: usize = 8;

/// An entry: the columns of its marks, its label and its detail.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub lead: usize,
    pub label: String,
    pub detail: String,
}

/// What stands in one place of the list: an entry, or a line that goes on with its detail.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Part {
    Entry { label: String, detail: String },
    Line(String),
}

/// `part` of entry `at`, in `row` from column `from` up to `to`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Spot {
    pub at: usize,
    pub row: usize,
    pub from: usize,
    pub to: usize,
    pub part: Part,
}

#[derive(Debug, Default)]
pub(super) struct Laid {
    pub spots: Vec<Spot>,
    pub rows: usize,
    /// The first entry in sight and the one after the last.
    pub shown: (usize, usize),
    pub side_by_side: bool,
}

/// `text` in at most `width` columns, with its beginning and its end.
pub(super) fn cut_middle(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_owned();
    }
    let room = width.saturating_sub(1);
    let (mut head, mut used) = (String::new(), 0);
    for ch in text.chars() {
        let own = display_width(&ch.to_string());
        if used + own > room.div_ceil(2) {
            break;
        }
        head.push(ch);
        used += own;
    }
    let mut tail = Vec::new();
    for ch in text.chars().rev() {
        let own = display_width(&ch.to_string());
        if used + own > room {
            break;
        }
        tail.push(ch);
        used += own;
    }
    let tail: String = tail.into_iter().rev().collect();
    let mark = if width == 0 { "" } else { "…" };
    format!("{}{mark}{}", head.trim_end(), tail.trim_start())
}

fn wrapped(text: &str, width: usize) -> Vec<String> {
    let lines = wrap_text(text, Style::default(), width.max(1));
    let mut lines: Vec<String> = lines
        .iter()
        .map(|l| plain(l).trim_end().to_owned())
        .collect();
    if lines.len() > MOST_LINES {
        lines.truncate(MOST_LINES);
        lines[MOST_LINES - 1].push_str(" …");
    }
    lines
}

/// The columns of an entry in one row.
fn columns(e: &Entry) -> usize {
    let detail = display_width(&e.detail);
    e.lead + display_width(&e.label) + if detail > 0 { detail + 2 } else { 0 }
}

/// One below the other, each of them whole: a detail goes on under its beginning, or below a
/// label that leaves it little room.
pub(super) fn stacked(entries: &[Entry], width: usize) -> Laid {
    let mut out = Laid { shown: (0, entries.len()), ..Laid::default() };
    for (at, e) in entries.iter().enumerate() {
        let label = cut_middle(&e.label, width.saturating_sub(e.lead));
        let beside = e.lead + display_width(&label) + 2;
        let fits = columns(e) <= width && !e.detail.contains('\n');
        let (mut lines, from) = match (e.detail.is_empty(), fits) {
            (true, _) => (Vec::new(), 0),
            (_, true) => (vec![e.detail.clone()], beside),
            _ if beside * 3 <= width => (wrapped(&e.detail, width - beside), beside),
            _ => (wrapped(&e.detail, width.saturating_sub(INDENT)), INDENT),
        };
        let detail = match from == beside && !lines.is_empty() {
            true => lines.remove(0),
            false => String::new(),
        };
        let part = Part::Entry { label, detail };
        out.spots
            .push(Spot { at, row: out.rows, from: 0, to: width, part });
        out.rows += 1;
        for line in lines {
            let part = Part::Line(line);
            out.spots
                .push(Spot { at, row: out.rows, from, to: width, part });
            out.rows += 1;
        }
    }
    out
}

/// Side by side, as many in a row as it takes.
fn flowed(entries: &[Entry], width: usize) -> Laid {
    let mut out =
        Laid { shown: (0, entries.len()), side_by_side: true, rows: 1, ..Laid::default() };
    let mut from = 0;
    for (at, e) in entries.iter().enumerate() {
        let own = columns(e).min(width);
        if from > 0 && from + own > width {
            (from, out.rows) = (0, out.rows + 1);
        }
        let label = cut_middle(&e.label, width.saturating_sub(e.lead));
        let used = e.lead + display_width(&label) + 2;
        let detail = match e.detail.is_empty() || used + 1 > width {
            true => String::new(),
            false => cut_middle(&e.detail.replace('\n', " "), width - used),
        };
        let part = Part::Entry { label, detail };
        let row = out.rows - 1;
        out.spots.push(Spot { at, row, from, to: from + own, part });
        from += own + GAP;
    }
    out
}

/// In `room` rows, too few for one entry in each: side by side with their details; else by
/// their labels, with the detail of the `selected` one below; else the rows around that one.
pub(super) fn side_by_side(entries: &[Entry], selected: usize, width: usize, room: usize) -> Laid {
    let whole = flowed(entries, width);
    if whole.rows <= room {
        return whole;
    }

    let named = entries
        .iter()
        .enumerate()
        .all(|(i, e)| !entries[..i].iter().any(|o| o.label == e.label));
    if named {
        let labels: Vec<Entry> = entries
            .iter()
            .map(|e| Entry { detail: String::new(), ..e.clone() })
            .collect();
        let mut laid = flowed(&labels, width);
        let detail = |e: &Entry| match e.detail.is_empty() {
            true => Vec::new(),
            false => wrapped(&e.detail, width.saturating_sub(INDENT)),
        };
        // the room of the longest, so that moving on does not change the height
        let most = entries.iter().map(|e| detail(e).len()).max().unwrap_or(0);
        if laid.rows + most <= room {
            for (n, line) in detail(&entries[selected]).into_iter().enumerate() {
                let (row, part) = (laid.rows + n, Part::Line(line));
                laid.spots
                    .push(Spot { at: selected, row, from: INDENT, to: width, part });
            }
            laid.rows += most;
            return laid;
        }
    }

    let mut laid = whole;
    let room = room.max(1);
    let at = laid.spots[selected].row;
    let first = at.saturating_sub(room - 1).min(laid.rows - room);
    laid.spots
        .retain(|s| (first..first + room).contains(&s.row));
    laid.spots.iter_mut().for_each(|s| s.row -= first);
    laid.rows = room;
    laid.shown = match (laid.spots.first(), laid.spots.last()) {
        (Some(a), Some(b)) => (a.at, b.at + 1),
        _ => (0, 0),
    };
    laid
}
