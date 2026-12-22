"""Two series over four quarters, and what the opt-in props make of them."""

from kohakutui import App, Cell, Chart, Composer, Markdown

SIZE = (76, 17)
SHOWS = "message"
CAPTIONS = ("default", 'colors="theme", end_labels, labels')


def draw(app: App, option: bool) -> None:
    props = {}
    if option:
        props = {
            "colors": "theme",
            "end_labels": True,
            "labels": ["Q1", "Q2", "Q3", "Q4"],
        }
    said = Markdown(source="The new plan overtook the old one in the third quarter:")
    cell = app.transcript.add(Cell(role="assistant", children=[said]))
    chart = cell.add(Chart(label="Revenue", height=8, digits=0, y_min=0, **props))
    chart.append({"old": [40, 46, 44, 41], "new": [12, 30, 47, 66]})
    app.bottom.add(Composer(placeholder="message", boxed=True)).focus()
