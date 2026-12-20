use super::*;
use studio_model::{Call, Skill};

#[derive(PartialEq, Copy, Clone)]
pub(super) enum Panel {
    Flow,
    Step,
    Stand,
    Prompts,
}

pub(super) fn access_call(s: &State) -> Option<&Call> {
    let e = s.event();
    let t = &s.current().turns[e.turn - 1];
    let d = t.access.get(e.access_ref?)?.as_ref()?;
    t.call(d, "choose_memory_access")
}

fn focus(s: &State) -> usize {
    let t = &s.current().turns[s.event().turn - 1];
    if let Some(c) = access_call(s) {
        return c.id;
    }
    if s.event().checkpoint == "K2" {
        if let Some(c) = t.calls.iter().find(|c| {
            memory_input(c).is_some_and(|meta| {
                meta["source"] == s.event().source && meta["writer_agent"] == s.event().agent
            })
        }) {
            return c.id;
        }
    }
    let op = match s.event().checkpoint.as_str() {
        "Ответ" => "orchestrator_response",
        "K2" | "Сверка" => "migrate_working_memory",
        "K1" => "skill_answer",
        _ => "route_skill",
    };
    t.calls.iter().position(|c| c.operation == op).unwrap_or(0)
}

pub(super) fn sync_selection(s: &mut State) {
    match s.panel {
        Panel::Stand => {
            s.skill = s
                .current()
                .skills
                .iter()
                .position(|k| current(s.event(), k))
                .unwrap_or(0);
        }
        Panel::Prompts => s.call = focus(s),
        Panel::Flow => s.camera.follow(),
        Panel::Step => {}
    }
}

pub(super) fn tabs(s: &State, p: Palette, w: f32) -> El {
    let mut tabs = row().gap(2.).padding(3.).radius(9.).fill(p.side);
    for (i, (panel, name, ic)) in [
        (Panel::Flow, "Потоки", &ARROW),
        (Panel::Step, "Шаг", &QUEUE),
        (Panel::Stand, "Стенд", &LAYERS),
        (Panel::Prompts, "Промпты", &AGENT),
    ]
    .into_iter()
    .enumerate()
    {
        let active = s.panel == panel && !s.list && !s.full_map;
        let c = if active { p.accent } else { p.sub };
        let mut b = keybutton(format!("panel{i}"), name, p)
            .px(if w < 690. { 5. } else { 10. })
            .h(29.)
            .gap(6.);
        if active {
            b = b.fill(p.bg).shadow(1., 2., p.ink.alpha(0.08));
        }
        if w > 910. || w < 690. {
            b = b.child(icon(ic, 15.).color(c));
        }
        if w >= 690. {
            b = b.child(txt(name, 13., 600., c));
        }
        tabs = tabs.child(b.on_press(move |s: &mut State| {
            s.list = false;
            s.full_map = false;
            s.panel = panel;
            sync_selection(s);
        }));
    }
    tabs
}

pub(super) fn link(c: &Call, p: Palette) -> El {
    let id = c.id;
    keybutton(format!("see-call{id}"), "Полный запрос", p)
        .h(30.)
        .gap(6.)
        .px(10.)
        .fill(p.blue.alpha(0.08))
        .child(txt("Полный запрос", 13., 610., p.blue))
        .child(icon(&ARROW, 15.).color(p.blue))
        .on_press(move |s: &mut State| {
            s.call = id;
            s.panel = Panel::Prompts;
        })
}

pub(super) fn offer(s: &State, p: Palette) -> Option<El> {
    let c = access_call(s)?;
    let system = &c.messages.iter().find(|m| m.role == "system")?.content;
    let task = &c.messages.iter().find(|m| m.role == "user")?.content;
    let instructions = system
        .split("\n\nВерни только один JSON-объект")
        .next()
        .unwrap_or(system);
    let mut panel = col()
        .w_full()
        .gap(7.)
        .padding(12.)
        .radius(8.)
        .fill(p.side)
        .child(txt("Что увидела модель  ·  OpenAPPA", 13., 630., p.blue))
        .child(txt(instructions, 14., 480., p.ink).w_full().wrap());
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(task) {
        for (k, name) in [
            ("task", "Задача"),
            ("reader", "Читатель"),
            ("writer", "Автор записи"),
            ("source", "Источник"),
        ] {
            if let Some(value) = v[k].as_str() {
                panel = panel.child(
                    row()
                        .w_full()
                        .gap(8.)
                        .child(small(name, p).w(94.))
                        .child(txt(value, 13., 540., p.ink).shrink().wrap()),
                );
            }
        }
    }
    Some(panel.child(link(c, p)))
}

