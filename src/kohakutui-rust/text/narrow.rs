//! Characters a terminal set up for Chinese, Japanese or Korean may draw two columns wide.
//!
//! Lines, arrows and dots have no width of their own: such a terminal gives them two columns
//! where every layout here counts one, and everything behind them moves to the right. There the
//! writers draw them with characters that take one column everywhere.

use std::cell::Cell;

use unicode_width::UnicodeWidthStr;

thread_local! {
    static WIDE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the terminal of this thread draws a line character two columns wide.
pub fn lines_are_wide() -> bool {
    WIDE.with(Cell::get)
}

pub fn set_lines_are_wide(on: bool) {
    WIDE.with(|w| w.set(on));
}

/// Whether the terminal draws `symbol` wider than it is counted.
pub fn is_wider(symbol: &str) -> bool {
    lines_are_wide() && !symbol.is_ascii() && symbol.width_cjk() > symbol.width()
}

/// What is written for `symbol` on such a terminal; the same where nothing says as much.
pub fn narrow(symbol: &str) -> &str {
    let Some(c) = symbol.chars().next().filter(|_| is_wider(symbol)) else {
        return symbol;
    };
    match c {
        '─' | '━' | '═' | '┄' | '┅' | '┈' | '┉' | '╌' | '╍' | '╴' | '╶' | '–' | '—' | '―' => {
            "-"
        }
        '│' | '┃' | '║' | '┆' | '┇' | '┊' | '┋' | '╎' | '╏' | '▎' | '▏' | '▍' | '▌' | '▐' => {
            "|"
        }
        '\u{250c}'..='\u{254b}' | '\u{2552}'..='\u{2570}' => "+",
        '▀' | '█' | '▉' | '▊' | '▋' | '■' | '▆' | '▇' | '▓' => "#",
        '▁' | '▂' | '▃' => "_",
        '▄' | '▅' | '▒' => "=",
        '░' | '·' | '…' | '⋯' | '•' | '‧' | '∙' => ".",
        '●' | '◆' | '★' | '◉' | '◎' | '▪' | '※' => "*",
        '○' | '◇' | '☆' | '◯' | '□' | '▫' | '°' => "o",
        '→' | '▶' | '▷' | '▸' | '›' | '»' | '⇒' | '≥' => ">",
        '←' | '◀' | '◁' | '◂' | '‹' | '«' | '⇐' | '≤' => "<",
        '↑' | '▲' | '△' | '▴' => "^",
        '↓' | '▼' | '▽' | '▾' => "v",
        '×' | '✕' | '✗' | '✖' => "x",
        '‘' | '’' | '′' => "'",
        '“' | '”' | '″' => "\"",
        _ => symbol,
    }
}
