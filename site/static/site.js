// Оформление и погода, ролики, симулятор «Как работает», пример шифрования, фильтр «Готовности».
const root = document.documentElement;
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
const saved = (key, fallback) => { try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; } };
const save = (key, value) => { try { localStorage.setItem(key, value); } catch { /* без хранилища выбор живёт до перезагрузки */ } };
root.classList.add("js");
root.dataset.skin = saved("skin", "glass");

// Погода на фоне: хлопья или капли, как за стеклом Napas. Скрытая вкладка сама останавливает кадры.
const sky = document.getElementById("sky");
const pen = sky.getContext("2d");
let weather = saved("weather", calm ? "none" : "snow");
let drops = [], frame = 0, last = 0;
function fit() {
  sky.width = innerWidth;
  sky.height = innerHeight;
  drops = Array.from({ length: Math.min(160, innerWidth / 9) }, () => ({ x: Math.random() * innerWidth, y: Math.random() * innerHeight, z: 0.3 + Math.random() * 0.7 }));
}
function draw(now) {
  const dt = Math.min(0.05, (now - last) / 1000);
  last = now;
  pen.clearRect(0, 0, sky.width, sky.height);
  pen.fillStyle = pen.strokeStyle = root.dataset.skin === "glass" ? "#cfe4ff" : "#ffffff";
  const rain = weather === "rain";
  for (const d of drops) {
    d.y += (rain ? 900 : 45) * d.z * dt;
    d.x += rain ? 0 : Math.sin(now / 1500 + d.z * 40) * 14 * dt;
    if (d.y > sky.height) { d.y = -20; d.x = Math.random() * sky.width; }
    pen.globalAlpha = d.z * (rain ? 0.3 : 0.7);
    pen.beginPath();
    if (rain) { pen.moveTo(d.x, d.y); pen.lineTo(d.x, d.y + 18 * d.z); pen.stroke(); }
    else { pen.arc(d.x, d.y, 2.2 * d.z, 0, 7); pen.fill(); }
  }
  frame = requestAnimationFrame(draw);
}
function setWeather(value) {
  weather = value;
  cancelAnimationFrame(frame);
  pen.clearRect(0, 0, sky.width, sky.height);
  if (value !== "none") frame = requestAnimationFrame((now) => { last = now; draw(now); });
}
fit();
addEventListener("resize", fit);
setWeather(weather);

const dock = document.querySelector(".dock");
dock.hidden = false;
const mark = () => dock.querySelectorAll("button").forEach((b) =>
  b.setAttribute("aria-pressed", String(b.dataset.skin ? b.dataset.skin === root.dataset.skin : b.dataset.weather === weather)));
mark();
dock.addEventListener("click", ({ target }) => {
  const { skin, weather: next } = target.dataset;
  if (skin) { root.dataset.skin = skin; save("skin", skin); }
  if (next) { const value = next === weather ? "none" : next; setWeather(value); save("weather", value); }
  mark();
});

document.querySelectorAll(".top nav a").forEach((a) => { if (a.getAttribute("href") === location.pathname) a.setAttribute("aria-current", "page"); });

// Ролик играет, только пока виден; при «меньше движения» остаются обычные кнопки.
const watch = (nodes, options, act) => { const eye = new IntersectionObserver((all) => all.forEach((e) => act(e, eye)), options); nodes.forEach((n) => eye.observe(n)); };
watch(document.querySelectorAll(".reveal"), { rootMargin: "0px 0px -8% 0px" }, (e, eye) => { if (e.isIntersecting) { e.target.classList.add("shown"); eye.unobserve(e.target); } });
if (!calm) {
  const clips = document.querySelectorAll("video.clip");
  clips.forEach((v) => { v.controls = false; v.addEventListener("click", () => { v.controls = true; }); });
  watch(clips, { threshold: 0.35 }, (e) => { if (e.isIntersecting) e.target.play().catch(() => { e.target.controls = true; }); else e.target.pause(); });
}