fn source(c: &Call) -> Option<String> {
    Some(memory_input(c)?["source"].as_str()?.to_owned())
}
pub(super) fn memory_input(c: &Call) -> Option<serde_json::Value> {
    if c.operation != "migrate_working_memory" {
        return None;
    }
    let input = c.messages.iter().find(|m| m.role == "user")?;
    let payload: serde_json::Value = serde_json::from_str(&input.content).ok()?;
    Some(payload["source_metadata"].clone())
}
pub(super) fn operation(op: &str) -> &str {
    match op {
        "choose_memory_access" => "Выбор OpenAPPA",
        "route_skill" => "Выбор навыка",
        "orchestrator_response" => "Ответ оркестратора",
        "skill_answer" => "Ответ навыка",
        "migrate_working_memory" => "Отбор в память",
        "extract_statement_query" => "Параметры выписки",
        _ => op,
    }
}
fn prompts(s: &State, p: Palette, w: f32, h: f32) -> El {
    let t = &s.current().turns[s.event().turn - 1];
    let mut head = row()
        .w_full()
        .center_y()
        .gap(12.)
        .child(txt(
            format!("Промпты  /  ход {}", s.event().turn),
            21.,
            650.,
            p.ink,
        ))
        .child(tag(&format!("{} выз.", t.calls.len()), p.blue));
    if w > 630. {
        head = head
            .child(spacer())
            .child(small("В порядке завершения вызовов", p));
    }
    let mut out = col().w(w).h(h).padding(20.).gap(16.).child(head);
    let Some(c) = t.calls.get(s.call) else {
        let note = if s.current().model == "fixed" {
            "Ответы заданы правилами. В этом прогоне запросов к модели не было."
        } else {
            "В журнале этого хода нет сообщений модели. Для новых прогонов включите --capture-prompts."
        };
        return out.child(txt(note, 15., 500., p.sub).w_full().wrap());
    };
    let narrow = w < 710.;
    let rail = if narrow { w - 40. } else { 234. };
    let mut list = col()
        .key(format!("call-list-{}-{}", s.run, s.event().turn))
        .w(rail)
        .gap(4.)
        .scroll(ScrollSpec::default())
        .h(if narrow { 112. } else { h - 94. });
    for call in &t.calls {
        let id = call.id;
        let active = id == s.call;
        let name = source(call)
            .map(|src| format!("Память · {}", origin(&src)))
            .unwrap_or_else(|| operation(&call.operation).to_string());
        let color = if active { p.accent } else { p.ink };
        list = list.child(
            keybutton(format!("call{id}"), &format!("{} · {name}", id + 1), p)
                .h(40.)
                .w(rail - 6.)
                .gap(10.)
                .px(10.)
                .fill(if active { p.tint } else { p.bg })
                .child(txt(format!("{:02}", id + 1), 12., 520., p.sub))
                .child(txt(name, 13., 580., color).shrink().truncate())
                .on_press(move |s: &mut State| s.call = id),
        );
    }
    let mut content = col()
        .key(format!("call-body-{}-{}-{}", s.run, s.at, c.id))
        .w(if narrow { w - 40. } else { w - rail - 58. })
        .h(if narrow { h - 224. } else { h - 94. })
        .gap(12.)
        .scroll(ScrollSpec::default())
        .child(
            txt(operation(&c.operation), 18., 630., p.ink)
                .w_full()
                .wrap(),
        )
        .child(
            small(
                format!(
                    "{}    /    {}    /    попытка {}",
                    c.model, c.operation, c.attempt
                ),
                p,
            )
            .w_full()
            .wrap(),
        );
    for (i, m) in c.messages.iter().enumerate() {
        let (name, color) = match m.role.as_str() {
            "system" => ("Системный промпт", p.violet),
            "user" => ("Входное сообщение", p.blue),
            "assistant" => ("Предыдущий ответ", p.accent),
            _ => ("Сообщение", p.ink),
        };
        content = content.child(
            col()
                .w_full()
                .padding(15.)
                .radius(10.)
                .border(1., p.line)
                .gap(10.)
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .center_y()
                        .child(tag(&m.role, color))
                        .child(txt(name, 14., 620., color).shrink().wrap()),
                )
                .child(
                    txt(&m.content, 14., 470., p.ink)
                        .key(format!("prompt-{}-{i}", c.id))
                        .w_full()
                        .wrap(),
                ),
        );
    }
    if !c.response.is_null() {
        content = content.child(flow::json_block("Ответ модели", &c.response, p));
    }
    if !c.reasoning_content.is_empty() {
        content = content
            .child(txt("Reasoning", 14., 620., p.violet))
            .child(txt(&c.reasoning_content, 14., 450., p.ink).w_full().wrap());
    }
    let body = if narrow { col() } else { row() };
    out = out.child(body.gap(18.).w_full().child(list).child(content));
    out
}

