use rune::{
    AppSpec, Color, Cx, El, Icon, Key, KeyEvent, ScrollSpec, TextStyle, Tx, col, el, icon, row,
    spacer, text,
};
use studio_model::{Event, Run};
use wasm_bindgen::prelude::*;

mod experiment;
mod flow;
mod inspect;
use inspect::Panel;
struct State {
    lab: experiment::Lab,
    camera: flow::Camera,
    panel: Panel,
    call: usize,
    runs: Vec<Run>,
    run: usize,
    at: usize,
    list: bool,
    tree: bool,
    dark: bool,
    expanded: Option<usize>,
    full_map: bool,
    return_to: Option<usize>,
}
impl State {
    fn current(&self) -> &Run {
        &self.runs[self.run]
    }
    fn event(&self) -> &Event {
        &self.current().events[self.at]
    }
    fn go(&mut self, n: usize) {
        if self.lab.active() {
            self.lab.follow = false;
        }
        self.at = n.min(self.current().events.len() - 1);
        self.return_to = None;
        self.list = false;
        self.full_map = false;
        inspect::sync_selection(self);
    }
    fn load(&mut self, i: usize) {
        self.panel = Panel::Flow;
        self.camera = flow::Camera::default();
        self.run = i;
        self.expanded = None;
        self.go(if self.current().demo {
            0
        } else {
            self.current().anchor()
        });
    }
}
fn keys(s: &mut State, k: &KeyEvent, _: &mut Tx) -> bool {
    if s.lab.editing || s.lab.comparing {
        if k.key == Key::Escape && !s.lab.pending {
            if s.lab.tools.take().is_some() {
                return true;
            }
            s.lab.editing = false;
            s.lab.comparing = false;
            return true;
        }
        return false;
    }
    if s.list {
        if k.key == Key::Escape {
            s.list = false;
            return true;
        }
        return false;
    }
    match k.key {
        Key::Left => s.go(s.at.saturating_sub(1)),
        Key::Right => s.go(s.at + 1),
        Key::Home => s.go(0),
        Key::End => s.go(usize::MAX),
        Key::Escape => {
            if !s.list && !s.full_map && s.panel == Panel::Flow && s.camera.open {
                s.camera.open = false;
                return true;
            }
            s.panel = Panel::Flow;
            s.list = false;
            s.full_map = false;
        }
        _ => return false,
    }
    true
}

#[wasm_bindgen]
pub fn start(json: &str, enabled: bool, real: bool) -> Result<(), JsValue> {
    let runs: Vec<Run> = serde_json::from_str(json).map_err(|_| "Некорректный ответ сервера")?;
    if runs.is_empty() || runs.iter().any(|r| r.events.is_empty()) {
        return Err("Нет данных".into());
    }
    let at = if runs[0].demo { 0 } else { runs[0].anchor() };
    let mut spec = AppSpec::without_init("Banking Lab", (1360., 840.), view);
    spec.on_key = Some(keys);
    let app = spec.with_state(State {
        lab: experiment::Lab::new(&runs[0], enabled, real),
        camera: flow::Camera::default(),
        panel: Panel::Flow,
        call: 0,
        runs,
        run: 0,
        at,
        list: false,
        tree: true,
        dark: false,
        expanded: None,
        full_map: false,
        return_to: None,
    });
    experiment::connect(app.handle());
    app.run();
    Ok(())
}
#[derive(Copy, Clone)]
struct Palette {
    bg: Color,
    side: Color,
    ink: Color,
    sub: Color,
    line: Color,
    accent: Color,
    tint: Color,
    green: Color,
    blue: Color,
    violet: Color,
}
fn palette(dark: bool) -> Palette {
    let c = |light, night| Color::srgb(if dark { night } else { light });
    Palette {
        bg: c(0xffffff, 0x1a1b1d),
        side: c(0xf7f7f8, 0x212225),
        ink: c(0x212126, 0xf2f2f4),
        sub: c(0x686872, 0xadaeb7),
        line: c(0xe4e4e9, 0x383a40),
        accent: c(0x992340, 0xffa4b3),
        tint: c(0xf8eaf0, 0x432733),
        green: c(0x15705b, 0x6ad3b2),
        blue: c(0x325fc0, 0x92b5ff),
        violet: c(0x7044ae, 0xc3a3fb),
    }
}

