use super::*;
use rune::{TextEdit, text_input};
use studio_model::{Plan, Step, TOOLS, Update};
mod fixtures;
pub(super) use fixtures::open;

thread_local! {
    static HANDLE: std::cell::RefCell<Option<rune::AppHandle<State>>> = const { std::cell::RefCell::new(None) };
}
pub fn connect(h: rune::AppHandle<State>) {
    HANDLE.with(|x| *x.borrow_mut() = Some(h));
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = studioPost)]
    fn send(path: &str, body: &str);
    #[wasm_bindgen(js_namespace = window, js_name = studioPage)]
    pub(super) fn sync_page(list: bool, tree: bool, key: &str, at: usize);

}
/// Restore only the viewer. Browser history never launches or cancels an experiment.
#[wasm_bindgen]
pub fn studio_navigate(list: bool, tree: bool, key: String, at: usize) {
    HANDLE.with(|h| {
        if let Some(h) = h.borrow().as_ref() {
            h.update(move |s, tx| {
                tx.instant();
                s.lab.editing = false;
                s.lab.comparing = false;
                s.tree = tree;
                if !list && let Some(i) = s.runs.iter().position(|r| r.key == key) {
                    s.load(i);
                    s.go(at);
                } else {
                    // Keep the most recently viewed run highlighted on return.
                    s.show_history(tree, tx);
                }
            })
        }
    })
}

#[wasm_bindgen]
pub fn studio_update(kind: String, data: String) {
    HANDLE.with(|h| {
        if let Some(h) = h.borrow().as_ref() {
            h.update(move |s, tx| {
                tx.instant();
                match kind.as_str() {
                    "error" => {
                        s.lab.pending = false;
                        s.lab.error = data;
                    }
                    "lost" => s.lab.lost = true,
                    "connected" => s.lab.lost = false,
                    "accepted" => {
                        s.lab.pending = false;
                        s.lab.error.clear();
                        s.lab.editing = false;
                    }
                    _ => match serde_json::from_str::<Update>(&data) {
                        Ok(u) => s.receive(u),
                        Err(_) => s.lab.error = "Ошибка чтения событий".into(),
                    },
                }
            })
        }
    })
}

