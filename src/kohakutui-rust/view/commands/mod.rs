//! The table of commands: which one a key means where the keys are and as things stand now, and
//! what the last line can say about it. The application sends the table; the keys the engine
//! has itself are in it under names that begin with `ui.`, so the user can change them too.

mod own;
mod parse;
#[cfg(test)]
mod tests;
mod when;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};

use super::{select, Chord, ViewState};
use crate::model::Model;
use crate::proto::{Mode, NodeId};
use crate::widgets::Hint;
pub(crate) use own::{Own, OWN};
#[cfg(feature = "python")]
pub(crate) use parse::sequence;
pub(crate) use when::When;

/// How long a sequence of keys waits for its next one.
const WAITS: Duration = Duration::from_millis(1500);

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Command {
    pub name: String,
    /// Each a sequence of one or more keys. Without any it is what a control does by itself, and
    /// only shown.
    pub keys: Vec<Vec<Chord>>,
    /// How its key is written.
    pub shown: String,
    /// The areas it is valid in; none: everywhere.
    pub places: Vec<NodeId>,
    pub when: When,
    /// The word for it in the last line: the first one whose condition holds.
    pub hint: Vec<(When, String)>,
    /// The user chose the keys.
    pub changed: bool,
}

/// What decides which commands are valid.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Now {
    /// The area that has the keys.
    pub area: Option<NodeId>,
    /// The user writes in what has the keys, and nothing is written there yet.
    pub writing: bool,
    pub empty: bool,
    pub dialog: bool,
    pub selection: bool,
    pub fullscreen: bool,
    /// A dialog waits to be answered.
    pub waits: bool,
}

impl Now {
    /// As things stand, with the keys at `target`.
    pub fn new(m: &Model, vs: &ViewState, target: Option<NodeId>) -> Self {
        let written = target.and_then(|t| m.comp(t)).and_then(|c| c.written());
        Now {
            area: target.and_then(|t| m.area_of(t)),
            writing: written.is_some(),
            empty: written == Some(false),
            dialog: m.top_overlay().is_some_and(|top| target == Some(top)),
            selection: select::active(vs),
            fullscreen: vs.mode == Mode::Fullscreen,
            waits: m.held().next().is_some(),
        }
    }

    /// The flags the engine sets itself.
    pub fn flags(&self) -> [(&'static str, bool); 5] {
        [
            ("writing", self.writing),
            ("empty", self.empty),
            ("dialog", self.dialog),
            ("selection", self.selection),
            ("fullscreen", self.fullscreen),
        ]
    }
}

/// What a key does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Press {
    /// The command of this name.
    Runs(String),
    /// It begins a sequence and is nothing else.
    Waits,
    /// No command's: it goes on to what has the keys.
    Passes,
}

type Key = (KeyCode, KeyModifiers);

/// The table, the flags of the application, and the sequence being typed.
#[derive(Debug, Default)]
pub(crate) struct Commands {
    list: Vec<Command>,
    flags: HashMap<String, bool>,
    typed: Vec<Key>,
    since: Option<Instant>,
    /// The next key goes to the application.
    pub taking: bool,
}

