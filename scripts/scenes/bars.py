"""Two series side by side: rows that touch, and rows grouped by label."""

from kohakutui import App, Bars, Cell, Composer, Markdown

SIZE = (70, 17)
SHOWS = "message"
CAPTIONS = ("default", 'gap=1, colors="theme"')


def draw(app: App, option: bool) -> None:
    props = {"gap": 1, "colors": "theme"} if option else {}
    bars = Bars(
        labels=["parser", "session", "wiring"],
        series=[
            {"name": "before", "data": [420, 310, 150]},
            {"name": "after", "data": [180, 260, 90]},
        ],
        **props,
    )
    said = Markdown(source="Milliseconds per run:")
    app.transcript.add(Cell(role="assistant", children=[said, bars]))
    app.bottom.add(Composer(placeholder="message", boxed=True)).focus()
