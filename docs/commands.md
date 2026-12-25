# Commands

What the user can do stands in one table. The keys, the last line, the help page and the list one
can search are made from it.

```python
from kohakutui import Command, Hints

app.flags["busy"] = False
app.commands.add(
    Command("stop", "Stop the answer", "esc", when="busy and empty", hint="stop", run=stop),
    Command("rename", "Give the chat another name", "r", where="chats", hint="rename", run=rename),
    Command("quit", "Leave", "ctrl+q", run=app.stop),
)
app.bottom.add(Hints())
```

| | |
| - | - |
| `name` | what code calls it |
| `title` | what the help page calls it |
| `keys` | a chord (`"ctrl+s"`), a sequence (`"esc esc"`), or several of them in a tuple |
| `where` | the [area](layout.md) that must have the keys, or several |
| `when` | a condition over flags |
| `hint` | the word beside its key in `Hints()`, while it is valid; or a word for each condition, the first that holds: `{"busy": "queue", "not empty": "send"}` |
| `label` | how its key is written, when not as in `keys`. With a `label` and no `keys` a command stands for what a control does by itself: `Command("pick", "Pick a row", label="↑↓", hint="pick")` is in the last line and on the help page |
| `run` | called without arguments on the event pump thread; the event `action` with the `name` comes in any case |

`run` must not wait for the user: a dialog that is asked from it goes on a thread of its own, or
through the `a`-prefixed forms.

## When a command is valid

`when` is made of flags with `and`, `or`, `not` and brackets. The program sets its own with
`app.flags["busy"] = True`, or several with `app.flags.update(busy=True, saved=False)`. The engine
has these:

| Flag | |
| - | - |
| `writing` | an input has the keys |
| `empty` | and nothing is written in it |
| `dialog` | a dialog has the keys |
| `selection` | text is selected |
| `fullscreen` | |

The engine decides when the key is pressed, so no line shows a key that does nothing. A flag that
neither the program nor the engine has is a `ValueError` when the command is added: give yours a
value first.

When several commands have the key, the user's own choice comes first, then a command of the area that
has the keys, then one with a condition. So "send" with `when="not busy"` and "queue" with
`when="busy"` share enter. The same key at the same place under the same condition twice is a
`ValueError`.

A plain letter is never taken from a field the user writes in. While a dialog is open, its own keys
come first; a command with `dialog` in its `when` is asked before it.

## Help, and other keys

As soon as there is a command, F1 opens a page with every key and ctrl+k a list of what can be done
now, to be searched and run. The engine's own keys are on the page as well. Enter on a row takes a
new key for it, backspace gives it its own back.

```python
@app.on("keys_changed")
def _(ev):
    save(ev.keys)                              # {"stop": ["ctrl+x"], "ui.find": ["ctrl+g"]}

app.commands.rebind(load())                    # at the start
```

When the user takes a key that another command has, theirs wins, and the page marks both.

| | |
| - | - |
| `app.commands.help = False` | no help page; F1 is free |
| `app.commands.palette = False` | no list; ctrl+k is free |
| `app.commands.changeable = False` | the page only shows the keys |
| `app.commands.run(name)` | does it as if its key were pressed, also the engine's (`"ui.find"`) |
| `app.commands.set(*commands)` | these are the whole table now, in this order; the same table again costs nothing, so it can be made anew whenever something in it may have changed, such as the language |
| `app.commands.keys_of(name)`, `.changed`, `.remove(name)` | |

The engine's commands are `ui.find`, `ui.beginning`, `ui.end`, `ui.pick`, `ui.expand`, `ui.next_area`,
`ui.previous_area`, `ui.answer`, `ui.fullscreen`, `ui.redraw`, `ui.suspend` (not on Windows),
`ui.help` and `ui.commands`; their keys are in [Built-in keys](dialogs.md#built-in-keys). The words
of both pages and the titles of these commands are in `WORDS`; see [Languages](languages.md).

`app.bind(chord, name)` gives one key without a table: an `action` event with the name.
