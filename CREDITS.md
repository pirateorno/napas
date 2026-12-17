# Credits

Napas Client использует эти открытые проекты. Спасибо их авторам.

## Интерфейс

- **[Makepad](https://github.com/makepad/makepad)** (MIT / Apache-2.0): весь интерфейс, отрисовка на видеокарте, видео, Opus-кодек голосовых
- **[rasterlottie](https://crates.io/crates/rasterlottie)**: анимированные стикеры Telegram
- **[image](https://github.com/image-rs/image)**: фото и WebP-стикеры
- **[rusty_vp9](https://crates.io/crates/rusty_vp9)**, **[webm-iterable](https://crates.io/crates/webm-iterable)**: видеостикеры WebM
- **[arboard](https://github.com/1Password/arboard)**: буфер обмена
- **[rfd](https://github.com/PolyMeilex/rfd)**: окна выбора файлов
- **[pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark)**: Markdown в сообщениях

## Сервисы и сеть

- **[grammers](https://github.com/Lonami/grammers)** (MIT / Apache-2.0): Telegram (MTProto)
- **[wreq](https://github.com/0x676e67/wreq)**: HTTPS и WebSocket
- **[BoringSSL](https://boringssl.googlesource.com/boringssl/)**: TLS
- **[sonic-rs](https://github.com/cloudwego/sonic-rs)**, **[serde](https://serde.rs)**: разбор JSON
- **[Tokio](https://tokio.rs)**: асинхронная работа с сетью
- **[LRCLIB](https://lrclib.net)**: синхронные тексты песен
- **[Spotify Web API](https://developer.spotify.com/documentation/web-api)**: управление музыкой

## Хранилище и безопасность

- **[SQLite3 Multiple Ciphers](https://github.com/utelle/SQLite3MultipleCiphers)** (MIT) поверх **[SQLite](https://sqlite.org)** (public domain) и **[rusqlite](https://github.com/rusqlite/rusqlite)**: зашифрованная база
- **[RustCrypto](https://github.com/RustCrypto)** (`argon2`, `chacha20poly1305`, `blake2`, `sha2`): шифрование сейфа
- **[zxcvbn](https://github.com/shssoichiro/zxcvbn-rs)**: проверка надёжности пароля
- **[zeroize](https://github.com/RustCrypto/utils)**: стирание ключей из памяти
- **[keyring](https://github.com/hwchen/keyring-rs)**: хранение входа в системе
- **[rkyv](https://rkyv.org)**: быстрые снимки состояния

## Шрифты и иконки

- **[Inter](https://rsms.me/inter/)** (SIL OFL 1.1): основной шрифт
- **[Lucide](https://lucide.dev)** (ISC): иконки интерфейса
- **[Simple Icons](https://simpleicons.org)** (CC0): логотипы Telegram, Discord и Spotify. Торговые марки принадлежат их владельцам.

## Справочники

- **[TDLib](https://github.com/tdlib/td)** и **[Telegram Desktop](https://github.com/telegramdesktop/tdesktop)**: протокол и поведение Telegram
- **[Serein](https://github.com/ViceVerse-cz/Serein)** (MIT / Apache-2.0): правила входа в Discord

Полный список всех библиотек с версиями — в `Cargo.lock`.

---

## Команда

| Роль | Кто |
|---|---|
| Главный архитектор | Claude Code |
| Ведущий Rust-разработчик | Claude Code |
| Дизайнер интерфейса | Claude Code |
| Художник по шейдерам | Claude Code |
| Инженер по безопасности | Claude Code |
| Криптограф | Claude Code |
| Специалист по анти-доксу | Claude Code |
| Тестировщик | Claude Code |
| Охотник за багами | Claude Code |
| Сетевой инженер | Claude Code |
| Специалист по протоколу Telegram | Claude Code |
| Укротитель Discord Gateway | Claude Code |
| Диджей и звукорежиссёр острова | Claude Code |
| Хранитель SQLite | Claude Code |
| Переводчик с UTF-16 на человеческий | Claude Code |
| Технический писатель | Claude Code |
| Менеджер по коммитам | Claude Code |
| Ответственный за кофе | Claude Code |
| Стажёр | Claude Code |
| Старший стажёр | Claude Code |
| Тимлид стажёров | Claude Code |
| Директор по пилюлям (Dynamic Island) | Claude Code |
| Главный по закруглённым углам | Claude Code |
| Повелитель Argon2id | Claude Code |
| Смотритель TPM-чипа | Claude Code |
| Начальник отдела «Не тот пароль» | Claude Code |
| Эксперт по zxcvbn и чужим паролям «qwerty123» | Claude Code |
| Сантехник утечек памяти | Claude Code |
| Дрессировщик borrow checker | Claude Code |
| Переговорщик с линкером (код 1102) | Claude Code |
| Специалист по `unsafe`, но аккуратно | Claude Code |
| Архивариус удалённых сообщений | Claude Code |
| Детектив по «был(а) недавно» | Claude Code |
| Будильник для спящих персон | Claude Code |
| Призрак на полставки | Claude Code |
| Прокси-курьер SOCKS5 | Claude Code |
| Каскадёр анимированных стикеров | Claude Code |
| Звукорежиссёр голосовых | Claude Code |
| Оператор кружочков | Claude Code |
| Сомелье Opus-кодеков | Claude Code |
| Синхронный переводчик текстов песен | Claude Code |
| Хранитель `Cargo.lock` | Claude Code |
| Изгонятель `openssl-sys` | Claude Code |
| Переименователь всего в Napas | Claude Code |
| Ночной сторож CI | Claude Code |
| Отдел кадров (нанимает Claude Code) | Claude Code |
| Бухгалтер (зарплата — 0 токенов) | Claude Code |
| Психолог для крашнувшегося rustc | Claude Code |
| Уборщица (удаляет `#[cfg(test)]` из merge.py) | Claude Code |
| Почётный читатель TDLib на 100 000 строк C++ | Claude Code |
| Тот, кто не может удалить пустую папку `prism-ui` | Claude Code |
| Генеральный продюсер, идеолог и тот, кто говорил «дальше дальше» | **Ya_Sanya__** |
