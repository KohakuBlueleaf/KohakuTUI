use ratatui::layout::Rect;

use super::*;
use crate::proto::value::map;
use crate::proto::Value;

const FILES: NodeId = 100;
const FILE: NodeId = 101;
const EVENTS: NodeId = 102;

/// Every area is as high as its id says, and ten columns wide.
struct Told(HashMap<NodeId, u16>);

impl Contents for Told {
    fn rows(&mut self, leaf: &Leaf, _columns: u16, _under_line: bool) -> u16 {
        self.0.get(&leaf.id).copied().unwrap_or(1)
    }

    fn columns(&mut self, _leaf: &Leaf, most: u16) -> u16 {
        most.min(10)
    }
}

type Entry = (&'static str, Value);

fn area(id: NodeId, props: Vec<Entry>) -> Value {
    map([("area", id.into())].into_iter().chain(props).collect())
}

fn group(kind: &'static str, kids: Vec<Value>, props: Vec<Entry>) -> Value {
    let kids = (kind, Value::Array(kids));
    map([kids].into_iter().chain(props).collect())
}

fn layouts(list: Vec<(u16, Value)>) -> Layouts {
    let list = list
        .into_iter()
        .map(|(from, tree)| Value::Array(vec![from.into(), tree]));
    Layouts::parse(&Value::Array(list.collect()))
        .unwrap()
        .unwrap()
}

struct Screen {
    changed: Changed,
    recent: Vec<NodeId>,
    keys: Option<NodeId>,
    rows: HashMap<NodeId, u16>,
}

fn screen() -> Screen {
    let (changed, recent, rows) = Default::default();
    Screen { changed, recent, keys: None, rows }
}

impl Screen {
    fn solve(&self, all: &Layouts, columns: u16, rows: u16) -> Placed {
        let window = Window {
            size: (columns, rows),
            changed: &self.changed,
            recent: &self.recent,
            keys: self.keys,
        };
        let area = Rect::new(0, 0, columns, rows);
        solve(all.at(columns).unwrap(), area, window, &mut Told(self.rows.clone()))
    }
}

/// Each area as (id, first column, columns, first row, rows).
fn spots(p: &Placed) -> Vec<(NodeId, u16, u16, u16, u16)> {
    let spot = |p: &Place| (p.leaf.id, p.all.x, p.all.width, p.all.y, p.all.height);
    p.areas.iter().filter(|p| !p.strip).map(spot).collect()
}

fn strips(p: &Placed) -> Vec<NodeId> {
    let strips = p.areas.iter().filter(|p| p.strip);
    strips.map(|p| p.leaf.id).collect()
}

#[test]
fn a_window_gets_the_layout_with_the_most_columns_that_fit() {
    let all = layouts(vec![
        (
            100,
            group(
                "row",
                vec![
                    area(FILES, vec![("size", 40u64.into())]),
                    area(FILE, vec![]),
                ],
                vec![],
            ),
        ),
        (0, group("one_of", vec![area(FILES, vec![]), area(FILE, vec![])], vec![])),
    ]);
    let mut s = screen();
    assert_eq!(spots(&s.solve(&all, 99, 10)), [(FILES, 0, 99, 0, 10)]);
    assert_eq!(spots(&s.solve(&all, 100, 10)), [(FILES, 0, 40, 0, 10), (FILE, 41, 59, 0, 10)]);
    // narrow, the one that had the keys last
    s.recent = vec![FILE, FILES];
    assert_eq!(spots(&s.solve(&all, 99, 10)), [(FILE, 0, 99, 0, 10)]);
}

#[test]
fn sizes_are_cells_parts_shares_and_content_within_their_limits() {
    let cases: Vec<(Vec<Entry>, u16)> = vec![
        (vec![("size", 24u64.into())], 24),
        (vec![("size", 0.3.into())], 30),
        (
            vec![
                ("size", 0.3.into()),
                ("max", Value::Array(vec![20u64.into()])),
            ],
            20,
        ),
        (
            vec![
                ("size", 60u64.into()),
                ("max", Value::Array(vec![0.5.into()])),
            ],
            50,
        ),
        (vec![("size", 5u64.into()), ("min", 12u64.into())], 12),
        // ten columns of content between two free ones
        (vec![("size", "content".into())], 12),
        // the line takes one of a hundred, the rest is divided three to one
        (vec![("share", 3u64.into())], 75),
    ];
    for (props, columns) in cases {
        let what = format!("{props:?}");
        let row = group("row", vec![area(FILES, props), area(FILE, vec![])], vec![]);
        let placed = screen().solve(&layouts(vec![(0, row)]), 100, 10);
        assert_eq!(spots(&placed)[0], (FILES, 0, columns, 0, 10), "{what}");
        assert_eq!(spots(&placed)[1], (FILE, columns + 1, 99 - columns, 0, 10), "{what}");
    }
}

#[test]
fn an_area_that_is_not_there_yet_leaves_its_cells_to_the_others() {
    let last = area(EVENTS, vec![("size", 20u64.into()), ("from_columns", 80u64.into())]);
    let all = layouts(vec![(0, group("row", vec![area(FILE, vec![]), last], vec![]))]);
    assert_eq!(spots(&screen().solve(&all, 79, 5)), [(FILE, 0, 79, 0, 5)]);
    assert_eq!(
        spots(&screen().solve(&all, 80, 5)),
        [(FILE, 0, 59, 0, 5), (EVENTS, 60, 20, 0, 5)]
    );
}

#[test]
fn short_of_columns_areas_fold_from_the_last_one_and_the_one_with_the_keys_at_the_end() {
    let side = |id| {
        area(
            id,
            vec![
                ("size", 30u64.into()),
                ("min", 20u64.into()),
                ("folds", true.into()),
            ],
        )
    };
    let middle = area(FILE, vec![("min", 30u64.into())]);
    let all = layouts(vec![(0, group("row", vec![side(FILES), middle, side(EVENTS)], vec![]))]);
    let mut s = screen();
    // first they give up columns down to their least, then they close
    assert_eq!(spots(&s.solve(&all, 72, 5)).len(), 3);
    assert_eq!(strips(&s.solve(&all, 71, 5)), [EVENTS]);
    s.keys = Some(EVENTS);
    assert_eq!(strips(&s.solve(&all, 71, 5)), [FILES]);
    assert_eq!(strips(&s.solve(&all, 45, 5)), [FILES, EVENTS]);
    // no room even for the strips
    assert_eq!(spots(&s.solve(&all, 20, 5)), [(FILE, 0, 20, 0, 5)]);
}

#[test]
fn a_column_measures_its_content_first_and_drops_what_is_empty() {
    let head = area(EVENTS, vec![("size", "content".into())]);
    let column = group("column", vec![head, area(FILE, vec![])], vec![("divider", Value::Nil)]);
    let all = layouts(vec![(0, column)]);
    let mut s = screen();
    s.rows.insert(EVENTS, 3);
    assert_eq!(spots(&s.solve(&all, 40, 10)), [(EVENTS, 0, 40, 0, 3), (FILE, 0, 40, 3, 7)]);
    s.rows.insert(EVENTS, 0);
    assert_eq!(spots(&s.solve(&all, 40, 10)), [(FILE, 0, 40, 0, 10)]);
}

#[test]
fn what_the_user_made_of_a_size_stays_until_another_one_is_declared() {
    let tree = |columns: u64| {
        let side = vec![("size", columns.into()), ("folds", true.into())];
        layouts(vec![(0, group("row", vec![area(FILES, side), area(FILE, vec![])], vec![]))])
    };
    let mut s = screen();
    let placed = s.solve(&tree(30), 100, 5);
    let owner = placed.bars[0].owner.clone().unwrap();
    assert!(owner.drags && owner.folds && owner.before);
    s.changed.change(&owner.key, |held| held.size = Some(44));
    assert_eq!(spots(&s.solve(&tree(30), 100, 5))[0].2, 44);
    assert_eq!(spots(&s.solve(&tree(30), 120, 5))[0].2, 44);
    assert_eq!(spots(&s.solve(&tree(24), 100, 5))[0].2, 24);
    s.changed
        .change(&owner.key, |held| held.folded = Some(true));
    assert_eq!(strips(&s.solve(&tree(30), 100, 5)), [FILES]);
}

#[test]
fn a_layout_that_makes_no_sense_is_refused() {
    let wrong = [
        map(vec![("area", "files".into())]),
        map(vec![]),
        group("row", vec![area(FILES, vec![("size", "wide".into())])], vec![]),
        group("row", vec![area(FILES, vec![])], vec![("divider", "dotted".into())]),
    ];
    for tree in wrong {
        let list = Value::Array(vec![Value::Array(vec![0u64.into(), tree.clone()])]);
        assert!(Layouts::parse(&list).is_err(), "{tree}");
    }
    assert_eq!(Layouts::parse(&Value::Nil), Ok(None));
}

#[test]
fn no_window_is_too_small_for_a_layout() {
    let kids = |divider: &'static str| {
        let titled = vec![
            ("title", "Files".into()),
            ("size", 9u64.into()),
            ("folds", true.into()),
        ];
        let inner = vec![
            area(EVENTS, vec![("size", "content".into())]),
            area(FILE, titled),
        ];
        let inner = group("column", inner, vec![("divider", divider.into())]);
        let side = area(
            FILES,
            vec![
                ("size", 0.4.into()),
                ("min", 14u64.into()),
                ("folds", true.into()),
            ],
        );
        group("row", vec![side, inner], vec![("divider", divider.into())])
    };
    for divider in ["line", "drag"] {
        let all = layouts(vec![(0, kids(divider))]);
        for columns in 0..40 {
            for rows in 0..14 {
                let window = Rect::new(0, 0, columns, rows);
                let placed = screen().solve(&all, columns, rows);
                let rects = placed.areas.iter().flat_map(|p| [p.all, p.inner]);
                let mut rects = rects.chain(placed.bars.iter().map(|b| b.at));
                let out = rects.find(|r| !r.is_empty() && window.intersection(*r) != *r);
                assert_eq!(out, None, "{columns}x{rows}");
            }
        }
    }
}
