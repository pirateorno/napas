# AGENTS.md — Руководство по проекту Napas Client

Этот файл описывает устройство репозитория **Napas**, ключевые архитектурные правила, команды сборки и проверки, а также работу с директорией `sources/`, где лежат эталонные исходники других клиентов.

---

## 1. Что такое Napas Client

**Napas Client** (раньше Prism) — нативный кроссплатформенный клиент на Rust (UI на **Makepad**), объединяющий несколько сервисов в одном приложении.
На текущем этапе реализованы база ядра, локальное хранилище и два мессенджера:
- **Telegram** (личный клиент на базе `grammers` 0.12: вход с 2FA, диалоги, папки/фильтры, фото/документы/Lightbox, ответы, правка/удаление, анти-удаление, реакции, закреплённые сообщения, статусы прочтения и набора, Избранное/Архив).
- **Discord** (клиент личного аккаунта: локальная модель `READY`, REST/Gateway транспорт на `wreq` + `sonic-rs`, нативный экран входа, `mock_discord`, Keyring; доработка дерева каналов, прав, медиа и голоса идёт по этапу 6 в `PLAN.txt`).

Общий мастер-план развития (включая будущие этапы: Floating Island / оверлей Windows, изолированные профили с анти-докс фильтром, `napas-audio` + Galaxy Buds 3 FE + YouTube, сырые логи + Whisper + MCP, P2P-синк на `iroh + loro`, WASM-плагины и Android) зафиксирован в `PLAN.txt`.

---

## 2. Структура репозитория

```text
napas/
├── Cargo.toml                  # Workspace (edition 2024, rust-version 1.98, resolver 3)
├── Cargo.lock
├── README.md                   # Документация по архитектуре, TLS и запуску
├── CHANGELOG.md               # Что нового по версиям; показывается на «Главной»
├── PLAN.txt                    # Мастер-план по этапам (от базового ядра до плагинов и мобайла)
├── TELEGRAM_METHODS.txt        # Сводка методов grammers 0.12 / Telegram API layer 233
├── .env.example                # Шаблон переменных окружения (loopback Discord, TG API ID/HASH)
├── crates/
│   ├── napas-core/             # Общие модели, ServiceAdapter, EventBus, StorageEngine, Markdown
│   └── napas-client/               # Нативный UI на Makepad (окна, шейдеры, чаты, вход, воркеры)
├── services/
│   ├── napas-discord/          # Адаптер Discord: REST, Gateway, auth/login, payload, keyring
│   ├── napas-spotify/          # Spotify Web API (PKCE-вход, трек, обложка, управление) + тексты LRCLIB на wreq
│   └── napas-telegram/         # Адаптер Telegram на grammers 0.12
├── site/                      # Сайт Napas: axum + maud, свой Cargo.lock (не в workspace). Страницы — src/*.rs; ролики — scripts/stage_tour.py.
│                              #   Готова функция Telegram/Discord — поменяй её строку в src/progress.rs. Код на страницах сверяет с исходниками `cargo test` в site/
├── scripts/
│   ├── stage.ps1              # Napas на вымышленном аккаунте: открыть экран и снять его
│   ├── stage_video.py         # Видео того же стенда (mp4)
│   ├── release.ps1            # Релиз: номер версии, дата в CHANGELOG.md, коммит и тег
│   └── check-tls-deps.ps1      # Проверка Cargo.lock: только BoringSSL (btls-sys), без openssl-sys
└── sources/                    # Справочные исходники других клиентов (НЕ часть сборки Napas!)
    ├── icons/                  # Lucide и Simple Icons, локальные SVG для интерфейса
    ├── Serein-main/            # Rust-клиент Discord (egui/wgpu)
    ├── td-master/              # TDLib (C++ библиотека Telegram + TL-схемы)
    └── tdesktop-dev/           # Telegram Desktop (C++ / Qt)
```

### Основные крейты Napas

