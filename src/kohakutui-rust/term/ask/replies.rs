//! Reading the answers of a terminal out of what comes in, and leaving everything else.

/// What was answered so far.
#[derive(Debug, Default)]
pub(super) struct Said {
    /// The cursor, (column, row) from 0, once for each time it was asked.
    pub cursor: Vec<(u16, u16)>,
    pub background: Option<(u8, u8, u8)>,
    /// It knows the keyboard protocol of kitty.
    pub keyboard: bool,
    pub name: Option<String>,
    pub cell: Option<(u16, u16)>,
    /// The device attributes, which come last.
    pub attributes: Option<Vec<u16>>,
    /// What is no answer, in whole sequences.
    pub rest: Vec<u8>,
}

/// One piece of the input, with its length.
enum Piece<'a> {
    /// `CSI`: what stands between it and its last byte, and that byte.
    Csi(&'a [u8], u8),
    Osc(&'a [u8]),
    Dcs(&'a [u8]),
    Other,
}

/// The first piece of what was heard; None while its end is missing.
fn next(heard: &[u8]) -> Option<(Piece<'_>, usize)> {
    let until_end = |piece: fn(&[u8]) -> Piece<'_>| {
        let body = &heard[2..];
        let end = (0..body.len()).find(|&i| body[i] == 7 || body[i..].starts_with(b"\x1b\\"))?;
        Some((piece(&body[..end]), 2 + end + if body[end] == 7 { 1 } else { 2 }))
    };
    match heard {
        [0x1b] => None,
        [0x1b, b'[', body @ ..] => {
            let end = body.iter().position(|b| (0x40..=0x7e).contains(b))?;
            Some((Piece::Csi(&body[..end], body[end]), 3 + end))
        }
        [0x1b, b']', ..] => until_end(|b| Piece::Osc(b)),
        [0x1b, b'P', ..] => until_end(|b| Piece::Dcs(b)),
        [0x1b, b'O', key, ..] if key.is_ascii_alphabetic() => Some((Piece::Other, 3)),
        [0x1b, b'O'] => None,
        // Alt and a key come as Esc and that key
        [0x1b, key, ..] if *key != 0x1b => Some((Piece::Other, 2)),
        _ => Some((Piece::Other, 1)),
    }
}

/// Whether the end that is missing is that of an answer, and not of a key.
pub(super) fn is_awaited(tail: &[u8]) -> bool {
    let begins = |with: &[u8]| tail.starts_with(with) || with.starts_with(tail);
    tail.len() > 2 && (begins(b"\x1b]11;") || begins(b"\x1bP>|") || tail.starts_with(b"\x1b["))
}

impl Said {
    /// Takes what is whole out of `heard`. What is left when no more of it comes (`all`) is a
    /// key, or an answer that broke off and is dropped.
    pub fn read(&mut self, heard: &mut Vec<u8>, all: bool) {
        let mut at = 0;
        while let Some((piece, len)) = next(&heard[at..]).filter(|_| at < heard.len()) {
            if !self.take(&piece) {
                self.rest.extend(&heard[at..at + len]);
            }
            at += len;
        }
        heard.drain(..at);
        if all {
            let tail = std::mem::take(heard);
            if tail.len() <= 2 {
                self.rest.extend(tail);
            }
        }
    }

    /// Keeps an answer; false for what is none.
    fn take(&mut self, piece: &Piece<'_>) -> bool {
        match piece {
            Piece::Csi(body, b'R') => match numbers(body)[..] {
                [row, col] if row > 0 && col > 0 => self.cursor.push((col - 1, row - 1)),
                _ => return false,
            },
            Piece::Csi([b'?', flags @ ..], b'u') if numbers(flags).len() == 1 => {
                self.keyboard = true;
            }
            Piece::Csi([b'?', all @ ..], b'c') => self.attributes = Some(numbers(all)),
            Piece::Csi(body, b't') => match numbers(body)[..] {
                [6, high, wide] => self.cell = (high > 0 && wide > 0).then_some((wide, high)),
                _ => return false,
            },
            Piece::Osc(body) => match body.strip_prefix(b"11;") {
                Some(value) => self.background = colour(value),
                None => return false,
            },
            Piece::Dcs(body) => match body.strip_prefix(b">|") {
                Some(name) => self.name = Some(String::from_utf8_lossy(name).into_owned()),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}

fn numbers(body: &[u8]) -> Vec<u16> {
    let text = std::str::from_utf8(body).unwrap_or_default();
    text.split(';').filter_map(|n| n.parse().ok()).collect()
}

/// `rgb:ffff/fafa/f0f0` with one to four digits a part (`rgba:` with a fourth part), or
/// `#rrggbb`.
fn colour(value: &[u8]) -> Option<(u8, u8, u8)> {
    let text = std::str::from_utf8(value).ok()?;
    if let Some(hex) = text.strip_prefix('#').filter(|h| h.len() == 6) {
        let n = u32::from_str_radix(hex, 16).ok()?;
        return Some(((n >> 16) as u8, (n >> 8) as u8, n as u8));
    }
    let parts = text
        .strip_prefix("rgb:")
        .or_else(|| text.strip_prefix("rgba:"))?;
    let mut part = parts.split('/').map(|p| {
        let most = (1u32 << (4 * p.len().clamp(1, 4))) - 1;
        let n = u32::from_str_radix(p, 16).ok()?.min(most);
        Some((n * 255 / most) as u8)
    });
    Some((part.next()??, part.next()??, part.next()??))
}
