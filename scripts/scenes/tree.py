"""A list of work: details after the labels (default), and at the right edge with the cursor's
own mark and the icon alone in the state's colour."""

from kohakutui import App, Composer, Tree

SIZE = (64, 9)
SHOWS = "review"
CAPTIONS = ("default", 'detail_align="right", cursor_mark="›", icon_tone')


def draw(app: App, option: bool) -> None:
    tone = "icon_tone" if option else "tone"
    items = [
        {"label": "coder", "icon": "●", tone: "running", "detail": "0:42"},
        {
            "label": "pytest tests/unit",
            "icon": "⚙",
            tone: "tool",
            "detail": "12 passed",
        },
        {"label": "explore", "icon": "◆", tone: "agent", "detail": "6 calls"},
        {"label": "review", "icon": "●", tone: "attention", "detail": "idle"},
    ]
    look = {"detail_align": "right", "cursor_mark": "›"} if option else {}
    app.transcript.add(Tree(items=items, **look)).focus()
    app.bottom.add(Composer(placeholder="message", boxed=True))