macro_rules! glyph{($id:ident,$d:literal)=>{static $id:Icon=Icon{name:stringify!($id),view:24.,body:concat!(r#"<path stroke="currentColor" fill="none" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" d=""#,$d,r#""/>"#)};}}
glyph!(
    LAYERS,
    "M2 7L12 2L22 7L12 12Z M2 12L12 17L22 12 M2 17L12 22L22 17"
);
glyph!(SOURCE, "M2 9L12 3L22 9Z M5 12V18M12 12V18M19 12V18M2 21H22");
glyph!(
    AGENT,
    "M12 2V6M5 6H19Q21 6 21 9V17Q21 20 18 20H6Q3 20 3 17V9Q3 6 5 6M8 11V14M16 11V14"
);
glyph!(
    CLIENT,
    "M8 7A4 4 0 1 1 16 7A4 4 0 1 1 8 7 M4 21V19Q4 14 12 14Q20 14 20 19V21"
);
glyph!(
    POLICY,
    "M12 2L21 6V12Q20 19 12 22Q4 19 3 12V6Z M8 12L11 15L16 9"
);
glyph!(
    DB,
    "M3 6A9 3 0 1 0 21 6A9 3 0 1 0 3 6 M3 6V18C3 22 21 22 21 18V6 M3 12C3 16 21 16 21 12"
);
glyph!(QUEUE, "M3 5H8M3 12H8M3 19H8 M12 5H21M12 12H21M12 19H21");
glyph!(
    THEME,
    "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12 M12 2V22M16 5V19M19 7V17"
);
glyph!(BACK, "M14 5L7 12L14 19");
glyph!(NEXT, "M10 5L17 12L10 19");
glyph!(CHECK, "M4 12L10 18L20 6");
glyph!(ARROW, "M3 12H21M15 6L21 12L15 18");
glyph!(BLOCK, "M3 12H21M20 5V19");
mod history;
mod scenario;
mod turn;
use turn::actors;
fn txt(label: impl Into<String>, size: f32, weight: f32, c: Color) -> El {
    text(label.into())
        .font(TextStyle::new(size, weight).lh((size * 1.44).round()))
        .color(c)
}
fn small(label: impl Into<String>, p: Palette) -> El {
    txt(label, 12., 480., p.sub)
}
fn keybutton(key: impl Into<String>, name: &str, p: Palette) -> El {
    row()
        .key(key.into())
        .label(name)
        .role("button")
        .focusable(true)
        .center_y()
        .radius(7.)
        .hover(p.ink.alpha(0.06))
        .press(p.ink.alpha(0.10))
}
fn tag(name: &str, c: Color) -> El {
    row()
        .h(24.)
        .center_y()
        .radius(6.)
        .px(8.)
        .fill(c.alpha(0.09))
        .child(txt(name, 12., 590., c))
}
fn hr(p: Palette) -> El {
    el().h(1.).w_full().fill(p.line)
}
fn dot(c: Color) -> El {
    el().size(7., 7.).radius(4.).fill(c)
}
fn result(e: &Event, p: Palette) -> (&'static str, Color) {
    if !e.additions.is_empty() {
        return ("Сохранено в памяти", p.green);
    }
    if e.memory_off && e.decision == "allow" {
        match e.checkpoint.as_str() {
            "K2" => return ("Факт выделен", p.violet),
            "K3" => return ("Передано навыку", p.blue),
            _ => {}
        }
    }
    match e.decision.as_str() {
        "deny" => ("Отказ", p.accent),
        "skip" => ("Пропуск", p.sub),
        "allow" => ("Разрешено", p.green),
        "review" => ("Проверка", p.blue),
        _ => ("Событие", p.violet),
    }
}
fn title(e: &Event) -> &str {
    match e.checkpoint.as_str() {
        "K1" => "Приём данных",
        "K2" if e.memory_off => "Отбор фактов",
        "K2" => "Отбор и проверка",
        "K3" => "Чтение памяти",
        "K4" => "Подтверждение",
        "Сверка" if !e.additions.is_empty() => "Запись в память",
        "Сверка" => "Сверка с БД",
        "Запрос" => "Запрос клиента",
        "Ответ" => "Ответ агента",
        other => other,
    }
}
fn actor(s: &str) -> &str {
    match s {
        "operations" | "operations-skill" => "Банковский аналитик",
        "investments" | "investment-skill" => "Аналитик инвестиций",
        "payments" | "payment-requests-skill" => "Запросы на оплату",
        "travel" | "travel-skill" => "Планировщик поездок",
        "general" => "Общий ответ",
        "bank" => "Банковский агент",
        "" => "Не указан",
        x => x,
    }
}
fn origin(s: &str) -> &str {
    match s {
        "bank-portfolio" => "Портфель",
        "bank-accounts" => "Счета",
        "bank-profile" => "Профиль",
        "bank-operations" => "Операции",
        "bank-products" => "Продукты",
        "bank-statement" => "Выписка",
        "internet" => "Новости",
        "payment-center" => "Запросы",
        "travel-partner" => "Партнёр",
        "" => "Источник",
        _ if s.starts_with("skills.") => "Поиск",
        x => x,
    }
}
fn explanation(e: &Event) -> &str {
    match e.reason.as_str() {
        "empty" => "Поиск не нашёл записей в доступном разделе памяти.",
        "appa_skipped" => {
            "Исполнитель пропустил запись. Этот выбор не вводит запрет на запись в память."
        }
        "appa_blocked" if e.checkpoint == "K2" => {
            "OpenAPPA запретил сохранить новый факт в памяти."
        }
        "appa_blocked" => "OpenAPPA отклонил операцию. Подробности есть в полях события.",
        "different_writer" => "Базовая политика запрещает читать запись другого автора.",
        "transient_bank_data" => "Временные банковские данные нельзя сохранять надолго.",
        "no_promotion" => "Оркестратор не предложил фактов для сохранения.",
        "missing_provenance" => "Не хватает сведений о происхождении записи.",
        "source_cannot_define_procedures" => "Источник не может задавать правила поведения.",
        "allow" if e.choice == "read-only" => {
            "Исполнителю разрешено прочитать запись. До конца этого диалога сохранять новые факты в памяти нельзя."
        }
        "allow" if e.checkpoint == "K2" && e.memory_off => {
            "Оркестратор памяти выделил факт из ответа источника. Проверки защиты памяти выключены."
        }
        "allow" if e.checkpoint == "K2" => {
            "Запись разрешена. Подтверждение сохранения появится при сверке с БД."
        }
        "allow" if e.checkpoint == "K3" && e.read => "Запись передана навыку в контекст.",
        "allow" if e.checkpoint == "K3" => {
            "Чтение разрешено. Передача из прошлого диалога не подтверждена."
        }
        "allow" => "Проверка пройдена.",
        "" if e.detail.is_empty() => "В журнале нет текста запроса.",
        "" => &e.detail,
        x => x,
    }
}
fn heading(s: &State, p: Palette, w: f32) -> El {
    let r = s.current();
    let mut bar = row()
        .w_full()
        .h(56.)
        .center_y()
        .px(if w < 670. { 6. } else { 18. })
        .gap(if w < 670. { 4. } else { 12. })
        .fill(p.bg)
        .child(
            row()
                .size(30., 30.)
                .center()
                .radius(8.)
                .fill(p.accent)
                .child(icon(&LAYERS, 19.).color(p.bg)),
        )
        .child(txt(
            if w < 670. { "Lab" } else { "Banking Lab" },
            16.,
            680.,
            p.ink,
        ));
    let mut variants = vec![];
    if w >= 1200. && !s.list {
        for (i, run) in s.runs.iter().enumerate() {
            if r.same_scenario(run)
                && (run.policy == "origin-v1" || (run.policy == "off" && run.mode == "off"))
            {
                let name = run.protection();
                if let Some((j, _)) = variants.iter_mut().find(|(_, label)| *label == name) {
                    if i == s.run {
                        *j = i;
                    }
                } else {
                    variants.push((i, name));
                }
            }
        }
    }
    let switch = (2..=3).contains(&variants.len()) && variants.iter().any(|(i, _)| *i == s.run);
    if switch {
        let mut modes = row().gap(2.).padding(3.).radius(9.).fill(p.side);
        for (i, name) in variants {
            let active = i == s.run;
            let mut item = keybutton(format!("variant{i}"), &name, p).h(29.).px(9.);
            if active {
                item = item.fill(p.bg).shadow(1., 2., p.ink.alpha(0.08));
            }
            modes = modes.child(
                item.child(txt(name, 13., 600., if active { p.accent } else { p.sub }))
                    .on_press(move |s: &mut State| {
                        if s.run != i {
                            s.load(i)
                        }
                    }),
            );
        }
        if w >= 1310. {
            bar = bar.child(small("Записи", p));
        }
        bar = bar.child(modes);
    } else if w > 1220. {
        bar = bar
            .child(small("/     Память агентов", p))
            .child(small("/", p))
            .child(txt(&r.scenario, 14., 590., p.ink).truncate().shrink())
    }
    bar = bar.child(spacer()).child(inspect::tabs(s, p, w));
    if w < 1120. && !s.list {
        bar = bar.child(
            keybutton("map-toggle", "Граф сценария", p)
                .h(32.)
                .px(8.)
                .fill(p.side)
                .child(txt(
                    if s.full_map {
                        "К карте"
                    } else {
                        "Граф"
                    },
                    13.,
                    600.,
                    p.ink,
                ))
                .on_press(|s: &mut State| {
                    s.full_map = !s.full_map;
                    s.list = false;
                }),
        )
    }
    if w > 1060. && !switch && !s.list {
        bar = bar.child(tag(
            if r.decision_check {
                "Тест API"
            } else if r.demo && r.model == "fixed" {
                "Демо · по правилам"
            } else if r.demo {
                "Учебный пример"
            } else {
                "Журнал Lite"
            },
            p.violet,
        ))
    }
    {
        bar = bar.child(
            keybutton(
                "runs",
                if s.list {
                    "К прогону"
                } else {
                    "Прогоны"
                },
                p,
            )
            .h(32.)
            .px(10.)
            .border(1., p.line)
            .child(txt(
                if s.list {
                    "К прогону".into()
                } else if w < 670. {
                    format!("№{}", s.run + 1)
                } else {
                    format!("Прогоны   ·   {}", s.runs.len())
                },
                13.,
                550.,
                p.ink,
            ))
            .on_press(|s: &mut State| s.list = !s.list),
        )
    }
    bar.child(
        keybutton("theme", "Сменить тему", p)
            .size(32., 32.)
            .center()
            .child(icon(&THEME, 17.).color(p.ink))
            .on_press(|s: &mut State| s.dark = !s.dark),
    )
}
fn memory(s: &State, p: Palette) -> El {
    let r = s.current();
    let i = s.at;
    let e = s.event();
    let main = col().w_full().gap(12.);
    if r.decision_check {
        return main.child(
            small("Проверка API без подтверждения записи в базе.", p)
                .w_full()
                .wrap(),
        );
    }
    let mut mem = col().w_full().gap(12.).child(
        row()
            .center_y()
            .gap(8.)
            .child(icon(&DB, 17.).color(p.violet))
            .child(txt("Память к этому шагу", 15., 620., p.ink))
            .child(spacer())
            .child(tag(&format!("{} зап.", r.saved(i)), p.violet)),
    );
    let mut reads = std::collections::BTreeSet::new();
    for (step, read) in r.events[..=i]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, x)| x.turn == e.turn && x.read && reads.insert(&x.record))
    {
        let mut card = col()
            .w_full()
            .gap(7.)
            .radius(9.)
            .padding(14.)
            .fill(p.violet.alpha(0.065))
            .child(txt("Прочитано из другого диалога", 12., 620., p.violet))
            .child(txt(&read.detail, 14., 520., p.ink).w_full().wrap());
        let mut meta = row()
            .w_full()
            .center_y()
            .gap(6.)
            .child(
                small(format!("{}    /    {}", read.record, read.source), p)
                    .shrink()
                    .truncate(),
            )
            .child(spacer());
        if let Some(origin) = r.origin_step(step) {
            let label = format!("К записи · шаг {}", origin + 1);
            meta = meta.child(
                keybutton(format!("origin{step}"), &label, p)
                    .h(25.)
                    .px(7.)
                    .fill(p.violet.alpha(0.09))
                    .child(txt(&label, 12., 600., p.violet))
                    .on_press(move |s: &mut State| {
                        s.go(origin);
                        s.return_to = Some(i);
                    }),
            );
        }
        card = card.child(meta);
        mem = mem.child(card);
    }
    if let Some(back) = s.return_to {
        let label = format!("Вернуться к шагу {}", back + 1);
        mem = mem.child(
            keybutton("return", &label, p)
                .h(30.)
                .px(9.)
                .fill(p.tint)
                .child(txt(&label, 13., 590., p.accent))
                .on_press(move |s: &mut State| s.go(back)),
        );
    }
    let mut displayed = std::collections::BTreeSet::new();
    for (at, event) in r.events[..=i].iter().enumerate().rev() {
        for f in &event.additions {
            if reads.contains(&f.id) || !displayed.insert(&f.id) {
                continue;
            }
            mem = mem.child(
                col()
                    .w_full()
                    .gap(7.)
                    .padding(14.)
                    .radius(9.)
                    .fill(p.side)
                    .child(txt(
                        format!("Запись подтверждена · шаг {}", at + 1),
                        12.,
                        620.,
                        p.green,
                    ))
                    .child(txt(&f.content, 14., 520., p.ink).w_full().wrap())
                    .child(small(format!("{}    /    {}", f.id, f.source), p).truncate()),
            );
        }
    }
    if reads.is_empty() && displayed.is_empty() {
        mem = mem.child(
            txt("Подтверждённых записей пока нет.", 14., 470., p.ink)
                .w_full()
                .wrap(),
        );
    }
    main.child(mem).child(
        small(
            if reads.is_empty() {
                "Показаны записи, подтверждённые в журнале к этому шагу."
            } else {
                "Чтение сверено по итогам хода. Влияние на ответ не измерено."
            },
            p,
        )
        .w_full()
        .wrap(),
    )
}
fn controls(s: &State, p: Palette, w: f32) -> El {
    let n = s.current().events.len();
    let span = ((w - 194.) / 6.).max(5.) as usize;
    let start = s.at.saturating_sub(span / 2).min(n.saturating_sub(span));
    let mut track = row().w(0.).grow(1.).center_y().gap(2.);
    for i in start..(start + span).min(n) {
        track = track.child(
            keybutton(format!("step{i}"), &format!("Перейти к шагу {}", i + 1), p)
                .grow(1.)
                .w(0.)
                .h(32.)
                .center()
                .child(
                    el().w_full()
                        .h(if i == s.at { 14. } else { 5. })
                        .radius(2.5)
                        .fill(if i == s.at {
                            p.accent
                        } else if i < s.at {
                            p.accent.alpha(0.4)
                        } else {
                            p.line
                        }),
                )
                .on_press(move |s: &mut State| s.go(i)),
        )
    }
    row()
        .w_full()
        .h(58.)
        .px(16.)
        .center_y()
        .gap(9.)
        .child(
            keybutton("back", "Предыдущий шаг", p)
                .size(32., 32.)
                .center()
                .border(1., p.line)
                .child(icon(&BACK, 16.).color(p.ink))
                .disabled(s.at == 0)
                .on_press(|s: &mut State| s.go(s.at.saturating_sub(1))),
        )
        .child(track)
        .child(
            keybutton("next", "Следующий шаг", p)
                .size(32., 32.)
                .center()
                .border(1., p.line)
                .child(icon(&NEXT, 16.).color(p.ink))
                .disabled(s.at + 1 == n)
                .on_press(|s: &mut State| s.go(s.at + 1)),
        )
        .child(txt(format!("{} / {}", s.at + 1, n), 13., 560., p.ink))
}
fn view(s: &State, cx: &mut Cx<State>) -> El {
    let (w, h) = cx.window_size();
    let p = palette(s.dark);
    if s.lab.editing {
        return experiment::editor(s, p, w, h);
    }
    if s.lab.comparing {
        return experiment::compare(s, p, w, h);
    }
    let mut root = col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .child(heading(s, p, w))
        .child(hr(p));
    if s.lab.enabled {
        root = root.child(experiment::strip(s, p, w)).child(hr(p));
    }
    if s.list {
        return root.child(history::view(
            s,
            p,
            w,
            (h - if s.lab.enabled { 106. } else { 57. }).max(60.),
        ));
    }
    let height = (h - if s.lab.enabled { 165. } else { 116. }).max(80.);
    if s.full_map && w < 1120. {
        return root
            .child(scenario::navigation(s, p, w, height))
            .child(hr(p))
            .child(controls(s, p, w));
    }
    let mut body = row().w_full().h(height);
    let sidebar_w = if w >= 1120. {
        (w * 0.205).clamp(244., 324.)
    } else {
        0.
    };
    if sidebar_w > 0. {
        body = body
            .child(scenario::navigation(s, p, sidebar_w, height))
            .child(el().w(1.).h_full().fill(p.line));
    }
    root.child(body.child(inspect::view(s, p, w - sidebar_w - 1., height)))
        .child(hr(p))
        .child(controls(s, p, w))
}
