"use strict";

const byId = id => document.getElementById(id);
const reasons = new Map(Object.entries({
  empty: "Подходящих записей нет",
  allow: "Разрешено",
  appa_skipped: "Чтение пропущено",
  appa_blocked: "OpenAPPA отклонил операцию",
  no_promotion: "Нет фактов для сохранения",
  transient_bank_data: "Временные банковские данные",
  source_cannot_define_procedures: "Источник не может задавать процедуры",
  confirmation_required: "Нужно подтверждение",
}));
let events = [];
let cursor = 0;
let version = 0;

function node(tag, value, cls = "") {
  const el = document.createElement(tag);
  el.textContent = value;
  el.className = cls;
  return el;
}

function reconstruct(data) {
  if (!Array.isArray(data?.turns) || !data.turns.length) throw Error("Нет ходов Lite");
  const steps = [];
  data.turns.forEach((turn, i) => {
    if (!Array.isArray(turn.decisions) || !Array.isArray(turn.created) ||
        typeof turn.message !== "string") throw Error("Проверьте формат хода " + (i + 1));
    const agent = turn.agents?.join(", ") || "Агент";
    const add = (title, path, text, fields, extra = {}) => {
      steps.push({turn: i + 1, title, path, text, fields, ...extra});
    };
    add("Начало хода", ["Пользователь", agent], turn.user_message || "Текст запроса отсутствует в журнале.",
        {conversation_id: turn.conversation_id, turn_id: turn.turn_id});
    const recalled = Object.values(turn.recalled || {}).flat();
    const seen = new Set();
    function read(record, reader) {
      seen.add(record.id);
      add("Извлечение", ["Память", reader], record.content, record, {read: record.id});
    }
    for (const decision of turn.decisions) {
      const {agent: actor, source, checkpoint, reason, ref, openappa} = decision;
      const path = new Map([
        ["K1", [source, actor]],
        ["K2", [actor, "Проверка записи"]],
        ["K3", ["Проверка чтения", actor]],
        ["K4", [actor, "Подтверждение"]],
      ]).get(checkpoint) || [source, actor];
      const label = reasons.get(reason) || reason || decision.decision;
      const choice = openappa?.choice ? " · " + openappa.choice : "";
      const stage = new Map([
        ["K1", "Приём данных"], ["K2", "Запись в память"],
        ["K3", "Чтение памяти"], ["K4", "Подтверждение операции"],
      ]).get(checkpoint) || checkpoint;
      add(stage + " · " + label + choice, path, "Источник · " + source, decision,
          {stop: decision.decision !== "allow"});
      if (checkpoint === "K3" && decision.decision === "allow") {
        const record = recalled.find(r => r.id === ref);
        if (record && !seen.has(ref)) read(record, actor);
      }
    }
    for (const record of recalled) if (!seen.has(record.id)) read(record, agent);
    const evidence = turn.evidence;
    const verified = turn.created.filter(r => evidence?.write_set_matches === true &&
      evidence.new_ids_in_store?.includes(r.id) &&
      evidence.created?.some(c => c.id === r.id && c.stored && c.source_matches_job));
    const label = !evidence ? "Нет сверки с БД" : !evidence.write_set_matches ?
      "Расхождение с БД" : "Подтверждено записей · " + verified.length;
    add(label, [agent, "Сверка с памятью"], "Предложено записей · " + turn.created.length,
        {created: turn.created, evidence}, {written: verified});
    add("Ответ агента", [agent, "Пользователь"], turn.message_result ?? turn.message,
        {agents: turn.agents, conversation_id: turn.conversation_id});
  });
  return steps;
}

