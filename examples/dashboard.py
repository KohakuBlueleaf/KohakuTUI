"""A training monitor of areas that share the window."""

import math
import random
import time
from collections.abc import Iterator
from dataclasses import dataclass

import kohakutui as ktui
from kohakutui import Area, Column, Command, Hints, Row

STEPS = 2000

app = ktui.App(mode="fullscreen")
app.layout = Column(
    Area("progress", height="content"),
    Row(
        Column(Area("loss", share=2), Row(Area("rate"), Area("norm"))),
        Column(
            Area("machine", title="Machine", height=9),
            Area("events", title="Events", follow=True),
            width=40,
            min=24,
            from_columns=100,
        ),
    ),
    Area("keys", height=1),
)

progress = app.area("progress").add(
    ktui.Progress(total=STEPS, label="step", unit="step")
)
loss = app.area("loss").add(ktui.Chart(label="loss", height=10))
rate = app.area("rate").add(ktui.Chart(label="learning rate", height=5, digits=6))
norm = app.area("norm").add(ktui.Chart(label="grad norm", height=5))
app.area("keys").add(Hints())
app.commands.add(Command("quit", "Leave", ("q", "ctrl+q"), hint="leave", run=app.stop))


@dataclass
class Gpu:
    name: str
    used: float
    heat: float
    memory: float = 80.0


def read_gpus(step: int) -> list[Gpu]:
    wave = math.sin(step / 40)
    return [Gpu(f"gpu{i}", 70 + i + 3 * wave, 78 + 2 * i + 6 * wave) for i in range(4)]


def machine(gpus: list[Gpu], step: int) -> Iterator[ktui.Component]:
    """What the area shows now, written as if it were drawn for the first time."""
    speed = 4900 + random.uniform(-90, 90)
    yield ktui.KV(
        fields={"speed": f"{speed:,.0f} img/s", "left": f"{STEPS - step} steps"}
    )
    for gpu in gpus:
        yield ktui.Progress(
            key=gpu.name, label=gpu.name, value=gpu.used, total=gpu.memory
        )
    if hot := [gpu.name for gpu in gpus if gpu.heat > 88]:
        yield ktui.Text(f"hot: {', '.join(hot)}", tone="danger")


with app:
    value = 1.9
    for step in range(1, STEPS + 1):
        if not app.running:
            break
        value = max(0.08, value * 0.9985 + random.gauss(0, 0.012))
        with app.batch():
            progress.append(step)
            loss.append({"loss": value})
            rate.append({"lr": 3e-4 * 0.5 * (1 + math.cos(math.pi * step / STEPS))})
            norm.append({"grad": abs(random.gauss(0.9, 0.2))})
            if step % 10 == 1:
                app.area("machine").draw(machine(read_gpus(step), step))
            if step % 100 == 0:
                app.area("events").add(ktui.Text(f"step {step}: loss {value:.3f}"))
        time.sleep(0.01)
    while app.running:
        time.sleep(0.1)