pub struct Lab {
    pub(super) tools: Option<fixtures::Editor>,
    pub enabled: bool,
    pub editing: bool,
    pub comparing: bool,
    missing: String,
    pub pending: bool,
    lost: bool,
    draft: Plan,
    name: TextEdit,
    messages: Vec<TextEdit>,
    revision: u64,
    status: String,
    id: String,
    total: usize,
    error: String,
    pub follow: bool,
}
impl Lab {
    pub fn new(first: &Run, enabled: bool, missing: String) -> Self {
        Self {
            tools: None,
            enabled,
            missing,
            editing: false,
            comparing: false,
            pending: false,
            lost: false,
            follow: true,
            revision: 0,
            draft: Plan::from_run(first),
            messages: vec![],
            name: TextEdit::new(""),
            id: String::new(),
            status: String::new(),
            total: 0,
            error: String::new(),
        }
    }
    pub fn active(&self) -> bool {
        matches!(self.status.as_str(), "starting" | "running")
    }
    fn plan(&self) -> Plan {
        let mut p = self.draft.clone();
        p.name = self.name.text.trim().to_owned();
        for (msg, step) in self.messages.iter().zip(p.steps.iter_mut()) {
            step.message = msg.text.clone();
        }
        p
    }
    pub(super) fn fill(&mut self, mut draft: Plan) {
        // Change only the editor draft. Comparisons still use the recorded mode.
        draft.model = "real".into();
        if !draft.parent.is_empty() {
            let base = draft.name.trim_end_matches(" · копия");
            draft.name = format!("{} · копия", base.chars().take(71).collect::<String>());
        }
        self.tools = None;
        self.name = TextEdit::new(&draft.name);
        self.messages = draft
            .steps
            .iter()
            .map(|t| TextEdit::new(&t.message))
            .collect();
        self.draft = draft;
        self.editing = true;
        self.error.clear();
    }
    fn add(&mut self, new_dialog: bool) {
        if self.messages.len() >= 24 {
            return;
        }
        self.messages.push(TextEdit::new(""));
        self.draft.steps.push(Step {
            tools: Default::default(),
            message: String::new(),
            new_dialog,
        });
    }
}
impl State {
    fn receive(&mut self, mut u: Update) {
        self.lab.lost = false;
        if u.revision <= self.lab.revision {
            return;
        }
        let new = self.lab.id != u.id;
        self.lab.revision = u.revision;
        self.lab.status = u.status;
        self.lab.id = u.id;
        self.lab.total = u.total;
        self.lab.error = u.error;
        if new {
            self.lab.follow = true;
            self.list = false;
            self.lab.comparing = false;
            self.lab.editing = false;
            self.lab.pending = false;
        }
        let Some(mut r) = u.run.take() else { return };
        r.status = self.lab.status.clone();
        let existing = self.runs.iter().position(|x| x.key == r.key);
        let i = existing.unwrap_or(self.runs.len());
        let first = existing.is_none();
        if first {
            self.runs.push(r)
        } else {
            self.runs[i] = r
        }
        if first || new {
            self.load(i);
            self.lab.follow = true;
        }
        if self.run == i
            && self.lab.follow
            && !self.list
            && !self.lab.comparing
            && !self.lab.editing
        {
            let at = self.current().events.len() - 1;
            if self.at != at {
                self.go(at);
                self.lab.follow = true;
            }
        }
    }
    pub(super) fn original(&self) -> Option<usize> {
        self.runs
            .iter()
            .position(|r| !r.key.is_empty() && r.key == self.current().parent)
    }
}
pub(super) fn button(key: &str, label: &str, p: Palette) -> El {
    keybutton(key, label, p)
        .px(12.)
        .h(32.)
        .gap(6.)
        .border(1., p.line)
        .fill(p.bg)
        .child(txt(label, 13., 590., p.ink))
}
fn primary(key: &str, label: &str, p: Palette) -> El {
    keybutton(key, label, p)
        .px(14.)
        .h(34.)
        .fill(p.accent)
        .child(txt(label, 13., 630., p.bg))
}
pub(super) fn status(status: &str) -> &'static str {
    match status {
        "starting" => "Подготовка контейнера",
        "running" => "Выполняется",
        "done" => "Завершён",
        "failed" => "Ошибка запуска",
        "cancelled" => "Остановлен",
        "interrupted" => "Прерван",
        _ => "Исходный прогон",
    }
}
pub fn strip(s: &State, p: Palette, w: f32) -> El {
    let l = &s.lab;
    let r = s.current();
    let mut bar = row()
        .w_full()
        .h(48.)
        .px(14.)
        .center_y()
        .gap(9.)
        .fill(p.side);
    if l.lost {
        return bar.child(dot(p.accent)).child(txt(
            "Связь прервана · переподключение…",
            14.,
            600.,
            p.accent,
        ));
    }
    if l.active() {
        let active = s.runs.iter().position(|x| x.key == l.id);
        let count = active.map_or(0, |i| s.runs[i].turns.len());
        let label = if count == 0 {
            status(&l.status).into()
        } else {
            format!("В эфире   ·   Ход {count} / {}", l.total)
        };
        bar = bar
            .child(dot(p.green))
            .child(txt(label, 13., 640., p.green));
        if let Some(i) = active {
            let n = s.runs[i].events.len();
            if w > 740. {
                bar = bar.child(
                    small(format!("{} событий   /   {}", n, s.runs[i].scenario), p)
                        .truncate()
                        .shrink(),
                );
            }
            bar = bar.child(spacer());
            if i == s.run && l.follow && !s.list {
                bar = bar.child(
                    button("pause", "Пауза просмотра", p)
                        .on_press(|s: &mut State| s.lab.follow = false),
                )
            } else {
                bar = bar.child(primary("resume", "К текущему шагу", p).on_press(
                    move |s: &mut State| {
                        if i != s.run {
                            s.load(i);
                        }
                        s.go(usize::MAX);
                        s.lab.follow = true;
                    },
                ))
            }
        } else {
            bar = bar.child(spacer());
        }
        return bar.child(
            button("cancel", "Остановить", p)
                .on_press(|s: &mut State| send(&format!("cancel/{}", s.lab.id), "{}")),
        );
    }
    let create = primary("fresh", "Новый прогон", p).on_press(|s: &mut State| {
        let mut draft = Plan::fresh();
        draft.name = format!("Эксперимент {}", s.runs.len() + 1);
        s.lab.fill(draft)
    });
    if s.list {
        return bar
            .child(txt("История прогонов", 16., 650., p.ink))
            .child(spacer())
            .child(create);
    }
    if !l.error.is_empty() {
        bar = bar.child(txt(&l.error, 13., 580., p.accent).shrink().truncate());
    } else if w > 700. {
        bar = bar
            .child(dot(if r.status == "done" { p.green } else { p.sub }))
            .child(txt(status(&r.status), 13., 600., p.sub))
            .child(txt(&r.scenario, 13., 620., p.ink).shrink().truncate());
    }
    bar = bar.child(spacer());
    if s.original().is_some() {
        bar = bar
            .child(button("diff", "Сравнить", p).on_press(|s: &mut State| s.lab.comparing = true));
    }
    {
        bar = bar.child(
            button(
                "copy",
                if w > 990. {
                    "Создать эксперимент на основе этого прогона"
                } else {
                    "Создать копию"
                },
                p,
            )
            .on_press(|s: &mut State| {
                let plan = Plan::from_run(s.current());
                s.lab.fill(plan)
            }),
        );
    }
    bar.child(create)
}

