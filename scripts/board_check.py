"""Checks «Доска» on the hidden stage (see stage_video.py). Each run ends within a minute.

    python scripts/board_check.py walk          its main features, pictures in target/shots
    python scripts/board_check.py speed [1500]  UI-thread time per frame with that many cards

The stage must be built (stage.ps1 start, then stop); for speed with CARGO_PROFILE_DEV_OPT_LEVEL=2,
or an unoptimised canvas is measured. A widget that does not come up ends the walk with its id.
"""
import json
import sys
import threading
import time

from stage_video import ROOT, Recorder

LIMIT = 55  # seconds, start of the stage included
SHOTS = ROOT / "target/shots"
# Of a 1240x820 window. The canvas has no widgets inside to ask for.
MIDDLE = (656, 425)
EMPTY = (500, 705)
FRIEND = (250, 183)  # in the chat list
LAST_MESSAGE = (600, 707)
MESSAGE_CARD = (740, 480)
LOOKS = {
    "dark": ("skin_glass", "skin_dark"),
    "light": ("skin_glass", "skin_light"),
    "retro": ("skin_retro", "skin_dark"),
    "aero": ("skin_aero", "skin_light"),
}


def seen(r, name):
    r.wait(f"q=path={name} state=visible")


def press(r, *names):
    for name in names:
        seen(r, name)
        r.ui("act", f"q=path={name} state=visible", "press")
        r.step(2)


def grab(r, name):
    r.hold(0.4)  # animations, on the stage's own clock
    r.call("grab", f"out={(SHOTS / f'board-{name}.png').as_posix()}")


def menu(r, at, item):
    r.click(*at, seconds=0.1, button=1)
    seen(r, item)


def telegram(r, change):
    """Has the last message edited or deleted (see stage.rs)."""
    file = ROOT / "target/stage" / change
    file.touch()
    r._until(lambda: not file.exists(), f"the stage did not {change}")
    time.sleep(0.7)  # its way through the worker shows on the canvas only
    r.hold(0.3)


def walk(r):
    press(r, "telegram_service")
    seen(r, "draft")
    r.click(*FRIEND)
    r.hold(1)
    grab(r, "chat")
    menu(r, FRIEND, "dialog_board")
    press(r, "dialog_board")
    menu(r, LAST_MESSAGE, "menu_board")
    press(r, "menu_board", "board_service")
    seen(r, "board_fit")
    grab(r, "pinned")

    menu(r, EMPTY, "bm_note")
    grab(r, "menu")
    press(r, "bm_note")
    seen(r, "board_text")
    r.ui("type", "q=path=board_text state=visible", "t=Просит предоплату")
    press(r, "board_save")
    grab(r, "note")

    telegram(r, "edit")
    menu(r, MESSAGE_CARD, "bm_extract")
    grab(r, "card-menu")
    press(r, "bm_extract")
    grab(r, "entities")
    telegram(r, "delete")
    grab(r, "deleted")

    r.call("key", "c=KeyA", "ctrl=1")
    press(r, "board_zone", "board_fit")
    grab(r, "area")
    press(r, "tool_layout", "board_fit")
    grab(r, "layout")
    press(r, "tool_check")
    grab(r, "snapshots")
    press(r, "tool_timeline")
    grab(r, "timeline")
    press(r, "tool_timeline")

    for look, buttons in LOOKS.items():
        press(r, "settings_open", *buttons, "settings_close", "tool_filter")
        seen(r, "tool_sure")
        grab(r, f"{look}-filter")
        press(r, "tool_filter")
        grab(r, look)
    print(f"pictures: {SHOTS}")


def measure(r, name, frames, act):
    def spent():
        counts = json.loads(r.call("uicounts"))
        return counts["cpu_ns"] - counts["answered_ns"]

    before = spent()
    act()
    # shortcut: CPU of the UI thread only, on Windows in ticks of 15.6 ms; for the GPU look at a shown window.
    print(f"{name}: {(spent() - before) / frames / 1e6:.2f} ms a frame, {frames} frames (120 FPS leaves 8.3)", flush=True)


def speed(r):
    press(r, "board_service", "board_fit")
    r.hold(0.5)
    grab(r, "big")
    # The middle column of the stage's board is empty, so this moves the canvas and not a card.
    r.move(*MIDDLE, seconds=0.1)
    r._mouse("down", "b=0")
    r.step(2)
    measure(r, "pan", 60, lambda: r.move(MIDDLE[0] + 300, MIDDLE[1] - 200, seconds=2))
    r._mouse("up", "b=0")
    r.step(2)
    grab(r, "big-panned")
    r.move(*MIDDLE, seconds=0.1)
    measure(r, "zoom in", 30, lambda: r.scroll(-1200, seconds=1))
    grab(r, "big-near")
    measure(r, "zoom out", 30, lambda: r.scroll(1200, seconds=1))


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else ""
    if what not in ("walk", "speed"):
        sys.exit(__doc__)
    big = ["--board-big", sys.argv[2] if len(sys.argv) > 2 else "1500"]
    r = Recorder("--board") if what == "walk" else Recorder(*big, scale=1)
    SHOTS.mkdir(parents=True, exist_ok=True)

    def stop():
        print(f"stopped: over {LIMIT} s", file=sys.stderr, flush=True)
        if stage := getattr(r, "stage", None):
            stage.kill()

    timer = threading.Timer(LIMIT, stop)
    timer.start()
    try:
        with r:
            walk(r) if what == "walk" else speed(r)
    finally:
        timer.cancel()


if __name__ == "__main__":
    main()
