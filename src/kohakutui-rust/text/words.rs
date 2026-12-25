//! The words the engine writes itself, in the language the application gave it: hints of
//! dialogs, notes about hidden rows and copied text. The English sentence is the key and the
//! fallback.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

static CURRENT: RwLock<Option<Arc<HashMap<String, String>>>> = RwLock::new(None);

/// The keys the user chose in place of the engine's own, by how those are written.
static KEYS: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// Every sentence `word` and `fill` are asked for; `{name}` is filled in where it is drawn.
pub const WORDS: &[&str] = &[
    "Yes",
    "No",
    "y/n · ←→ · enter",
    "←→ · enter",
    "enter",
    "enter submit · esc cancel",
    "enter submit · alt+enter newline · esc cancel",
    "enter submit · esc {esc}",
    "enter submit · alt+enter newline · esc {esc}",
    "type to filter",
    "no matches",
    "unavailable",
    "sections",
    "list",
    "options",
    "↑↓ section",
    "↑↓ move",
    "↑↓ move · space tick",
    "↑↓ change {name}",
    "enter select · esc cancel",
    "enter select · esc {esc}",
    "{shown} of {total}",
    "↑ {n} more",
    "←/→ choose",
    "space",
    "type · enter",
    "search history",
    "no match",
    "[Pasted text #{n} +{lines} lines]",
    "{from}–{to} of {total}",
    "↑↓ scroll",
    "wheel scrolls in full screen",
    "esc close",
    "enter use",
    "↑↓ move · esc",
    "find:",
    "↑ older · ↓ newer · esc",
    "↓ {n} new · ctrl+end",
    "↓ {n} more · ctrl+end",
    "{n} waiting · {key} to answer",
    "{n} waiting · {key} to answer after this dialog",
    "⋯ {n} more lines above",
    "… {n} more lines",
    "… {n} earlier rows",
    "+{n} more",
    "ctrl+o expands",
    "(ctrl+o to expand)",
    "done",
    "running…",
    "no data",
    "no data yet",
    "(no changes)",
    "(empty)",
    "copied {n} characters",
    "copied {n} characters to tmux and sent them to the terminal",
    "sent {n} characters to the terminal's clipboard",
];

/// Installs the translations for every later frame; an empty map is English again.
pub fn set_current(words: HashMap<String, String>) {
    if let Ok(mut g) = CURRENT.write() {
        *g = Some(Arc::new(words));
    }
}

/// Writes each key in `keys` as the one next to it from now on.
pub fn set_keys(keys: Vec<(String, String)>) {
    if let Ok(mut g) = KEYS.write() {
        *g = keys;
    }
}

/// `english` in the language of the application, with the keys the user chose.
pub fn word(english: &str) -> String {
    let mut text = translated(english);
    if let Ok(keys) = KEYS.read() {
        for (own, new) in keys.iter() {
            text = text.replace(own, new);
        }
    }
    text
}

fn translated(english: &str) -> String {
    debug_assert!(WORDS.contains(&english), "not in WORDS: {english}");
    CURRENT
        .read()
        .ok()
        .and_then(|g| g.as_ref()?.get(english).cloned())
        .unwrap_or_else(|| english.to_owned())
}

/// `word(english)` with each `{name}` replaced by its value.
pub fn fill(english: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = String::new();
    let text = word(english);
    let mut rest = text.as_str();
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = values.iter().find(|(name, _)| {
            rest[1..]
                .strip_prefix(name)
                .is_some_and(|r| r.starts_with('}'))
        });
        match known {
            Some((name, value)) => {
                out.push_str(&value.to_string());
                rest = &rest[name.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}