// Симулятор: порядок и тексты — по настоящему коду (compose.rs, chat_ui.rs, chat_worker/telegram).
const PERSONAS = {
  home: { name: "Основной", proxy: "", ghost: false },
  work: { name: "Работа", proxy: "10.8.0.2:1080", ghost: false },
  ghost: { name: "Призрак", proxy: "10.8.0.7:1080", ghost: true },
};
function messageSteps(form) {
  const persona = PERSONAS[form.persona.value], text = form.text.value.trim(), length = [...text].length, steps = [];
  steps.push(persona.ghost
    ? ["skip-step", "Статус «печатает» не отправлен", "Персона в режиме призрака."]
    : ["ok", "Собеседник видит «печатает»", "Napas сообщает об этом, пока ты набираешь текст."]);
  if (!length) return [...steps, ["stop", "Отправлять нечего", "Пустое сообщение никуда не уходит."]];
  if (length > 4096) return [...steps, ["stop", "Слишком длинно", `${length} символов, а можно 4096. Текст остался в поле.`]];
  steps.push(["ok", "Текст проверен", `${length} из 4096 символов.`]);
  steps.push(form.asleep.checked
    ? ["warn", `По легенде «${persona.name}» спит`, "Первое нажатие остановлено с предупреждением. Считаем, что ты нажал ещё раз."]
    : ["ok", `Персона: ${persona.name}`, "По её часовому поясу сейчас не ночь, можно писать."]);
  steps.push(["ok", "Сообщение уже в чате", "Показано как отправляемое и стоит в очереди фонового потока."]);
  if (persona.proxy && form.down.checked) return [...steps,
    ["stop", `Прокси ${persona.proxy} не отвечает`, "Напрямую Napas не пойдёт: это раскрыло бы твой IP."],
    ["warn", "Не отправлено, но текст цел", "Он вернулся в черновик или в буфер обмена."]];
  return [...steps,
    ["ok", persona.proxy ? `Соединение через прокси ${persona.proxy}` : "Прямое соединение", persona.proxy ? "Открыто ещё при входе Персоны, через него идёт всё." : "У этой Персоны прокси не задан."],
    ["ok", "Telegram принял сообщение", "Разметка превращена в формат Telegram, в ответ пришёл номер сообщения."],
    ["ok", "Сохранено в зашифрованную базу", "Рядом с ответом Telegram. В чате появилась галочка."]];
}
function loginSteps(form) {
  const persona = PERSONAS[form.persona.value];
  const steps = [
    ["ok", "Процесс защищён", "Другим программам запрещено читать память Napas."],
    ["ok", "Пароль превращён в ключ", "Argon2id: 64 МБ памяти, три прохода."]];
  if (form.wrong.checked) return [...steps, ["stop", "Сейф не открылся", "Неверный пароль. Сеть не запускалась, переписка не читалась."]];
  steps.push(["ok", "Сейф открыт", "Из vault.bin получен главный ключ, из него — ключи файлов и базы."]);
  if (form.broken.checked) return [...steps, ["stop", "Список Персон повреждён", "Неизвестно, какой нужен прокси, поэтому сеть не запущена."]];
  steps.push(["ok", `Персона: ${persona.name}`, persona.ghost ? "Прочитаны её прокси, часовой пояс и режим призрака." : "Прочитаны её прокси, часовой пояс и время сна."]);
  if (persona.proxy && form.down.checked) return [...steps, ["stop", `Прокси ${persona.proxy} не отвечает`, "Соединения нет. Напрямую Napas не подключается."]];
  return [...steps,
    ["ok", persona.proxy ? `Подключение через ${persona.proxy}` : "Прямое подключение", "Открываю сохранённую сессию Telegram."],
    ["ok", "Telegram узнал сессию", "Если бы нет — Napas попросил бы номер или QR-код."],
    ["ok", "Чаты на экране", "Сначала из своей базы, потом догружается новое."]];
}
const sim = document.getElementById("sim");
if (sim) {
  sim.hidden = false;
  const form = sim.querySelector("form"), trace = sim.querySelector(".trace");
  let run = 0;
  const sync = () => {
    form.querySelectorAll("[data-flow]").forEach((part) => { part.hidden = part.dataset.flow !== form.flow.value; });
    form.down.disabled = !PERSONAS[form.persona.value].proxy;
  };
  sync();
  form.addEventListener("change", sync);
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const mine = ++run;
    trace.replaceChildren();
    for (const [state, title, text] of (form.flow.value === "login" ? loginSteps : messageSteps)(form)) {
      const row = document.createElement("li"), head = document.createElement("strong"), note = document.createElement("span");
      row.className = state;
      head.textContent = title;
      note.textContent = text;
      row.append(head, note);
      trace.append(row);
      if (!calm) await new Promise((done) => setTimeout(done, 550));
      if (mine !== run) return;
    }
  });
  form.requestSubmit();
}

// Пример шифрования: PBKDF2 → AES-GCM из браузера.
const crypt = document.getElementById("crypt");
if (crypt && globalThis.crypto?.subtle) {
  crypt.hidden = false;
  const form = crypt.querySelector("form"), bytes = crypt.querySelector(".bytes"), result = crypt.querySelector(".result");
  let box = null;
  const key = async (password, salt) => {
    const raw = await crypto.subtle.importKey("raw", new TextEncoder().encode(password), "PBKDF2", false, ["deriveKey"]);
    return crypto.subtle.deriveKey({ name: "PBKDF2", hash: "SHA-256", salt, iterations: 200000 }, raw, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
  };
  const say = (text, kind) => { result.textContent = text; result.className = `result ${kind}`; };
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const salt = crypto.getRandomValues(new Uint8Array(16)), iv = crypto.getRandomValues(new Uint8Array(12));
    const data = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await key(form.password.value, salt), new TextEncoder().encode(form.text.value));
    box = { salt, iv, data };
    bytes.textContent = [...salt, ...iv, ...new Uint8Array(data)].map((b) => b.toString(16).padStart(2, "0")).join(" ");
    form.elements.open.disabled = false;
    say("Зашифровано. Теперь измени пароль и нажми «Открыть».", "");
  });
  form.elements.open.addEventListener("click", async () => {
    try {
      const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: box.iv }, await key(form.password.value, box.salt), box.data);
      say(`Открылось: «${new TextDecoder().decode(plain)}»`, "good");
    } catch { say("Не открылось: пароль другой. Ни одной буквы не видно.", "bad"); }
  });
  form.requestSubmit();
}

const filter = document.querySelector(".filter");
if (filter) {
  filter.hidden = false;
  filter.addEventListener("click", ({ target }) => {
    const show = target.dataset.show;
    if (!show) return;
    filter.querySelectorAll("button").forEach((b) => b.setAttribute("aria-pressed", String(b === target)));
    document.querySelectorAll(".group").forEach((group) => {
      const rows = [...group.querySelectorAll(".checks li")];
      rows.forEach((row) => { row.hidden = show !== "all" && !row.classList.contains(show); });
      group.hidden = rows.every((row) => row.hidden);
    });
  });
}
