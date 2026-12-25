//! The commands the engine has itself.

use crossterm::event::{KeyCode, KeyModifiers};

use crate::view::Chord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Own {
    Find,
    Beginning,
    End,
    Pick,
    Expand,
    NextArea,
    PreviousArea,
    Answer,
    Mode,
    Redraw,
    Suspend,
    Help,
    Palette,
}

/// Every one of them, in the order the help page lists them.
pub(crate) const OWN: &[Own] = &[
    Own::Find,
    Own::Beginning,
    Own::End,
    Own::Pick,
    Own::Expand,
    Own::NextArea,
    Own::PreviousArea,
    Own::Answer,
    Own::Mode,
    Own::Redraw,
    Own::Suspend,
    Own::Help,
    Own::Palette,
];

impl Own {
    /// (name, key, title).
    fn row(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Own::Find => ("ui.find", "ctrl+f", "Find in the text"),
            Own::Beginning => ("ui.beginning", "ctrl+home", "Go to the beginning"),
            Own::End => ("ui.end", "ctrl+end", "Go to the end"),
            Own::Pick => ("ui.pick", "ctrl+up", "Pick a message"),
            Own::Expand => ("ui.expand", "ctrl+o", "Open everything that is folded"),
            Own::NextArea => ("ui.next_area", "f6", "Next area"),
            Own::PreviousArea => ("ui.previous_area", "shift+f6", "Previous area"),
            Own::Answer => ("ui.answer", "f2", "Answer what waits"),
            Own::Mode => ("ui.fullscreen", "ctrl+t", "Full screen on or off"),
            Own::Redraw => ("ui.redraw", "ctrl+l", "Draw the screen again"),
            Own::Suspend => ("ui.suspend", "ctrl+z", "Back to the shell for a while"),
            Own::Help => ("ui.help", "f1", "All keys"),
            Own::Palette => ("ui.commands", "ctrl+k", "All commands"),
        }
    }

    /// Whether this system has it.
    pub fn exists(self) -> bool {
        cfg!(unix) || self != Own::Suspend
    }

    pub fn name(self) -> &'static str {
        self.row().0
    }

    /// The key it has while the user has chosen none.
    pub fn key(self) -> &'static str {
        self.row().1
    }

    #[cfg(feature = "python")]
    pub fn title(self) -> &'static str {
        self.row().2
    }

    pub fn chord(self) -> Option<Chord> {
        // the application says whether help and palette are there, by a row of its table, and
        // which key answers
        let there = !matches!(self, Own::Help | Own::Palette | Own::Answer);
        Chord::parse(self.key()).filter(|_| there)
    }

    /// Whether its own key is `(code, mods)`; to go somewhere in the text ctrl is enough.
    pub fn fits(self, code: KeyCode, mods: KeyModifiers) -> bool {
        let goes = matches!(self, Own::Beginning | Own::End | Own::Pick);
        self.chord().is_some_and(|c| match goes {
            true => c.parts().0 == code && mods.contains(c.parts().1),
            false => c.matches(code, mods),
        })
    }

    /// Whether it is about the full screen only.
    pub fn full(self) -> bool {
        use Own::{Beginning, End, Find, NextArea, Pick, PreviousArea};
        matches!(self, Find | Beginning | End | Pick | NextArea | PreviousArea)
    }

    pub fn named(name: &str) -> Option<Own> {
        OWN.iter().copied().find(|o| o.name() == name)
    }
}