1. **`crates/napas-core`** (`src/lib.rs`)
   - `model.rs` — унифицированные модели с идентификаторами сервиса (`ServiceId`, `EntityId`, `UnifiedUser`, `UnifiedGuild`, `UnifiedChannel`, `ChannelKind`, `GuildFolder`, `UnifiedMessage`, `StateSnapshot`, `ReadState`, `PresenceStatus`, `RelationshipKind`, `UnifiedAudioTrack`, реакции и др.).
   - `adapter.rs` — объектобезопасный асинхронный трейт `ServiceAdapter` (`connect`, `disconnect`, `synchronize`, `execute(ServiceAction)`) и `ToolDescriptor` (задел под подтверждаемые действия через MCP).
   - `events.rs` — `EventBus` на ограниченном `tokio::sync::broadcast` (`NapasEvent`, `ConnectionState`).
   - `extensions.rs` — трейты-заглушки для будущих модулей без затягивания их зависимостей в ядро: `AudioEngine`, `McpRegistry`, `SyncEngine`, `PluginHost`.
   - `markdown.rs` — общий разбор Markdown (`pulldown-cmark`).
   - `vault.rs` — сейф мастер-пароля: Argon2id → KEK → случайный DEK в `vault.bin` профиля (XChaCha20-Poly1305, заголовок — AAD, стоимость Argon2 из файла ограничена). После `Key::activate()` подключи DEK шифруют профиль: `vault::seal`/`unseal` для `state.rkyv`, `MediaCache` и `telegram.session` (при открытом сейфе незашифрованный файл или база отклоняются: миграции нет), ключ SQLite — в `storage::connect`. `vault::backup`/`restore` — копия `vault.bin` и возврат из неё (существующий файл заменяется, только если копия открывает данные этого профиля). `vault/tpm.rs` (Windows) — вход по PIN: DEK дополнительно обёрнут RSA-ключом в TPM (`vault.tpm`); тест с настоящим TPM помечен `#[ignore]`, т.к. тратит попытку счётчика блокировки. Файлы запечатываются под свой путь (`NAPAS-ENC2`: AAD — путь внутри профиля, файл, скопированный на чужое место или в другую Персону, не откроется); старые `NAPAS-ENC1` читаются и переписываются при следующей записи. Токены Discord (`<папка Персоны>/discord.token`) и Spotify (`spotify.token` в корне) — `vault::save_secret`/`load_secret`; запись из keyring при первом чтении переезжает в сейф.
   - **Бывший Prism:** всё в коде, файлах и ОС называется Napas (крейты `napas-*`, сигнатуры `NAPAS-*`, keyring `napas-*`, переменные `NAPAS_*`).
   - `links.rs` — инспектор ссылок без сети: очистка трекеров, предупреждения, разбор редиректов. Сеть — в `napas-client/src/link_worker.rs` (`wreq` + socks5h прокси персоны), окно — `chat_ui/inspector.rs`; веб-ссылки открывай через `App::open_web_link`, не `open_link` напрямую.
   - `personas.rs` — Группы и Персоны: `Registry` в `personas.json` (запечатан сейфом). Данные Персоны — в `personas/<id>/`, а у первой (`main`) — в корне профиля. Корень (`chat_worker::profile()`) хранит только общее: `vault.bin`, `vault.tpm`, `personas.json`. `save_group`/`open_group`/`import_group` — Группа в файле `.napas` (конверт общий с доской, `board_export::lock`/`unlock`; сессий в нём нет). Группа может быть пустой; часовой пояс — имя IANA (`Passport.zone`), старый `utc_offset_minutes` читается как запасной.
   - `board.rs` — «Доска»: карточки (заметка, снимок сообщения, человек), связи и рамки; до 6 досок Персоны в одном `board.json` (запечатан сейфом; повреждённый файл не открывается и не перезаписывается). Экран — `napas-client/src/chat_ui/board.rs`, холст — `board_view.rs`, график онлайна — `online_chart.rs`.
     Рядом: `entities.rs` (поиск кошельков, ссылок, телефонов в тексте), `board_graph.rs` (путь, соседи, раскладка), `board_export.rs` (экспорт и `.napas`); в клиенте — `chat_ui/board_tools.rs` (меню и инструменты) и `board_timeline.rs`. Проверка на стенде: `python scripts/board_check.py walk` и `speed 1500`. Пример на 100 карточек: `cargo run -p napas-core --example demo_board -- <файл.napas> <пароль>` (на стенде — `--board-file`).
   - `storage.rs` + `storage/` (`chat.rs`, `chat.sql`, `anti_delete.sql`, `reactions.sql`, `client_state.rs`, `client_state.sql`, `media.rs`, `schema.sql`) — `StorageEngine` и `MediaCache`. В `client_state.sql` (схема v14) — и напоминания к сообщениям: воркер раз в 5 с выдаёт наступившие (каждое один раз), UI (`chat_ui/reminders.rs`) показывает уведомление с переходом к сообщению. Там же — правила автозагрузки медиа (тип × вид чата × лимит размера), их проверяет воркер Telegram перед авто-скачиванием. `events.sql`/`events.rs` (схема v15, индексы — `events_index.sql`, v16) — `events_log` (набор текста, смена имени/@username/bio/фото, старт/стоп/офлайн Napas; 90 дней) и `profile_seen` (последние значения профиля); пишет только воркер. `people.sql`/`people.rs` (v17) — автор сообщения, участники групп, пересечения и таймлайн. `archive.rs` — архив медиа `archive_blobs/` со своим `archive.sqlite3`, вне `MediaCache`.

