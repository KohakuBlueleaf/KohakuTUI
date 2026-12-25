# Terminals

At the start the engine asks the terminal, once, what it can do. An app reads the answers from
`app.terminal`; without reading them it already gets what follows from them.

```python
app = ktui.App(theme="auto").start()
print(app.terminal)
# Terminal(name='kitty(0.41.1)', background='#fafafa', light=True, keyboard=True,
#          pictures='kitty', cell=(9, 18), wide_lines=False)
```

| Field | Meaning | What the engine does with it |
| ----- | ------- | ---------------------------- |
| `background`, `light` | the colour behind the text, and whether it is a light one | `theme="auto"` takes `kohaku-light` or `kohaku-dark` |
| `keyboard` | shift+enter, ctrl+enter and enter are told apart | shift+enter is a new line in a `Composer` and can be bound |
| `pictures` | `"kitty"`, `"iterm2"`, `"sixel"` or None | an `Image` is a real picture instead of half blocks |
| `cell` | width and height of a cell in pixels | the size of a picture |
| `wide_lines` | line characters take two columns, as with some East Asian settings | lines, dots and arrows are written with characters one column wide |
| `name` | what the terminal calls itself | |

A question that is not answered means "no": the app starts after one second at most, with half
blocks and the dark theme. An answer that comes later than that does not reach the input. Nothing is
asked where `TERM` is empty, `dumb` or `linux`.

## What is known of which terminal

| Terminal | Pictures | shift+enter |
| -------- | -------- | ----------- |
| kitty from 0.28, Ghostty | kitty's | yes |
| iTerm2, WezTerm | iTerm2's | if the terminal has kitty's keyboard protocol switched on |
| Windows Terminal, foot, xterm (`-ti vt340`), others with sixels | sixels | on Unix, where the terminal has kitty's keyboard protocol |
| tmux | half blocks | with the settings below |
| GNU screen, the old Windows console, Terminal of macOS | half blocks | no |

Where shift+enter is not told from enter, alt+enter and ctrl+j make a new line everywhere.

### tmux

tmux 3.5 and newer passes the keys on with two lines in `~/.tmux.conf`, in a terminal that sends
them the way xterm does. kitty does not: inside tmux, shift+enter is enter there.

```
set -s extended-keys on
set -s extended-keys-format csi-u
```

## Deciding it yourself

| Setting | Effect |
| ------- | ------ |
| `App(pictures="blocks")` | half blocks everywhere; `"kitty"`, `"iterm2"` and `"sixel"` ask for one way |
| `KOHAKUTUI_PICTURES` | the same by the user, for an app that leaves `pictures` at `"auto"` |
| `KOHAKUTUI_ASK=never` | the terminal is asked nothing |

## In tests

The emulated terminal says what the test tells it, and nothing without:

```python
app = ktui.App(
    backend="test",
    theme="auto",
    told=ktui.Terminal(background="#ffffff", pictures="sixel", cell=(10, 20)),
)
```
