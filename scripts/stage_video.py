"""Records the hidden stage (see stage.ps1) as an mp4: Napas on a made-up account, scripted.

    with Recorder() as r:                 # starts its own stage, unlocks it
        r.ui("act", "q=path=telegram_service", "press")
        r.hold(1)                         # nothing is written yet: this is the setup
        r.record()
        r.click(250, 183)
        r.hold(1)
        r.save("C:/out.mp4")

Points are logical pixels of the window, title bar included, as in stage.ps1. The app runs on
Makepad's virtual clock: it moves one frame per written frame, so playback is smooth however slow
a frame is. The user's mouse, keyboard and screen are not used. Needs Python with PyAV, and an
already built stage (stage.ps1 start, then stop).
"""
import json
import re
import subprocess
import sys
import tempfile
import time
from fractions import Fraction
from pathlib import Path

import av

ROOT = Path(__file__).resolve().parent.parent
REMOTE = ROOT / "target/remote/debug/makepad-remote.exe"
STAGE = ROOT / "target/debug/examples/stage.exe"
LOG = ROOT / "target/stage.log"
FPS = 30
TITLE_BAR = 29  # its text says "[remote]"
HIDDEN = subprocess.CREATE_NO_WINDOW


class Recorder:
    def __init__(self, *options, width=1240, height=820, scale=2):
        """options go to the stage, such as "--board" (see stage.rs)."""
        self.options = options
        self.size, self.scale = (width, height), scale
        self.at = (width / 2, height / 2)

    def __enter__(self):
        if LOG.exists():
            LOG.unlink()  # held open by a running stage: fails here instead of mixing two
        args = [str(STAGE), "--virtual-clock", "--window", f"{self.size[0]}x{self.size[1]}@{self.scale}", *self.options]
        with LOG.open("wb") as log:
            self.stage = subprocess.Popen(
                args, cwd=ROOT, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log, creationflags=HIDDEN
            )
        self.temp = tempfile.TemporaryDirectory()
        self.raw = Path(self.temp.name) / "raw.mp4"
        try:
            self._until(lambda: re.search(r"remote\] pid=\d+", LOG.read_text(errors="replace")), "the stage did not start")
            self._until(lambda: json.loads(self.call("status")).get("w"), "no window")
            self.wait("q=path=vault_password")
            self.ui("type", "q=path=vault_password", "t=stage")
            self.ui("act", "q=path=vault_submit", "press")
            self.wait("q=path=telegram_service")
        except BaseException:
            self.__exit__()
            raise
        return self

    def __exit__(self, *_):
        try:
            self.call("quit")
            self.stage.wait(5)
        except (RuntimeError, subprocess.TimeoutExpired):
            self.stage.kill()
            self.stage.wait()
        self.temp.cleanup()

    def _until(self, ready, error, seconds=30):
        end = time.monotonic() + seconds
        while not (found := ready()):
            if time.monotonic() > end or self.stage.poll() is not None:
                raise RuntimeError(f"{error}, see {LOG}")
            time.sleep(0.05)
        return found

    def call(self, *args):
        """One remote command; its answer as text."""
        command = [str(REMOTE), "app", str(self.stage.pid), *map(str, args)]
        done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=60, creationflags=HIDDEN)
        if done.returncode or done.stdout.startswith('{"err"'):
            raise RuntimeError(f"{' '.join(command[3:])}: {done.stdout}{done.stderr}")
        return done.stdout

    def ui(self, *args):
        return self.call("ui", *args)

    def step(self, frames=1):
        self.call("step", f"frames={frames}", f"fps={FPS}")

    def wait(self, query, seconds=30):
        """Steps until a widget is there. Work on other threads takes real time, not the app's."""

        def shown():
            self.step()
            try:
                return re.search(r"#\w+ ", self.ui("find", query, "timeout_ms=200"))
            except RuntimeError as error:
                if "no tree yet" in str(error):  # asked for now, built by the next step
                    return None
                raise

        self._until(shown, f"no {query}", seconds)

    def record(self):
        """What was before is setup; the video starts here."""
        self.call("cursor", "show=1", f"x={self.at[0]}", f"y={self.at[1]}")
        self.call("cap", "start", f"path={self.raw.as_posix()}", f"fps={FPS}", "overwrite=1")

    def hold(self, seconds):
        self.step(max(1, round(seconds * FPS)))

    def move(self, x, y, seconds=0.5):
        (x0, y0), frames = self.at, max(1, round(seconds * FPS))
        for i in range(1, frames + 1):
            t = i / frames
            t = t * t * (3 - 2 * t)  # starts and stops gently, like a hand
            self.at = (x0 + (x - x0) * t, y0 + (y - y0) * t)
            self._mouse("move")
            self.step()

    def _mouse(self, kind, *args):
        self.call("mouse", f"k={kind}", f"x={self.at[0]:.1f}", f"y={self.at[1]:.1f}", *args)

    def _press(self, button=0):
        self._mouse("down", f"b={button}")
        self.step(2)
        self._mouse("up", f"b={button}")
        self.step(2)

    def click(self, x, y, seconds=0.5, button=0):
        """button=1 is the right one."""
        self.move(x, y, seconds)
        self._press(button)

    def double_click(self, x, y, seconds=0.5):
        self.click(x, y, seconds)
        self._press()

    def drag(self, x1, y1, x2, y2, seconds=1.0):
        self.move(x1, y1)
        self._mouse("down", "b=0")
        self.step(2)
        self.move(x2, y2, seconds)
        self._mouse("up", "b=0")
        self.step(2)

    def scroll(self, dy, seconds=0.5):
        """Over the pointer; positive goes down."""
        frames = max(1, round(seconds * FPS))
        for _ in range(frames):
            self._mouse("scroll", "dx=0", f"dy={dy / frames:.2f}")
            self.step()

    def type(self, text, per_letter=0.06):
        """Into the focused field."""
        for letter in text:
            self.call("text", f"t={letter}")
            self.hold(per_letter)

    def save(self, path, width=None, crf=20):
        """Ends the recording and writes it without the title bar, `width` pixels wide if given."""
        report = json.loads(self.call("cap", "stop"))
        crop = TITLE_BAR * self.scale
        with av.open(str(self.raw)) as source, av.open(str(path), "w", options={"movflags": "faststart"}) as target:
            out, count = None, 0
            for frame in source.decode(video=0):
                picture = frame.to_ndarray(format="rgb24")[crop:]
                picture = picture[: picture.shape[0] // 2 * 2, : picture.shape[1] // 2 * 2]
                frame = av.VideoFrame.from_ndarray(picture, format="rgb24")
                if width:
                    height = round(frame.height * width / frame.width / 2) * 2
                    frame = frame.reformat(width, height, "yuv420p", interpolation="LANCZOS")
                if out is None:
                    out = target.add_stream("libx264", rate=FPS)
                    out.height, out.width = frame.height, frame.width
                    out.pix_fmt, out.options = "yuv420p", {"crf": str(crf), "preset": "medium"}
                frame.pts, frame.time_base = count, Fraction(1, FPS)
                target.mux(out.encode(frame))
                count += 1
            if out is None:
                raise RuntimeError("nothing was recorded")
            target.mux(out.encode())
        assert count == report["frames"], f"{count} frames of {report['frames']}"
        return f"{path}: {out.width}x{out.height}, {count / FPS:.1f} s, {Path(path).stat().st_size / 1e6:.1f} MB"


if __name__ == "__main__":
    with Recorder() as demo:
        demo.ui("act", "q=path=telegram_service", "press")
        demo.wait("q=path=draft")
        demo.hold(1)
        demo.record()
        demo.click(250, 183)
        demo.hold(0.5)
        demo.click(570, 710, button=1)
        demo.hold(1)
        print(demo.save(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/stage.mp4"))
