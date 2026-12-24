//! Greedy word wrap over styled spans by display width: words break at spaces, wide (CJK)
//! characters break anywhere, and a word longer than the width is split by grapheme. No row
//! starts with closing punctuation (，。」) or ends with an opening bracket (「（): those stay with
//! the character they belong to.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::source;

/// Display width of a string in terminal columns.
pub fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// The unstyled text of a line.
pub fn plain(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

/// No row starts with these.
const CLOSING: &str = "、。，．・：；！？％）〕］｝〉》」』】〗〙’”…‥ー～々ゝゞヽヾ\
                       ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ";
/// Nor with these after a wide character, unless text goes on right behind them (`文.txt`).
const CLOSING_ASCII: &str = ",.!?:;)]}%";
/// No row ends with these (the ASCII ones: before a wide character).
const OPENING: &str = "（〔［｛〈《「『【〖〘‘“";
const OPENING_ASCII: &str = "([{";

/// A word, a single wide grapheme, or a run of spaces; pieces keep their styles. Punctuation
/// that may not be parted from its character is in the same atom.
struct Atom {
    pieces: Vec<(String, Style)>,
    width: usize,
    space: bool,
    /// It ends with a wide (CJK) grapheme: a line may break after it.
    wide: bool,
    /// It ends with an opening bracket.
    opening: Option<Opening>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    Wide,
    Ascii,
}

impl Opening {
    fn of(g: &str) -> Option<Opening> {
        if OPENING.contains(g) {
            Some(Opening::Wide)
        } else if OPENING_ASCII.contains(g) {
            Some(Opening::Ascii)
        } else {
            None
        }
    }
}

/// Whether `g` stays with the wide text before it, given the grapheme after it.
fn closes(g: &str, after_wide: bool, next: Option<&str>) -> bool {
    let goes_on = || next.is_some_and(|n| n.starts_with(|c: char| c.is_ascii_alphanumeric()));
    CLOSING.contains(g) || (after_wide && CLOSING_ASCII.contains(g) && !goes_on())
}

fn atoms(spans: &[Span<'_>]) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    let mut graphemes = spans
        .iter()
        .flat_map(|s| s.content.graphemes(true).map(|g| (g, s.style)))
        .peekable();
    while let Some((g, style)) = graphemes.next() {
        let next = graphemes.peek().map(|(g, _)| *g);
        let w = display_width(g);
        let space = g.chars().all(char::is_whitespace);
        let wide = w > 1;
        let last = out.last_mut().filter(|last| last.space == space);
        let closing = last
            .as_ref()
            .is_some_and(|last| !space && closes(g, last.wide, next));
        let joins = |last: &Atom| {
            let opened = match last.opening {
                Some(Opening::Wide) => true,
                Some(Opening::Ascii) => wide,
                None => false,
            };
            closing || opened || (!wide && !last.wide)
        };
        match last.filter(|last| joins(last)) {
            Some(last) => {
                match last.pieces.last_mut() {
                    Some((text, s)) if *s == style => text.push_str(g),
                    _ => last.pieces.push((g.to_owned(), style)),
                }
                last.width += w;
                last.wide = wide || (closing && last.wide);
                last.opening = Opening::of(g);
            }
            None => out.push(Atom {
                pieces: vec![(g.to_owned(), style)],
                width: w,
                space,
                wide,
                opening: Opening::of(g),
            }),
        }
    }
    out
}

#[derive(Default)]
struct Builder {
    lines: Vec<Line<'static>>,
    cur: Vec<Span<'static>>,
    width: usize,
}

impl Builder {
    fn push(&mut self, text: &str, style: Style, w: usize) {
        match self.cur.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push_str(text),
            _ => self.cur.push(Span::styled(text.to_owned(), style)),
        }
        self.width += w;
    }

    fn push_atom(&mut self, atom: &Atom) {
        for (text, style) in &atom.pieces {
            self.push(text, *style, display_width(text));
        }
    }

    /// Ends the row where the text goes on: `space` is dropped at the break, and so is what the
    /// row ends with.
    fn break_line(&mut self, space: &[(String, Style)]) {
        let mut dropped = space.to_vec();
        while let Some(last) = self.cur.last_mut() {
            let trimmed = last.content.trim_end().len();
            if trimmed == last.content.len() {
                break;
            }
            dropped.insert(0, (last.content[trimmed..].to_owned(), last.style));
            last.content.to_mut().truncate(trimmed);
            if last.content.is_empty() {
                self.cur.pop();
            } else {
                break;
            }
        }
        let mut spans = std::mem::take(&mut self.cur);
        spans.extend(source::wrapped(&dropped));
        self.lines.push(Line::from(spans));
        self.width = 0;
    }
}

/// Wraps one logical line of spans to `width` columns, each row but the last marked as going on
/// (`source::wrapped`). An empty input gives one empty line.
pub fn wrap_spans(spans: &[Span<'_>], width: usize) -> Vec<Line<'static>> {
    wrap_to(&source::expand_tabs(spans), width, width)
}

/// Columns a line of code is indented by before a row it goes on in, past its own indentation.
const GOES_ON: usize = 2;

/// Wraps a line of code: the rows after the first stand a little further in than the line itself.
/// The sign of a diff's line counts as indentation; deep indentation leaves half of the width.
pub fn wrap_code(spans: &[Span<'_>], width: usize) -> Vec<Line<'static>> {
    let spans = source::expand_tabs(spans);
    let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
    let code = text.strip_prefix(['+', '-']).unwrap_or(&text).trim_start();
    let own = display_width(&text[..text.len() - code.len()]);
    let indent = (own + GOES_ON).min(width / 2);

    let mut rows = wrap_to(&spans, width, width - indent);
    for row in rows.iter_mut().skip(1) {
        row.spans.insert(0, source::blank(indent));
    }
    rows
}

/// Wraps one line to `first` columns in its first row and `rest` in the others.
fn wrap_to(spans: &[Span<'_>], first: usize, rest: usize) -> Vec<Line<'static>> {
    let (first, rest) = (first.max(1), rest.max(1));
    let mut b = Builder::default();
    let mut started = false;
    for atom in atoms(spans) {
        let width = if b.lines.is_empty() { first } else { rest };
        if atom.space {
            if b.width + atom.width <= width {
                b.push_atom(&atom);
            } else if b.width > 0 {
                b.break_line(&atom.pieces);
            }
            started = true;
            continue;
        }
        if b.width + atom.width <= width {
            b.push_atom(&atom);
        } else if atom.width <= rest {
            b.break_line(&[]);
            b.push_atom(&atom);
        } else {
            let mut graphemes = atom
                .pieces
                .iter()
                .flat_map(|(text, style)| text.graphemes(true).map(|g| (g, *style)))
                .peekable();
            while let Some((g, style)) = graphemes.next() {
                let width = if b.lines.is_empty() { first } else { rest };
                let w = display_width(g);
                // with the punctuation that closes it, if any
                let held = graphemes.peek().filter(|(g, _)| CLOSING.contains(g));
                let needs = w + held.map_or(0, |(g, _)| display_width(g));
                if b.width + needs > width && b.width > 0 {
                    b.break_line(&[]);
                }
                b.push(g, style, w);
            }
        }
        started = true;
    }
    if !b.cur.is_empty() || !started || b.lines.is_empty() {
        b.lines.push(Line::from(std::mem::take(&mut b.cur)));
    } else if let Some(last) = b.lines.pop() {
        // only blanks followed: the text ends here
        b.lines.push(source::unwrapped(last));
    }
    b.lines
}

/// Cuts a line to `width` columns, keeping styles; a wide grapheme that would straddle the
/// edge is dropped. Its wrap mark, past the last column, stays.
pub fn clip(line: Line<'static>, width: usize) -> Line<'static> {
    let mut used = 0;
    let mut spans = Vec::new();

    for span in line.spans {
        if used >= width && !span.content.is_empty() {
            break;
        }
        if used + display_width(&span.content) <= width {
            used += display_width(&span.content);
            spans.push(span);
            continue;
        }

        let mut text = String::new();
        for g in span.content.graphemes(true) {
            let w = display_width(g);
            if used + w > width {
                break;
            }
            text.push_str(g);
            used += w;
        }
        spans.push(Span::styled(text, span.style));
        break;
    }

    Line::from(spans).style(line.style)
}

/// Wraps text that may contain newlines, one style for all of it.
pub fn wrap_text(text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    text.split('\n')
        .flat_map(|l| wrap_spans(&[Span::styled(l.to_owned(), style)], width))
        .collect()
}
