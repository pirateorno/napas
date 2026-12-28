# Сайт Napas

Один бинарник на Rust: `axum` отдаёт страницы (`maud`) и `static/`.

| Адрес | Файл | Что там |
|---|---|---|
| `/` | `src/home.rs` | функции, у каждой свой ролик |
| `/how` | `src/how.rs` | симулятор и разбор по шагам с кодом Napas |
| `/security` | `src/security.rs` | что защищено, на примерах, и что нет |
| `/progress` | `src/progress.rs` | готовность Telegram и Discord; процент считается из списка |
| `/changelog` | `src/main.rs` | из `../CHANGELOG.md` при сборке |

Куски кода на страницах `cargo test` сверяет с настоящими файлами: код Napas изменился — тест покажет, какую строку поправить.

```powershell
cd site
cargo run --release                 # http://127.0.0.1:8080
```

Переменные: `NAPAS_SITE_ADDR` (адрес, по умолчанию `127.0.0.1:8080`), `NAPAS_SITE_STATIC` (папка `static`).

## Ролики

`static/media/` снимается на стенде (вымышленный аккаунт, без сети):

```powershell
./scripts/stage.ps1 start; ./scripts/stage.ps1 stop   # собрать стенд
py scripts/stage_tour.py                                # все сцены; нужен Python с PyAV и Pillow
py scripts/stage_tour.py weather vault                  # только эти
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
