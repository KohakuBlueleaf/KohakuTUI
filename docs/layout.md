# Layout

In full screen a window is divided into **areas**: parts with a name, each with content of its
own that scrolls, finds, selects, folds and takes the keys by itself. `app.layout` says where they
are; `app.area(name)` is the node to put something into.

```python
import kohakutui as ktui
from kohakutui import Area, Column, Hints, Row

app = ktui.App(mode="fullscreen")
talk = Column(
    Area("transcript"),
    Area("live", height="content"),
    Area("bottom", height="content"),
    divider=None,
)
app.layout = {
    0: talk,
    100: Row(Area("chats", title="Chats", width=24, min=14, folds=True), talk),
}
chats = app.area("chats").add(ktui.Tree(items=[...]))
```

`transcript`, `live`, `bottom` and `head` are the regions `app.transcript`, `app.live` and so on;
every other name is an area of your own. Whole programs are in [`../examples/`](../examples/).

## Rows and columns

| | |
| - | - |
| `Row(…)` | its parts side by side |
| `Column(…)` | its parts one above the other |
| `OneOf(…)` | one of its parts, which fills it: the one that had the keys last, at first the first. `app.area(name).focus()` turns to another |
| `Area(name)` | an area. `title` stands in the line above it, or on its first row; `follow=True` keeps it at its end while content is added (left out, only the transcript does); `gap` is the blank rows between its children; `aside=True` is for one beside what is read, such as a list |
| `CHAT` | the screen there is without a layout; it may be a part of another |

They go into each other. The size of a part is along the row or column it is in:

| | |
| - | - |
| `width=24` | columns, in a `Row`; in a `Column` it is `height`, in rows |
| `width=0.3` | a part of the whole |
| `width="content"` | as large as what is in it |
| `share=2` | twice as much of what is left as one with `share=1`, which is what a part without a size has |
| `min`, `max` | limits: `min` in cells, `max` in cells (`64`) or a part (`0.5`), or both: `max=(0.5, 64)` |
| `from_columns`, `from_rows` | it is only there in a window at least that large |

A dict gives a layout by the columns of the window: the one with the largest number that fits. A
resize goes from one to the other without the program. A layout that cannot be (an area in it
twice, a `width` inside a `Column`) is a `ValueError` when it is set.

## Dividers and folding

Between the parts of a `Row` or `Column` is a line. Beside a part with a `width` or `height` in
cells or a part of the whole it can be dragged; `divider="line"` is a line that cannot, `divider=None`
no line at all. With the keys in an area, alt+←/→ moves its divider.

With `folds=True` an area can be closed to a strip: a double click on its divider, or the mark in
its title, closes it, a click on the strip opens it. When the window is too small for every `min`,
the areas that fold close by themselves, the last one first and the one with the keys at the end.
`folded=True` starts it closed.

## What stays

The content belongs to the name and not to the place: another layout, or another entry of the
dict, keeps how far an area is scrolled, its caret, its folds and which area has the keys. A size the
user dragged stays until a layout says another one for that name. An area that is in no layout goes on
taking content and is shown when it is in one again.

An area costs what is on screen of it, however much it holds, as the transcript does. F6, shift+F6
and a click move the keys from area to area; ctrl+f, ctrl+home, ctrl+end and pgup act on the one that
has them. With the keys in an area that is `aside`, they act on what it stands beside.

## Areas from code

```python
detail = app.area("detail")
detail.draw(what_it_shows_now())    # or add(), as on every node
detail.focus()                      # the keys; it opens when it is folded
detail.show(document)               # a document in it; None: its own content again
detail.scroll_to(top=True)
detail.fold()                       # closes it; fold(False) opens it
detail.columns, detail.rows, detail.shown, detail.folded
```

When an area gets another size, or comes, goes or folds, the event `area` says so, with `name`,
`columns`, `rows`, `shown`, `folded` and `by_user` (it was dragged or folded by hand). Text wraps by
itself; the event is for what a program computes from the size, and for keeping what the user
chose: `width` and `height` are the size as a layout takes it, 0 while it is folded or not shown.

Inline there are no areas: `transcript`, `live` and `bottom` are shown as without a layout.
