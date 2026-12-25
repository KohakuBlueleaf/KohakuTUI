//! Sixels: bands of six rows, each drawn once per colour, as characters that hold six dots.

use std::io::Write;

use super::scale::Indexed;

/// The part `x`, `y`, `wide`, `high` of a picture. Only the colours it uses are defined, and
/// what is transparent leaves the cell as it is.
pub(super) fn encode(from: &Indexed, (x, y, wide, high): (usize, usize, usize, usize)) -> Vec<u8> {
    let wide = from.wide.saturating_sub(x).min(wide);
    let rows: Vec<&[u8]> = (y..from.high.min(y + high))
        .map(|row| &from.data[row * from.wide + x..][..wide])
        .collect();
    let mut out = Vec::new();
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{wide};{}", rows.len());

    let mut used = [false; 256];
    rows.iter()
        .flat_map(|row| row.iter())
        .for_each(|&c| used[usize::from(c)] = true);
    for (i, c) in from.palette.iter().enumerate().filter(|(i, _)| used[i + 1]) {
        let [r, g, b] = c.map(|v| (u32::from(v) * 100 + 127) / 255);
        let _ = write!(out, "#{};2;{r};{g};{b}", i + 1);
    }

    for (n, band) in rows.chunks(6).enumerate() {
        if n > 0 {
            out.push(b'-');
        }
        let mut here = [false; 256];
        band.iter()
            .flat_map(|row| row.iter())
            .for_each(|&c| here[usize::from(c)] = true);
        let colours = (1..=255u8).filter(|&c| here[usize::from(c)]);
        for (i, colour) in colours.enumerate() {
            if i > 0 {
                out.push(b'$');
            }
            let _ = write!(out, "#{colour}");
            let dots = (0..wide).map(|x| {
                let set = |(bit, row): (usize, &&[u8])| u8::from(row[x] == colour) << bit;
                band.iter().enumerate().map(set).sum::<u8>()
            });
            runs(&mut out, dots);
        }
    }
    out.extend(b"\x1b\\");
    out
}

/// The same character more than three times in a row is written once, with how often.
fn runs(out: &mut Vec<u8>, dots: impl Iterator<Item = u8>) {
    let mut write = |dot: u8, times: usize| {
        let c = dot + b'?';
        if times > 3 {
            let _ = write!(out, "!{times}{}", char::from(c));
        } else {
            out.extend(std::iter::repeat_n(c, times));
        }
    };
    let mut last: Option<(u8, usize)> = None;
    for dot in dots {
        last = match last {
            Some((same, times)) if same == dot => Some((same, times + 1)),
            Some((other, times)) => {
                write(other, times);
                Some((dot, 1))
            }
            None => Some((dot, 1)),
        };
    }
    // blank dots at the end need not be written
    if let Some((dot, times)) = last.filter(|(dot, _)| *dot != 0) {
        write(dot, times);
    }
}
