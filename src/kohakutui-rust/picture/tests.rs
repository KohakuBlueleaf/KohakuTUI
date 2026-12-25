//! Stage: picture. Marks against what kitty reads, strips against the picture they are cut from.

use unicode_segmentation::UnicodeSegmentation;

use super::scale::{decode, indexed, Rgba};
use super::*;
use crate::text::display_width;

/// A picture in which every pixel has a colour of its own, and a transparent corner.
fn sample(wide: usize, high: usize) -> Rgba {
    let pixel = |x: usize, y: usize| {
        let clear = x < wide / 4 && y < high / 4;
        let part = |v: usize, of: usize| (v * 255 / of.max(1)) as u8;
        [
            part(x, wide),
            part(y, high),
            90,
            if clear { 0 } else { 255 },
        ]
    };
    let data = (0..high)
        .flat_map(|y| (0..wide).flat_map(move |x| pixel(x, y)))
        .collect();
    Rgba { wide, high, data }
}

/// The dots a sixel sets, read as a terminal reads them: (x, y) and the colour in percent.
fn dots(sixel: &[u8]) -> HashMap<(usize, usize), [u32; 3]> {
    let text = std::str::from_utf8(sixel).unwrap();
    let body = text.strip_prefix("\x1bP0;1;0q").unwrap();
    let body = body.strip_suffix("\x1b\\").unwrap();
    let mut out = HashMap::new();
    let mut colours: HashMap<u32, [u32; 3]> = HashMap::new();
    let (mut x, mut y, mut colour, mut times) = (0, 0, 0, 1);
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        let mut numbers = Vec::new();
        if matches!(c, '"' | '#' | '!') {
            let mut text = String::new();
            while let Some(d) = chars.next_if(|d| d.is_ascii_digit() || *d == ';') {
                text.push(d);
            }
            numbers = text.split(';').map(|n| n.parse::<u32>().unwrap()).collect();
        }
        match (c, &numbers[..]) {
            ('"', _) => {}
            ('#', [n, 2, r, g, b]) => _ = colours.insert(*n, [*r, *g, *b]),
            ('#', [n]) => colour = *n,
            ('!', [n]) => times = *n as usize,
            ('$', _) => x = 0,
            ('-', _) => (x, y) = (0, y + 6),
            ('?'..='~', _) => {
                let bits = c as u8 - b'?';
                for _ in 0..std::mem::replace(&mut times, 1) {
                    for bit in (0..6).filter(|bit| bits >> bit & 1 == 1) {
                        out.insert((x, y + bit), colours[&colour]);
                    }
                    x += 1;
                }
            }
            other => panic!("{other:?}"),
        }
    }
    out
}

#[test]
fn a_mark_is_one_column_and_says_which_cell_it_is() {
    for (picture, row) in [(0, 0), (300, 7), (65_535, 254)] {
        let text = marks(picture, row, MOST_CELLS);
        assert_eq!(display_width(&text), usize::from(MOST_CELLS));
        for (col, cell) in text.graphemes(true).enumerate() {
            let mark = at(cell).unwrap();
            assert_eq!(mark, Mark { picture, row, col: col as u16 });
        }
    }
    // the first digits and one from the end of the list kitty publishes
    let mark = |row, col| kitty_mark(Mark { picture: 1, row, col });
    assert_eq!(mark(0, 1), "\u{10eeee}\u{305}\u{30d}");
    assert_eq!(mark(2, 254), "\u{10eeee}\u{30e}\u{a8e4}");
    assert_eq!(at("x"), None);
}

#[test]
fn the_strips_of_a_picture_put_together_are_the_picture() {
    let cell = (9, 19);
    let picture = Picture::new(&files::png(&sample(90, 70)).unwrap()).unwrap();
    let place = picture.place_in(12, cell);
    // 12 × 9 pixels wide, and as high as the shape of the picture asks for
    assert_eq!(place, (12, 4));
    picture.rows(place);
    let whole = sample(90, 70).scaled(12 * 9, 4 * 19);

    for row in 0..place.1 {
        for (from, cols) in [(0, 5), (5, 7)] {
            let set = dots(&picture.strip_sixel(row, from, cols, cell, cell.1).unwrap());
            for y in 0..19 {
                for x in 0..usize::from(cols) * 9 {
                    let at = (usize::from(row) * 19 + y) * whole.wide + usize::from(from) * 9 + x;
                    let p = &whole.data[at * 4..][..4];
                    let Some(got) = set.get(&(x, y)) else {
                        assert!(p[3] < 128, "a hole at {x}, {y} of row {row}");
                        continue;
                    };
                    assert!(p[3] >= 128, "a dot where there is nothing");
                    for i in 0..3 {
                        let off = i32::from(p[i]) * 100 / 255 - got[i] as i32;
                        assert!(off.abs() < 14, "{got:?} for {p:?}");
                    }
                }
            }
            assert!(set.keys().all(|(_, y)| *y < 19), "nothing below the row");
        }
    }

    let file = picture.strip_file(1, 5, 7, cell).unwrap();
    let double = sample(90, 70).scaled(12 * 18, 4 * 38);
    assert_eq!(decode(&file).unwrap(), double.part((5 * 18, 38, 7 * 18, 38)));
}

#[test]
fn a_picture_of_few_colours_keeps_them_exactly() {
    let colours = [[200, 30, 30, 255], [255, 255, 255, 255], [0, 0, 0, 255]];
    let data = (0..600).flat_map(|i| colours[i / 7 % 3]).collect();
    let from = Rgba { wide: 30, high: 20, data };
    let got = indexed(&from);
    let back = got.data.iter().map(|&c| got.palette[usize::from(c) - 1]);
    assert!(back.zip(from.data.chunks(4)).all(|(a, b)| a == b[..3]));
}

#[test]
fn what_is_no_png_is_no_picture() {
    assert!(Picture::new(b"GIF89a").is_none());
    let mut cut = files::png(&sample(40, 40)).unwrap();
    cut.truncate(60);
    // its size can be read, its pixels cannot
    if let Some(picture) = Picture::new(&cut) {
        picture.rows((4, 2));
        assert!(picture.strip_sixel(0, 0, 4, (10, 20), 20).is_none());
        assert!(picture.colours(4, 4).is_empty());
    }
}
