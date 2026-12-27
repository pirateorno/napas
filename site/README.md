# Сайт Napas

Один бинарник на Rust: `axum` отдаёт страницы (`maud`) и `static/`. «Что нового» строится из `../CHANGELOG.md` при сборке.

```powershell
cd site
cargo run --release                 # http://127.0.0.1:8080
```

Переменные: `NAPAS_SITE_ADDR` (адрес, по умолчанию `127.0.0.1:8080`), `NAPAS_SITE_STATIC` (папка `static`).

## Видео и кадры

`static/media/` снимается на стенде (вымышленный аккаунт, без сети):

```powershell
./scripts/stage.ps1 start; ./scripts/stage.ps1 stop   # собрать стенд
py scripts/stage_tour.py                                # нужен Python с PyAV и Pillow
```

## Хостинг на своём домене

1. VPS с Linux, A-запись домена (например `napas.com`) на его IP.
2. `cargo build --release`, скопировать `target/release/napas-site` и `static/` на сервер.
3. Запустить с `NAPAS_SITE_ADDR=127.0.0.1:8080` (systemd-служба), а HTTPS отдать Caddy:

```
napas.com {
    reverse_proxy 127.0.0.1:8080
}
```

Caddy сам получит и будет продлевать сертификат Let's Encrypt.
