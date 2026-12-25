"""A list with detail: the files of a folder, and the one the cursor is on."""

import sys
import threading
from pathlib import Path

import kohakutui as ktui
from kohakutui import Area, Column, Command, Hints, OneOf, Row

ROOT = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent)
PATHS = [p for p in ROOT.iterdir() if p.suffix in (".py", ".md")]
PATHS.sort(key=lambda path: path.name.lower())
BY_NAME = {path.name: path for path in PATHS}
TAGS: dict[Path, str] = {}

app = ktui.App(mode="fullscreen")
keys = Area("keys", height=1)
app.layout = {
    0: Column(OneOf(Area("files"), Area("file")), keys, divider=None),
    100: Column(Row(Area("files", width=40, min=30), Area("file")), keys, divider=None),
}
files, file = app.area("files"), app.area("file")
app.area("keys").add(Hints())
shown = {"path": PATHS[0]}


def show(path: Path) -> None:
    shown["path"] = path
    lang = "python" if path.suffix == ".py" else None
    # the name as the key: another file is another field, not the same one with another text
    parts = [
        ktui.Text(path.name, bold=True),
        ktui.Field(key="tags", label="Tags", control="text", value=TAGS.get(path, "")),
        ktui.Code(path.read_text(encoding="utf-8"), lang=lang),
    ]
    file.draw(ktui.Stack(key=path.name, children=parts))


rows = [{"label": name, "value": name} for name in BY_NAME]
tree = files.add(ktui.Tree(items=rows, report_cursor=True))


@app.on("change", tree)
def _(ev: ktui.Event) -> None:
    if "cursor" in ev.value:
        show(BY_NAME[ev.value["cursor"]])


@app.on("change", key="tags")
def _(ev: ktui.Event) -> None:
    TAGS[shown["path"]] = ev.value


def ask() -> None:
    name = app.choose("Find a file", rows)
    if name is not None:
        tree.update(selected=name)
        show(BY_NAME[name])


def find() -> None:
    """Asks on a thread of its own: a command must not wait for an answer."""
    threading.Thread(target=ask, daemon=True).start()


app.commands.add(
    Command(
        "open", "Read the file", "enter", where="files", hint="read", run=file.focus
    ),
    Command(
        "back", "Back to the list", "esc", where="file", hint="back", run=files.focus
    ),
    Command(
        "find", "Find a file", ("/", "ctrl+p"), where="files", hint="find", run=find
    ),
    Command("quit", "Leave", "ctrl+q", hint="leave", run=app.stop),
)

show(PATHS[0])
with app:
    tree.focus()
    for _event in app.events():
        pass