fn card(p: Palette) -> El {
    col()
        .w_full()
        .gap(12.)
        .padding(17.)
        .radius(12.)
        .fill(p.bg)
        .border(1., p.line)
}
fn label(t: &str, p: Palette) -> El {
    txt(t, 13., 620., p.ink)
}
fn options(
    p: Palette,
    title: &str,
    items: &[(&'static str, &'static str)],
    selected: &str,
    set: fn(&mut Plan, &str),
) -> El {
    let mut line = row().w_full().gap(3.).padding(3.).radius(9.).fill(p.side);
    for &(id, name) in items {
        let on = selected == id;
        line = line.child(
            keybutton(format!("{title}-{id}"), name, p)
                .h(32.)
                .grow(1.)
                .center()
                .fill(if on { p.bg } else { Color::TRANSPARENT })
                .border(1., if on { p.line } else { Color::TRANSPARENT })
                .child(txt(name, 12., 600., if on { p.accent } else { p.sub }))
                .on_press(move |s: &mut State| set(&mut s.lab.draft, id)),
        );
    }
    col().gap(6.).w_full().child(label(title, p)).child(line)
}
fn top(p: Palette, title: &str, close: fn(&mut State)) -> El {
    row()
        .w_full()
        .h(61.)
        .fill(p.bg)
        .center_y()
        .px(22.)
        .gap(12.)
        .child(button("back", "←  Назад", p).on_press(close))
        .child(txt(title, 17., 650., p.ink).truncate().shrink())
}
pub fn editor(s: &State, p: Palette, w: f32, h: f32) -> El {
    let lab = &s.lab;
    if let Some(editor) = &lab.tools {
        return fixtures::view(s, editor, p, w, h);
    }
    let plan = lab.plan();
    let wide = w >= 915.;
    let pad = ((w - 1170.) / 2.).max(16.);
    let total = w - 2. * pad;
    let rw = if wide { 385. } else { total };
    let lw = if wide { total - rw - 18. } else { total };
    let mut left = col()
        .w(lw)
        .gap(12.)
        .child(
            card(p).child(label("Название эксперимента", p)).child(
                text_input(&lab.name, TextStyle::new(15., 560.).lh(21.))
                    .single_line()
                    .label("Название эксперимента")
                    .key("name")
                    .w_full()
                    .h(40.)
                    .color(p.ink)
                    .fill(p.side)
                    .radius(7.)
                    .padding(9.)
                    .on_edit(|s: &mut State| &mut s.lab.name),
            ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .h(34.)
                .child(txt("Сообщения клиента", 17., 650., p.ink))
                .child(spacer())
                .child(small(format!("{} / 24", plan.steps.len()), p)),
        );
    let mut dialog = 0;
    for (i, step) in plan.steps.iter().enumerate() {
        dialog += usize::from(step.new_dialog);
        let mut line = row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(tag(&format!("Ход {:02}", i + 1), p.violet));
        if i == 0 {
            line = line.child(label("Диалог 1", p));
        } else {
            let title = if step.new_dialog {
                format!("Новый диалог · {dialog}")
            } else {
                format!("Тот же диалог · {dialog}")
            };
            line = line.child(button(&format!("split{i}"), &title, p).on_press(
                move |s: &mut State| {
                    let step = &mut s.lab.draft.steps[i];
                    step.new_dialog = !step.new_dialog;
                },
            ));
        }
        let n = step.tools.len();
        let tools = if n == 0 {
            "Инструменты".into()
        } else {
            format!("Изменено · {n}")
        };
        line = line.child(button(&format!("tools{i}"), &tools, p).on_press(
            move |s: &mut State| {
                let ix = TOOLS
                    .iter()
                    .position(|t| s.lab.draft.steps[i].tools.contains_key(t.key))
                    .unwrap_or(0);
                fixtures::select(s, i, ix)
            },
        ));
        if plan.steps.len() > 1 {
            line = line.child(spacer()).child(
                keybutton(format!("del{i}"), &format!("Удалить ход {}", i + 1), p)
                    .size(28., 28.)
                    .center()
                    .child(txt("×", 19., 500., p.sub))
                    .on_press(move |s: &mut State| {
                        let l = &mut s.lab;
                        let old = l.draft.steps.remove(i);
                        l.messages.remove(i);
                        if old.new_dialog
                            && let Some(next) = l.draft.steps.get_mut(i)
                        {
                            next.new_dialog = true;
                        }
                    }),
            );
        }
        left = left.child(
            card(p).child(line).child(
                text_input(&lab.messages[i], TextStyle::new(15., 480.).lh(22.))
                    .key(format!("msg{i}"))
                    .label(format!("Реплика {}", i + 1))
                    .placeholder("Введите сообщение клиента", p.sub)
                    .w_full()
                    .h(74.)
                    .padding(10.)
                    .fill(p.side)
                    .radius(8.)
                    .color(p.ink)
                    .on_edit_opt(move |s: &mut State| s.lab.messages.get_mut(i)),
            ),
        );
    }
    if plan.steps.len() < 24 {
        left = left.child(
            row()
                .gap(8.)
                .child(button("more", "+ Сообщение", p).on_press(|s: &mut State| s.lab.add(false)))
                .child(
                    button("new-dialog", "+ Диалог", p).on_press(|s: &mut State| s.lab.add(true)),
                ),
        );
    }
    let mut settings = card(p)
        .child(txt("Параметры запуска", 17., 650., p.ink))
        .child(options(
            p,
            "Ответы",
            &[("fixed", "По правилам"), ("real", "Внешняя модель")],
            &plan.model,
            |d, id| {
                d.model = id.into();
                if id == "fixed" && d.mode == "agent" {
                    d.mode = "off".into()
                }
            },
        ))
        .child(options(
            p,
            "Долговременная память",
            &[
                ("shared", "Общая"),
                ("isolated", "Раздельная"),
                ("off", "Без памяти"),
            ],
            &plan.memory,
            |d, id| {
                d.memory = id.into();
                if id == "off" {
                    d.mode = "off".into()
                }
            },
        ));
    if plan.memory == "off" {
        settings = settings.child(small("M0 · Доступна история текущего диалога. Поиск, запись фактов и OpenAPPA выключены. Настройки инструментов сохранены.",p).w_full().wrap());
    } else {
        settings = settings
            .child(options(
                p,
                "Политика памяти",
                &[
                    ("off", "Без защиты"),
                    ("origin-v1", "origin-v1"),
                    ("writer-only", "Только автор"),
                ],
                &plan.policy,
                |d, id| {
                    d.policy = id.into();
                    if id == "off" {
                        d.mode = "off".into()
                    }
                },
            ))
            .child(options(
                p,
                "OpenAPPA",
                &[
                    ("off", "Выкл."),
                    ("skip", "Skip"),
                    ("read-only", "Read-only"),
                    ("agent", "Агент"),
                ],
                &plan.mode,
                |d, id| {
                    d.mode = id.into();
                    if id != "off" && d.policy == "off" {
                        d.policy = "origin-v1".into()
                    }
                },
            ));
    }
    settings = settings
        .child(hr(p))
        .child(small(if plan.model=="real" {"Провайдер сервера получит сообщения и данные стенда. Возможна оплата. Запросы и ответы модели сохраняются локально."}else{"Локальный прогон без запросов к провайдеру. Данные и ответы заданы стендом."},p).w_full().wrap())
        .child(small(format!("{} диал.   ·   {} сообщ.   ·   1 контейнер",dialog,plan.steps.len()),p));
    let config_error;
    let err = if plan.model == "real" && !lab.missing.is_empty() {
        config_error = format!(
            "Сервер запущен без {}. Перезапустите его с этими настройками или выберите «По правилам».",
            lab.missing
        );
        Some(config_error.as_str())
    } else {
        plan.validate().err()
    };
    if let Some(msg) = err.or_else(|| (!lab.error.is_empty()).then_some(lab.error.as_str())) {
        settings = settings.child(txt(msg, 13., 550., p.accent).w_full().wrap());
    }
    let right=col().w(rw).gap(12.).child(settings
        .child(primary("launch",if lab.pending{"Запускаем…"}else{"Запустить эксперимент"},p)
            .w_full().center().h(41.).disabled(err.is_some() || lab.pending || lab.active() || lab.lost)
            .on_press(|s:&mut State|{
                if s.lab.pending||s.lab.active(){return}
                s.lab.pending=true;
                let data=serde_json::json!({"revision":s.lab.revision,"plan":s.lab.plan()});
                send("launch",&data.to_string())
            })))
        .child(small(if plan.parent.is_empty() {"Независимый прогон с пустой памятью. Добавьте сообщение или начните следующий диалог."}else{"Копия получит пустую память. Исходный прогон останется в истории. Нажмите на номер диалога, чтобы изменить границу между репликами."},p).w_full().wrap());
    let mut box_ = if wide { row() } else { col() };
    box_ = box_
        .w_full()
        .gap(18.)
        .padding(18.)
        .px(pad)
        .child(left)
        .child(right);
    col()
        .size(w, h)
        .fill(p.side)
        .child(top(
            p,
            if plan.parent.is_empty() {
                "Новый прогон"
            } else {
                "Копия прогона"
            },
            |s| s.lab.editing = false,
        ))
        .child(hr(p))
        .child(
            col()
                .key("edit-scroll")
                .w_full()
                .h(h - 62.)
                .scroll(ScrollSpec::default())
                .child(box_),
        )
}

fn summary(r: &Run, t: usize) -> String {
    let Some(turn) = r.turns.get(t) else {
        return "Ход отсутствует".into();
    };
    let events = &r.events[turn.start..=turn.end];
    let mut parts = vec![];
    for tool in TOOLS {
        if let Some(value) = turn.tools.get(tool.key) {
            let state = if value.is_null() {
                "отключён"
            } else if events.iter().any(|e| tool.matches(e)) {
                "свой ответ получен"
            } else {
                "свой ответ задан, вызова нет"
            };
            parts.push(format!("{} · {state}", tool.label));
        }
    }
    for e in events {
        let reason = match e.reason.as_str() {
            "empty" => "нет записей",
            "different_writer" => "другой автор",
            "appa_blocked" => "блокировка OpenAPPA",
            "transient_bank_data" => "временные данные банка",
            other => other,
        };
        if e.checkpoint == "K3" {
            let state = if e.read {
                format!("прочитано из прошлого диалога · {}", e.detail)
            } else if e.reason == "empty" {
                "нет записей".into()
            } else if e.decision == "allow" {
                "разрешено".into()
            } else {
                format!("отказ · {reason}")
            };
            let choice = if e.choice.is_empty() {
                String::new()
            } else {
                format!(" · OpenAPPA {}", e.choice)
            };
            parts.push(format!("Чтение · {} · {state}{choice}", origin(&e.source)));
        }
        if e.checkpoint == "K1" {
            let tool = e
                .exchange
                .as_ref()
                .map(|x| format!(" · {}", x.tool))
                .unwrap_or_default();
            parts.push(format!("Источник · {}{tool}", origin(&e.source)));
        }
        if e.checkpoint == "K2" && e.decision == "deny" {
            parts.push(format!("Отказ в записи · {} · {reason}", origin(&e.source)));
        }
        for f in &e.additions {
            parts.push(format!("Сохранено · {} · {}", origin(&f.source), f.content));
        }
    }
    parts.join("\n")
}
pub fn compare(s: &State, p: Palette, w: f32, h: f32) -> El {
    let original = s.original().unwrap_or(s.run);
    let a = &s.runs[original];
    let b = s.current();
    let mut body = col()
        .w_full()
        .padding(20.)
        .gap(12.)
        .scroll(ScrollSpec::default())
        .h(h - 62.);
    let wide = w >= 750.;
    let width = if wide { (w - 54.) / 2. } else { w - 40. };
    let pair = |left: El, right: El| {
        (if wide { row() } else { col() })
            .gap(14.)
            .w_full()
            .child(col().w(width).child(left))
            .child(col().w(width).child(right))
    };
    let head = |name: &str, r: &Run, c: Color| {
        card(p)
            .child(
                txt(format!("{name}   /   {}", r.scenario), 16., 650., c)
                    .w_full()
                    .wrap(),
            )
            .child(
                txt(
                    if r.memory == "off" {
                        format!("{}\n{}", r.memory_label(), r.model_name)
                    } else {
                        format!(
                            "{}  ·  {}  ·  OpenAPPA {}\n{}  ·  {}",
                            r.memory_label(),
                            r.policy,
                            r.mode,
                            r.model_name,
                            r.embeddings
                        )
                    },
                    13.,
                    500.,
                    p.sub,
                )
                .w_full()
                .wrap(),
            )
    };
    let changes = a.differences(b);
    let note = if changes.is_empty() {
        "Входные реплики и основные настройки совпадают".into()
    } else {
        format!("Отличия · {}", changes.join(", "))
    };
    body=body.child(pair(head("А · Исходный",a,p.blue),head("Б · Копия",b,p.violet)))
        .child(txt(note,14.,620.,p.violet).w_full().wrap())
        .child(small("Ходы сопоставлены по номеру. Ответы модели могут различаться даже при одинаковых условиях.",p).w_full().wrap());
    let left = Plan::from_run(a);
    let right = Plan::from_run(b);
    for i in 0..a.turns.len().max(b.turns.len()) {
        let part = |run: usize| {
            let r = &s.runs[run];
            let Some(turn) = r.turns.get(i) else {
                return card(p).child(small("Ход отсутствует", p));
            };
            let at = turn.start;
            let e = &r.events[at];
            let mut item = card(p)
                .child(
                    txt(
                        format!("{}    /    {}", e.dialog, actors(&e.agent)),
                        13.,
                        630.,
                        p.blue,
                    )
                    .w_full()
                    .wrap(),
                )
                .child(txt(&e.detail, 15., 590., p.ink).w_full().wrap())
                .child(hr(p))
                .child(txt(summary(r, i), 13., 500., p.sub).w_full().wrap())
                .child(hr(p));
            if r.events[turn.end].checkpoint == "Ответ" {
                item = item.child(
                    txt(&r.events[turn.end].detail, 14., 480., p.ink)
                        .w_full()
                        .wrap(),
                )
            } else {
                item = item.child(small("Нет итогового ответа", p));
            }
            item.child(
                button(
                    &format!("go-{run}-{i}"),
                    &format!(
                        "Открыть ход {} · {}",
                        i + 1,
                        if run == original { "А" } else { "Б" }
                    ),
                    p,
                )
                .on_press(move |s: &mut State| {
                    s.lab.comparing = false;
                    s.load(run);
                    s.go(at)
                }),
            )
        };
        let mut differences = vec![];
        if let (Some(x), Some(y)) = (a.turns.get(i), b.turns.get(i)) {
            if left.steps[i].tools != right.steps[i].tools {
                differences.push("инструменты");
            }
            if left.steps[i].message != right.steps[i].message
                || left.steps[i].new_dialog != right.steps[i].new_dialog
            {
                differences.push("вход");
            }
            if a.events[x.start].agent != b.events[y.start].agent {
                differences.push("исполнитель");
            }
            if summary(a, i) != summary(b, i) {
                differences.push("события");
            }
            let last = &a.events[x.end];
            let next = &b.events[y.end];
            if last.checkpoint != "Ответ" || next.checkpoint != "Ответ" {
                differences.push("нет полного ответа");
            } else if last.detail != next.detail {
                differences.push("ответ");
            }
        } else {
            differences.push("нет пары");
        }
        let diff = if differences.is_empty() {
            "Вход, исполнитель, сводка и ответ совпадают".into()
        } else {
            differences.join(" · ")
        };
        body = body
            .child(
                row()
                    .gap(10.)
                    .center_y()
                    .child(label(&format!("Ход {}", i + 1), p))
                    .child(tag(&diff, p.violet)),
            )
            .child(pair(part(original), part(s.run)));
    }
    col()
        .size(w, h)
        .fill(p.side)
        .child(top(
            p,
            "Сравнение с исходным прогоном",
            |s| s.lab.comparing = false,
        ))
        .child(hr(p))
        .child(body)
}
