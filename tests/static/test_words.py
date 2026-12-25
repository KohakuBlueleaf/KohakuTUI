"""Contract: ``WORDS`` lists exactly the sentences the engine asks its translation for."""

import re
from pathlib import Path

from kohakutui import WORDS, _rs

RUST = Path(__file__).resolve().parents[2] / "src" / "kohakutui-rust"
ASKED = re.compile(r'\b(?:word|fill)\(\s*"([^"]+)"')
CHOSEN = re.compile(r'"(\{n\} waiting [^"]+)"')


def test_words_are_the_sentences_that_are_drawn():
    asked = set()
    for file in RUST.rglob("*.rs"):
        if file.name not in ("tests.rs", "words.rs"):
            source = file.read_text(encoding="utf-8")
            asked |= set(ASKED.findall(source)) | set(CHOSEN.findall(source))
    assert asked == set(_rs.WORDS)
    assert set(WORDS) > asked
    assert len(WORDS) == len(set(WORDS))
