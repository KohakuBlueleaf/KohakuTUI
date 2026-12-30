# Components

Every component is a dataclass in `kohakutui` (also `kohakutui.ui`). Pass it to `add`; change
it later with `node.update(prop=value)`. Props left as `None` use the default. Containers
(`Stack`, `Frame`, `Cell`, `Scroll`, `Columns`, `Tabs`) take `children=[...]`.

Every node also takes `node.update(hidden=True)`: it and its children are not drawn, take no
focus and no keys, and keep their state (an input keeps its draft); `hidden=None` shows it again.
Inline, a hidden node that is sealed never reaches scrollback; an open one holds back what
follows it, as every open node does.

Every component takes `background`, a colour role, palette name or `#rrggbb` behind its whole
width: `Footer(left="…", background="surface")`. On a `Pane` it covers the column to its full
height. Text with a background of its own (a selection, a user message) keeps it. The roles
`surface` and `raised` are made for this; see [Layers](themes.md#layers).

![Panes, tabs and footer with a rule between them, and on a surface layer](images/components/layers.png)

Every component takes `key`, a name for `node.draw` and for its events, and `feed`, its data piece
by piece; see [Drawing](drawing.md).

`tone` props take a colour role (`muted`, `faint`, `accent`, `tool`, `agent`, `running`,
`attention`, `danger`, `ok`, …), a palette name or `#rrggbb`; see [Themes](themes.md).

## Layout

### `Stack`

A vertical container.

| Prop | Meaning |
| ---- | ------- |
| `title` | a bold line above the children |
| `gap` | blank lines between children |
| `align_labels` | the `Field`s directly in it share one label column, as wide as the longest label (at most half of the row) |
| `tab_order` | `"newest"`: tab enters the last child first, then the ones before it (the order inside each child stays) |

`Document` and the regions take `tab_order` too: with
`app.transcript.update(tab_order="newest")` one tab from the input reaches the newest form in
the transcript, however many older ones there are; a form in the live region, under the
transcript, comes before them.

### `Frame`

Children behind a left edge, under a rule with a title; the right side stays open, so text in it
can be selected and nothing has to line up at the right.

| Prop | Meaning |
| ---- | ------- |
| `title` | written into the rule (bold) |
| `note` | at the right end of the rule, such as the key that enters a form; left out where both do not fit |
| `tone`, `note_tone` | colours of the edge (default `border`) and the note (default `muted`) |
| `align_labels` | one label column for the `Field`s directly in it |
| `bar` | only a bar at the left, in `tone`, with the title above the children: a note, a quote |

![A form of loose controls, and the same form in a frame with one label column](images/components/frame.png)

### `Cell`

One transcript entry: an icon by role, an optional title row, children indented under it.

| Prop | Meaning |
| ---- | ------- |
| `role` | `system` (default), `user`, `assistant`, `tool`, `error`; picks the icon and colours. `user` cells (what the person typed) sit on a tinted band |
| `title` | the header text (bold) |
| `detail` | muted text after the title, such as a command's arguments |
| `status` | `running` (spinner), `ok`, `error`, `interrupted`, `waiting…`, or free text shown after the title |
| `icon` | overrides the role's icon |
| `tone` | colour of the icon and title |
| `trailer` | a muted line printed when the cell seals, such as a duration |
| `collapsed`, `summary` | fold to the header and `summary` until opened (ctrl+o, click, keyboard); an empty `summary` leaves the header alone |
| `stream_flush` | let a streaming `Markdown` last child reach scrollback line by line before sealing |
| `batch` | group child cells: invisible below `batch` children, from there one "N `title`" header ("N items" untitled) with the names of its members, or with its `summary` in place of the names |

### `Scroll`

Children seen through a window of `height` rows, following the end until scrolled.

| Prop | Meaning |
| ---- | ------- |
| `height` | visible rows (0: all) |
| `title` | a bold line above |
| `keys` | `{"s": "stop"}`: pressing a key selects that action (`select` with the action as value) |
| `top` | open it at the first line, for a text to read |
| `dock` | `"input"` to use it as a dialog at the input box |

↑↓, pgup/pgdn and home/end scroll it as a dialog; in full screen the wheel scrolls a box in the
transcript, an area or a pane, and what is around it once the box is at its end.

### `Columns`

Children side by side.

| Prop | Meaning |
| ---- | ------- |
| `count` | columns per row, equal widths; further children start a new row (0: all in one row) |
| `gap` | blank columns between them |
| `min_width` | narrower than this, the columns stack instead |
| `pack` | each child at its own width, wrapping when the row is full (a row of badges or buttons) |
| `rule` | a thin line between the columns |

### `Tabs`

A row of `labels` over its children, one pane each; only pane `active` is drawn, and controls
in a closed pane cannot take focus. Focused, ←/→ switch; in full screen a click on a label
does. Each switch emits `change` with the new index.

### `Divider`

A horizontal rule; `label` is written into it, or with `heading=True` stands before it in bold.

## Text

### `Text`

Wrapped text in one style. `value`, `tone`, `bold`, `dim`, `italic`; `append` adds text. With
`link="https://…"` the whole text is a hyperlink (see [Links](#links)).

`spans` gives runs with a style each, drawn instead of `value`: strings, or `{"text", "tone",
"bold", "italic", "dim", "link", "background"}`. `hang` indents every row after the first, so a
long entry stays clear of its mark. `code=True` wraps every line as one of code or of a diff:
its later rows stand a little further in than the line itself.

```python
Text(spans=[{"text": "✓ ", "tone": "ok"}, "Create the branch", {"text": "  main", "tone": "muted"}], hang=2)
Text("+    total = sum(prices)", tone="ok", code=True)
Text(spans=[{"text": " live ", "tone": "ok", "background": "raised"}])
```

Text wraps at spaces and between wide characters. In Chinese and Japanese text no row starts with
closing punctuation (，。」…) or ends with an opening bracket (「（).

### `Markdown`

Markdown with headings, lists, tables, code blocks, quotes and inline styles. `source` sets it;
with `streaming=True`, `append` streams source in and only finished blocks are laid out as
final. `[name](url)` shows `name` as a hyperlink, and bare `http(s)://` URLs in prose are
links too (not in code). The cells of a table wrap when it is wider than the terminal,
and its rows then stand apart; `:--:` and `---:` set the text of a column in its middle or at its
right. A line of code that wraps goes on a little further in than it starts.

### Links

Links are OSC 8 hyperlinks: the text is shown, the URL travels with it, and the terminal opens
it (ctrl+click or cmd+click in most terminals). A link wrapped over several lines stays one
link. In full screen the mouse is the app's, so a click on a link sends a `link` event with
its `url`, and the app opens http, https and mailto URLs in the browser (`App(open_links=False)`
turns that off; handle `link` yourself instead). `app.open_url(url)` opens one from a button.

Only http, https, mailto and file URLs become links; anything else, or a URL with control
characters, stays text with the URL written after it. `App(links="text")` writes every link as
`name (url)`, for terminals or multiplexers that drop OSC 8 (tmux without its `hyperlinks`
feature); plain output does that by itself.

### `Code`

Monospace text behind a gutter. `value`, `lang` (keywords bold and comments muted, for common
languages), `max_lines` (keep only the tail).

### `Log`

A scrolling log: `\n` ends a line, `\r` rewrites the current one (progress output works).
`title`, `max_lines`, `height`.

### `KV`

Aligned label/value rows from `fields=[{"label", "value"}]` or a dict.

### `Table`

| Prop | Meaning |
| ---- | ------- |
| `columns` | keys, or `{"key", "label", "align"}`; `align` `"right"` for numbers |
| `rows` | lists, or dicts keyed by column key; `append` adds rows |
| `max_rows` | only the last ones |
| `borders` | `False`: blanks between the columns |
| `sortable` | the header takes the keys: ←/→ move over the names, enter or a click sends `select` with the column's key; the app sorts the rows |
| `sorted` | `{"key", "desc"}`: marks that column ▴ or ▾ |

Where the columns do not fit, the widest one is cut first.

## Status

### `Status`

A spinner with a label and the elapsed time. `label`, `spinner`, `tone`.

### `Progress`

A bar with value/total, rate and ETA. `value`, `total`, `label`, `unit`, `tone`; `append(n)` sets
the value. With `still=True` it is a share rather than work under way: no rate or ETA, and a line
of at most 40 columns.

### `Sparkline`

A one-line chart of recent values. `label`, `values`, `max_points`, `digits`; `append` takes a
number or a list, and NaN leaves a gap.

### `Chart`

A multi-row line chart over the whole run, downsampled to the width. `label`, `height`, `unit`,
`digits`, `y_min`, `y_max`, `max_points`. `append` takes a number or a list (one series named
after `label`), or a dict such as `{"loss": 0.41, "ema": 0.43}` to feed several series at once;
NaN leaves a gap.

| Prop | Meaning |
| ---- | ------- |
| `mode` | `"area"`: what is under each line filled, read from zero unless `y_min` says else. `"scatter"`: points instead of lines; `append` takes `[x, y]`, a list of them, or `{"series": points}`, and `max_points` drops the oldest |
| `labels` | written along the x axis at even steps, instead of the first and last step; one without room is left out |
| `end_labels` | each series' name and last value at the end of its line instead of in the legend, while that leaves the plot half of the width |
| `colors` | `"theme"` (sapphire, amber, sage, coral, taaffeite, aquamarine) or a list of tones, one per series; default: the terminal's own colours |

![A line chart with a legend, and with theme colours, end labels and x labels](images/components/chart.png)

### `Bars`

Horizontal bars in eighth-of-a-cell steps, one row per label; the bar room is capped at 48
cells, so wide terminals do not stretch them.

| Prop | Meaning |
| ---- | ------- |
| `labels` | one per row |
| `series` | `[{"name", "data"}]`; with several, each label gets one row per series and a legend |
| `stacked` | the series as coloured segments of one bar per label |
| `max` | the full length (a gauge, shown as `value / max`); otherwise the longest bar fills |
| `percent` | write each value as its share of the total, drawn against the total (a pie) |
| `digits` | decimals; none for whole numbers, else two |
| `gap` | blank rows between one label and the next |
| `colors` | as in `Chart` |

![Bars of two series, and the same with a gap and theme colours](images/components/bars.png)

### `Heatmap`

A grid of numbers, each cell shaded by where its value lies between the lowest and the highest.
In the `terminal` scheme, which has no shades, a block glyph (`░▒▓█`) carries the level.

| Prop | Meaning |
| ---- | ------- |
| `columns`, `rows` | the names along the top and the left |
| `values` | one list per row; `None` leaves the cell empty |
| `min`, `max` | the ends of the shading, instead of the lowest and highest value |
| `digits` | decimals; none for whole numbers, else two |
| `show_values` | `False` draws the shades alone; so does a width with no room for the values |
| `tone` | the colour of the highest value (default `accent`) |

![A table of numbers, and the same numbers as a heatmap](images/components/heatmap.png)

### `Image`

A picture: a real one in a terminal that shows those (see [Terminals](terminals.md)), else half
blocks, two pixels to a cell. In full screen it scrolls and is covered like text; inline it goes
into the scrollback.

```python
app.transcript.add(ktui.Image.from_file("plot.png", width=60, alt="loss", caption=True))
```

| Prop | Meaning |
| ---- | ------- |
| `png` | the bytes of a PNG file |
| `pixels` | rows of `"#rrggbb"` (`""` transparent) for the half blocks; made of `png` when left out |
| `width` | the most columns it takes (default 64, or one per pixel of `pixels`); less where there is less room |
| `alt` | stands in where nothing can be drawn |
| `caption` | `True` writes `alt` under the picture |

`Image.from_file` takes a path, bytes or a file object. PNG needs nothing else; other formats need
Pillow.

## Input and status rows

### `Composer`

The input box: multi-line editing, history (↑↓), a `/` command popup, paste detection.

| Prop | Meaning |
| ---- | ------- |
| `placeholder` | shown while empty |
| `boxed` | draw it in a rounded box |
| `commands` | `[{"name", "desc"}]` for the `/` popup |
| `history` | previous entries |
| `rich_submit` | submit `{"text", "now"}`: `now` is true for ctrl+enter or ctrl+s |
| `triggers` | `["@"]`: a word starting with one sends `change` `{"complete": {"trigger", "query"}}` |
| `suggestions` | the answer to it, `[{"label", "value", "detail"}]`, listed under the text |
| `gives_way` | set together with `value`: a message you suggest, which stands selected. Enter sends it, the first letter or paste takes its place, backspace empties it, any other key makes it the user's own text |
| `report_enter` | enter with nothing written, which submits nothing, sends `change` `{"enter": "empty"}` |
| `value` | set the text (and leave the history: ↑ starts at the newest entry again) |
| `title`, `title_right` | text in the box's top edge, at its left and right; the right one is left out where both do not fit |

![A boxed input with a status line under it, and with both in its border](images/components/composer.png)

Keys: enter submits; shift+enter, alt+enter, ctrl+j or `\` before enter insert a newline. In a
list under the text ↑↓ move, tab or enter takes the entry, and esc closes it and sends `change`
`{"dismissed": "suggestions"}`, or `"commands"` for the list of the commands.

Every text input takes the editing keys of a shell; a key the app binds is the app's.

| Key | Does |
| --- | ---- |
| ctrl+a / ctrl+e, home / end | start / end of the line |
| ctrl+←/→, alt+←/→, alt+b / alt+f | one word back / on |
| ctrl+w | delete back to the space before |
| alt+backspace, ctrl+backspace | delete the word before |
| alt+d, ctrl+del | delete the word after |
| ctrl+u / ctrl+k | delete to the start / end of the line |
| ctrl+y | insert what one of these deleted last |
| ctrl+_ (ctrl+z on Windows) | undo |

A long paste shows as one short token and is sent whole, also from a console that sends a paste as
keys.

### `Button`

One focusable line (↓ from the composer reaches it). `label`, `value`, `hint`,
`focused_hint`. With `segments=[{"label", "value"}]` it is several buttons in a row: ←/→ choose
one while focused, and `select` carries that segment's value and index. `tone` colours what is
not focused; `separator` stands between segments, and with one the row keeps its widths while it
is focused.

### `Field`

One form control, focusable inside the transcript: tab enters it, ↓↑ move between controls,
esc hands the keys back. Each edit emits one `change` with the new value.

| Prop | Meaning |
| ---- | ------- |
| `control` | `slider`, `number`, `radio`, `select`, `checkbox`, `toggle`, `rating`, `text`, `date` (typed, like `text`) |
| `label` | shown before the control |
| `value` | the current value |
| `options` | `[{"label", "value"}]` (or strings) for `radio` and `select` |
| `min`, `max`, `step` | for `slider` and `number` (←/→ step; shift+→ steps by ten) |
| `placeholder` | for an empty `text` |
| `disabled` | draw it without taking focus |

Typing into a `number` replaces its value; a focused `text` field draws a caret.

### `Footer`

One status line: `left` and `right` text.

### `Hints`

One line of the keys that work now, each with its word, from the table of
[commands](commands.md); as many as fit, whole.

| Prop | Meaning |
| ---- | ------- |
| `right` | the names of the commands that stand at the right end, which has a third of the line and up to half where there is room; `True`: all of them |
| `keep` | the names of those that go last when there is too little room |
| `look` | `"plain"` writes the keys as their words, not bold |

## Full-screen chrome

Drawn in full screen only, so an inline app can build them and lose nothing.

### `Pane`

A side column under `app.panels`: `side` `"left"` or `"right"`, `width` columns (at least
`min`), `title`, `collapsed` to a one-column strip, `hidden` not laid out at all (its
content hidden too). Children stack inside; the wheel scrolls
it, a tree or a box under the pointer first. With a title, a click on the title row (◂ / ▸) collapses it. The user drags its divider, double-clicks the divider to collapse it, clicks the strip
to open it, and, with keys inside it, moves the divider with alt+←/→. Each change is a `pane`
event (`id`, `width`, `collapsed`) for the app to remember. When the main pane would get
narrower than 30 columns, panes collapse for that frame (right ones first). Panes take the
full height; the transcript, toasts, live rows and the bottom region (input, footer) share
the column between them, and the row above the input is kept for the live rows, so a
spinner coming and going does not move the transcript.

```python
rail = app.panels.add(Pane(side="left", width=24, title="Agents"))
tree = rail.add(Tree(items=[{"label": "root", "value": "root"}]))
```

### `TabStrip`

A row of tabs, usually in `app.head` (full width, above the panes): `tabs` as `[{"label", "value", "dot", "badge",
"closable"}]` (`dot` a tone for a status dot, `badge` a count), `active` the index. Click or
←/→ selects (`select` with the value), a middle click or ctrl+w on a closable tab closes it
(`close` with the value as the reason). A strip wider than its row scrolls by whole tabs
behind `‹` / `›`. With `look="page"` the active tab takes the page's own background, so on a
`background="surface"` strip it joins the page below, and the selection colours show only
while the strip has the keys.

### `Tree`

An outline: `items` as `[{"label", "value", "detail", "note", "icon", "tone", "open", "children"}]`.
↑↓ move, → opens, ← closes or steps out, enter or a click selects (`select` with the value),
a click on ▸ toggles. `children: True` (no list) can open and sends `change` with
`{"expand": value}` so the app can fill it in. `height` keeps that many rows: the wheel
scrolls them in full screen and leaves the cursor where it is, a key brings its row back.
`selected` moves the cursor to a value. When `items` change, the cursor stays on its item.
`detail` follows the label, `note` stands at the right end of the row. `node.reveal()` scrolls to
the row the cursor is on.

| Prop | Meaning |
| ---- | ------- |
| `report_cursor` | `change` with `{"cursor": value}` when the user moves to another item, at most once per frame, so a detail beside the tree can follow |
| `keys` | `{"s": "stop"}`: pressing the character sends `change` with `{"key": "stop", "value": value}` |
| `detail_align` | `"right"` puts the details at the right edge; a label without room for it is cut |
| `label_min` | rows are cut to their width with "…": the detail first, then the note; this many cells of a label stay (10 when an item has a note) |
| `cursor_mark` | a glyph (`"›"`) before the item the cursor is on, also while the tree does not have the keys |
| `icon_tone` (on an item) | colours the icon alone; `tone` colours icon and label |

![A tree with details after the labels, and at the right edge with a cursor mark](images/components/tree.png)

### `Matrix`

Who belongs to what, such as the members of channels: `columns` crossed by `rows`, each row's
cells joined by a line. ↑↓←→ move over the cells, the rows' names and the columns' names; home
and end go to the row's name and its last column. Enter, or a click where the cursor already is,
sends `select` with `{"row": value, "column": value}`; the one the cursor is not on (on a name)
is `None`. When there are more columns than fit, they scroll sideways with the cursor and the
head row says how many are out of view.

| Prop | Meaning |
| ---- | ------- |
| `columns`, `rows` | strings, or `{"label", "value", "detail", "icon", "tone", "icon_tone"}`; a column's `detail` is below its name (one row per line), a row's at the right end when there is room. A row's line and cells take its `tone`, else its `icon_tone`, else the accent |
| `cells` (on a row) | `{column value: glyph}`, such as `{"coder": "●"}` |
| `line` (on a row) | what joins its cells, default `━` |
| `selected` | `{"row", "column"}`: moves the cursor; when rows or columns change it stays on its own |
| `gap` | lines between rows, default 1 |
| `report_cursor` | `change` with `{"cursor": {"row", "column"}}`, at most once per frame |
| `keys` | `{"d": "remove"}`: `change` with `{"key": "remove", "row": …, "column": …}` |

![Channel members as a table, and as a matrix](images/components/matrix.png)

### Follow and focus

Scrolled up, the full-screen transcript stays where it is while messages arrive below, and
the "↓ N new" line counts them (ctrl+end goes back to following). The last user message
above the view stays on its top row. A control that gets the keys, or the row a key moves to in
a list, comes into view, in the document and in panes. F6 / shift+F6 move the keys between areas: the
document, the head row, each open pane and the bottom, or the areas of the [layout](layout.md).

## Dialogs

`Picker`, `Prompt`, `Confirm`, `Card` and `Scroll` are dialogs when added to `app.overlays` or
shown with `app.run_dialog(spec)`; see [Dialogs and input](dialogs.md) for their props.
