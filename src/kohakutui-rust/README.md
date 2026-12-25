# kohakutui-rust/

The engine crate (`kohakutui`, lib `kohakutui_rs`). With the `python` feature it builds the
`kohakutui._rs` extension module; without it, it is pure Rust and `cargo test
--no-default-features` links no Python.

## Layout

Every module is a directory whose only entry point is `mod.rs`: declarations, the module's
public types and re-exports. Logic lives in sibling files, unit tests in `tests.rs`, pyo3
bindings in `python.rs` (gated on the `python` feature, registered from `lib.rs`).

| Module | Responsibility | Key files |
| ------ | -------------- | --------- |
| `lib.rs` | Crate root, `VERSION`, the `_rs` pymodule | |
| `proto/` | `Op`, `Event`, value helpers, Python ↔ value conversion | `decode.rs`, `encode.rs`, `value.rs`, `python.rs` |
| `text/` | Wrapping by display width, Markdown to lines tagged with source offsets, streaming hold-back, theme, the engine's own words | `wrap.rs`, `markdown.rs`, `stream.rs`, `theme.rs`, `words.rs` |
| `picture/` | Pictures: the marks that stand for their cells, scaling, PNG and sixel output | `marks.rs`, `scale.rs`, `files.rs`, `sixel.rs` |
| `widgets/` | The `Component` trait, the registry, every component | `registry.rs`, `cell.rs`, `composer.rs`, `editor.rs`, `picker.rs`, ... |
| `model/` | Regions, the node tree, seal and flush rules, the log of what changed | `tree.rs`, `apply.rs`, `changes.rs` |
| `view/` | Scrollback flushing, the inline screen, layouts to rectangles (`place/`), full-screen frames (`frame/`), what a scrolled area shows (`doc/`), keys and mouse (`input/`), the table of commands (`commands/`), selection (`select/`), chords | `flush.rs`, `inline.rs`, `place/`, `frame/`, `doc/`, `input/`, `commands/`, `render.rs` |
| `term/` | What the terminal can do (`ask/`), TTY output, history insertion, pictures, viewport, alternate screen, restore guard, test screen | `ask/`, `history.rs`, `pictures.rs`, `screen.rs`, `out.rs`, `guard.rs` |
| `runtime/` | Engine and input threads, `Session`, the `_Session` pyclass | `engine.rs`, `session.rs`, `input.rs`, `python.rs` |

## Dependency direction

`proto` ← `text` ← `picture` ← `widgets` ← `model` ← `view` ← `term` ← `runtime` ← `lib.rs` bindings. A
module never imports one to its right.

## Features

| Feature | Effect |
| ------- | ------ |
| `python` | pyo3 bindings and the `_rs` module |
