//! The marks that stand for the cells of a picture.
//!
//! One is the character kitty places pictures with (U+10EEEE) and four combining characters:
//! row, column, and the number of the picture in two. Kitty reads the first two itself; the
//! picture it takes from the colour of the text, which the writer sets.

/// A character for private use, one column wide.
const PLACE: char = '\u{10eeee}';

/// The combining characters kitty counts with, as runs.
const DIGITS: [(u32, u32); 86] = [
    (0x305, 0x305),
    (0x30d, 0x30e),
    (0x310, 0x310),
    (0x312, 0x312),
    (0x33d, 0x33f),
    (0x346, 0x346),
    (0x34a, 0x34c),
    (0x350, 0x352),
    (0x357, 0x357),
    (0x35b, 0x35b),
    (0x363, 0x36f),
    (0x483, 0x487),
    (0x592, 0x595),
    (0x597, 0x599),
    (0x59c, 0x5a1),
    (0x5a8, 0x5a9),
    (0x5ab, 0x5ac),
    (0x5af, 0x5af),
    (0x5c4, 0x5c4),
    (0x610, 0x617),
    (0x657, 0x65b),
    (0x65d, 0x65e),
    (0x6d6, 0x6dc),
    (0x6df, 0x6e2),
    (0x6e4, 0x6e4),
    (0x6e7, 0x6e8),
    (0x6eb, 0x6ec),
    (0x730, 0x730),
    (0x732, 0x733),
    (0x735, 0x736),
    (0x73a, 0x73a),
    (0x73d, 0x73d),
    (0x73f, 0x741),
    (0x743, 0x743),
    (0x745, 0x745),
    (0x747, 0x747),
    (0x749, 0x74a),
    (0x7eb, 0x7f1),
    (0x7f3, 0x7f3),
    (0x816, 0x819),
    (0x81b, 0x823),
    (0x825, 0x827),
    (0x829, 0x82d),
    (0x951, 0x951),
    (0x953, 0x954),
    (0xf82, 0xf83),
    (0xf86, 0xf87),
    (0x135d, 0x135f),
    (0x17dd, 0x17dd),
    (0x193a, 0x193a),
    (0x1a17, 0x1a17),
    (0x1a75, 0x1a7c),
    (0x1b6b, 0x1b6b),
    (0x1b6d, 0x1b73),
    (0x1cd0, 0x1cd2),
    (0x1cda, 0x1cdb),
    (0x1ce0, 0x1ce0),
    (0x1dc0, 0x1dc1),
    (0x1dc3, 0x1dc9),
    (0x1dcb, 0x1dcc),
    (0x1dd1, 0x1de6),
    (0x1dfe, 0x1dfe),
    (0x20d0, 0x20d1),
    (0x20d4, 0x20d7),
    (0x20db, 0x20dc),
    (0x20e1, 0x20e1),
    (0x20e7, 0x20e7),
    (0x20e9, 0x20e9),
    (0x20f0, 0x20f0),
    (0x2cef, 0x2cf1),
    (0x2de0, 0x2dff),
    (0xa66f, 0xa66f),
    (0xa67c, 0xa67d),
    (0xa6f0, 0xa6f1),
    (0xa8e0, 0xa8f1),
    (0xaab0, 0xaab0),
    (0xaab2, 0xaab3),
    (0xaab7, 0xaab8),
    (0xaabe, 0xaabf),
    (0xaac1, 0xaac1),
    (0xfe20, 0xfe26),
    (0x10a0f, 0x10a0f),
    (0x10a38, 0x10a38),
    (0x1d185, 0x1d189),
    (0x1d1aa, 0x1d1ad),
    (0x1d242, 0x1d244),
];

/// The part of a picture that belongs in a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub picture: u16,
    pub row: u16,
    pub col: u16,
}

fn digit(n: u16) -> char {
    let mut left = u32::from(n);
    for (from, to) in DIGITS {
        if left <= to - from {
            return char::from_u32(from + left).unwrap_or(PLACE);
        }
        left -= to - from + 1;
    }
    PLACE
}

fn value(c: char) -> Option<u16> {
    let (c, mut before) = (c as u32, 0);
    for (from, to) in DIGITS {
        if (from..=to).contains(&c) {
            return u16::try_from(before + c - from).ok();
        }
        before += to - from + 1;
    }
    None
}

/// The marks of the first `cols` cells of a row.
pub fn marks(picture: u16, row: u16, cols: u16) -> String {
    let [high, low] = picture.to_be_bytes().map(u16::from);
    (0..cols)
        .flat_map(|col| [PLACE, digit(row), digit(col), digit(high), digit(low)])
        .collect()
}

/// The mark at the start of `text`, or None.
pub fn at(text: &str) -> Option<Mark> {
    let mut chars = text.chars();
    if chars.next() != Some(PLACE) {
        return None;
    }
    let mut next = || chars.next().and_then(value);
    let (row, col, high, low) = (next()?, next()?, next()?, next()?);
    Some(Mark { picture: high << 8 | low, row, col })
}

/// What kitty is written for a mark.
pub fn kitty_mark(mark: Mark) -> String {
    [PLACE, digit(mark.row), digit(mark.col)].iter().collect()
}
