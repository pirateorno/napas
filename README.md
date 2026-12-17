# Napas

Нативный Rust-клиент для нескольких сервисов. Начальный срез проверяет модель личного аккаунта Discord, локальное хранение и интерфейс. Общий ход работ в [PLAN.txt](PLAN.txt), детали Discord в [DISCORD_CHECKLIST.md](DISCORD_CHECKLIST.md).

## Workspace

```text
Napas/
├── Cargo.toml
├── Cargo.lock
├── PLAN.txt
├── DISCORD_CHECKLIST.md
├── crates/
│   ├── napas-core/
│   │   └── src/{adapter.rs, events.rs, extensions.rs, model.rs, storage.rs, storage/}
│   └── napas-client/
│       └── src/{lib.rs, main.rs}
├── services/
│   └── napas-discord/
│       └── src/{lib.rs, rest.rs, gateway.rs}
└── scripts/
    └── check-tls-deps.ps1
```

- **napas-core** определяет модели с идентификаторами сервиса, объектобезопасный асинхронный `ServiceAdapter`, типизированный `EventBus` и профильное хранилище. Контракты аудио, MCP, синхронизации и плагинов можно реализовать в отдельных крейтах без добавления их зависимостей в ядро.
- **napas-client** открывает нативное окно Makepad. `PortalList` создаёт строки по мере отрисовки и переиспользует виджеты. Локальный ввод проходит через `EventBus`, а `SignalToUI` просит Makepad обновить окно. При ширине ниже 720 логических пикселей боковая навигация скрывается. GPU-шейдеры рисуют фон и знак Napas.
- **napas-discord** преобразует `READY` в модели ядра и содержит локальный REST/Gateway-транспорт. В `READY` проверяются серверы, папки, переписки, связи, присутствие, непрочитанные и сообщения. [Discord Gateway](https://docs.discord.com/developers/events/gateway)

## Поток данных

```text
Makepad UI ── команда ──► ограниченная mpsc-очередь ──► ServiceAdapter / Tokio
                                                            │
Discord HTTPS/WSS ◄────────────── wreq ◄─────────────────────┤
Discord HTTPS/WSS ──► wreq ──► sonic-rs ──► модели Napas ─────┘
                                                 │
                                      StorageEngine / worker
                                                 │ после записи
                                                 ▼
Makepad UI ◄── SignalToUI + проекция ◄──────── EventBus
```

Это схема интеграции. В текущем срезе REST-адаптер публикует состояние подключения, а окно демонстрирует мост `EventBus` → `SignalToUI` на локальных сообщениях. Общая очередь команд, Gateway и запись сетевых данных подключаются в следующих шагах.

Команды отправки и редактирования проходят через ограниченную очередь с результатом операции, чтобы применять backpressure. Уведомления идут через ограниченный `broadcast`; большие сообщения передаются как `Arc<UnifiedMessage>`. Если подписчик получает `Lagged`, он получает свежую страницу или проекцию из состояния и продолжает с новой версии. Сетевые операции и SQLite выполняются вне потока отрисовки. Будущий MCP направляет подтверждённые команды через тот же API адаптера.

## Сеть и хранение

- **wreq** обслуживает REST и WebSocket. `TransportConfig` принимает адреса loopback, заголовки, готовое значение авторизации и JSON Identify. Для стенда отключены прокси и перенаправления. Gateway ограничивает размеры как сжатых, так и распакованных данных. [wreq 0.15.3](https://docs.rs/wreq/0.15.3/wreq/)
- **sonic-rs** проверяет JSON на сетевой границе. Из необходимых полей получаются типизированные данные и общие модели. Архивный формат в сеть не передаётся. [sonic-rs](https://github.com/cloudwego/sonic-rs)
- **rkyv** хранит реконструируемый снимок навигации и последних сообщений. Снимок ограничен 16 МиБ и версионирован. Запись идёт во временный файл с атомарной заменой. Чтение загружает байты в выровненный буфер, проверяет структуру через `rkyv::access` и предоставляет заимствованный архив без десериализации дерева объектов. При несовместимом снимке вызывающий код может перестроить его из актуальных данных. [rkyv access](https://docs.rs/rkyv/latest/rkyv/fn.access.html)
- **SQLite FTS5** хранит историю. SQLite поставляется через `rusqlite/bundled`. Триггеры обновляют внешний FTS-индекс в той же операции, что и сообщение. Поиск использует параметризованную фразу, выдача ограничена 100 результатами. Индекс по каналу и времени обслуживает выборку последних сообщений. Формат архивированных записей в БД привязан к версии её схемы. Для `sqlite-vec` пригоден стабильный `messages.rowid`, к которому можно привязать отдельную таблицу эмбеддингов в будущей миграции. [SQLite FTS5](https://www.sqlite.org/fts5.html)
- **Дисковый LRU** отдаёт поток чтения для кешированного файла и обновляет время доступа. Бюджет ограничивает размер сохранённых медиа, верхняя граница составляет 4096 записей. Каждый профиль хранится в отдельной директории и обслуживается одним владельцем. Файлы кэша и сообщений содержат локальные данные приложения. Токены и параметры возобновления Gateway в снимок не входят.

## Проверка на Windows

Интерфейс использует [Makepad 2.0.0](https://github.com/makepad/makepad/tree/15cf31c3a0f67f762acf7c382b8322554b6415d3). Ревизия закреплена в `Cargo.toml` и `Cargo.lock`. Для первой загрузки нужен доступ к GitHub и crates.io. Если Cargo работает в автономном режиме, выполните `cargo --config net.offline=false fetch --locked`. Разметка и шейдеры находятся в `script_mod!` в `crates/napas-client/src/lib.rs`. На десктопе `napas_client::run()` запускает платформенный цикл событий Makepad в главном потоке.

Для Napas в `rust-toolchain.toml` закреплён Rust 1.100.1. Минимальная версия в манифесте — 1.98. Для сборки под Windows нужны Visual Studio C++ Build Tools. Для сборки сетевого транспорта `napas-discord` дополнительно нужны Git, CMake, NASM и libclang. Если bindgen не видит DLL, укажите её директорию в `LIBCLANG_PATH`.

```powershell
cargo run --locked -p napas-client
cargo test --locked --workspace
./scripts/check-tls-deps.ps1
```

TLS-проверка сканирует `Cargo.lock`, который охватывает разрешённые Cargo зависимости всех платформ. Она требует BoringSSL и завершится ошибкой при появлении `openssl-sys`. В текущей ветке `wreq` нативные привязки называются `btls-sys`. Путь до привязок показывает `cargo tree --locked -p napas-discord -i btls-sys`.

Режим `fixture-preview` загружает сообщения из той же фикстуры `sample_ready.json`, которую читает тест протокола и хранилища. Он включает декодер Discord без фичи `transport`, поэтому для этой команды BoringSSL не требуется.

```powershell
cargo run --locked -p napas-client --features fixture-preview
```

Для локального транспорта скопируйте `.env.example` в `.env`. Адреса REST и Gateway должны указывать на loopback. Если стенд проверяет заголовок Authorization, задайте `PRISM_SESSION_PROFILE=loopback` и сохраните полное значение заголовка через скрытый ввод. Конфигурация загружается через `DiscordClient::from_env_file(".env")`.

```powershell
cargo run --locked -p napas-discord --example session_keyring -- save loopback
cargo run --locked -p napas-discord --example session_keyring -- check .env
```

Подключены Windows Credential Manager, Apple Keychain и Linux kernel keyring. Тест нативного хранилища запускается на Windows. [Keyring](https://docs.rs/keyring/3.6.3/keyring/)

### Вход в аккаунт

Экран входа включается фичей `discord-login`. Она подключает сетевой транспорт и BoringSSL, поэтому сборка по умолчанию и Android-библиотека остаются без него. Настройки берутся из `.env` в текущей папке или из файла, указанного в `PRISM_ENV_FILE`. Профиль хранилища задаёт `PRISM_SESSION_PROFILE`, по умолчанию используется `discord`.

```powershell
cargo run --locked -p napas-client --features discord-login
```

Для проверки чата с тестовым аккаунтом запустите `cargo run --locked -p napas-discord --example mock_discord`. Создайте отдельный `.env.mock` по активным loopback-настройкам из `.env.example`, поставьте порт `19090` в обоих URL и задайте `PRISM_SESSION_PROFILE=mock-discord`. Перед запуском Napas укажите `$env:PRISM_ENV_FILE = ".env.mock"`. В форме входа используйте тестовый токен `mock.token.local`. Сервер хранит сообщения в памяти и рассылает изменения всем подключённым клиентам.

При запуске Napas ищет сохранённый вход и ждёт READY. Если входа нет или хранилище не ответило за 10 с, открывается форма. Сначала нужно отметить «Это мой аккаунт, вхожу сам», затем войти по email или телефону с паролем (с шагом MFA, если он есть) или вставить готовый токен сессии. Токен сохраняется в системное хранилище только после READY. «Выйти» удаляет сохранённую запись, но не отзывает сессию на сервере. Логика входа (`napas_discord::auth`) не зависит от сети, сетевая часть находится в `login.rs`. По умолчанию транспорт работает с loopback-адресами. Для подключения к Discord используйте блок настроек `PRISM_ALLOW_DISCORD_REMOTE=1` из `.env.example`. Правила разбора ответов перенесены из Serein (`discord-api/src/login.rs`, MIT OR Apache-2.0). Свойства клиента для REST и Gateway формирует `fingerprint.rs`. Окна hCaptcha, QR-входа и входа через веб-страницу пока нет.

Релиз использует Thin LTO и сохраняет переносимый набор инструкций по умолчанию. Для локального сравнения на x86-64 или AArch64 можно собрать с `RUSTFLAGS="-C target-cpu=native"`. Эта настройка применяется к crate-графу целиком, поэтому её включают для конкретной тестовой машины. На целевых мобильных устройствах предстоит проверить SIMD, safe area и бюджет кадра 8,33 мс при 120 Гц. [Рекомендации sonic-rs по SIMD](https://github.com/cloudwego/sonic-rs#quick-to-use-sonic-rs)

## Android ARM64

Makepad экспортирует JNI-вход из библиотеки UI. До перехода на Makepad 2 сборка `libnapas_client.so` проверялась с NDK 27.1 и API 29. Для C-компилятора используйте `aarch64-linux-android29-clang`, для линковки через обычный `clang` передайте `-C link-arg=--target=aarch64-linux-android29`. Команда Cargo для нативной библиотеки приведена ниже. Упаковка Android-приложения и проверка на устройстве идут отдельным этапом.

```powershell
cargo rustc --locked -p napas-client --lib --target aarch64-linux-android --crate-type cdylib
```
