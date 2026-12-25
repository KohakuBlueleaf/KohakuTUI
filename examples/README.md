# Examples

Whole programs, one file each, for `App.layout`, `Node.draw` and `App.commands`
([Layout](../docs/layout.md), [Drawing](../docs/drawing.md), [Commands](../docs/commands.md)).
Run them with `python examples/chat.py` and so on; F1 shows the keys, ctrl+q leaves.

| File | Shows |
| ---- | ----- |
| `chat.py` | A chat with a list of conversations beside it from 100 columns on and what is running from 160 on; esc stops an answer |
| `dashboard.py` | Areas that share the window, one of them drawn anew from what is measured |
| `files.py` | A list with detail: side by side in a wide window, one in place of the other in a narrow one |

`tests/e2e/test_examples.py` plays each of them on the emulated terminal.
