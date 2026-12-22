"""Areas told apart by rules (default) and by `background` layers."""

from kohakutui import App, Cell, Composer, Footer, Markdown, Pane, TabStrip, Tree

SIZE = (92, 14)
SHOWS = "3 files"
CAPTIONS = ("default", 'background="surface", look="page"')


def draw(app: App, option: bool) -> None:
    surface = "surface" if option else None
    if option:
        app.set_theme("kohaku-dark", {"current_bg": "raised"}, truecolor=True)
    tabs = [
        {"label": "chat", "value": "chat", "dot": "running"},
        {"label": "work", "value": "work", "badge": "2"},
        {"label": "graph", "value": "graph"},
    ]
    app.head.add(
        TabStrip(tabs=tabs, background=surface, look="page" if option else None)
    )
    rail = app.panels.add(
        Pane(side="left", width=22, title="Agents", background=surface)
    )
    rail.add(
        Tree(
            items=[
                {"label": "solo", "icon": "●", "tone": "running"},
                {"label": "reviewer", "icon": "○", "tone": "muted"},
            ]
        )
    )
    reply = "The parser is split into **3 files**; the tests pass."
    app.transcript.add(Cell(role="assistant", children=[Markdown(source=reply)]))
    app.bottom.add(Composer(placeholder="message · / commands", boxed=True)).focus()
    app.bottom.add(Footer(left="solo · main", right="ctx 18%", background=surface))