2. **`crates/napas-client`** (`src/lib.rs`, `src/main.rs`)
   - UI на `makepad-widgets 2.0.0 (Git, rev в Cargo.toml)`, `PortalList` для виртуализированных списков. **Вся разметка `script_mod!`, GPU-шейдеры (`NapasMaterial`) и шаблоны виджетов лежат в `src/lib.rs`**, а логика экрана чата — в `chat_ui.rs`.
   - `chat_ui.rs`, `telegram_ui.rs`, `telegram_media.rs`, `login_ui.rs` — экраны и виджеты чатов, медиа/Lightbox и входа. `chat_ui/home.rs` — «Главная» (непрочитанное обоих сервисов: список закрытого присылает его воркер, `Response::Unread`, не чаще раза в 5 с), `chat_ui/forward.rs` — окно пересылки, `chat_ui/schedule.rs` — календарь и быстрое время отправки, `chat_ui/profile.rs` — окно «О чате» поверх чатов (`profile_layer`), `chat_ui/stories.rs` — ряд историй над списком чатов, `chat_ui/settings.rs` — единый экран настроек (Ctrl+,), `chat_ui/personas.rs` — страница и меню Персон (пустое поле прокси при сохранении оставляет прежний прокси, убирает его только «Убрать прокси»). Список (`PortalList`) внутри всплывающего меню держи в `MessageMenuOverlay`: только он держит слой открытым между шагами отрисовки списка. `chat_ui/palette.rs` — командная палитра (Ctrl+P всегда, Ctrl+K вне поля ввода: внутри него Ctrl+K отдан под ссылку при форматировании). `chat_ui/keys_help.rs` — список клавиш (Ctrl+/): новое сочетание добавляй строкой в `keys_help` в `lib.rs`. Кнопку-иконку оборачивай в `Tip{ text: "…", кнопка }`, подсказки рисует `TipLayer` в конце окна. `map_view.rs` + `map_worker.rs` — карта в окне геопозиции (`Modal::Location`): плитки OpenStreetMap только через прокси Персоны, кэш запечатан в `<папка Персоны>/map` (его чистит «Очистить кэш»); стенд и отладочная сборка берут плитки с `NAPAS_MAP_URL`. `menu_prefs.rs` — какие необязательные пункты есть в меню сообщения (файл `message_menu` рядом со `skin`). Запись голосовых и кружков (`voice.rs`, `camera.rs`): удержание одной кнопки, затем `review` — без «Отправить» запись никуда не уходит.
     - **Важно про вставку картинок на Windows (`telegram_media.rs` / `chat_ui.rs`):** в `telegram_media::windows_paste` используется Win32-хук `WH_GETMESSAGE`, который устанавливается в `run()` в потоке Win32 до запуска Makepad 2 и для вставки изображения подменяет `Ctrl+V` на `VK_F12` через защёлку `IMAGE_PASTE` (`take_image_paste()`). Не удаляй обработку `KeyCode::F12` в `chat_ui.rs` как «лишнюю».
   - `vault_ui.rs` — экран сейфа: до первого входа `start_session` (воркеры, Spotify, вход Discord) не вызывается; блокировка (Ctrl+Shift+L, простой, Win+L) завершает сессию целиком: воркеры, Telegram, Discord и Spotify останавливаются, `vault::deactivate()` зануляет ключи файлов и SQLite (запись без ключа после первого входа запрещена, открытым текстом ничего не пишется); разблокировка тем же сейфом (`Key::matches_active`) снова вызывает `start_session`. `tray.rs` (Windows) — значок в трее (API трея Makepad): закрытие главного окна (`WindowCloseRequested`) только прячет его, выход — пункт «Выход» в меню значка; автозапуск — значение `Napas` в `HKCU\…\Run` с флагом `--tray`. `guard.rs` (Windows) — защита процесса, глобальная Ctrl+Alt+Shift+L (экстренный выход) и сигналы блокировки.
   - **SQLite = SQLite3 Multiple Ciphers:** `vendor/libsqlite3-sys` (форк 0.41.0 через `[patch.crates-io]`) собирает `sqlite3mc-src` вместо обычного `sqlite3.c`. При обновлении `rusqlite` обнови и форк, иначе шифрование базы пропадёт.
   - `chat_worker.rs` + `chat_worker/{network.rs, telegram.rs}`, `login_worker.rs` — фоновые Tokio-воркеры; обновление UI идёт через `ToUISender<Response>` + `SignalToUI`.
   - Фичи в `crates/napas-client/Cargo.toml`:
     - `default = ["fixture-preview", "telegram", "spotify", "link-inspector"]`. `spotify` (вкладка «Музыка») и `link-inspector` (инспектор ссылок) тянут BoringSSL на Windows; без них сборка обходится без него.
     - `fixture-preview` — предпросмотр на данных `services/napas-discord/tests/sample_ready.json`.
     - `telegram` — интеграция с `napas-telegram`, декодирование картинок (`image`), буфер обмена (`arboard`) и диалог файлов (`rfd`) на десктопе.
     - `discord-login` — включает нативный экран входа Discord (`napas-discord/transport` + BoringSSL) и модули `chat_worker/network.rs` и `login_worker.rs` (`network`).

