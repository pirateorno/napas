"""Ролики Napas для сайта: по сцене на функцию, site/static/media/<сцена>.mp4 и первый кадр <сцена>.jpg.

    py scripts/stage_tour.py                # все сцены
    py scripts/stage_tour.py weather vault  # только эти

Снимается на стенде (stage_video.Recorder): вымышленный аккаунт, без сети и без мыши пользователя.
Нужны собранный стенд (stage.ps1 start, затем stop), Python с PyAV и Pillow.
"""

import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import av

from stage_video import ROOT, Recorder

OUT = ROOT / "site/static/media"
WIDTH = 1600  # ширина роликов: вдвое шире места на странице, чёткий текст на экранах 2x
RECT = re.compile(r"(-?\d+),(-?\d+) (\d+)x(\d+)")


class Tour(Recorder):
    def center(self, query, match=0):
        """Середина виджета в логических точках окна."""
        found = RECT.findall(self.ui("find", query))
        if not found:
            raise RuntimeError(f"нет {query}")
        x, y, w, h = map(int, found[match])
        return x + w / 2, y + h / 2

    def tap(self, query, seconds=0.6, after=0.8):
        self.wait(query)  # списки приходят от воркера в реальном времени, а часы стенда виртуальные
        self.click(*self.center(query), seconds)
        self.hold(after)

    def go(self, query):
        """Подготовка до записи: нажать без мыши и дать воркеру настоящее время (фото, списки)."""
        self.wait(query)
        self.ui("act", query, "press")
        self.settle()

    def settle(self, seconds=1.0):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            self.step(2)
            time.sleep(0.05)

    def key(self, code, *mods):
        self.call("key", f"c={code}", *mods)
        self.step(2)


def chat(t):
    t.go("q=path=telegram_service")
    t.wait("q=text=Оля Коваль")
    t.click(*t.center("q=text=Оля Коваль"), 0.1)
    t.settle(2)


def hero(t):
    chat(t)
    t.go("q=path=home_service")
    t.record()
    t.hold(1.2)
    t.tap("q=path=telegram_service", 0.5, 1.8)
    t.tap("q=path=board_service", 0.5, 2)
    t.tap("q=name=Музыка", 0.5, 1.3)
    t.tap("q=name=Discord", 0.5, 1.5)
    t.tap("q=name=Главная", 0.5, 1)


def telegram(t):
    chat(t)
    t.record()
    t.hold(0.6)
    t.click(660, 233, 0.6, 1)
    t.hold(1.6)
    t.key("Escape")
    t.hold(0.4)
    t.tap("q=path=draft", 0.6, 0.2)
    t.type("ok, sending it right now", 0.07)
    t.hold(0.3)
    t.key("Enter")
    t.settle(0.8)
    t.hold(1.6)


def palette(t):
    chat(t)
    t.record()
    t.hold(0.6)
    t.key("KeyP", "ctrl=1")
    t.hold(1.4)
    t.type("муз", 0.2)
    t.hold(1)
    t.key("Enter")
    t.hold(1.8)


def weather(t):
    chat(t)
    t.go("q=path=settings_open")
    t.go("q=path=weather_snow")
    t.go("q=path=telegram_service")
    t.record()
    t.hold(3)
    t.tap("q=path=settings_open", 0.6, 0.6)
    t.tap("q=path=weather_rain", 0.6, 0.8)
    t.tap("q=path=telegram_service", 0.6, 3)
    t.finish = lambda: (t.go("q=path=settings_open"), t.go("q=path=weather_none"))


def board(t):
    t.go("q=path=board_service")
    t.go("q=path=board_fit")
    t.record()
    t.hold(1)
    for _ in range(3):
        t.tap("q=path=board_zoom_in", 0.4, 0.3)
    t.drag(700, 500, 460, 350, 1.4)
    t.hold(1.2)
    t.tap("q=path=board_fit", 0.6, 1.6)


def personas(t):
    t.go("q=path=settings_open")
    t.go("q=name=Персоны")
    t.record()
    t.hold(0.8)
    x, y = t.center("q=text=Активна", -1)  # первое — в пояснении над списком
    t.click(x + 54, y, 0.7)  # карандаш справа от «Активна»
    t.hold(2.6)
    t.move(740, 520, 0.8)
    t.hold(1.4)


def vault(t):
    chat(t)
    t.record()
    t.hold(1)
    t.key("KeyL", "ctrl=1", "shift=1")
    t.wait("q=path=vault_password")
    t.hold(1.4)
    t.tap("q=path=vault_password", 0.6, 0.2)
    t.type("stage", 0.16)
    t.hold(0.3)
    t.tap("q=path=vault_submit", 0.5, 0.2)
    t.wait("q=path=telegram_service")
    t.hold(2)


def skins(t):
    chat(t)
    t.go("q=path=settings_open")
    t.record()
    t.hold(0.6)
    for skin in ("skin_retro", "skin_aero"):
        t.tap(f"q=path={skin}", 0.5, 0.9)
        t.tap("q=path=telegram_service", 0.5, 1.8)
        t.tap("q=path=settings_open", 0.5, 0.9)  # дерево виджетов отстаёт на кадр от смены страницы
    t.tap("q=path=skin_glass", 0.5, 1)
    t.finish = lambda: t.go("q=path=skin_glass")


SCENES = [hero, telegram, palette, weather, board, personas, vault, skins]


def poster(clip):
    with av.open(str(clip)) as video:
        next(video.decode(video=0)).to_image().save(clip.with_suffix(".jpg"), quality=84, optimize=True, progressive=True)


def main(names):
    scenes = [scene for scene in SCENES if not names or scene.__name__ in names]
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        # Доска на 100 карточек с вымышленными людьми и связями, под паролем стенда.
        cards = Path(temp) / "demo.napas"
        demo = ["cargo", "run", "--locked", "-q", "-p", "napas-core", "--example", "demo_board", "--", str(cards), "stage"]
        subprocess.run(demo, cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
        with Tour("--board-file", str(cards), "stage") as t:
            for scene in scenes:
                t.finish = lambda: None
                scene(t)
                clip = OUT / f"{scene.__name__}.mp4"
                print(t.save(clip, WIDTH, 25), flush=True)
                poster(clip)
                t.finish()


if __name__ == "__main__":
    main(sys.argv[1:])