/// A letter or another sign without ctrl or alt: what one writes with.
fn plain((code, mods): Key) -> bool {
    matches!(code, KeyCode::Char(_)) && !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn means(keys: &[Chord], typed: &[Key]) -> bool {
    keys.len() == typed.len() && begins(keys, typed)
}

fn begins(keys: &[Chord], typed: &[Key]) -> bool {
    let both = keys.iter().zip(typed);
    keys.len() >= typed.len()
        && both
            .into_iter()
            .all(|(k, (code, mods))| k.matches(*code, *mods))
}

impl Commands {
    pub fn set(&mut self, list: Vec<Command>) {
        self.list = list;
        self.typed.clear();
    }

    pub fn set_flags(&mut self, flags: Vec<(String, bool)>) {
        self.flags.extend(flags);
    }

    /// Whether any key of the table is `(code, mods)`.
    pub fn uses(&self, code: KeyCode, mods: KeyModifiers) -> bool {
        let keys = self.list.iter().flat_map(|c| c.keys.iter().flatten());
        keys.into_iter().any(|k| k.matches(code, mods))
    }

    fn holds(&self, when: &When, now: &Now) -> bool {
        let flags = now.flags();
        when.holds(&|name| {
            let own = flags.iter().find(|(n, _)| *n == name).map(|(_, on)| *on);
            own.unwrap_or_else(|| self.flags.get(name).copied().unwrap_or(false))
        })
    }

    fn valid(&self, c: &Command, now: &Now) -> bool {
        let here = c.places.is_empty() || now.area.is_some_and(|a| c.places.contains(&a));
        let own = Own::named(&c.name).is_none_or(|own| now.fullscreen || !own.full());
        here && own && self.holds(&c.when, now)
    }

    /// The valid commands, the one that wins a key first: the user's own choice, then a command
    /// of this place, then one with a condition, the engine's at the end.
    fn ranked(&self, now: &Now) -> Vec<&Command> {
        let mut valid: Vec<&Command> = self.list.iter().filter(|c| self.valid(c, now)).collect();
        valid.sort_by_key(|c| {
            let own = Own::named(&c.name).is_some();
            (!c.changed, own, c.places.is_empty(), c.when.is_always())
        });
        valid
    }

    /// The names of the commands that would do something now, the engine's own at the end.
    pub fn valid_names(&self, now: &Now) -> Vec<String> {
        let valid = self.list.iter().filter(|c| self.valid(c, now));
        let mut names: Vec<String> = valid.map(|c| c.name.clone()).collect();
        for own in OWN.iter().filter(|o| match o {
            Own::Answer => now.waits,
            own => own.chord().is_some() && (now.fullscreen || !own.full()),
        }) {
            if own.exists() && !self.list.iter().any(|c| c.name == own.name()) {
                names.push(own.name().to_owned());
            }
        }
        names
    }

    /// The keys typed so far of a sequence, while it waits for the next one.
    fn typed(&self) -> &[Key] {
        match self.since {
            Some(at) if at.elapsed() < WAITS => &self.typed,
            _ => &[],
        }
    }

    /// When a waiting sequence is given up.
    pub fn until(&self) -> Option<Instant> {
        self.since
            .filter(|_| !self.typed.is_empty())
            .map(|at| at + WAITS)
    }

    /// Whether a sequence stopped waiting since the last call.
    pub fn expire(&mut self) -> bool {
        let over = !self.typed.is_empty() && self.typed().is_empty();
        if over {
            self.typed.clear();
        }
        over
    }

    /// What `key` does before what has the keys sees it. An open dialog takes keys first but
    /// for commands that name `dialog`.
    pub fn press(&mut self, now: &Now, key: Key) -> Press {
        if now.writing && plain(key) {
            self.typed.clear();
            return Press::Passes;
        }
        let mut typed = self.typed().to_vec();
        typed.push(key);
        let first = |c: &&Command| !now.dialog || c.when.names("dialog");
        let ranked: Vec<&Command> = self.ranked(now).into_iter().filter(first).collect();
        let whole = |typed: &[Key]| {
            let mut found = ranked.iter();
            found.find(|c| c.keys.iter().any(|k| means(k, typed)))
        };
        let part = |typed: &[Key]| {
            let mut keys = ranked.iter().flat_map(|c| &c.keys);
            keys.any(|k| k.len() > typed.len() && begins(k, typed))
        };

        if typed.len() > 1 {
            if let Some(c) = whole(&typed) {
                let name = c.name.clone();
                self.typed.clear();
                return Press::Runs(name);
            }
        }
        if !part(&typed) {
            typed = vec![key];
        }
        let waits = part(&typed);
        let runs = whole(&[key]).map(|c| c.name.clone());
        self.typed = if waits { typed } else { Vec::new() };
        self.since = Some(Instant::now());
        match runs {
            Some(name) => Press::Runs(name),
            None if waits && plain(key) => Press::Waits,
            None => Press::Passes,
        }
    }

    /// The command for a `key` that an open dialog did not use.
    pub fn after_dialog(&self, now: &Now, key: Key) -> Option<String> {
        let ranked = self.ranked(now);
        let mut found = ranked.iter().filter(|c| !c.when.names("dialog"));
        let found = found.find(|c| c.keys.iter().any(|k| means(k, &[key])));
        found.map(|c| c.name.clone())
    }

    /// The keys the last line shows now, each with its word: those of the area with the keys
    /// first, then in the order of the table. While a sequence waits, what can follow.
    pub fn hints(&self, now: &Now) -> Vec<Hint> {
        let typed = self.typed();
        let mut ranked = self.ranked(now);
        ranked.retain(|c| !now.dialog || c.when.names("dialog"));
        let wins = |c: &Command, keys: &[Chord]| {
            let first = ranked
                .iter()
                .find(|other| other.keys.iter().any(|k| k == keys));
            first.is_some_and(|w| w.name == c.name)
        };
        let mut place_first: Vec<&Command> =
            self.list.iter().filter(|c| self.valid(c, now)).collect();
        place_first.sort_by_key(|c| c.places.is_empty());
        let mut out = Vec::new();
        for c in place_first {
            let word = c.hint.iter().find(|(when, _)| self.holds(when, now));
            let Some((_, word)) = word.filter(|_| !c.shown.is_empty()) else {
                continue;
            };
            let hint = |key: String| Hint { name: c.name.clone(), key, word: word.clone() };
            let Some(keys) = c.keys.first() else {
                if typed.is_empty() {
                    out.push(hint(c.shown.clone()));
                }
                continue;
            };
            let written = now.writing && plain(keys[0].parts());
            if written || !wins(c, keys) {
                continue;
            }
            let mut shown = c.shown.clone();
            if !typed.is_empty() {
                if keys.len() <= typed.len() || !begins(keys, typed) {
                    continue;
                }
                let rest: Vec<&str> = c.shown.split(' ').skip(typed.len()).collect();
                shown = rest.join(" ");
            }
            out.push(hint(shown));
        }
        out
    }

    /// What the engine itself does at `key`: at the keys the user chose for it, else at its own.
    pub fn own(&self, code: KeyCode, mods: KeyModifiers) -> Option<Own> {
        let at = |own: &&Own| {
            let changed = self.list.iter().find(|c| c.name == own.name());
            match changed {
                Some(c) => c.keys.iter().any(|k| means(k, &[(code, mods)])),
                None => own.fits(code, mods),
            }
        };
        OWN.iter().find(at).copied()
    }

    /// The keys the user chose for the engine's commands: (its own key, how the new one is
    /// written, the new one).
    pub fn changed_keys(&self) -> impl Iterator<Item = (Own, &str, Option<Chord>)> {
        self.list.iter().filter_map(|c| {
            let own = Own::named(&c.name)?;
            let first = c.keys.first().and_then(|k| k.first()).copied();
            Some((own, c.shown.as_str(), first))
        })
    }

    /// Whether a sequence waits for its next key.
    pub fn waiting(&self) -> bool {
        !self.typed().is_empty()
    }
}
