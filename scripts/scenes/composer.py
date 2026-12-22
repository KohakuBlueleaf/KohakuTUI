"""Whose input it is and which model answers: on a line of its own (default), or in the box."""

from kohakutui import App, Cell, Composer, Footer, Markdown

SIZE = (76, 11)
SHOWS = "ctx 18%"
CAPTIONS = ("default, with a Footer", "title, title_right")


def draw(app: App, option: bool) -> None:
    reply = "The parser is split into **3 files**; the tests pass."
    app.transcript.add(Cell(role="assistant", children=[Markdown(source=reply)]))
    who, model = "coder", "gpt-5.6 · ctx 18%"
    border = {"title": who, "title_right": model} if option else {}
    app.bottom.add(Composer(placeholder="message", boxed=True, **border)).focus()
    if not option:
        app.bottom.add(Footer(left=who, right=model))
