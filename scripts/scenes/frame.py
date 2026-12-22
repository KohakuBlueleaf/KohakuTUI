"""A form in a reply: loose controls (default), and in a frame with one label column."""

from kohakutui import App, Cell, Composer, Field, Frame, Markdown, Stack

SIZE = (70, 13)
SHOWS = "Effort"
CAPTIONS = ("default, in a Stack", "Frame, align_labels=True")


def draw(app: App, option: bool) -> None:
    fields = [
        Field(control="select", label="Model", value="luna", options=["luna", "terra"]),
        Field(control="slider", label="Temperature", value=40, min=0, max=100),
        Field(control="toggle", label="Web search", value=True),
        Field(control="rating", label="Effort", value=3),
    ]
    if option:
        form = Frame(
            title="Settings",
            note="tab to use",
            tone="accent",
            note_tone="accent",
            align_labels=True,
            children=fields,
        )
    else:
        form = Stack(title="Settings", children=fields)
    said = Markdown(source="Pick what suits you:")
    app.transcript.add(Cell(role="assistant", children=[said, form]))
    app.bottom.add(Composer(placeholder="message", boxed=True)).focus()
