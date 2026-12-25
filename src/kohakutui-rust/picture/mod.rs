//! Real pictures: what stands for them in lines of text, and what they are drawn from.
//!
//! A component draws a picture as text: every cell it covers is one mark that says which part of
//! which picture belongs there. Marks move, scroll and are covered like any other text, and only
//! the writers in `term` know how the terminal shows a picture (`Pictures`): kitty's own marks,
//! or strips one row high that are painted over blank cells.

mod files;
mod marks;
mod scale;
mod sixel;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

pub use marks::{at, kitty_mark, marks, Mark};
use scale::{Indexed, Rgba};

/// Rows and columns a picture may take: as many as there are marks for.
pub const MOST_CELLS: u16 = 255;
/// Width and height of a cell in pixels where the terminal does not say.
pub const USUAL_CELL: (u16, u16) = (10, 20);

/// Pictures that are too big to be meant for a terminal.
const MOST_PIXELS: u64 = 64_000_000;

thread_local! {
    /// The size of a cell, on a thread whose terminal shows real pictures.
    static SHOWN: Cell<Option<(u16, u16)>> = const { Cell::new(None) };
}

/// The size of a cell in pixels, where real pictures are drawn; None: they are drawn in blocks.
pub fn shown() -> Option<(u16, u16)> {
    SHOWN.with(Cell::get)
}

pub fn set_shown(cell: Option<(u16, u16)>) {
    SHOWN.with(|c| c.set(cell));
}

/// A picture, for as long as a component holds it.
pub struct Picture {
    /// Which one it is in the marks.
    number: u16,
    png: Vec<u8>,
    /// Its width and height in pixels.
    size: (u32, u32),
    made: Mutex<Made>,
}

/// What is made of a picture for the place it has.
#[derive(Default)]
struct Made {
    /// Columns and rows it takes.
    place: (u16, u16),
    /// The size of a cell the rest is made for.
    cell: (u16, u16),
    scaled: Option<Arc<Rgba>>,
    indexed: Option<Arc<Indexed>>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}, {:?})", self.number, self.size)
    }
}

fn all() -> &'static Mutex<HashMap<u16, Weak<Picture>>> {
    static ALL: OnceLock<Mutex<HashMap<u16, Weak<Picture>>>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
}

/// The picture a mark names, while it is there.
pub fn find(number: u16) -> Option<Arc<Picture>> {
    let all = all().lock().unwrap_or_else(|e| e.into_inner());
    all.get(&number).and_then(Weak::upgrade)
}

impl Picture {
    /// From the bytes of a PNG file; None for what is none.
    pub fn new(png: &[u8]) -> Option<Arc<Picture>> {
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let size = scale::size_of(png)?;
        if size.0 == 0 || size.1 == 0 || u64::from(size.0) * u64::from(size.1) > MOST_PIXELS {
            return None;
        }
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let made = Mutex::default();
        let picture = Arc::new(Picture { number, png: png.to_vec(), size, made });
        let mut all = all().lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, one| one.strong_count() > 0);
        all.insert(number, Arc::downgrade(&picture));
        Some(picture)
    }

    pub fn number(&self) -> u16 {
        self.number
    }

    pub fn png(&self) -> &[u8] {
        &self.png
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The columns and rows it takes in at most `cols` columns, in the shape it has.
    pub fn place_in(&self, cols: usize, cell: (u16, u16)) -> (u16, u16) {
        let rows = |cols: u16| {
            let wide = f64::from(cols) * f64::from(cell.0);
            let high = wide * f64::from(self.size.1) / f64::from(self.size.0);
            (high / f64::from(cell.1.max(1))).round().max(1.0)
        };
        let mut cols = cols.clamp(1, usize::from(MOST_CELLS)) as u16;
        let most = f64::from(MOST_CELLS);
        if rows(cols) > most {
            cols = ((f64::from(cols) * most / rows(cols)) as u16).max(1);
        }
        (cols, rows(cols).min(most) as u16)
    }

    /// Gives it a place of `cols` columns and `rows` rows, and returns the marks of each row.
    pub fn rows(&self, (cols, rows): (u16, u16)) -> Vec<String> {
        self.made().place = (cols, rows);
        (0..rows).map(|row| marks(self.number, row, cols)).collect()
    }

    /// Columns and rows it was given last.
    pub fn place(&self) -> (u16, u16) {
        self.made().place
    }

    /// Lets go of what was made for its place.
    pub fn forget(&self) {
        let mut made = self.made();
        (made.scaled, made.indexed) = (None, None);
    }

    /// `cols` cells of one row as a file for iTerm2, from column `from` on.
    pub fn strip_file(&self, row: u16, from: u16, cols: u16, cell: (u16, u16)) -> Option<Vec<u8>> {
        // pixels of such a terminal are often two a side
        let cell = (cell.0 * 2, cell.1 * 2);
        let scaled = self.scaled(cell)?;
        files::png(&scaled.part(strip(row, from, cols, cell)))
    }

    /// The same as sixels, at most `high` pixels high.
    pub fn strip_sixel(
        &self,
        row: u16,
        from: u16,
        cols: u16,
        cell: (u16, u16),
        high: u16,
    ) -> Option<Vec<u8>> {
        let scaled = self.scaled(cell)?;
        let indexed = {
            let mut made = self.made();
            made.indexed
                .get_or_insert_with(|| Arc::new(scale::indexed(&scaled)))
                .clone()
        };
        let mut part = strip(row, from, cols, cell);
        part.3 = part.3.min(high.into());
        Some(sixel::encode(&indexed, part))
    }

    fn made(&self) -> std::sync::MutexGuard<'_, Made> {
        self.made.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn scaled(&self, cell: (u16, u16)) -> Option<Arc<Rgba>> {
        let mut made = self.made();
        let (cols, rows) = made.place;
        let size = (usize::from(cols * cell.0), usize::from(rows) * usize::from(cell.1));
        let fits = made
            .scaled
            .as_ref()
            .is_some_and(|s| (s.wide, s.high) == size);
        if !fits || made.cell != cell {
            made.cell = cell;
            made.indexed = None;
            made.scaled = Some(Arc::new(scale::decode(&self.png)?.scaled(size.0, size.1)));
        }
        made.scaled.clone()
    }

    /// Its colours in `wide` × `high` pixels, None where it is transparent.
    pub fn colours(&self, wide: usize, high: usize) -> Vec<Vec<Option<(u8, u8, u8)>>> {
        let Some(whole) = scale::decode(&self.png) else {
            return Vec::new();
        };
        let scaled = whole.scaled(wide, high);
        let pixel = |p: &[u8]| (p[3] >= 128).then_some((p[0], p[1], p[2]));
        scaled
            .data
            .chunks(wide.max(1) * 4)
            .map(|row| row.chunks(4).map(pixel).collect())
            .collect()
    }
}

/// The pixels of a run of cells: x, y, width and height.
fn strip(row: u16, from: u16, cols: u16, cell: (u16, u16)) -> (usize, usize, usize, usize) {
    let (wide, high) = (usize::from(cell.0), usize::from(cell.1));
    (
        usize::from(from) * wide,
        usize::from(row) * high,
        usize::from(cols) * wide,
        high,
    )
}
