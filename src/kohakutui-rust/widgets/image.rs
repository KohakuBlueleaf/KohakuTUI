//! `image`: a picture, a real one where the terminal shows those, else drawn with half blocks:
//! two pixels per cell (top in the foreground, bottom in the background), on any colour terminal.
//!
//! `pixels` is a list of rows, each a list of `#rrggbb` (or `""` / nil for transparent), and
//! `png` the bytes of the picture itself; the SDK's `Image.from_file` makes both from a picture
//! file. The blocks are made of the PNG where there are no `pixels`. `width` is the most columns
//! it takes (else as many as there are pixels in a row, or 64), and with less room it is scaled
//! down. `alt` is written where there is nothing to draw, and under the picture as a caption when
//! `caption` is set.

use std::any::Any;
use std::cell::RefCell;
use std::sync::Arc;

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_str};
use super::text::truncate;
use super::{Component, Ctx, WidgetError};
use crate::picture::{self, Picture};
use crate::proto::value::{display, get};
use crate::proto::Value;
use crate::text::{source, theme};

/// Columns of a picture that says nothing about its size.
const COLS: usize = 64;

type Pixels = Vec<Vec<Option<Color>>>;

#[derive(Debug, Default)]
pub struct Image {
    /// Rows of pixels; None is transparent.
    pixels: Pixels,
    picture: Option<Arc<Picture>>,
    /// The pixels of the picture for a number of columns, when it came without any.
    blocks: RefCell<Option<(usize, Pixels)>>,
    /// The most columns.
    width: Option<usize>,
    alt: String,
    caption: bool,
}

impl Image {
    /// The columns it takes in `room`.
    fn cols(&self, room: usize) -> usize {
        let of_picture = self.picture.as_ref().map(|p| p.size().0 as usize);
        let own = match widest(&self.pixels) {
            0 => self.width.unwrap_or(COLS).min(of_picture.unwrap_or(COLS)),
            wide => self.width.unwrap_or(wide),
        };
        own.min(room)
    }

    /// The marks of a real picture.
    fn marks(&self, picture: &Picture, room: usize, cell: (u16, u16)) -> Vec<Line<'static>> {
        let rows = picture.rows(picture.place_in(self.cols(room), cell));
        rows.into_iter()
            .map(|row| Line::from(Span::styled(row, source::rule(Style::default()))))
            .collect()
    }

    /// The pixels made of the picture for `cols` columns.
    fn blocks(&self, picture: &Picture, cols: usize) -> Vec<Line<'static>> {
        let mut made = self.blocks.borrow_mut();
        if !made.as_ref().is_some_and(|(of, _)| *of == cols) {
            let (wide, high) = picture.size();
            let rows = (cols * high as usize / (wide as usize).max(1)).max(1);
            let theme = theme::current();
            let colour = |(r, g, b)| theme.color(&format!("#{r:02x}{g:02x}{b:02x}"));
            let pixels = picture.colours(cols, rows.min(2 * usize::from(picture::MOST_CELLS)));
            let row = |row: Vec<Option<(u8, u8, u8)>>| {
                row.into_iter().map(|p| p.and_then(colour)).collect()
            };
            *made = Some((cols, pixels.into_iter().map(row).collect()));
        }
        made.as_ref()
            .map_or(Vec::new(), |(_, pixels)| half_blocks(pixels, cols))
    }
}

fn widest(pixels: &Pixels) -> usize {
    pixels.iter().map(Vec::len).max().unwrap_or(0)
}

/// `pixels` in at most `room` columns, two rows of them in one of the text.
fn half_blocks(pixels: &Pixels, room: usize) -> Vec<Line<'static>> {
    let (sw, sh) = (widest(pixels), pixels.len());
    let w = sw.min(room);
    if w == 0 || sh == 0 {
        return Vec::new();
    }
    let h = (sh * w / sw).max(1);
    let sample = |x: usize, y: usize| -> Option<Color> {
        pixels.get(y * sh / h)?.get(x * sw / w).copied().flatten()
    };
    let row = |row: usize| -> Vec<Span<'static>> {
        (0..w)
            .map(|x| {
                let bottom = (row + 1 < h).then(|| sample(x, row + 1)).flatten();
                match (sample(x, row), bottom) {
                    (Some(t), Some(b)) => Span::styled("▀", Style::default().fg(t).bg(b)),
                    (Some(t), None) => Span::styled("▀", Style::default().fg(t)),
                    (None, Some(b)) => Span::styled("▄", Style::default().fg(b)),
                    (None, None) => Span::raw(" "),
                }
            })
            .collect()
    };
    (0..h).step_by(2).map(|y| Line::from(row(y))).collect()
}

fn pixel(v: &Value) -> Option<Color> {
    match v {
        Value::Nil => None,
        other => {
            let s = display(other);
            if s.is_empty() {
                None
            } else {
                theme::current().color(&s)
            }
        }
    }
}

impl Component for Image {
    fn kind(&self) -> &'static str {
        "image"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "alt", &mut self.alt);
        upd_bool(p, "caption", &mut self.caption, false);
        if let Some(width) = get(p, "width") {
            self.width = width.as_u64().map(|w| w.max(1) as usize);
        }
        if let Some(png) = get(p, "png") {
            self.picture = match png {
                Value::Nil => None,
                Value::Binary(bytes) => Some(Picture::new(bytes).ok_or(WidgetError::BadProp {
                    prop: "png",
                    reason: "the bytes of a PNG file".into(),
                })?),
                _ => {
                    let reason = "the bytes of a PNG file".into();
                    return Err(WidgetError::BadProp { prop: "png", reason });
                }
            };
            *self.blocks.borrow_mut() = None;
        }
        if let Some(rows) = get(p, "pixels").filter(|v| **v != Value::Nil) {
            let Some(rows) = rows.as_array() else {
                return Err(WidgetError::BadProp {
                    prop: "pixels",
                    reason: "a list of rows".into(),
                });
            };
            self.pixels = rows
                .iter()
                .map(|r| {
                    r.as_array()
                        .map(|c| c.iter().map(pixel).collect())
                        .unwrap_or_default()
                })
                .collect();
        }
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        let mut out = match &self.picture {
            _ if width == 0 => Vec::new(),
            Some(picture) => match picture::shown() {
                Some(cell) => self.marks(picture, width, cell),
                None if self.pixels.is_empty() => self.blocks(picture, self.cols(width)),
                None => half_blocks(&self.pixels, self.cols(width)),
            },
            None => half_blocks(&self.pixels, self.cols(width)),
        };
        if out.is_empty() {
            let alt = truncate(&format!("[image: {}]", self.alt), width);
            return vec![Line::from(Span::styled(alt, theme::muted()))];
        }
        if self.caption && !self.alt.is_empty() {
            out.push(Line::from(Span::styled(truncate(&self.alt, width), theme::muted())));
        }
        out
    }

    fn forget(&self) {
        *self.blocks.borrow_mut() = None;
        if let Some(picture) = &self.picture {
            picture.forget();
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
