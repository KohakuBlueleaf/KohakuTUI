//! The colours `chart` and `bars` give their series.

use ratatui::style::{Color, Style};

use crate::proto::value::{display, get};
use crate::proto::Value;
use crate::text::theme;

const ANSI: [Color; 6] = [
    Color::Cyan,
    Color::Magenta,
    Color::Yellow,
    Color::Green,
    Color::Blue,
    Color::Red,
];
/// `colors: "theme"`: palette names, neighbours far apart in hue.
const THEME: [&str; 6] = [
    "sapphire",
    "amber",
    "sage",
    "coral",
    "taaffeite",
    "aquamarine",
];

/// Colours by series index, starting over after the last: the terminal's own (default), the
/// theme's, or tones the app names.
#[derive(Debug, Default)]
pub(crate) struct Palette(Vec<String>);

impl Palette {
    /// Takes `colors`: `"theme"`, a list of tones, or nil.
    pub(crate) fn update(&mut self, p: &Value) {
        if let Some(v) = get(p, "colors") {
            self.0 = match v.as_array() {
                Some(tones) => tones.iter().map(display).collect(),
                None if v.as_str() == Some("theme") => THEME.map(str::to_owned).to_vec(),
                None => Vec::new(),
            };
        }
    }

    pub(crate) fn style(&self, series: usize) -> Style {
        match self.0.len() {
            0 => Style::default().fg(ANSI[series % ANSI.len()]),
            n => theme::tone(&self.0[series % n]),
        }
    }
}
