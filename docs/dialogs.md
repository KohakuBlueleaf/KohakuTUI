# Dialogs and input

## Showing a dialog

The quick forms block until answered and return the answer, or `None` for cancelled (esc),
stopped or timed out:

```python
model = app.choose("Model", ["gpt", "claude", "gemini"])
name = app.ask("Project name?", placeholder="my-app")
ok = app.confirm("Delete the build folder?", default=False)
action = app.card("Deploy", "Push **v1.2** to production?", ["Deploy", "Cancel"])
```

Each has an async twin (`achoose`, `aask`, `aconfirm`, `acard`). For full control, build the
spec yourself:

```python
answer = app.run_dialog(ktui.Picker(items=items, sidebar=True, dock="input"))
answer = await app.run_dialog_async(spec, on_open=lambda node: ...)
```

`on_open` receives the dialog's node while it is open, so a live dialog (a log that follows a
running job) can keep changing. What it changes at once, also elsewhere on the screen, is in the
first frame with the dialog. Blocking forms must not run on the event pump thread (inside an
`@app.on` callback); use the async forms there, or another thread.

## Dialogs never trap

- `dock="input"` draws the dialog where the input box is, in both modes, so the eyes stay where
  the user just typed; esc gives the input back. Without it, an inline dialog sits above the
  input and a full-screen one is a centred box.
- A docked dialog may leave to a node above it what it is about: the command it asks to run, in a
  cell in `app.live`. `about="command: rm -rf build", about_node=cell.id` keeps that in sight: in
  every frame in which the node does not begin in sight (a terminal of few rows, one that was just
  made smaller, a page that is scrolled past it, the other mode) the text stands in the upper line
  of the box, cut in its middle where it is too long. Without `about_node` it always stands there.
  Give the node that begins with it, and change both in one `app.batch()`.
- With a non-docked dialog open, typed characters still reach the composer. Tab or esc after
  typing returns the keys to the dialog.
- esc closes a dialog with reason `escape`; the program decides what that means (hide a question
  until later, cancel a choice).
- A key, a paste or a click that came before the dialog was drawn goes to what was on the screen
  then. A dialog that comes within 0.15 s after another one went takes the place of that.
- A program that is busy hears of an answer late. What is pressed after esc, or another `close`,
  goes to what lies under the dialog at once. After any other answer a second dialog may follow,
  so what is pressed until the program has heard of it is lost: a key pasted for the second one
  never lands in the input. Say `followed=False` where nothing follows; then it goes to what lies
  under the dialog too.

In full screen a mouse press away from the dialog closes it (a `close` event with reason
`escape`, as esc gives) and then reaches what it landed on, so a click on another list entry
or a tab is never swallowed by an open prompt or picker.

## Dialogs the user did not ask for

A dialog takes the keys when it opens. For one that arrives on its own (an approval from a
running agent, a question from another task) that would hand it whatever the user is typing, so
open it with `grab=False`:

```python
answer = await app.run_dialog_async(
    ktui.Card(title="Run rm -rf build?", actions=["allow", "deny"], default="deny", dock="input"),
    grab=False,
)
```

- It is announced above the input (`! 1 waiting · f2 to answer`, then the oldest one, muted) and
  takes no keys: typing, pastes, held keys and keys already on their way stay with the input.
- The answer key (`App(answer_key="f2")`) opens the oldest one; from that key on it has the
  keys, like any dialog. Give the safe answer as `default`: enter gives it.
- esc puts it back among the waiting ones, behind the others, instead of closing it.
- When it is answered the keys return to the input and its draft. The next one is announced, and
  the answer key opens it only once it has been on screen for 0.4 s, so a repeated or held
  key never answers something unread.
- A dialog the user opened keeps the keys; the announcement then says "after this dialog".

A binding on the same key wins over `answer_key`.

A dialog that opens by itself after another one was answered (the next approval of a row) may
take the keys at once with `settle=0.3`: what is pressed while it has been on screen for less
than that is lost, so the key meant for the one before never answers it. ctrl+c still interrupts.

## Picker

A fuzzy-filtered list.

| Prop | Meaning |
| ---- | ------- |
| `items` | strings, or `{"label", "value", "detail", "group", "current", "available", "checked", "choices", "chosen"}` |
| `title`, `placeholder` | heading and filter hint; a blank hint, for a list of a few items, leaves the filter's row out until something is typed |
| `max_visible` | entries shown at once; fewer where the screen is too low for them |
| `sidebar` | `group`s become a section column on the left (a tab row when narrow) |
| `section` | open on this section |
| `compare` | choices to weigh against each other: as many as can be are in sight at once, see below |
| `multi` | ☐/☑ rows: space ticks, the answer is the list of ticked values (the highlighted one when none is) |
| `back` | ← with nothing to its left closes with reason `back`, for nested pickers |
| `esc` | what the hint says esc does, instead of "cancel", such as `"later"` for a question that stays open |
| `dock` | `"input"` |
| `report_filter` | `change` with `{"filter": text}` as the user types, for items the app looks up; new `items` leave the highlight on its item while something is typed |

