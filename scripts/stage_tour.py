"""Тур по Napas для сайта: видео site/static/media/tour.mp4 и кадры *.jpg к разделам.

    py scripts/stage_tour.py [папка]      # по умолчанию site/static/media

Снимается на стенде (stage_video.Recorder): вымышленный аккаунт, без сети и без мыши пользователя.
Нужны собранный стенд (stage.ps1 start, затем stop), Python с PyAV и Pillow.
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

from stage_video import ROOT, TITLE_BAR, Recorder

WIDTH = 1600  # ширина кадров для сайта
RECT = re.compile(r"(-?\d+),(-?\d+) (\d+)x(\d+)")


class Tour(Recorder):
    def center(self, query):
        """Середина виджета в логических точках окна."""
        found = RECT.search(self.ui("find", query))
        if not found:
            raise RuntimeError(f"нет {query}")
        x, y, w, h = map(int, found.groups())
        return x + w / 2, y + h / 2

    def tap(self, query, seconds=0.6, after=0.8):
        self.wait(query)  # списки приходят от воркера в реальном времени, а часы стенда виртуальные
        self.click(*self.center(query), seconds)
        self.hold(after)

    def key(self, code, *mods):
        self.call("key", f"c={code}", *mods)
        self.step(2)

    def still(self, path):
        """Кадр без заголовка окна, в JPEG: на сайте он легче PNG в несколько раз."""
        with tempfile.TemporaryDirectory() as temp:
            png = Path(temp) / "still.png"
            self.call("grab", f"out={png.as_posix()}")
            with Image.open(png) as picture:
                bar = TITLE_BAR * picture.width // self.size[0]  # снимок в пикселях, заголовок — в точках
                picture = picture.convert("RGB").crop((0, bar, *picture.size))
                picture.thumbnail((WIDTH, WIDTH))
                picture.save(path, quality=86, optimize=True, progressive=True)


def tour(out: Path):
    out.mkdir(parents=True, exist_ok=True)
    board = out / "demo.napas.tmp"
    # Доска на 100 карточек с вымышленными людьми и связями, под паролем стенда.
    subprocess.run(
        ["cargo", "run", "--locked", "-q", "-p", "napas-core", "--example", "demo_board", "--", str(board), "stage"],
        cwd=ROOT, check=True,
    )
    try:
        with Tour("--board-file", str(board), "stage") as t:
            t.ui("act", "q=path=home_service", "press")
            t.hold(1.5)
            t.record()

            # Главная: непрочитанное обоих сервисов и что нового
            t.hold(2)
            t.scroll(300, 1.2)
            t.hold(1)

            # Telegram: чат, реакции, меню сообщения, профиль
            t.tap("q=name=Telegram")
            t.tap("q=text=Оля Коваль", after=1.5)
            t.still(out / "chats.jpg")
            t.still(out / "poster.jpg")
            t.move(660, 233)
            t.hold(0.4)
            t._press(1)
            t.hold(1.8)
            t.key("Escape")
            t.hold(0.6)
            t.move(800, 400)
            t.scroll(-500, 1.2)
            t.hold(1)

            # Командная палитра
            t.key("KeyP", "ctrl=1")
            t.hold(0.6)
            t.type("оля", 0.12)
            t.hold(1)
            t.key("Enter")
            t.hold(1.2)

            # Discord
            t.tap("q=name=Discord", after=1.5)

            # Доска: обзор, приближение, перетаскивание
            t.tap("q=name=Доска", after=1.5)
            t.still(out / "board.jpg")
            t.click(130, 784)  # «+» масштаба внизу слева
            t.hold(0.4)
            t.click(130, 784)
            t.hold(0.6)
            t.drag(700, 500, 420, 330, 1.4)
            t.hold(1)
            t.click(166, 784)
            t.hold(1.5)

            # Музыка и Остров
            t.tap("q=name=Музыка", after=1.5)

            # Настройки: темы и погода
            t.tap("q=path=settings_open", after=1)
            t.tap("q=path=skin_retro", after=1.4)
            t.tap("q=path=skin_aero", after=1.4)
            t.tap("q=path=skin_glass", after=1)
            t.tap("q=path=weather_snow", after=1)
            t.tap("q=name=Telegram", after=3.5)  # снег идёт за стеклом панелей
            t.tap("q=path=settings_open", after=0.8)
            t.tap("q=path=weather_rain", after=2.5)
            t.tap("q=path=weather_none", after=0.6)
            t.tap("q=name=Сейф", after=1.6)
            t.still(out / "vault.jpg")
            t.tap("q=name=Персоны", after=1.6)
            t.still(out / "personas.jpg")

            # Блокировка и вход мастер-паролем
            t.key("KeyL", "ctrl=1", "shift=1")
            t.wait("q=path=vault_password")
            t.hold(1.2)
            t.tap("q=path=vault_password", after=0.3)
            t.type("stage", 0.1)
            t.hold(0.3)
            t.tap("q=path=vault_submit", after=0.5)
            t.wait("q=path=telegram_service")
            t.ui("act", "q=path=telegram_service", "press")
            t.hold(2)
            print(t.save(out / "tour.mp4"))
    finally:
        board.unlink(missing_ok=True)


if __name__ == "__main__":
    tour(Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "site/static/media")
