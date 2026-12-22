"""Requests per weekday and part of the day: as a table, and as a heatmap."""

from kohakutui import App, Cell, Composer, Heatmap, Markdown, Table

SIZE = (70, 14)
SHOWS = "message"
CAPTIONS = ("a Table", "Heatmap")

DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri"]
PARTS = ["night", "morning", "noon", "evening"]
VALUES = [
    [3, 5, 4, 6, 12],
    [48, 62, 71, 66, 40],
    [55, 80, 93, 77, 52],
    [21, 30, 28, 44, 61],
]


def draw(app: App, option: bool) -> None:
    if option:
        grid = Heatmap(columns=DAYS, rows=PARTS, values=VALUES)
    else:
        rows = [[part, *values] for part, values in zip(PARTS, VALUES)]
        grid = Table(columns=["", *DAYS], rows=rows)
    said = Markdown(source="Requests by part of the day:")
    app.transcript.add(Cell(role="assistant", children=[said, grid]))
    app.bottom.add(Composer(placeholder="message", boxed=True)).focus()