3. **`services/napas-discord`**
   - `device.rs` — хранение cookies устройства в памяти между входом и REST-запросами.
   - `fingerprint.rs` — свойства клиента для REST и Gateway.
   - `auth.rs` — чистая (несетевая) логика разбора/валидации входа (с правилами из `Serein`).
   - `login.rs` — сетевой логин, MFA, проверка сессии (`verify_session`, `/users/@me` + READY).
   - `rest.rs` — REST-клиент на `wreq` с глобальным и по-маршрутным rate limiter (`X-RateLimit-*`, 429 backoff).
   - `gateway.rs` — WebSocket Gateway (`Identify`, `Heartbeat`/ACK, `zlib-stream`, `Resume`).
   - `payload.rs` — разбор JSON (`READY`, каналы, гильдии, сообщения) через `sonic-rs`.
   - `session.rs` — `TransportConfig`, `SessionKeyring` (Windows Credential Manager / Keychain / Linux keyring) и `zeroize`. Discord живёт внутри Персоны: запись keyring `<профиль>.<id персоны>` (у `main` — прежняя), прокси Персоны (`ConfiguredTransport::with_proxy`, socks5h) для входа, REST, Gateway и `/app`, cookies устройства — на одну сессию. Spotify, наоборот, общий: Персоны и их прокси на него не действуют, смена Персоны его не перезапускает (останавливает только блокировка).
   - `local.rs` — локальные вспомогательные структуры.
   - `examples/` — `mock_discord.rs` (локальный стенд на одном порту `127.0.0.1:19090`: сервер делает `socket.peek` и сам роутит REST `/api/v10/` и WebSocket `GET /gateway`, отдельного порта 19091 нет) и `session_keyring.rs`.
   - `tests/` — `fixture.rs`, `login.rs`, `loopback.rs`, `session_config.rs`, `sample_ready.json`.
   - Фича `transport` (по умолчанию включена в крейте, но выключена в зависимости `napas-client` без `discord-login`) подключает `wreq`, `keyring`, `dotenvy`, `tokio`.

