//! Reading the table an application sends: one map per command.

use super::{Command, When};
use crate::proto::value::{bool_of, get, str_of};
use crate::proto::{NodeId, ProtoError, Value};
use crate::view::Chord;

/// The keys of a sequence written with spaces between them ("esc esc"); the error names the one
/// that is no key.
pub(crate) fn sequence(text: &str) -> Result<Vec<Chord>, String> {
    let keys: Result<Vec<Chord>, String> = text
        .split_whitespace()
        .map(|key| Chord::parse(key).ok_or_else(|| format!("`{key}` is not a key")))
        .collect();
    keys.and_then(|k| match k.is_empty() {
        true => Err("a key is expected".to_owned()),
        false => Ok(k),
    })
}

impl Command {
    /// Every row of the table.
    pub fn parse_all(rows: &Value) -> Result<Vec<Command>, ProtoError> {
        let rows = rows.as_array().ok_or(ProtoError::Type("rows"))?;
        rows.iter().map(Command::parse).collect()
    }

    fn parse(row: &Value) -> Result<Command, ProtoError> {
        let name = str_of(row, "name").ok_or(ProtoError::Missing("name"))?;
        let invalid = |field: &'static str, value: String| ProtoError::Invalid { field, value };
        let list = |key: &str| {
            let list = get(row, key).and_then(Value::as_array);
            list.into_iter().flatten()
        };
        let written: Vec<&str> = list("keys").filter_map(Value::as_str).collect();
        let keys = written.iter().map(|k| sequence(k));
        let keys: Result<Vec<_>, _> = keys.collect();
        let when = |text: &str| When::parse(text).map_err(|e| invalid("when", e));
        // a word, or [[condition, word], …]
        let hint = match str_of(row, "hint") {
            Some(word) => vec![(When::Always, word.to_owned())],
            None => list("hint")
                .filter_map(|pair| {
                    let [on, word] = pair.as_array()?.as_slice() else {
                        return None;
                    };
                    Some((on.as_str()?, word.as_str()?))
                })
                .map(|(on, word)| Ok((when(on)?, word.to_owned())))
                .collect::<Result<_, ProtoError>>()?,
        };
        let label = str_of(row, "label").or(written.first().copied());
        Ok(Command {
            name: name.to_owned(),
            keys: keys.map_err(|e| invalid("keys", e))?,
            shown: label.unwrap_or_default().to_owned(),
            places: list("where")
                .filter_map(Value::as_u64)
                .collect::<Vec<NodeId>>(),
            when: when(str_of(row, "when").unwrap_or_default())?,
            hint,
            changed: bool_of(row, "changed").unwrap_or(false),
        })
    }
}
