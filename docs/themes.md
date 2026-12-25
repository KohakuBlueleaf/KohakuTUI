# Themes

```python
app = ktui.App(theme="tokyo-night")
app.set_theme("kohaku-light")
app.set_theme("kohaku-dark", {"accent": "#ff8fb1", "tool": "sapphire"}, truecolor=True)
print(ktui.THEMES)
```

## Schemes

| Scheme | Notes |
| ------ | ----- |
| `kohaku-dark` (default), `kohaku-light` | the Kohaku gem palette: iolite accent, amber attention, sapphire tools |
| `colorblind-dark`, `colorblind-light` | the Kohaku layout with Okabe–Ito colours: success is blue and errors orange, so they never depend on telling red from green |
| `solarized-dark`, `solarized-light` | Solarized |
| `tokyo-night` | Tokyo Night |
| `terminal` | only the terminal's own 16 colours and its default background: no bands, no tints |

`theme="auto"` takes `kohaku-light` where the terminal says its background is light, else
`kohaku-dark` (see [Terminals](terminals.md)).

Switching at runtime redraws everything, including full-screen content already laid out.

## Colour roles

Components ask for roles, not colours, so a scheme or an override changes them everywhere:

| Role | Used for |
| ---- | -------- |
| `text`, `muted`, `faint` | body text, secondary text, hints |
| `accent` | focus, the prompt mark, selected items |
| `user`, `assistant` | icons of the `user` and `assistant` cell roles |
| `tool`, `agent` | `tool` cells (commands, steps) and nested or delegated work |
| `running`, `attention`, `danger`, `ok` | spinners, warnings, errors, success |
| `code`, `border` | inline code, frames |
| `selection_fg`, `selection_bg` | the selection bar |
| `user_bg` | the band behind the user's own messages |
| `focus_bg` | the tint of the area of a dialog that has the keys |
| `current_bg` | the current row of a tree that does not have the keys; follows `focus_bg` unless overridden |
| `surface`, `raised` | layers for the `background` prop (below) |

In `kohaku-light` and `colorblind-light` the gems are too pale for words, so a word asked for in
a gem is written in that gem's ink (at least 4.5:1 on the page, its layers and the selection).
Marks such as `●`, `✓` and frames keep the gem, and so does a colour you override.

`overrides` maps a role or a palette name to `#rrggbb` or another name, so
`{"accent": "iolite"}` and `{"accent": "#9b8cff"}` both work. A component's `tone` prop takes
the same names.

## Layers

`surface` is one step from the page, `raised` one step further (the "↓ N more" mark over a
scrolled transcript is on it). Used as `background`, they separate areas by tone instead of
rules:

```python
app.panels.add(Pane(side="left", title="Agents", background="surface"))
app.head.add(TabStrip(tabs=[...], background="surface", look="page"))
app.bottom.add(Footer(left="ready", background="surface"))
```

On a layer, and behind the user's own messages, text without a colour of its own takes the
theme's `text`, so it reads in a terminal whose default was made for another background. The
page itself stays the terminal's background. `terminal` has no layers: a `background` role
draws nothing there, so do not rely on it alone to tell two things apart.

## Truecolor

24-bit colour is used when the terminal supports it: `COLORTERM` says `truecolor` or `24bit`,
or the host is one known to (Windows Terminal, VS Code, iTerm2, WezTerm, Ghostty). Otherwise every
colour falls back to the nearest of the 256-colour palette.
GNU screen always gets the nearest of the 256 colours. `truecolor=True` or `False` forces it either way.

With `NO_COLOR` set to any text, no colour is written; what would have the
selection's colours, such as the control with the keys, is reversed.