4. **`services/napas-telegram`**
   - Обёртка над `grammers-client` / `grammers-mtsender` / `grammers-session` (`0.12`).
   - `config.rs` — загрузка `NAPAS_TG_API_ID` / `NAPAS_TG_API_HASH`.
   - `session.rs`, `file_session.rs` — `TelegramSession`, шаги авторизации (`LoginState`), файловая сессия.
     - **Инвариант `FileSession` (`telegram.session`):** этот JSON-файл хранит только `api_id`, `home_dc`, `dc_options`, `peers` (`access_hash`), `updates` (`UpdatesState`) и `dialog_states`, а сами сообщения и медиа лежат отдельно в `StorageEngine` (`accounts/<id>/messages.sqlite3`).
   - `client.rs` — `TelegramClient`, `TelegramDialogs`, `TelegramMessage`, события, работа с историей, отправкой, медиа, реакциями, закрепами.
   - `dialog_state.rs` — состояние диалогов (`DialogState`, `DialogChange`, `UserPresence`).
   - `convert.rs`, `markdown.rs` — конвертация моделей и UTF-16 сущностей в Markdown (`entities_to_markdown`).
     - **Инвариант ID сообщений (`convert.rs`):** для каналов формат `message:<dialog_id>:<msg_id>`, а для личек и обычных групп — `message:<msg_id>` (без peer), потому что MTProto-апдейты удаления вне каналов приходят только со списком ID без указания чата. Не «унифицируй» этот формат — иначе сломается анти-удаление в личных чатах.

---

## 3. Ключевые архитектурные инварианты

1. **Никакой сети и SQLite в UI-потоке.**
   Весь ввод-вывод, SQLite и сетевые вызовы выполняются в фоновых воркерах Tokio. UI общается через ограниченные очереди команд (backpressure).
   - **Фактический транспорт в UI vs `EventBus`:** сейчас реальные воркеры (`chat_worker/telegram.rs` и `chat_worker/network.rs`) отправляют обновления в UI напрямую через `ToUISender<Response>` + `SignalToUI` в обход `EventBus`. Через `EventBus` пока работает только оффлайн-стенд `LocalSession` (и там `chat_worker.rs` читает лишь `NapasEvent::Typing`). При этом `EventBus` — целевой контракт для межсервисных событий, будущих модулей и `activity_log`; при подписке на него в случае `Lagged` нужно перезагружать свежую проекцию/страницу, а не падать.
2. **Двухуровневое локальное хранилище (`StorageEngine`) — по одному владельцу на профиль.**
   - **Снимок (`rkyv`)**: навигация и последние сообщения; лимит `MAX_SNAPSHOT_BYTES = 16 MiB`, версионированный заголовок (`NAPAS-SNAPSHOT`), запись через временный файл с атомарной заменой, чтение без десериализации через `rkyv::access`. Секреты (токены, параметры Resume) в снимок **не** попадают.
   - **SQLite (`rusqlite/bundled`)**: WAL-режим, `FTS5` для поиска по сообщениям, триггеры, мягкое удаление (`deleted_at` / `anti_delete.sql`), история правок и реакции.
   - **Дисковый LRU (`MediaCache`)**: лимит по байтам и верхняя граница по количеству записей (4096).
3. **Строго BoringSSL, никакого `openssl-sys`.**
   Для `wreq` используется `btls-sys` (и `webpki-roots`). После любых изменений зависимостей обязательно запускай `./scripts/check-tls-deps.ps1`.
4. **Безопасность и границы транспорта.**
   - JSON на сетевой границе разбирается через `sonic-rs`.
   - Пароли, токены, MFA-коды и тикеты в памяти оборачиваются/зануляются через `zeroize`, в ОС хранятся через `keyring`.
   - По умолчанию транспорт Discord настроен на loopback (см. `.env.example`); удалённый Discord включается явно через `NAPAS_ALLOW_DISCORD_REMOTE=1`.
   - Не обходить анти-бот/CAPTCHA механизмы и не подменять TLS-отпечатки без явной задачи от пользователя.

---

## 4. Команды сборки, запуска и проверки (Windows / Android)