fn block(title: &str, sub: &str, ic: &'static Icon, c: Color, p: Palette, w: f32) -> El {
    row()
        .w(w)
        .h(69.)
        .gap(9.)
        .px(12.)
        .center_y()
        .fill(c.alpha(0.055))
        .border(1., c.alpha(0.24))
        .radius(9.)
        .child(icon(ic, 19.).color(c))
        .child(
            col()
                .shrink()
                .gap(3.)
                .child(txt(title, 14., 620., p.ink).wrap())
                .child(txt(sub, 12., 500., c).wrap()),
        )
}
fn arrow(c: Color) -> El {
    row().w(28.).center().child(icon(&ARROW, 18.).color(c))
}
pub(super) fn current(e: &Event, k: &Skill) -> bool {
    e.agent == k.identity || e.agent.split(", ").any(|a| a == k.name)
}
fn services(k: &Skill) -> &'static str {
    match k.identity.as_str() {
        "operations-skill" => "АБС · MCP",
        "investment-skill" => "АБС и финансовые новости · MCP",
        "travel-skill" => "Агент поездок · A2A",
        "payment-requests-skill" => "Центр оплаты · MCP",
        _ => "Источники",
    }
}
fn used(r: &Run, k: &Skill) -> bool {
    r.events.iter().any(|e| current(e, k))
}
pub(super) fn stand(s: &State, p: Palette, w: f32, h: f32) -> El {
    let r = s.current();
    let width = w - 40.;
    let compact = width < 780.;
    let mut page = col()
        .w(w)
        .h(h)
        .padding(20.)
        .gap(14.)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .gap(10.)
                .center_y()
                .child(txt("Схема стенда", 22., 660., p.ink))
                .child(tag(&r.scenario, p.blue)),
        );
    if r.skills.is_empty() {
        return page.child(txt("Конфигурация навыков не сохранена. Доступны только участники, отмеченные в журнале.",15.,500.,p.sub).w_full().wrap())
            .child(txt(r.turns.iter().map(|t|actors(&r.events[t.start].agent)).collect::<Vec<_>>().join("  →  "),15.,600.,p.ink).w_full().wrap())
            .child(small(format!("{}  /  {}  /  OpenAPPA · {}",r.memory,r.policy,r.mode),p).w_full().wrap());
    }
    let model = r
        .turns
        .iter()
        .flat_map(|t| t.calls.iter())
        .next()
        .map(|c| c.model.as_str())
        .unwrap_or(if r.model == "fixed" {
            "Фиксированные ответы"
        } else {
            &r.model
        });
    let active = r.skills.iter().filter(|k| used(r, k)).count();
    let legend = format!(
        "{model}    /    Навыки {active} из {}    /    Зелёный — текущий шаг, синий — другие шаги, серый — без вызовов",
        r.skills.len()
    );
    page = page.child(small(legend, p).w_full().wrap());
    let left = if compact {
        width
    } else {
        (width * 0.215).min(240.)
    };
    let right = if compact { width } else { width - left - 38. };
    let a = (right * 0.40).min(310.);
    let b = right - a - 28.;
    let input = if compact {
        row().w_full().center_y().gap(8.)
    } else {
        col().w(left).center().gap(10.)
    };
    let card = if compact { (width - 8.) / 2. } else { left };
    let mut input = input.child(block("Клиент", &r.auth, &CLIENT, p.blue, p, card));
    if !compact {
        input = input.child(txt("↓", 19., 530., p.sub));
    }
    input = input.child(block(
        "Оркестратор",
        "Выбор навыка",
        &AGENT,
        p.accent,
        p,
        card,
    ));
    let mut paths = col().w(right).gap(8.);
    let selected = s.skill.min(r.skills.len() - 1);
    for (i, k) in r.skills.iter().enumerate() {
        let c = if !used(r, k) {
            p.sub
        } else if current(s.event(), k) {
            p.green
        } else {
            p.blue
        };
        let origins = k
            .sources
            .iter()
            .map(|src| origin(src))
            .collect::<Vec<_>>()
            .join(" · ");
        let observed = r
            .events
            .iter()
            .filter(|e| e.checkpoint == "K1" && e.agent == k.identity)
            .count();
        let size = if width < 515. {
            152.
        } else if width < 690. {
            94.
        } else {
            76.
        };
        let mut lane = keybutton(format!("skill-{i}"), actor(&k.name), p)
            .w(a)
            .h(size)
            .px(10.)
            .gap(8.)
            .radius(9.)
            .border(
                if selected == i { 1.7 } else { 1. },
                if selected == i { c } else { p.line },
            )
            .fill(c.alpha(0.06))
            .on_press(move |s: &mut State| s.skill = i);
        if a > 195. {
            lane = lane.child(icon(&LAYERS, 17.).color(c));
        }
        lane = lane.child(
            col()
                .shrink()
                .gap(3.)
                .child(txt(actor(&k.name), 14., 630., c).wrap())
                .child(small(&k.name, p).wrap()),
        );
        let endpoints = col()
            .w(b)
            .h(size)
            .px(12.)
            .center()
            .gap(4.)
            .radius(9.)
            .border(1., p.line)
            .child(
                txt(
                    format!("{}  /  проверок источника — {observed}", services(k)),
                    12.,
                    600.,
                    c,
                )
                .w_full()
                .wrap(),
            )
            .child(
                txt(origins, 13., 490., if used(r, k) { p.ink } else { p.sub })
                    .w_full()
                    .wrap(),
            );
        paths = paths.child(
            row()
                .w(right)
                .center_y()
                .child(lane)
                .child(arrow(c))
                .child(endpoints),
        );
    }
    if compact {
        page = page.child(input).child(paths);
    } else {
        page = page.child(
            row()
                .w_full()
                .center_y()
                .child(input)
                .child(col().gap(0.).child(el().h(104.)).child(arrow(p.accent)))
                .child(el().w(2.).h(252.).fill(p.line))
                .child(el().w(8.))
                .child(paths),
        );
    }
    let k = &r.skills[selected];
    let tools = k.tools.join("    ·    ");
    page = page.child(
        col()
            .w_full()
            .gap(5.)
            .padding(12.)
            .fill(p.side)
            .radius(9.)
            .child(
                txt(
                    format!("{}    /    Инструменты навыка", k.identity),
                    13.,
                    600.,
                    p.ink,
                )
                .w_full()
                .wrap(),
            )
            .child(txt(tools, 13., 510., p.sub).w_full().wrap()),
    );
    let mem = match r.memory.as_str() {
        "shared" => "Общая память",
        "isolated" => "Раздельная память",
        x => x,
    };
    page = page
        .child(hr(p))
        .child(txt("Проверки доступа и память", 15., 630., p.ink));
    let stack = width < 640.;
    let mut line = if stack {
        col().gap(6.)
    } else {
        row().center_y()
    };
    let mw = if stack { width } else { (width - 56.) / 3. };
    for (i, node) in [
        block(
            "Политика памяти",
            if r.policy == "off" {
                "Выключена · K2/K3"
            } else {
                &r.policy
            },
            &POLICY,
            p.blue,
            p,
            mw,
        ),
        block(
            "OpenAPPA",
            &format!("{}  {}", r.mode, r.version),
            &POLICY,
            p.accent,
            p,
            mw,
        ),
        block("MongoDB", mem, &DB, p.violet, p, mw),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 && !stack {
            line = line.child(arrow(p.sub));
        }
        line = line.child(node);
    }
    page.child(line).child(
        small(
            format!(
                "Поиск  ·  {}    /    Партнёр поездок  ·  {}",
                r.embeddings, r.partner
            ),
            p,
        )
        .w_full()
        .wrap(),
    )
}
pub(super) fn view(s: &State, p: Palette, w: f32, h: f32) -> El {
    match s.panel {
        Panel::Flow => flow::view(s, p, w, h),
        Panel::Stand => stand(s, p, w, h),
        _ => prompts(s, p, w, h),
    }
}