The `detail` stands beside the label, cut where the row ends. The highlighted item shows a longer
one in full, wrapped below its row (at most 8 lines). The list keeps the rows for the longest, and
what the highlighted item leaves of them goes to the first others that are cut.

With `compare` every item shows its `detail` in full, on the rows below it, where there are enough.
Where there are too few, the items stand side by side if all of them are whole that way, and ←/→
move between them too. Else there are rows around the highlighted item, which is whole while another
one is in sight, and the hint says which ones these are ("2–4 of 6"). A text that is cut keeps its
beginning and its end. `compare` may change while the list is open; it does nothing for a list with
groups, `choices`, `more` or `back`.

Items with `choices=[["reasoning", ["low", "high"]], ["speed", ["normal", "fast"]]]` show option
chips; selecting one answers `{"value": ..., "choices": {"reasoning": "high", "speed": "fast"}}`.
`current` marks the item it opens on, with ✓; `available: false` greys an item out.

**Keys work on one focused area at a time.** A picker has up to three areas: the *sections*
(sidebar), the *list*, and the highlighted row's *options*. The focused area is tinted and its
selected element is a solid bar; the hint line names only that area's keys.

| Key | Does |
| --- | ---- |
| ←/→, tab / shift+tab | move the focus across sections, list and options (inside options, ←/→ first step across the option groups) |
| ↑↓ | act on the focused area: next section, next item, next value |
| pgup/pgdn | page the list |
| enter | select, from any area |
| typing, editing keys | filter; the focus goes to the list. While filtering, the sidebar counts matches per section |
| space | tick a row (`multi`) |
| esc | cancel |

An item is also found by its `words`, which are not shown: each typed word may stand anywhere in
them. An item with `more="rename, delete"` offers that on →, which answers `{"value": ..., "more":
True}`.

## Prompt

A question with a text answer. `question`, `placeholder`, `value` (prefill), `multiline`
(alt+enter for a newline), `secret` (shown as •, answered as typed), `esc` (as for a picker), `dock`.
With `report_draft` it sends `change` with `{"draft": text}` whenever the text changes, so that
the app still has what was typed when the dialog is closed; `value` puts it back.
With `marked` the `value` stands selected, for a name or a number that is mostly replaced: typing or
pasting takes its place, backspace empties it, and an arrow key goes into it to change it.

## Confirm

Yes or no; submits a bool. `question`, `default`, `yes`, `no` (labels), `dock`.

## Card

A titled Markdown body with buttons. `title`, `body`, `actions` (strings or `{"id", "label"}`),
`default` (the id highlighted at first), `back`, `dock`. ←/→, ↑↓ and tab move between the buttons;
enter, a button's digit or a click chooses; the answer is the action's id. With `words=True`
it also takes an answer in words: typing or pasting opens a line in place of the buttons, and
enter answers with its text; each `change` event carries `{"draft": text}`, `esc` says in its
hint what esc does, and with nothing left in the line the buttons are back.

## Scroll as a dialog

A `Scroll` with `dock="input"` is a read-only view (a log, a trace) with action keys:

```python
answer = app.run_dialog(ktui.Scroll(
    title="npm run dev", height=15, keys={"s": "stop", "b": "background"}, dock="input",
    children=[ktui.Log()],
))
```

↑↓, pgup/pgdn and home/end scroll it; a mapped key answers with its action; esc closes it.

## Built-in keys

Once an app has [commands](commands.md), f1 shows all keys and ctrl+k all commands, and the user can
change those of the engine too.

| Key | Does |
| --- | ---- |
| f2 (`answer_key`) | opens the oldest dialog that arrived unasked |
| ctrl+t | inline ↔ full screen |
| ctrl+l | draw the screen again |
| ctrl+z (not on Windows) | back to the shell; `fg` continues the app |
| ctrl+o | open every folded cell; from inline, a full-screen expanded view and back on the next ctrl+o |
| ctrl+c | depends on `interrupt=` (see [Getting started](getting-started.md#ctrlc)) |
| esc | closes the top dialog; with none open, an `action` event named `escape` |
| ↓ from the composer | steps onto a button row under it; ↑ back |
| pgup/pgdn, ctrl+home/ctrl+end | scroll the full-screen transcript, jump to its top or back to following its end |
| ctrl+↑ (full screen) | keyboard navigation over messages with keys of their own, foldable headers and forms: ↑↓ or j/k move, enter or space folds or enters the form, esc leaves |
| mouse (full screen) | wheel scrolls (a scroll box, or a tree or picker with more rows than it shows, under the pointer first), click toggles a header, hover highlights it, drag, double- and triple-click select and copy (a click acts on release) |
| `ctrl+c` / `esc` with text selected (full screen) | copies it once more and ends the selection / only ends it |
| F6 / shift+F6 (full screen) | move the keys to the next / previous area: document, head row, panes, bottom |
| esc / click on the input (full screen) | with the keys in the head row or a pane, gives them back to the input |
| alt+←/→ (full screen, keys in a pane or an area) | move its divider |
| divider of a pane or an area (full screen) | drag resizes, double-click collapses, a click on a collapsed strip opens it |

`app.bind("ctrl+b", "jobs")` turns a chord into an `action` event named `jobs`;
`app.unbind(chord)` removes it.