```powershell
# Обычный запуск UI (по умолчанию: fixture-preview + telegram; на Windows с BoringSSL для Spotify)
cargo run --locked -p napas-client

# Только предпросмотр фикстуры Discord
cargo run --locked -p napas-client --features fixture-preview

# Запуск с нативным входом Discord (требует Git, CMake, NASM, libclang / LIBCLANG_PATH)
cargo run --locked -p napas-client --features discord-login

# Запуск локального мок-сервера Discord и проверка keyring
cargo run --locked -p napas-discord --example mock_discord
cargo run --locked -p napas-discord --example session_keyring -- save loopback
cargo run --locked -p napas-discord --example session_keyring -- check .env

# Прогон тестов workspace (ВНИМАНИЕ: в napas-client по умолчанию выключена фича discord-login,
# поэтому без --all-features модули login_worker.rs (network) и chat_worker/network.rs не компилируются!)
cargo test --locked --workspace

# Полная проверка napas-client, включая discord-login (требует CMake, NASM, libclang)
cargo test --locked -p napas-client --all-features
cargo check --locked -p napas-client --features discord-login

# Проверка TLS-зависимостей (запрет openssl-sys, наличие boring-sys/btls-sys)
./scripts/check-tls-deps.ps1

# Всё сразу: 6 комбинаций фич по очереди (-j 2), тесты, Clippy, cargo audit, TLS. -Quick — без тестов
./scripts/check-all.ps1

# Посмотреть дизайн: Napas на вымышленном аккаунте Telegram, окно скрыто (-Show — показать).
# Открывает любой экран и снимает его, не трогая мышь, интернет и настоящий профиль (свой — target/stage).
# Имена кнопок — id из script_mod!; b=1 — правая кнопка; все команды — help.
./scripts/stage.ps1 start
./scripts/stage.ps1 ui act q=path=settings_open press wait=1
./scripts/stage.ps1 grab out=C:/shot.png
./scripts/stage.ps1 stop
# Видео того же стенда — scripts/stage_video.py (Python с PyAV; `Recorder("--board")` — история для «Доски»).

# Сборка нативной библиотеки для Android ARM64 (NDK 27.1+, API 29)
cargo rustc --locked -p napas-client --lib --target aarch64-linux-android --crate-type cdylib
```

---

## 5. Папка `sources/` — как ею пользоваться

> **Правило поиска:** при поиске по коду Napas **всегда исключай `sources/`** (например, `--glob '!sources/**'` в `rg` или поиск только по `crates/`, `services/`). Папки `td-master`, `tdesktop-dev` и `Serein-main` огромны — слепой поиск по корню мгновенно забьёт контекст десятками тысяч строк чужого C++/Rust. Внутрь `sources/` заходи только точечно, как в справочник.

Директория `sources/` содержит **эталонные исходники сторонних клиентов**. Они **не входят в workspace Napas** и не компилируются вместе с ним — это локальная база знаний.

**Когда туда смотреть:**
Если при разработке фичи в Napas непонятно:
- как устроен протокол, порядок сетевых запросов, формат JSON/TL-ответов или обработка конкретных кодов ошибок;
- как в оригинале работают сложные клиентские механизмы (расчёт `Permissions` в Discord, `ReadState`/Ack, папки серверов, Voice Gateway, `Pts`/обновления в Telegram, альбомы, цитаты/Reply, фильтры диалогов, `FileReference`, автоподгрузка истории и т.п.);
- какие граничные случаи нужно учесть;

— **иди в `sources/` и изучай, как соответствующая функция реализована там**.
Используй `sources/` как референс по алгоритмам и протоколу, перенося логику в архитектуру Napas (`napas-core`, `napas-client` / Makepad, `sonic-rs`, `wreq`, `grammers`). Не копируй бездумно зависимости или UI-фреймворки из `sources/` (`egui`, `Qt`, `OpenSSL` и т.п.), а при заимствовании отдельных правил из `Serein` сохраняй пометку об источнике (MIT OR Apache-2.0), как это уже сделано для `login.rs`.

### Карта содержимого `sources/`

#### 5.1. `sources/Serein-main/` — нативный Rust-клиент Discord (`egui` + `wgpu`)
Самый близкий по языку и целям референс для `napas-discord` и будущих Discord-фич:
- **`AGENTS.md` и `docs/`** — подробная документация по архитектуре и протоколу:
  - `docs/authentication.md` — поток входа, MFA, капча, обработка 429 (на его основе уже построена часть `napas-discord/src/auth.rs` и `login.rs`).
  - `docs/discord-compatibility.md`, `docs/architecture.md`, `docs/voice.md`, `docs/storage-policy.md`, `docs/performance.md`, `docs/threat-model.md`.
- **`crates/discord-protocol/src/`** — структуры wire-протокола и парсинг событий/сущностей:
  - `ready.rs`, `read_state.rs`, `guild_folders.rs`, `permissions.rs`, `messaging_permissions.rs`, `embeds.rs`, `attachments.rs`, `reactions.rs`, `pins.rs`, `polls.rs`, `threads.rs`, `thread_members.rs`, `forum.rs`, `presence.rs`, `relationships.rs`, `search.rs`, `stickers.rs`, `gifs.rs`, `typing.rs`, `notifications.rs`.
