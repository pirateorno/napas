//! Writes the sample investigation as an archive to open in «Доска» → «Файл»:
//! `cargo run -p napas-core --example demo_board -- <file.napas> <password>`.
//! Everybody in it is invented; hosts, phones and IPs are from the ranges reserved for examples,
//! and wallets are made from hashes, so nobody has their keys.
use napas_core::{
    board::{Board, Confidence, Content, Context, Link, Role, Source},
    board_export,
    entities::Kind,
    model::{EntityId, ServiceId},
};
use sha2::{Digest, Sha256};

use Confidence::{Fact, Guess, Likely};

fn seed(name: &str) -> Vec<u8> {
    Sha256::digest(format!("napas demo {name}")).to_vec()
}

/// An address with a right checksum.
fn wallet(version: u8, name: &str) -> String {
    const DIGITS: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut bytes = vec![version];
    bytes.extend_from_slice(&seed(name)[..20]);
    bytes.extend_from_slice(&Sha256::digest(Sha256::digest(&bytes))[..4]);
    let mut digits: Vec<u32> = Vec::new();
    for byte in &bytes {
        let mut carry = u32::from(*byte);
        for digit in &mut digits {
            carry += *digit << 8;
            *digit = carry % 58;
            carry /= 58;
        }
        while carry > 0 {
            digits.push(carry % 58);
            carry /= 58;
        }
    }
    let zeros = bytes.iter().take_while(|byte| **byte == 0).map(|_| '1');
    zeros.chain(digits.iter().rev().map(|digit| char::from(DIGITS[*digit as usize]))).collect()
}

fn hex(name: &str, bytes: usize) -> String {
    seed(name)[..bytes].iter().map(|byte| format!("{byte:02x}")).collect()
}

