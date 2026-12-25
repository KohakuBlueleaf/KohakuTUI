//! Decoding a PNG, scaling it, and reducing its colours to a palette.

use std::io::Cursor;

/// Pixels as red, green, blue and alpha, a byte each.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Rgba {
    pub wide: usize,
    pub high: usize,
    pub data: Vec<u8>,
}

/// Pixels as numbers of a palette, 0 for a transparent one and the others from 1.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Indexed {
    pub wide: usize,
    pub high: usize,
    pub data: Vec<u8>,
    pub palette: Vec<[u8; 3]>,
}

/// Width and height of a PNG.
pub(super) fn size_of(bytes: &[u8]) -> Option<(u32, u32)> {
    let reader = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
    Some((reader.info().width, reader.info().height))
}

pub(super) fn decode(bytes: &[u8]) -> Option<Rgba> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut raw = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut raw).ok()?;
    let pixels = raw[..info.buffer_size()].chunks_exact(info.color_type.samples());
    let data = match info.color_type {
        png::ColorType::Rgba => raw[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => pixels.flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => pixels.flat_map(|p| [p[0], p[0], p[0], 255]).collect(),
        png::ColorType::GrayscaleAlpha => pixels.flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(Rgba { wide: info.width as usize, high: info.height as usize, data })
}

impl Rgba {
    /// In another size: every pixel is the mean of those it stands for.
    pub fn scaled(&self, wide: usize, high: usize) -> Rgba {
        if (wide, high) == (self.wide, self.high) {
            return self.clone();
        }
        let from = |i: usize, n: usize, of: usize| {
            let first = i * of / n;
            first
                ..((i + 1) * of)
                    .div_ceil(n)
                    .clamp(first + 1, of.max(first + 1))
        };
        let mut data = Vec::with_capacity(wide * high * 4);
        for y in 0..high {
            for x in 0..wide {
                let (mut sum, mut alpha, mut count) = ([0u64; 3], 0u64, 0u64);
                for sy in from(y, high, self.high) {
                    for sx in from(x, wide, self.wide) {
                        let p = &self.data[(sy * self.wide + sx) * 4..][..4];
                        let a = u64::from(p[3]);
                        for i in 0..3 {
                            sum[i] += u64::from(p[i]) * a;
                        }
                        alpha += a;
                        count += 1;
                    }
                }
                data.extend(sum.map(|s| (s / alpha.max(1)) as u8));
                data.push((alpha / count.max(1)) as u8);
            }
        }
        Rgba { wide, high, data }
    }

    /// The pixels `x`, `y`, `wide`, `high`; those outside are transparent.
    pub fn part(&self, (x, y, wide, high): (usize, usize, usize, usize)) -> Rgba {
        let mut data = vec![0; wide * high * 4];
        let there = self.wide.saturating_sub(x).min(wide) * 4;
        for row in 0..self.high.saturating_sub(y).min(high) {
            let from = ((y + row) * self.wide + x) * 4;
            let to = row * wide * 4;
            data[to..to + there].copy_from_slice(&self.data[from..from + there]);
        }
        Rgba { wide, high, data }
    }
}

/// Colours a sixel palette has at most; the first of the 256 is left to the terminal.
const COLOURS: usize = 255;

/// The five high bits of each part: colours that are close share one.
fn key(p: &[u8]) -> usize {
    usize::from(p[0] >> 3) << 10 | usize::from(p[1] >> 3) << 5 | usize::from(p[2] >> 3)
}

/// With the colours that fit it best, and the error of every pixel spread over its neighbours.
pub(super) fn indexed(from: &Rgba) -> Indexed {
    let palette = palette(from);
    let mut near: Vec<Option<u8>> = vec![None; 1 << 15];
    let mut data = Vec::with_capacity(from.wide * from.high);
    // what the pixels of this row and of the next one still owe, one more at each side
    let mut owed = vec![[0i32; 3]; from.wide + 2];
    for row in from.data.chunks(from.wide.max(1) * 4) {
        let mut next = vec![[0i32; 3]; from.wide + 2];
        for (x, p) in row.chunks(4).enumerate() {
            if p[3] < 128 || palette.is_empty() {
                data.push(0);
                continue;
            }
            let wanted: [i32; 3] =
                std::array::from_fn(|i| (i32::from(p[i]) + owed[x + 1][i] / 16).clamp(0, 255));
            let wanted8 = wanted.map(|v| v as u8);
            let at = *near[key(&wanted8)].get_or_insert_with(|| nearest(&palette, &wanted8));
            data.push(at + 1);
            for (i, wanted) in wanted.iter().enumerate() {
                let error = wanted - i32::from(palette[usize::from(at)][i]);
                owed[x + 2][i] += error * 7;
                next[x][i] += error * 3;
                next[x + 1][i] += error * 5;
                next[x + 2][i] += error;
            }
        }
        owed = next;
    }
    Indexed { wide: from.wide, high: from.high, data, palette }
}

fn nearest(palette: &[[u8; 3]], p: &[u8; 3]) -> u8 {
    let far = |c: &[u8; 3]| -> i32 {
        (0..3)
            .map(|i| (i32::from(c[i]) - i32::from(p[i])).pow(2))
            .sum()
    };
    let best = (0..palette.len()).min_by_key(|&i| far(&palette[i]));
    best.unwrap_or(0) as u8
}

/// Median cut: the group of colours that is spread widest is parted until there are enough.
fn palette(from: &Rgba) -> Vec<[u8; 3]> {
    let mut bins: Vec<([u64; 3], u64)> = vec![([0; 3], 0); 1 << 15];
    for p in from.data.chunks(4).filter(|p| p[3] >= 128) {
        let bin = &mut bins[key(p)];
        for (sum, part) in bin.0.iter_mut().zip(p) {
            *sum += u64::from(*part);
        }
        bin.1 += 1;
    }
    let mean = |(sum, n): &([u64; 3], u64)| sum.map(|s| (s / n.max(&1)) as u8);
    let used: Vec<_> = bins.into_iter().filter(|b| b.1 > 0).collect();
    if used.is_empty() {
        return Vec::new();
    }

    // the widest part of a group: how far its colours lie apart, and in which of the three
    let spread = |group: &[([u64; 3], u64)]| {
        let of = |i: usize| {
            let values = || group.iter().map(|b| mean(b)[i]);
            values().max().unwrap_or(0) - values().min().unwrap_or(0)
        };
        (0..3).map(|i| (of(i), i)).max().unwrap_or((0, 0))
    };
    let mut groups = vec![(spread(&used), used)];
    while groups.len() < COLOURS {
        let widest = (0..groups.len())
            .max_by_key(|&i| groups[i].0 .0)
            .unwrap_or(0);
        let ((wide, part), _) = groups[widest];
        if wide == 0 {
            break;
        }
        let (_, mut group) = groups.swap_remove(widest);
        group.sort_by_key(|b| mean(b)[part]);
        let half = group.iter().map(|b| b.1).sum::<u64>() / 2;
        let mut before = 0;
        let cut = group.iter().position(|b| {
            before += b.1;
            before > half
        });
        let rest = group.split_off(cut.unwrap_or(0).clamp(1, group.len() - 1));
        groups.push((spread(&group), group));
        groups.push((spread(&rest), rest));
    }
    groups
        .iter()
        .map(|(_, group)| {
            let all = group.iter().fold(([0; 3], 0), |mut all, b| {
                for i in 0..3 {
                    all.0[i] += b.0[i];
                }
                all.1 += b.1;
                all
            });
            mean(&all)
        })
        .collect()
}
