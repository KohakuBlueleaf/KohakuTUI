"""A chat whose window has one, two or three columns, by how wide it is."""

import time

import kohakutui as ktui
from kohakutui import Area, Column, Command, Hints, Row

CHATS = ["Trip to Kyoto", "Sourdough", "Tax questions"]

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
    160: Row(
        Area("chats", title="Chats", width=28, min=14, folds=True),
        talk,
        Area("running", title="Running", width=0.3, min=20, max=64, folds=True),
    ),
}

names = {title: title for title in CHATS}
chats = app.area("chats").add(ktui.Tree(report_cursor=True))
running = app.area("running").add(ktui.Text("nothing", tone="muted"))
box = app.bottom.add(ktui.Composer(placeholder="say something"))
app.bottom.add(Hints())

at = {"chat": CHATS[0]}


def list_chats() -> None:
    chats.update(items=[{"label": n, "value": title} for title, n in names.items()])


def stop() -> None:
    app.flags["busy"] = False


def rename() -> None:
    names[at["chat"]] = f"{at['chat']} ({time.strftime('%H:%M')})"
    list_chats()


list_chats()
app.flags["busy"] = False
app.commands.add(
    Command(
        "stop", "Stop the answer", "esc", when="busy and empty", hint="stop", run=stop
    ),
    Command(
        "rename",
        "Give the chat another name",
        "r",
        where="chats",
        hint="rename",
        run=rename,
    ),
    Command("quit", "Leave", "ctrl+q", hint="leave", run=app.stop),
)


@app.on("change", chats)
def _(ev: ktui.Event) -> None:
    if "cursor" in ev.value:
        at["chat"] = ev.value["cursor"]


def answer(question: str) -> None:
    """Writes an answer word by word until it is whole or stopped."""
    app.print(question, role="user")
    app.flags["busy"] = True
    running.update(value=f"answering: {question}", tone="accent")
    text = app.live.add(ktui.Markdown(streaming=True))
    said = ""
    for word in (
        f"You wrote **{question}**. There is much to say about it. ".split(" ") * 5
    ):
        if not app.flags["busy"] or not app.running:
            said += "… stopped"
            break
        said += word + " "
        text.append(word + " ")
        time.sleep(0.04)
    text.remove()
    app.transcript.add(ktui.Markdown(said))
    app.flags["busy"] = False
    running.update(value="nothing", tone="muted")


with app:
    box.focus()
    for ev in app.events():
        if ev.kind == "submit" and ev.id == box.id:
            answer(ev.value)