enum Is {
    Note(&'static str),
    /// Kind, value, what is known.
    Thing(Kind, String, &'static str),
    /// Chat, author, text, day of October 2026 with hours, deleted.
    Said(&'static str, &'static str, String, f64, bool),
}

struct Area {
    title: &'static str,
    color: u8,
    /// The place among the areas: column, row.
    at: (f64, f64),
    cards: Vec<(&'static str, Is)>,
}

const COLUMNS: usize = 4;
const STEP: (f64, f64) = (270.0, 190.0);

fn areas() -> Vec<Area> {
    use Is::{Note, Said, Thing};
    use Kind::*;
    let thing = |kind, value: &str, about| Thing(kind, value.to_owned(), about);
    let (btc, btc2, eth, eth2) = (wallet(0, "btc"), wallet(0, "btc 2"), format!("0x{}", hex("eth", 20)), format!("0x{}", hex("eth 2", 20)));
    let (tron, tron2, ltc, doge) = (wallet(0x41, "tron"), wallet(0x41, "tron 2"), wallet(0x30, "ltc"), wallet(0x1e, "doge"));
    vec![
        Area {
            title: "Кто он", color: 1, at: (1.0, 1.0),
            cards: vec![
                ("intro", Note("ПРИМЕР. Все люди, кошельки, сайты и события здесь вымышлены, совпадения случайны.")),
                ("viktor", thing(Person, "Виктор Ланской", "Главный. Называет себя «финансовый советник». По его словам, 38 лет.")),
                ("alias1", thing(Person, "Павел Верес", "Имя на сайте обменника. Фото то же, что у Ланского.")),
                ("alias2", thing(Person, "Victor Lane", "Имя в англоязычных чатах.")),
                ("birthday", Note("День рождения: 14 марта. Сам написал в чате «Автоклуб»: «завтра мне 38».")),
                ("photo", Note("Фото профиля одно и то же у Ланского и Вереса. На фоне видна набережная и жёлтый кран.")),
                ("speech", Note("Пишет «вообщем» и ставит две точки вместо трёх. Так же пишет Верес.")),
                ("sleep", Note("В сети с 11:00 до 03:00 по Киеву. Ночью отвечает быстрее, чем днём.")),
                ("car", Note("Хвастался серым универсалом. Номер на фото закрыт стикером.")),
                ("city", thing(Place, "Город Приморск-Южный", "Вымышленный город. Назван в двух переписках.")),
                ("office", thing(Place, "ул. Маячная, 17, офис 4", "Адрес с сайта. По словам Ирины, там закрытая дверь без вывески.")),
                ("pier", thing(Coordinates, "46.123400, 30.567800", "Точка из фото набережной. Примерная.")),
            ],
        },
        Area {
            title: "Контакты", color: 2, at: (0.0, 1.0),
            cards: vec![
                ("nick1", thing(Username, "lanskoy_vymysel", "Основной ник.")),
                ("nick2", thing(Username, "veres_obmen_vymysel", "Ник «поддержки».")),
                ("nick3", thing(Username, "vlane_vymysel", "Старый ник, удалён в сентябре.")),
                ("phone1", thing(Phone, "+12025550143", "С сайта обменника.")),
                ("phone2", thing(Phone, "+12025550178", "Давал лично Олегу.")),
                ("mail1", thing(Email, "victor@severwind.example", "Для «инвесторов».")),
                ("mail2", thing(Email, "support@severwind.example", "Поддержка обменника.")),
                ("mail3", thing(Email, "v.lane@mail.example", "Указан при регистрации домена.")),
                ("invite", thing(Invite, "VymyselPrimer01", "Закрытый канал «Сигналы Ланского».")),
                ("channel", Note("Канал «Сигналы Ланского»: 1 240 подписчиков, но на постах по 30 просмотров. Похоже на накрутку.")),
                ("club", Note("Чат «Автоклуб»: здесь он пишет под своим именем и не осторожничает.")),
                ("rename", Note("12 сентября сменил имя с «Victor Lane» на «Виктор Ланской».")),
            ],
        },
        Area {
            title: "Сайты и техника", color: 3, at: (0.0, 0.0),
            cards: vec![
                ("site1", thing(Domain, "severwind.example", "Главный сайт обменника.")),
                ("site2", thing(Domain, "sever-wind.example", "Копия. Появилась через два дня после жалоб.")),
                ("site3", thing(Domain, "lane-capital.example", "Прошлый проект, закрыт весной.")),
                ("page1", thing(Url, "https://severwind.example/team", "Страница «Команда»: Павел Верес.")),
                ("page2", thing(Url, "https://lane-capital.example/about", "Тот же текст, что у нового сайта.")),
                ("ip1", thing(Ip, "203.0.113.24", "Здесь оба сайта обменника.")),
                ("ip2", thing(Ip, "198.51.100.7", "Старый сервер Lane Capital.")),
                ("logo", thing(Hash, &hex("logo", 32), "Отпечаток файла логотипа: на всех трёх сайтах один.")),
                ("whois", Note("Домены severwind и lane-capital зарегистрированы на одну почту.")),
                ("template", Note("Отзывы на сайте взяты из шаблона: те же имена, что у lane-capital.")),
                ("counter", Note("Счётчик «обменов сегодня» растёт и без посетителей: число считает сама страница.")),
                ("licence", Note("Номер лицензии внизу сайта не существует: в нём не хватает двух цифр.")),
            ],
        },
        Area {
            title: "Деньги", color: 4, at: (1.0, 0.0),
            cards: vec![
                ("btc", Thing(Btc, btc.clone(), "Принимал деньги от Олега и Марины.")),
                ("btc2", Thing(Btc, btc2, "Сюда уходит всё с первого кошелька.")),
                ("eth", Thing(Eth, eth, "Указан на сайте.")),
                ("eth2", Thing(Eth, eth2, "Указан в закрытом канале.")),
                ("tron", Thing(Trc20, tron.clone(), "USDT. Самый активный.")),
                ("tron2", Thing(Trc20, tron2, "Промежуточный, живёт по одному дню.")),
                ("ltc", Thing(Ltc, ltc.clone(), "Дал Ирине, когда «Bitcoin перегружен».")),
                ("doge", Thing(Doge, doge, "Для «чаевых» в канале.")),
                ("xmr", thing(Xmr, "Monero: адрес на скриншоте обрезан", "Добавлено вручную, целиком адреса нет.")),
                ("card", thing(Other, "Карта •••• 0000", "Для возвратов. Имя получателя: P. Veres.")),
                ("sum", Note("Всего по рассказам: 14 600 USDT от пяти человек.")),
                ("fee", Note("Схема: обмен «зависает», за разблокировку просят ещё 10 %.")),
            ],
        },
        Area {
            title: "Люди вокруг", color: 5, at: (2.0, 1.0),
            cards: vec![
                ("oleg", thing(Person, "Олег Тишко", "Пострадавший. Потерял 4 000 USDT.")),
                ("marina", thing(Person, "Марина Соль", "Пострадавшая. 2 600 USDT.")),
                ("irina", thing(Person, "Ирина Дубко", "Пострадавшая. Ездила по адресу офиса.")),
                ("gleb", thing(Person, "Глеб Арно", "Пострадавший. Заплатил «комиссию» дважды.")),
                ("yana", thing(Person, "Яна Верба", "Пострадавшая. Сохранила всю переписку.")),
                ("denis", thing(Person, "Денис Кроль", "Ведёт канал «Сигналы Ланского».")),
                ("alisa", thing(Person, "Алиса Норд", "Пишет хвалебные отзывы.")),
                ("roman", thing(Person, "Роман Шпак", "Делал сайты. Говорит, что ему не заплатили.")),
                ("denis_role", Note("Денис получает 15 % с каждого, кого привёл. Сам проговорился.")),
                ("alisa_bot", Note("Алиса пишет отзывы ровно раз в 40 минут. Скорее всего, бот.")),
                ("roman_talks", Note("Роман готов показать договор и доступы к старому серверу.")),
                ("common", Note("Все пятеро пришли из чата «Автоклуб».")),
            ],
        },
        Area {
            title: "Переписка", color: 1, at: (2.0, 0.0),
            cards: vec![
                ("m1", Said("Олег Тишко", "Виктор Ланской", format!("Кидай на этот, вообщем он основной.. {btc}"), 3.52, false)),
                ("m2", Said("Олег Тишко", "Олег Тишко", "Отправил 4000. Когда придёт обмен?".into(), 3.55, false)),
                ("m3", Said("Олег Тишко", "Виктор Ланской", "Зависло на проверке.. нужно ещё 10 % для разблокировки".into(), 3.81, false)),
                ("m4", Said("Марина Соль", "Павел Верес", format!("USDT только сюда: {tron}"), 6.44, false)),
                ("m5", Said("Марина Соль", "Марина Соль", "Почему у вас фото как у Ланского?".into(), 6.61, false)),
                ("m6", Said("Марина Соль", "Павел Верес", "Это мой брат, вообщем не важно..".into(), 6.62, true)),
                ("m7", Said("Ирина Дубко", "Виктор Ланской", format!("Биткоин перегружен, давай лайткоин {ltc}"), 9.7, false)),
                ("m8", Said("Ирина Дубко", "Ирина Дубко", "Я возле офиса. Тут закрытая дверь и нет вывески.".into(), 11.5, false)),
                ("m9", Said("Автоклуб", "Виктор Ланской", "Завтра мне 38, угощаю всех кофе на набережной".into(), 1.8, false)),
                ("m10", Said("Автоклуб", "Денис Кроль", "Мне с каждого новенького 15 %, так что приводите друзей".into(), 12.9, true)),
                ("m11", Said("Глеб Арно", "Павел Верес", "Пишите на support@severwind.example, там всё решат".into(), 14.3, false)),
                ("m12", Said("Роман Шпак", "Роман Шпак", "Я делал ему lane-capital.example, потом severwind.example. Не заплатил.".into(), 16.6, false)),
            ],
        },
        Area {
            title: "Хронология", color: 2, at: (0.0, 2.0),
            cards: vec![
                ("t1", Note("Март. Открыт Lane Capital.")),
                ("t2", Note("Май. Lane Capital закрыт, жалобы на невыплаты.")),
                ("t3", Note("12 сентября. Новое имя и новый ник.")),
                ("t4", Note("20 сентября. Появился severwind.example.")),
                ("t5", Note("1 октября. Первые сообщения в «Автоклубе».")),
                ("t6", Note("3 октября. Олег переводит 4 000 USDT.")),
                ("t7", Note("6 октября. Марина замечает одинаковые фото. Ответ удалён через минуту.")),
                ("t8", Note("11 октября. Ирина приезжает в офис.")),
                ("t9", Note("13 октября. Появляется копия сайта.")),
                ("t10", Note("16 октября. Роман рассказывает про оба сайта.")),
            ],
        },
        Area {
            title: "Версии", color: 5, at: (1.0, 2.0),
            cards: vec![
                ("v1", Note("Ланской и Верес — один человек: фото, речь и часы в сети совпадают.")),
                ("v2", Note("Lane Capital и «Северный ветер» — одна схема под новым именем.")),
                ("v3", Note("Денис знает о схеме и получает долю.")),
                ("v4", Note("Алиса — бот или купленные отзывы.")),
                ("v5", Note("Против: Роман обижен из-за денег и может преувеличивать.")),
                ("v6", Note("Против: одинаковую речь можно подделать.")),
                ("v7", Note("Другая версия: вторым ником пользуется помощник, а не сам Ланской.")),
                ("v8", Note("Не проверено: кому принадлежит второй Bitcoin-кошелёк.")),
                ("v9", Note("Не проверено: живёт ли он в Приморске-Южном сейчас.")),
            ],
        },
        Area {
            title: "Итог и дальше", color: 3, at: (2.0, 2.0),
            cards: vec![
                ("end1", Note("Вывод: за обоими именами, скорее всего, стоит один человек.")),
                ("end2", Note("Вывод: сайты связаны почтой, логотипом и рассказом Романа.")),
                ("end3", Note("Вывод: деньги пострадавших сходятся на двух кошельках.")),
                ("do1", Note("Сделать: попросить у Романа договор.")),
                ("do2", Note("Сделать: сохранить копии обоих сайтов.")),
                ("do3", Note("Сделать: собрать чеки Глеба и Яны.")),
                ("do4", Note("Сделать: узнать у Ирины точное время поездки.")),
                ("do5", Note("Сделать: собрать всё в файл для заявления.")),
                ("do6", Note("Попробуйте: правая кнопка на карточке → «Показать соседей» или «Путь отсюда…».")),
            ],
        },
    ]
}

/// From, to, label, how sure, the card that proves it.
type Line = (&'static str, &'static str, &'static str, Confidence, Option<&'static str>);

const LINES: &[Line] = &[
    ("viktor", "alias1", "один человек?", Likely, Some("photo")),
    ("viktor", "alias2", "прежнее имя", Fact, Some("rename")),
    ("viktor", "birthday", "", Fact, Some("m9")),
    ("alias1", "photo", "то же фото", Fact, Some("m5")),
    ("viktor", "speech", "", Likely, Some("m1")),
    ("alias1", "speech", "", Likely, Some("m6")),
    ("viktor", "sleep", "", Fact, None),
    ("viktor", "car", "", Fact, None),
    ("viktor", "city", "живёт?", Guess, None),
    ("photo", "pier", "место съёмки", Guess, None),
    ("viktor", "nick1", "ник", Fact, None),
    ("alias1", "nick2", "ник", Fact, None),
    ("alias2", "nick3", "ник", Fact, None),
    ("alias1", "phone1", "телефон", Fact, Some("page1")),
    ("viktor", "phone2", "телефон", Fact, None),
    ("viktor", "mail1", "почта", Fact, None),
    ("site1", "mail2", "поддержка", Fact, Some("m11")),
    ("alias2", "mail3", "почта", Likely, None),
    ("invite", "channel", "", Fact, None),
    ("viktor", "club", "пишет здесь", Fact, Some("m9")),
    ("site1", "office", "адрес с сайта", Fact, None),
    ("site1", "site2", "копия", Fact, None),
    ("site1", "ip1", "сервер", Fact, None),
    ("site2", "ip1", "сервер", Fact, None),
    ("site3", "ip2", "сервер", Fact, None),
    ("site1", "page1", "", Fact, None),
    ("site3", "page2", "", Fact, None),
    ("site1", "logo", "логотип", Fact, None),
    ("site3", "logo", "логотип", Fact, None),
    ("whois", "mail3", "", Fact, None),
    ("site3", "whois", "", Fact, None),
    ("site1", "eth", "указан на сайте", Fact, None),
    ("eth2", "invite", "указан в канале", Fact, None),
    ("btc", "btc2", "переводит", Fact, None),
    ("tron", "tron2", "переводит", Likely, None),
    ("alias1", "card", "получатель", Likely, None),
    ("m1", "btc", "есть в тексте", Fact, Some("m1")),
    ("m4", "tron", "есть в тексте", Fact, Some("m4")),
    ("m7", "ltc", "есть в тексте", Fact, Some("m7")),
    ("m2", "sum", "", Fact, None),
    ("m3", "fee", "", Fact, None),
    ("oleg", "m2", "написал", Fact, None),
    ("marina", "m5", "написала", Fact, None),
    ("irina", "m8", "написала", Fact, None),
    ("denis", "m10", "написал", Fact, None),
    ("roman", "m12", "написал", Fact, None),
    ("gleb", "m11", "получил", Fact, None),
    ("m8", "office", "проверила", Fact, None),
    ("m12", "site1", "сделал", Likely, Some("m12")),
    ("denis", "invite", "ведёт", Likely, None),
    ("denis", "denis_role", "", Fact, Some("m10")),
    ("alisa", "alisa_bot", "", Likely, None),
    ("roman", "roman_talks", "", Fact, None),
    ("oleg", "common", "", Fact, None),
    ("marina", "common", "", Fact, None),
    ("yana", "common", "", Fact, None),
    ("t1", "t2", "", Fact, None),
    ("t2", "t3", "", Fact, None),
    ("t3", "t4", "", Fact, None),
    ("t4", "t5", "", Fact, None),
    ("t5", "t6", "", Fact, None),
    ("t6", "t7", "", Fact, None),
    ("t7", "t8", "", Fact, None),
    ("t8", "t9", "", Fact, None),
    ("t9", "t10", "", Fact, None),
    ("v1", "end1", "", Likely, Some("photo")),
    ("v2", "end2", "", Fact, Some("whois")),
    ("v5", "v2", "против", Guess, None),
    ("v6", "v1", "против", Guess, None),
    ("v7", "v1", "спорит", Guess, None),
];

fn board() -> Board {
    let mut board = Board { name: "Дело Ланского (пример)".into(), ..Board::default() };
    let mut ids = std::collections::HashMap::new();
    let nobody = EntityId { service: ServiceId("demo".into()), remote: String::new() };
    for area in areas() {
        let (x, y) = (area.at.0 * 1300.0, area.at.1 * 800.0);
        let rows = area.cards.len().div_ceil(COLUMNS) as f64;
        let zone = board.add_zone(x - 25.0, y - 60.0, COLUMNS as f64 * STEP.0 + 20.0, rows * STEP.1 + 70.0).unwrap();
        let zone = board.zone_mut(zone).unwrap();
        (zone.title, zone.color) = (area.title.into(), area.color);
        for (n, (key, is)) in area.cards.into_iter().enumerate() {
            let (x, y) = (x + (n % COLUMNS) as f64 * STEP.0, y + (n / COLUMNS) as f64 * STEP.1);
            let id = match is {
                Is::Note(text) => board.add(x, y, Content::Note { text: text.into() }),
                Is::Thing(kind, value, about) => board.add(x, y, Content::Entity { kind, value, about: about.into() }),
                Is::Said(chat, author, text, day, deleted) => board.add(x, y, Content::Message {
                    chat: chat.into(),
                    author: author.into(),
                    text,
                    // 1 October 2026.
                    sent_at_ms: 1_790_812_800_000 + ((day - 1.0) * 86_400_000.0) as i64,
                    deleted,
                    source: Source::new(&nobody, None),
                    context: Context::default(),
                    snapshot: None,
                }),
            };
            let id = id.unwrap();
            let card = board.card_mut(id).unwrap();
            if key.starts_with("end") {
                card.role = Some(Role::Conclusion);
            }
            // `add` moves a card away from its neighbours; these have places of their own.
            (card.x, card.y) = (x, y);
            card.color = u8::from(key == "viktor");
            assert!(ids.insert(key, id).is_none(), "{key} twice");
        }
    }
    for &(from, to, label, confidence, proof) in LINES {
        let line = Link { from: ids[from], to: ids[to], label: label.into(), arrow: true, confidence, evidence: proof.map(|key| ids[key]), ..Link::default() };
        assert!(board.link(line), "{from} — {to}");
    }
    assert_eq!(board.cards.len(), 100);
    board
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(path), Some(password)) = (arguments.next(), arguments.next()) else {
        panic!("demo_board <file.napas> <password>");
    };
    let bytes = board_export::seal(&[board()], password.as_bytes()).unwrap();
    board_export::open(&bytes, password.as_bytes()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    println!("{path}");
}
