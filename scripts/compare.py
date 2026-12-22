"""Component pictures for docs/components.md: the default look above, the option below.

``scripts/scenes/<name>.py`` defines ``SIZE`` (columns, rows), ``draw(app, option)`` and ``SHOWS``
(a text on screen once it is drawn). Both looks run headless and are painted like the README
images.

    uv run --with pillow --with fonttools python scripts/compare.py layers [--out DIR]
"""

import argparse
import runpy
from pathlib import Path

import screenshots
from PIL import Image
from screenshots import (
    FONT_CANDIDATES,
    SYMBOL_CANDIDATES,
    WINDOW,
    Fonts,
    first,
    new_app,
    paint,
    shown,
    until,
)

SCENES = Path(__file__).parent / "scenes"
OUT = Path("docs/images/components")
# the page of the Kohaku palette, which its layers are steps from
PAGE = "#16130F"
CAPTIONS = ("default", "with the option")


def capture(scene: dict, option: bool) -> list:
    app = new_app(*scene["SIZE"], scene.get("MODE", "fullscreen"))
    try:
        scene["draw"](app, option)
        until(app, lambda: shown(app, scene["SHOWS"]))
        return app.screen_cells()
    finally:
        app.stop()


def stacked(images: list[Image.Image]) -> Image.Image:
    width = max(i.width for i in images)
    out = Image.new("RGB", (width, sum(i.height for i in images)), WINDOW)
    y = 0
    for image in images:
        out.paste(image, (0, y))
        y += image.height
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=OUT)
    parser.add_argument("--size", type=int, default=22, help="font size in pixels")
    parser.add_argument("scenes", nargs="*")
    args = parser.parse_args()

    screenshots.BACKGROUND = PAGE
    fonts = Fonts(first(FONT_CANDIDATES), first(SYMBOL_CANDIDATES), args.size)
    args.out.mkdir(parents=True, exist_ok=True)
    for name in args.scenes or sorted(p.stem for p in SCENES.glob("*.py")):
        scene = runpy.run_path(str(SCENES / f"{name}.py"))
        captions = scene.get("CAPTIONS", CAPTIONS)
        looks = [
            paint(capture(scene, option), fonts, f"{name} · {captions[option]}")
            for option in (False, True)
        ]
        path = args.out / f"{name}.png"
        stacked(looks).save(path, optimize=True)
        print(path)


if __name__ == "__main__":
    main()
