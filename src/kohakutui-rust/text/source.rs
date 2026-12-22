//! What drawn text copies as.
//!
//! A line on screen holds more than its source: gutters, borders, icons, padding, and breaks
//! where it was wrapped. Renderers mark those here, and a full-screen selection reads the marks
//! to give back the source text. Marks are style modifiers outside the ones terminals know
//! (`strip` removes them before printing) and, for a wrapped line, an empty last span.

use std::borrow::Cow;

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use super::display_width;

/// Not part of the text: a gutter, an icon, padding.
const DECOR: Modifier = Modifier::from_bits_retain(1 << 9);
/// Decoration that makes a row of its own (a rule, a border): the row is not a line of text.
const RULE: Modifier = Modifier::from_bits_retain(1 << 10);
/// Drawn in place of another character of the source (see `stands_for`).
const STANDS: Modifier = Modifier::from_bits_retain(1 << 11);

/// Columns a tab takes on screen.
const TAB: usize = 4;

/// `style` for decoration within a row of text.
pub fn decor(style: Style) -> Style {
    style.add_modifier(DECOR)
}

/// `style` for a row that is only decoration.
pub fn rule(style: Style) -> Style {
    style.add_modifier(RULE)
}

/// `style` for a glyph that copies as the character it stands for.
pub fn stands(style: Style) -> Style {
    style.add_modifier(STANDS)
}

/// `n` blank columns that are not part of the text.
pub fn blank(n: usize) -> Span<'static> {
    Span::styled(" ".repeat(n), decor(Style::default()))
}

/// The border between two columns of a table: it copies as a tab.
pub fn column_border(style: Style) -> [Span<'static>; 3] {
    [blank(1), Span::styled("│", stands(style)), blank(1)]
}

/// The source character of a glyph marked with `stands`.
fn stands_for(glyph: &str) -> &str {
    match glyph {
        "•" => "-",
        // a table's column border, and the first column of a tab
        "│" | " " => "\t",
        other => other,
    }
}

/// The modifiers a terminal knows.
pub fn strip(modifier: Modifier) -> Modifier {
    modifier & Modifier::all()
}

/// The white space a wrapped line drops at a break; anything else there counts as a space.
const GAPS: [char; 4] = [' ', '\t', '\u{3000}', '\u{a0}'];
/// A mark holds a run of up to `RUN` of them. (An RGB underline colour is a link's mark.)
const RUN_BITS: u8 = 6;
const RUN: u8 = (1 << RUN_BITS) - 1;

/// The last spans of a line that goes on in the next row: the break is not in the source, where
/// `dropped` is (nothing between wide characters or inside a long word).
pub fn wrapped(dropped: &[(String, Style)]) -> Vec<Span<'static>> {
    // runs of one character: (its place in GAPS, how many), a span each
    let mut runs: Vec<(u8, u8)> = Vec::new();
    for (text, style) in dropped {
        if style.add_modifier.contains(DECOR) {
            continue;
        }
        for c in text.chars() {
            let c = if style.add_modifier.contains(STANDS) {
                '\t'
            } else {
                c
            };
            let kind = GAPS.iter().position(|g| *g == c).unwrap_or(0) as u8;
            match runs.last_mut() {
                Some((k, n)) if *k == kind && *n < RUN => *n += 1,
                _ => runs.push((kind, 1)),
            }
        }
    }
    if runs.is_empty() {
        runs.push((0, 0));
    }
    runs.into_iter()
        .map(|(kind, n)| {
            let mark = Color::Indexed(kind << RUN_BITS | n);
            Span::styled("", Style::default().underline_color(mark))
        })
        .collect()
}

fn wrap_mark(span: &Span<'_>) -> Option<String> {
    match span.style.underline_color {
        Some(Color::Indexed(mark)) if span.content.is_empty() => {
            let gap = GAPS[usize::from(mark >> RUN_BITS)];
            Some(std::iter::repeat_n(gap, (mark & RUN).into()).collect())
        }
        _ => None,
    }
}

/// Removes wrap marks, for a line that shares its row with others.
pub fn unwrapped(mut line: Line<'static>) -> Line<'static> {
    line.spans.retain(|s| wrap_mark(s).is_none());
    line
}

/// Spans with every tab as blank columns that copy as the tab.
pub fn expand_tabs<'s, 'a>(spans: &'s [Span<'a>]) -> Cow<'s, [Span<'a>]> {
    if !spans.iter().any(|s| s.content.contains('\t')) {
        return Cow::Borrowed(spans);
    }
    let mut out = Vec::new();
    for span in spans {
        for (i, part) in span.content.split('\t').enumerate() {
            if i > 0 {
                out.push(Span::styled(" ", stands(span.style)));
                out.push(Span::styled(" ".repeat(TAB - 1), decor(span.style)));
            }
            if !part.is_empty() {
                out.push(Span::styled(part.to_owned(), span.style));
            }
        }
    }
    Cow::Owned(out)
}

/// One grapheme of the source on a row: its text, first column and columns taken (0 for one the
/// terminal does not draw).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    pub text: String,
    pub x: usize,
    pub width: usize,
}

/// A drawn row read back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub glyphs: Vec<Glyph>,
    /// The row is a border or a rule: no line of text at all.
    pub rule: bool,
    /// The text goes on in the next row, after this white space.
    pub wrapped: Option<String>,
}

impl Row {
    pub fn read(line: &Line<'_>) -> Row {
        let mut row = Row::default();
        let mut x = 0;
        for span in &line.spans {
            if let Some(gap) = wrap_mark(span) {
                row.wrapped.get_or_insert_default().push_str(&gap);
                continue;
            }
            let marks = line.style.patch(span.style).add_modifier;
            row.rule |= marks.contains(RULE);
            let skipped = marks.intersects(DECOR | RULE);
            for g in span.content.graphemes(true) {
                let width = if g.contains(char::is_control) {
                    0
                } else {
                    display_width(g)
                };
                if !skipped {
                    let text = if marks.contains(STANDS) {
                        stands_for(g)
                    } else {
                        g
                    };
                    // text after the mark belongs to something else on the same row
                    if !text.trim().is_empty() {
                        row.wrapped = None;
                    }
                    row.glyphs.push(Glyph { text: text.to_owned(), x, width });
                }
                x += width;
            }
        }
        row.rule &= row.glyphs.iter().all(|g| g.text.trim().is_empty());
        row
    }

    /// The glyphs any part of which lies in the columns `from..to`.
    pub fn within(&self, from: usize, to: usize) -> impl Iterator<Item = &Glyph> {
        self.glyphs
            .iter()
            .filter(move |g| g.x < to && g.x + g.width.max(1) > from)
    }

    /// The text in the columns `from..to`, without the blanks that end the row.
    pub fn text(&self, from: usize, to: usize) -> String {
        let mut out: String = self.within(from, to).map(|g| g.text.as_str()).collect();
        out.truncate(out.trim_end().len());
        out
    }
}

/// The source text of `rows` from column `start` of the first to column `end` (exclusive) of
/// the last.
pub fn text(rows: &[Row], start: usize, end: usize) -> String {
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if row.rule {
            continue;
        }
        let last = i + 1 == rows.len();
        let from = if i == 0 { start } else { 0 };
        let to = if last { end } else { usize::MAX };
        out.push_str(&row.text(from, to));
        match &row.wrapped {
            _ if last => {}
            Some(gap) => out.push_str(gap),
            None => out.push('\n'),
        }
    }
    out.trim_matches('\n').to_owned()
}
