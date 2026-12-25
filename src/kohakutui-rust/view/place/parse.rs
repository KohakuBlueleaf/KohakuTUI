//! Reading the layouts an application sends: `[[least columns, tree], …]`.

use super::{Divider, Item, Layouts, Leaf, Limit, Shape, Size};
use crate::proto::value::{bool_of, get, num, str_of};
use crate::proto::{ProtoError, Value};

const WRONG: ProtoError = ProtoError::Type("layouts");

impl Layouts {
    /// None for nil: the application has no layout of its own.
    pub fn parse(v: &Value) -> Result<Option<Layouts>, ProtoError> {
        if v.is_nil() {
            return Ok(None);
        }
        let mut list = Vec::new();
        for entry in v.as_array().ok_or(WRONG)? {
            let [from, tree] = entry.as_array().ok_or(WRONG)?.as_slice() else {
                return Err(WRONG);
            };
            list.push((cells(from).ok_or(WRONG)?, item(tree)?));
        }
        list.sort_by_key(|(from, _)| *from);
        Ok(Some(Layouts(list)))
    }
}

fn cells(v: &Value) -> Option<u16> {
    v.as_u64().map(|n| n.min(u64::from(u16::MAX)) as u16)
}

fn item(v: &Value) -> Result<Item, ProtoError> {
    let kids = |key: &str| -> Option<Result<Vec<Item>, ProtoError>> {
        Some(get(v, key)?.as_array()?.iter().map(item).collect())
    };
    let shape = if let Some(id) = get(v, "area").and_then(Value::as_u64) {
        let title = str_of(v, "title").map(str::to_owned);
        let gap = get(v, "gap").and_then(cells).unwrap_or(0);
        let aside = bool_of(v, "aside").unwrap_or(false);
        let follow = bool_of(v, "follow");
        Shape::Area(Leaf { id, title, follow, gap: gap.into(), aside })
    } else if let Some(list) = kids("row") {
        Shape::Row(list?, divider(v)?)
    } else if let Some(list) = kids("column") {
        Shape::Column(list?, divider(v)?)
    } else if let Some(list) = kids("one_of") {
        Shape::OneOf(list?)
    } else if bool_of(v, "chat") == Some(true) {
        Shape::Chat
    } else {
        return Err(WRONG);
    };
    let share = get(v, "share").and_then(num).unwrap_or(1.0).max(0.0);
    let size = match get(v, "size") {
        None | Some(Value::Nil) => Size::Share(share),
        Some(s) if s.as_str() == Some("content") => Size::Content,
        Some(s) => match limit(s).ok_or(WRONG)? {
            Limit::Cells(n) => Size::Cells(n),
            Limit::Part(f) => Size::Part(f),
        },
    };
    let from = |key: &str| get(v, key).and_then(cells).unwrap_or(0);
    let max = get(v, "max").and_then(Value::as_array);
    let max = max.into_iter().flatten().map(|l| limit(l).ok_or(WRONG));
    Ok(Item {
        shape,
        size,
        min: get(v, "min").and_then(cells),
        max: max.collect::<Result<_, _>>()?,
        from: (from("from_columns"), from("from_rows")),
        folds: bool_of(v, "folds").unwrap_or(false),
        folded: bool_of(v, "folded").unwrap_or(false),
    })
}

/// A whole number is cells, a fraction a part of the whole.
fn limit(v: &Value) -> Option<Limit> {
    match v {
        Value::F32(_) | Value::F64(_) => num(v).map(|f| Limit::Part(f.clamp(0.0, 1.0))),
        _ => cells(v).map(Limit::Cells),
    }
}

fn divider(v: &Value) -> Result<Divider, ProtoError> {
    let Some(d) = get(v, "divider") else {
        return Ok(Divider::Drag);
    };
    match d.as_str() {
        _ if d.is_nil() => Ok(Divider::None),
        Some("drag") => Ok(Divider::Drag),
        Some("line") => Ok(Divider::Line),
        _ => Err(WRONG),
    }
}