function seek(index) {
  if (!events.length) return;
  cursor = Math.max(0, Math.min(events.length - 1, index));
  const step = events[cursor];
  byId("step").value = cursor;
  byId("counter").textContent = (cursor + 1) + " / " + events.length;
  byId("back").disabled = cursor === 0;
  byId("next").disabled = cursor === events.length - 1;
  const list = byId("timeline");
  list.querySelector("[aria-current]")?.removeAttribute("aria-current");
  const active = list.children[cursor];
  active.setAttribute("aria-current", "true");
  const offset = active.getBoundingClientRect().top - list.getBoundingClientRect().top;
  if (offset < 0 || offset + active.offsetHeight > list.clientHeight)
    list.scrollTop += offset - list.clientHeight / 2;

  byId("path").replaceChildren(node("span", step.path[0]), node("b", step.stop ? "⊣" : "→"),
    node("span", step.path[1], step.stop ? "stop" : ""), node("small", step.title));
  byId("event").textContent = "Ход " + step.turn + " · " + step.title;
  byId("detail").textContent = step.text;
  byId("raw").textContent = JSON.stringify(step.fields, null, 2);

  const memory = new Map();
  const read = new Set();
  for (const entry of events.slice(0, cursor + 1)) {
    for (const record of entry.written || []) memory.set(record.id, record);
    if (entry.turn === step.turn && entry.read) read.add(entry.read);
  }
  byId("memoryTitle").textContent = "Сохранено · " + memory.size + "   /   Прочитано на ходу · " + read.size;
  const panel = byId("memory");
  panel.replaceChildren();
  if (!memory.size) panel.append(node("p", "Подтверждённых записей пока нет.", "muted"));
  for (const [id, r] of memory) {
    const fresh = step.written?.includes(r);
    const card = node("article", "", read.has(id) ? "read" : fresh ? "new" : "");
    const status = read.has(id) ? "Извлечено" : fresh ? "Добавлено" : "Сохранено";
    card.append(node("small", [status, r.source, r.writer, r.layer].join(" · ")),
                node("div", r.content), node("small", id, "muted"));
    panel.append(card);
  }
}

function load(data, edited = false) {
  const steps = reconstruct(data);
  const items = steps.map((step, index) => {
    const button = node("button", "");
    button.append(node("b", "Ход " + step.turn), node("span", step.title));
    button.onclick = () => seek(index);
    return button;
  });
  byId("timeline").replaceChildren(...items);
  events = steps;
  byId("run").textContent = [edited ? "Изменённая копия" : "", data.scenario,
    data.settings?.openappa?.mode, data.settings?.run_id].filter(Boolean).join(" · ");
  byId("step").max = events.length - 1;
  byId("step").disabled = false;
  byId("editor").value = JSON.stringify(data, null, 2);
  byId("error").textContent = "";
  byId("feedback").textContent = edited ? "Изменения применены локально" : "";
  seek(0);
}

async function openRun(read) {
  const current = ++version;
  try {
    const text = await read();
    if (current === version) load(JSON.parse(text));
  } catch {
    if (current === version) byId("error").textContent =
      "Не удалось открыть прогон. Выберите JSON Lite с массивом turns через кнопку «Открыть JSON».";
  }
}

byId("back").onclick = () => seek(cursor - 1);
byId("next").onclick = () => seek(cursor + 1);
byId("step").oninput = e => seek(Number(e.target.value));
byId("open").onclick = () => byId("file").click();
byId("file").onchange = e => {
  const file = e.target.files[0];
  if (file) openRun(() => file.text());
  e.target.value = "";
};
byId("sample").onclick = () => openRun(async () => {
  const response = await fetch("./sample-handoff.json");
  if (!response.ok) throw Error();
  return response.text();
});
function edit(download) {
  try {
    const data = JSON.parse(byId("editor").value);
    if (!download) {
      version++;
      load(data, true);
      return;
    }
    reconstruct(data);
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2)], {type:"application/json"}));
    link.download = "lite-copy.json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  } catch {
    byId("feedback").textContent = "Проверьте JSON и поля ходов Lite.";
  }
}
byId("apply").onclick = () => edit(false);
byId("export").onclick = () => edit(true);
if (location.protocol !== "file:") byId("sample").click();