- **`crates/discord-api/src/`** — REST-запросы к Discord:
  - `login.rs`, `upload.rs` (и `upload/`), `channel_actions.rs`, `server_actions.rs`, `server_roles.rs`, `server_invites.rs`, `guild_folders.rs`, `group_actions.rs`, `interactions.rs`, `message_options.rs`, `profile_edit.rs`, `user_actions.rs`, `forum.rs`.
- **`crates/discord-gateway/src/`** — WebSocket Gateway:
  - `compression.rs`, `channel_events.rs`, `thread_events.rs`, `presence.rs`, `member_search.rs`, `remote_auth.rs` (QR-вход), `voice.rs`, `activity.rs`.
- **`crates/discord-voice/src/`** — голосовой стек и стриминг:
  - `transport.rs`, `crypto.rs`, `audio.rs`, `microphone.rs`, `mixer.rs`, `jitter.rs`, `capture.rs`, `screen.rs`, `video*.rs` (приём/декодирование/кодирование видео).
- **`crates/client-core/src/`** — бизнес-логика клиента:
  - `permissions.rs` (расчёт битовых масок прав и перезаписей), `channel_list.rs`, `guild_folders.rs`, `read_state.rs`, `replies.rs`, `forwarding.rs`, `reactions.rs`, `polls.rs`, `search.rs`, `auth.rs`, `captcha.rs`, `typing.rs`, `slowmode.rs`.
- **`crates/deepfilternet/`** — интеграция нейросетевого шумоподавления DeepFilterNet3.
- **`crates/local-store/`**, **`crates/session-cache/`**, **`crates/ui/`** — кэширование и UI-паттерны.

#### 5.2. `sources/td-master/` — TDLib (официальная C++ библиотека Telegram)
Лучший источник истины по **протокольной логике, синхронизации, состояниям и TL-схемам Telegram**:
- **`td/generate/scheme/`** — полные `.tl`-схемы:
  - `telegram_api.tl` — методы и типы MTProto API Telegram (удобно сверять вместе с `TELEGRAM_METHODS.txt` и типами в `grammers`).
  - `mtproto_api.tl`, `td_api.tl`, `e2e_api.tl`, `secret_api.tl`.
- **`td/telegram/`** — реализация всех доменных менеджеров (почти для каждой подсистемы есть пара `FooManager.h` / `FooManager.cpp`):
  - Диалоги, папки и сообщения: `DialogManager.*`, `DialogFilterManager.*`, `MessagesManager.*`, `MessageQueryManager.*`, `DraftMessageManager.*`, `ForumTopicManager.*`, `SavedMessagesManager.*`.
  - Авторизация и безопасность: `AuthManager.*`, `PasswordManager.*`, `PrivacyManager.*`, `SecretChatsManager.*`.
  - Синхронизация и обновления: `UpdatesManager.*`, `PtsManager.h`, `StateManager.*`, `ConfigManager.*`.
  - Медиа и файлы: `FileReferenceManager.*` (как обновлять протухшие `file_reference`), `DownloadManager.*`, `DocumentsManager.*`, `VideosManager.*`, `VoiceNotesManager.*`, `VideoNotesManager.*`, `AnimationsManager.*`, `StickersManager.*`, `WebPagesManager.*`.
  - Прочее: `ReactionManager.*`, `PollManager.*`, `NotificationSettingsManager.*`, `OnlineManager.*`, `DialogActionManager.*` (индикаторы набора/записи), `TranscriptionManager.*`, `CallManager.*`, `GroupCallManager.*`.

