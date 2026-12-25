"""The words of the help page, the list of commands and the engine's own commands, which an
application translates together with those of the engine."""

from kohakutui import _rs

TITLES = {name: title for name, _, title in _rs.engine_commands()}

HELP = (
    "Keys",
    "Commands",
    "Everywhere",
    "The screen",
    "enter: another key",
    "{title}: press the new key",
    "esc leaves it as it is · backspace gives it its own again",
    "taken by {title}",
    "takes it from {title}",
    "This key cannot be used",
    "no key",
)

#: Every sentence ``App.set_words`` can translate.
WORDS = (*_rs.WORDS, *(w for w in (*TITLES.values(), *HELP) if w not in _rs.WORDS))
