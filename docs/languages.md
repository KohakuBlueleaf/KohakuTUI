# Languages

What an app writes is its own; the engine adds a few words: the hints under a dialog, the note
about hidden rows, "no matches", where copied text went, the help page and the names of its own
commands. `WORDS` lists them, and `set_words` gives
them in another language:

```python
app = ktui.App(words={"no matches": "kein Treffer", "↑ {n} more": "↑ {n} weitere"})
app.set_words({})  # English again
print(ktui.WORDS)
```

The English sentence is the key. `{n}`, `{shown}` and the like are filled in where the sentence is
drawn and may stand in any order; a sentence that is left out stays English. The words belong to
the process, like the theme, and can be changed while the app runs: what is on screen is redrawn,
what already is in scrollback stays.

Key names (`enter`, `esc`, `←→`) are part of the sentences, so a translation repeats them. `space`
names a key too.