#### 5.3. `sources/tdesktop-dev/` — Telegram Desktop (C++ / Qt)
Лучший источник истины по **пользовательским сценариям, UI-поведению и десктопной механике Telegram**:
- **`Telegram/SourceFiles/AGENTS.md`** — подробный внутренний атлас (`Source atlas`) с картой всех каталогов и ответственностей `tdesktop`.
- **`Telegram/SourceFiles/api/` и `apiwrap.cpp/.h`** — как клиент собирает и вызывает запросы к Telegram API (`api_chat_filters.*`, `api_cloud_password.*`, `api_chat_participants.*`, `api_bot.*` и др.).
- **`Telegram/SourceFiles/data/`** — клиентские модели: `Data::Session` (`data_session.*`), пиры (`data_peer*`, `data_user*`, `data_channel*`), треды и фильтры (`data_chat_filters*`, `data_forum*`), медиа (`data_photo*`, `data_document*`, `data_web_page*`), стикеры и реакции (`stickers/`, `data_message_reaction*`).
- **`Telegram/SourceFiles/dialogs/`** — список диалогов, поиск, архив, папки/фильтры.
- **`Telegram/SourceFiles/history/` и `history/view/`** — рендеринг истории сообщений, пузыри, ответы/цитаты (`history_view_reply*`, `history_view_rich_quote*`), медиа внутри сообщений (`history/view/media/`), панель ввода (`history/view/controls/`), реакции (`history/view/reactions/`), верхние панели (`history_view_top_bar_widget*`, `history_view_pinned_bar*`).
- **`Telegram/SourceFiles/media/` и `storage/`** — загрузка/выгрузка файлов, потоковое воспроизведение, кеширование медиа; также рядом в `Telegram/` лежат `lib_lottie/`, `lib_webrtc/`, `lib_ui/` (включая `lib_ui/ui/text/` для работы с текстом и `TextWithEntities`).
- **`Telegram/SourceFiles/chat_helpers/`** — автодополнение `@`/`#`/`/`, пикеры эмодзи/стикеров/GIF, форматирование ввода.
- **`Telegram/SourceFiles/window/`** — окна, уведомления (`notifications_*`), переключение чатов и тем (`themes/`).

---

#### 5.4. `sources/icons/` — локальные иконки

- `lucide/<имя>.svg` — контурные иконки для действий и навигации. В соседних JSON есть метаданные, включая авторов и варианты применения.
- `simpleicons/<имя>.svg` — логотипы сервисов и брендов, например `telegram.svg`.
- Ищи нужный файл точечно внутри соответствующего набора. Перед использованием проверь условия лицензии и правила бренда. Переноси в ресурсы Napas только выбранные SVG, сохраняя `viewBox` и необходимые атрибуции. Сборка не должна зависеть от наличия `sources/`.

---

## 6. Как подходить к задачам в этом репозитории

1. Перед крупной доработкой сверься с `PLAN.txt` (там же чеклист Discord — этап 6 — и раздел «БАГИ И ТЕХДОЛГ»), чтобы не нарушать текущий этап и архитектурные границы.
2. Если задача касается протокола Discord/Telegram, неочевидной обработки событий или воспроизведения поведения официального/нативного клиента — сначала найди аналогичный узел в `sources/` (`Serein-main`, `td-master`, `tdesktop-dev`) и проверь детали реализации там.
3. Пиши компактные, неблокирующие изменения: сетевую логику и парсинг держи в `services/napas-*`, общие модели/БД — в `crates/napas-core`, отображение и взаимодействие с Makepad — в `crates/napas-client`.
4. После изменений прогоняй `cargo test --locked --workspace` (или таргетированные тесты + проверку UI-сборки) и `./scripts/check-tls-deps.ps1`, если менялись зависимости или `Cargo.lock`.
   - Telegram проверяется без интернета: `services/napas-telegram/tests/fake/mod.rs` — подставной сервер (настоящий MTProto на 127.0.0.1). На нём стоят `tests/client.rs` и сквозные тесты окна `crates/napas-client/src/chat_ui/telegram_tests.rs`. Новый метод API — новая ветка в `answer`. В тестах `chat_worker::profile()` — временная папка, настоящий профиль они не трогают.
5. Заметное пользователю изменение — строка в `[Unreleased]` файла `CHANGELOG.md` в том же коммите, простыми словами (рефакторинг, тесты и документы не пишем). Версия одна на workspace (`Cargo.toml`); релиз — `./scripts/release.ps1 patch|minor|major` после `./scripts/check-all.ps1`: скрипт поднимает номер, датирует список, делает коммит и тег `vX.Y.Z`, но не пушит. Сам агент версию не поднимает и релиз не делает — только после явного согласия пользователя. Но предлагать обязан: когда в `[Unreleased]` накопилось заметное и оно проверено (обычно после пуша), напиши, какой номер предлагаешь и почему (`minor` — есть новое, `patch` — только исправления).
