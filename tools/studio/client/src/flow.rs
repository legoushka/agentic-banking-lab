//! Replay of observed logical transfers, independent of physical call ordering.
use super::*;
use rune::{Drag, Phase};
use serde_json::Value;
use studio_model::Call;

glyph!(UP, "M12 21V3M5 10L12 3L19 10");
glyph!(DOWN, "M12 3V21M5 14L12 21L19 14");
glyph!(LOOKUP, "M17 17L22 22 M18 10A8 8 0 1 1 2 10A8 8 0 1 1 18 10");
glyph!(STOP_DOWN, "M12 3V20M5 20H19");
glyph!(STOP_UP, "M12 21V4M5 4H19");
glyph!(LEFT, "M21 12H3M10 5L3 12L10 19");
glyph!(STOP_LEFT, "M21 12H4M4 5V19");

fn store_label(e: &Event) -> (&'static str, Option<&'static Icon>) {
    if e.checkpoint == "K3" && e.read {
        ("Чтение", Some(&UP))
    } else if e.checkpoint == "Сверка" && !e.additions.is_empty() {
        ("Запись", Some(&DOWN))
    } else if e.checkpoint == "Сверка" {
        ("Сверка", None)
    } else {
        ("Связь с БД", None)
    }
}

pub(super) struct Camera {
    offset: [f32; 2],
    zoom: f32,
    pub open: bool,
    pub(super) tab: usize,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: [0.; 2],
            zoom: 1.,
            open: false,
            tab: 0,
        }
    }
}
impl Camera {
    pub fn follow(&mut self) {
        if self.tab != 3 {
            self.tab = 0;
        }
    }
    fn zoom_at(&mut self, factor: f32, x: f32, y: f32) {
        let next = (self.zoom * factor).clamp(0.55, 3.8);
        self.offset = [
            x + (self.offset[0] - x) * next / self.zoom,
            y + (self.offset[1] - y) * next / self.zoom,
        ];
        self.zoom = next;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Client,
    Delegate(usize),
    Tool(usize, usize),
    Gate(usize),
    Store,
}
const SKILLS: [&str; 4] = ["operations", "investments", "payments", "travel"];
const NAMES: [&str; 4] = ["Банк", "Инвестиции", "Оплата", "Поездки"];
const SERVICES: [&str; 4] = ["АБС", "Новости", "Центр оплаты", "Партнёр"];
fn involves(r: &Run, e: &Event, i: usize) -> bool {
    r.skills
        .iter()
        .any(|k| k.name == SKILLS[i] && inspect::current(e, k))
}
fn service(e: &Event) -> Option<usize> {
    match e.source.as_str() {
        "internet" => Some(1),
        "payment-center" => Some(2),
        "travel-partner" => Some(3),
        name if name.starts_with("bank-") => Some(0),
        _ => None,
    }
}
impl Link {
    fn contains(self, r: &Run, e: &Event) -> bool {
        let stage = e.checkpoint.as_str();
        match self {
            Self::Client => matches!(stage, "Запрос" | "Ответ"),
            Self::Delegate(i) => matches!(stage, "Запрос" | "Ответ") && involves(r, e, i),
            Self::Tool(i, j) => stage == "K1" && involves(r, e, i) && service(e) == Some(j),
            Self::Gate(i) => matches!(stage, "K2" | "K3") && involves(r, e, i),
            Self::Store => stage == "Сверка" || (stage == "K3" && e.read),
        }
    }
    fn label(self) -> String {
        match self {
            Self::Client => "Клиент и оркестратор".into(),
            Self::Delegate(i) => format!("Оркестратор и {}", NAMES[i]),
            Self::Tool(i, j) => format!("{} и {}", NAMES[i], SERVICES[j]),
            Self::Gate(i) => format!("{} и память", NAMES[i]),
            Self::Store => "Хранилище памяти".into(),
        }
    }
}
fn blocked(e: &Event) -> bool {
    matches!(e.decision.as_str(), "deny" | "skip" | "review")
}
fn no_data(e: &Event) -> bool {
    matches!(e.reason.as_str(), "empty" | "no_promotion")
        || (e.checkpoint == "Сверка" && e.additions.is_empty())
}
fn tone(e: &Event, p: Palette) -> Color {
    if !e.additions.is_empty() {
        p.green
    } else if no_data(e) {
        p.sub
    } else if blocked(e) {
        p.accent
    } else if e.checkpoint == "K1" {
        p.blue
    } else if matches!(e.checkpoint.as_str(), "K2" | "K3" | "Сверка") {
        p.violet
    } else {
        p.green
    }
}
fn caption(e: &Event) -> String {
    if let Some(t) = &e.exchange {
        return format!("{} · {}", t.protocol, t.tool);
    }
    if !e.choice.is_empty() {
        return format!("OpenAPPA · {}", e.choice);
    }
    if e.reason == "empty" {
        return "Поиск · память пуста".into();
    }
    if e.reason == "no_promotion" {
        return format!("{} · нет фактов для записи", origin(&e.source));
    }
    if e.checkpoint == "Сверка" {
        return if e.additions.is_empty() {
            "Сверка с БД".into()
        } else {
            format!("Сохранено в памяти · +{}", e.additions.len())
        };
    }
    if e.checkpoint == "K2" && e.decision == "allow" {
        return format!("Факт выделен · {}", origin(&e.source));
    }
    if e.decision == "deny" {
        return format!("{} · отказ · {}", title(e), origin(&e.source));
    }
    if e.source.is_empty() {
        return title(e).into();
    }
    format!("{} · {}", title(e), origin(&e.source))
}
struct Map<'a> {
    s: &'a State,
    p: Palette,
    root: El,
    x: f32,
    y: f32,
    z: f32,
}
impl Map<'_> {
    fn put(&mut self, child: El, x: f32, y: f32) {
        self.root = std::mem::replace(&mut self.root, el())
            .child(child.absolute(self.x + x * self.z, self.y + y * self.z));
    }
    fn node(
        &mut self,
        x: f32,
        y: f32,
        name: &str,
        sub: &str,
        ic: &'static Icon,
        c: Color,
        active: bool,
    ) {
        let z = self.z;
        let p = self.p;
        let mut body = col()
            .paint_order(3)
            .size(174. * z, 78. * z)
            .gap(4. * z)
            .center()
            .radius(12. * z)
            .fill(p.bg)
            .border(
                if active { 2. } else { 1. },
                if active { c } else { p.line },
            )
            .shadow(2., 4., p.ink.alpha(0.045));
        body = body
            .child(
                row()
                    .gap(7. * z)
                    .center_y()
                    .child(icon(ic, 18. * z).color(c))
                    .child(txt(name, 15. * z, 640., if active { c } else { p.ink })),
            )
            .child(txt(sub, 12.5 * z, 480., p.sub));
        if name == "MongoDB" {
            body = body
                .key("database-snapshot")
                .label("Показать память к этому шагу")
                .role("button")
                .focusable(true)
                .hover(p.violet.alpha(0.1))
                .on_press(|s: &mut State| {
                    s.camera.open = true;
                    s.camera.tab = 3;
                });
        }
        if let Some(service) = SERVICES.iter().position(|v| *v == name)
            && self.s.lab.enabled
            && !self.s.lab.active()
        {
            body = body
                .key(format!("service-{service}"))
                .label(format!("Настроить {name}"))
                .role("button")
                .focusable(true)
                .hover(c.alpha(0.10))
                .press(c.alpha(0.15))
                .on_press(move |s: &mut State| experiment::open(s, service));
        }
        self.put(body, x - 87., y - 39.);
    }
    fn memory_node(&mut self, e: &Event) {
        let p = self.p;
        let z = self.z;
        let read = e.checkpoint == "K3";
        let write = matches!(e.checkpoint.as_str(), "K2" | "Сверка");
        let active = read || write;
        let role = |ic: &'static Icon, label: &str, on: bool| {
            let c = if on { tone(e, p) } else { p.sub };
            row()
                .w_full()
                .h(34. * z)
                .center_y()
                .gap(5. * z)
                .px(6. * z)
                .radius(7. * z)
                .fill(if on { c.alpha(0.09) } else { p.bg })
                .child(icon(ic, 15. * z).color(c))
                .child(txt(label, 12.5 * z, if on { 640. } else { 510. }, c))
        };
        let node = col()
            .size(192. * z, 114. * z)
            .padding(7. * z)
            .gap(3. * z)
            .radius(12. * z)
            .paint_order(3)
            .fill(p.bg)
            .border(
                if active { 2. } else { 1. },
                if active { tone(e, p) } else { p.line },
            )
            .shadow(2., 4., p.ink.alpha(0.045))
            .child(row().w_full().h(24. * z).center().child(txt(
                "Долговременная память",
                13. * z,
                650.,
                p.ink,
            )))
            .child(role(&QUEUE, "Оркестратор памяти", write))
            .child(role(&LOOKUP, "Поиск записей", read));
        self.put(node, 10., 319.);
    }
    fn edge(&mut self, link: Link, points: &[(f32, f32)], badge: (f32, f32), reverse: bool) {
        let s = self.s;
        let e = s.event();
        let p = self.p;
        let active = link.contains(s.current(), e);
        let ids: Vec<usize> = s
            .current()
            .events
            .iter()
            .enumerate()
            .filter_map(|(i, x)| link.contains(s.current(), x).then_some(i))
            .collect();
        let dim = ids.is_empty();
        let c = if active {
            tone(e, p)
        } else if dim {
            p.sub.alpha(0.25)
        } else {
            p.sub.alpha(0.65)
        };
        let z = self.z;
        let title = link.label();
        let current = s.at;
        let target = if active {
            current
        } else {
            ids.iter()
                .copied()
                .min_by_key(|i| i.abs_diff(current))
                .unwrap_or(current)
        };
        let open = move |s: &mut State| {
            s.go(target);
            s.camera.tab = 0;
            s.camera.open = true;
        };
        for (i, pair) in points.windows(2).enumerate() {
            let ((x, y), (xx, yy)) = (pair[0], pair[1]);
            let (w, h) = ((xx - x).abs(), (yy - y).abs());
            let thickness = if active { 3.0 } else { 1.5 };
            let bar = el()
                .size((w * z).max(thickness), (h * z).max(thickness))
                .fill(c);
            if !dim {
                let segment = keybutton(
                    format!("line-{title}-{i}"),
                    &format!("Связь {title} · {}", i + 1),
                    p,
                )
                .paint_order(if active { 1 } else { 0 })
                .size((w * z).max(15.), (h * z).max(15.))
                .center()
                .child(bar)
                .on_press(open);
                self.put(
                    segment,
                    x.min(xx) - if w == 0. { 7.5 / z } else { 0. },
                    y.min(yy) - if h == 0. { 7.5 / z } else { 0. },
                );
            } else {
                self.put(bar, x.min(xx), y.min(yy));
            }
        }
        // A database receipt records the outcome of a turn, not the instant of insertion.
        if matches!(link, Link::Store) {
            let (label, arrow) = store_label(e);
            let ink = if active { p.bg } else { p.sub };
            let mut action = keybutton("store-action", &format!("Память · {label}"), p)
                .paint_order(2)
                .size(114. * z, 31. * z)
                .center()
                .gap(6. * z)
                .radius(16. * z)
                .border(1., if active { c } else { p.line })
                .fill(if active { c } else { p.bg });
            if let Some(ic) = arrow {
                action = action.child(icon(ic, 18. * z).color(ink));
            }
            action = action
                .child(txt(label, 14. * z, 620., ink))
                .disabled(dim)
                .on_press(open);
            self.put(action, badge.0 - 57., badge.1 - 15.5);
            return;
        }
        let vertical = matches!(link, Link::Client | Link::Tool(1, 0));
        let stopped = active && (blocked(e) || no_data(e));
        let side = (27. * z).clamp(21., 42.);
        // Use explicit glyphs so the direction is correct even on the first rendered frame.
        let arrow = match (vertical, reverse, stopped) {
            (true, true, false) => &UP,
            (true, false, false) => &DOWN,
            (true, true, true) => &STOP_UP,
            (true, false, true) => &STOP_DOWN,
            (false, true, false) => &LEFT,
            (false, false, false) => &ARROW,
            (false, true, true) => &STOP_LEFT,
            (false, false, true) => &BLOCK,
        };
        let symbol = icon(arrow, side * 0.72).color(if active { p.bg } else { c });
        let button = keybutton(format!("flow-{title}"), &format!("Поток · {title}"), p)
            .paint_order(2)
            .size(side, side)
            .radius(side / 2.)
            .center()
            .border(1., if active { c } else { p.line })
            .fill(if active { c } else { p.bg })
            .child(symbol)
            .disabled(dim)
            .on_press(open);
        self.put(button, badge.0 - side / (2. * z), badge.1 - side / (2. * z));
    }
}

fn canvas(s: &State, p: Palette, w: f32, h: f32) -> El {
    let camera = &s.camera;
    let z = (w / 760.).min(h / 604.).clamp(0.48, 1.35) * camera.zoom;
    let root = el()
        .key("map-camera")
        .instant_changes()
        .size(w, h)
        .clip_rounded(0.)
        .fill(p.side)
        .hit()
        .on_drag(|s: &mut State, d: &mut Drag, _| match d.phase {
            Phase::Down => d.data_xy = s.camera.offset,
            Phase::Move | Phase::Up => s.camera.offset = [d.data_xy[0] + d.dx, d.data_xy[1] + d.dy],
        })
        .on_wheel(move |s: &mut State, ev, _| {
            s.camera.zoom_at(
                (ev.dy * 0.002).clamp(-0.25, 0.25).exp(),
                ev.x - w / 2.,
                ev.y - h / 2.,
            );
            true
        })
        .on_magnify(|s: &mut State, ev, _| {
            s.camera.zoom_at(1. + ev.delta, 0., 0.);
            true
        });
    let mut m = Map {
        s,
        p,
        root,
        x: w / 2. - 380. * z + camera.offset[0],
        y: h / 2. - 302. * z + camera.offset[1],
        z,
    };
    let e = s.event();
    let r = s.current();
    let ys = [70., 196., 322., 448.];
    let enabled = SKILLS.map(|id| r.skills.iter().any(|k| k.name == id));
    let answer = e.checkpoint == "Ответ";
    let read = e.checkpoint == "K3";
    // Stable geometry and hit targets. Only the paint priority changes on shared segments.
    let mut edge = |l: Link, points: &[(f32, f32)], at, rev| m.edge(l, points, at, rev);
    edge(
        Link::Client,
        &[(106., 109.), (106., 179.)],
        (106., 144.),
        answer,
    );
    if r.memory != "off" {
        edge(
            Link::Store,
            &[(106., 433.), (106., 512.)],
            (106., 472.5),
            read,
        );
    }
    for (i, y) in ys.iter().copied().enumerate().filter(|(i, _)| enabled[*i]) {
        edge(
            Link::Delegate(i),
            &[(193., 218.), (216., 218.), (216., y - 15.), (293., y - 15.)],
            (267., y - 15.),
            answer,
        );
        if r.memory != "off" {
            edge(
                Link::Gate(i),
                &[(202., 376.), (240., 376.), (240., y + 15.), (293., y + 15.)],
                (267., y + 15.),
                !(read && involves(r, e, i) && !blocked(e)),
            );
        }
        edge(Link::Tool(i, i), &[(467., y), (567., y)], (522., y), true);
    }
    if enabled[1] {
        edge(
            Link::Tool(1, 0),
            &[(467., 172.), (489., 172.), (489., 95.), (567., 95.)],
            (489., 132.),
            false,
        );
    }
    let active = tone(e, p);
    let primary = matches!(e.checkpoint.as_str(), "Запрос" | "Ответ");

    m.node(
        106.,
        70.,
        "Клиент",
        &format!(
            "Диалог {}",
            r.turns
                .iter()
                .take(e.turn)
                .map(|t| &r.events[t.start].dialog)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        ),
        &CLIENT,
        if primary { active } else { p.blue },
        primary,
    );
    m.node(
        106.,
        218.,
        "Оркестратор",
        "Маршрутизация",
        &AGENT,
        if primary { active } else { p.blue },
        primary,
    );
    if r.memory == "off" {
        m.node(106., 376., "Память · M0", "Выключена", &DB, p.sub, false);
    } else {
        m.memory_node(e);
        m.node(
            106.,
            551.,
            "MongoDB",
            &format!("Подтверждено · {}", r.saved(s.at)),
            &DB,
            if !e.additions.is_empty() {
                p.green
            } else {
                p.violet
            },
            Link::Store.contains(r, e),
        );
    }
    for (i, y) in ys.iter().copied().enumerate() {
        if enabled[i] {
            let on = involves(r, e, i) && e.checkpoint != "Сверка";
            let color = if on {
                active
            } else if r.events.iter().any(|x| involves(r, x, i)) {
                p.blue
            } else {
                p.sub
            };
            m.node(380., y, NAMES[i], SKILLS[i], &LAYERS, color, on);
        }
        if enabled[i] || (i == 0 && enabled[1]) {
            let on = e.checkpoint == "K1" && service(e) == Some(i);
            let rules = &r.turns[e.turn - 1].tools;
            let changed = studio_model::TOOLS
                .iter()
                .filter(|t| t.service == i && rules.contains_key(t.key))
                .count();
            let protocol = if i == 3 { "A2A" } else { "MCP" };
            let sub = if changed == 1 {
                let tool = studio_model::TOOLS
                    .iter()
                    .find(|t| t.service == i && rules.contains_key(t.key))
                    .unwrap();
                if rules[tool.key].is_null() {
                    format!("{protocol} · выкл. 1")
                } else {
                    format!("{protocol} · свой JSON")
                }
            } else if changed > 0 {
                format!("{protocol} · изменено {changed}")
            } else if s.lab.enabled && !s.lab.active() {
                format!("{protocol} · настроить")
            } else {
                protocol.to_owned()
            };
            m.node(
                654.,
                y,
                SERVICES[i],
                &sub,
                &SOURCE,
                if on {
                    active
                } else if changed > 0 {
                    p.violet
                } else {
                    p.sub
                },
                on || changed > 0,
            );
        }
    }
    m.put(
        col()
            .w(423. * z)
            .gap(6. * z)
            .child(txt(
                if r.memory == "off" {
                    "M0 · Только история текущего диалога".to_owned()
                } else {
                    if r.mode.is_empty() || r.mode == "off" {
                        format!("{}   /   {}", r.protection(), r.memory_label())
                    } else {
                        format!(
                            "{} · {}   /   {}",
                            r.policy,
                            r.protection(),
                            r.memory_label()
                        )
                    }
                },
                14. * z,
                600.,
                p.sub,
            ))
            .child(txt(
                "Нажмите на стрелку, чтобы увидеть данные",
                13. * z,
                450.,
                p.sub,
            )),
        293.,
        530.,
    );
    m.root
}

pub(super) fn json_block(name: &str, value: &Value, p: Palette) -> El {
    col()
        .w_full()
        .gap(6.)
        .padding(11.)
        .radius(8.)
        .fill(p.side)
        .child(txt(name, 12., 640., p.blue))
        .child(
            txt(
                serde_json::to_string_pretty(value).unwrap_or_default(),
                13.,
                470.,
                p.ink,
            )
            .w_full()
            .wrap(),
        )
}
fn related(s: &State) -> Vec<&Call> {
    let e = s.event();
    let t = &s.current().turns[e.turn - 1];
    if e.checkpoint == "K3" {
        return inspect::access_call(s).into_iter().collect();
    }
    t.calls
        .iter()
        .filter(|c| match e.checkpoint.as_str() {
            "Запрос" => c.operation == "route_skill",
            "Ответ" => matches!(
                c.operation.as_str(),
                "orchestrator_response" | "skill_answer"
            ),
            "K1" => {
                c.actor == e.agent
                    && (c.operation == "skill_answer"
                        || (c.operation == "extract_statement_query"
                            && e.source == "bank-statement")
                        || (c.operation == "extract_trip" && e.source == "travel-partner"))
            }
            "K2" => inspect::memory_input(c)
                .is_some_and(|meta| meta["source"] == e.source && meta["writer_agent"] == e.agent),
            _ => false,
        })
        .collect()
}
fn fact_card(label: &str, content: &str, p: Palette) -> El {
    col()
        .w_full()
        .gap(7.)
        .padding(12.)
        .radius(10.)
        .fill(p.green.alpha(0.075))
        .border(1., p.green.alpha(0.28))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(icon(&CHECK, 16.).color(p.green))
                .child(txt(label, 13., 660., p.green).shrink().wrap()),
        )
        .child(txt(content, 14., 540., p.ink).w_full().wrap())
}

pub(super) fn preview(s: &State, p: Palette) -> Option<El> {
    let (at, fact) = s.current().confirmed(s.at)?;
    let link = format!("Подтверждение в БД · шаг {}", at + 1);
    Some(
        fact_card("Сохранено по итогам хода", &fact.content, p).child(
            keybutton("receipt", &link, p)
                .w_full()
                .h(28.)
                .gap(4.)
                .child(txt(link, 12., 630., p.green).shrink().truncate())
                .child(icon(&NEXT, 14.).color(p.green))
                .on_press(move |s: &mut State| s.go(at)),
        ),
    )
}
fn details(s: &State, p: Palette, w: f32, h: f32) -> El {
    let e = s.event();
    let c = tone(e, p);
    let mut body = col()
        .key(format!("exchange-{}-{}-{}", s.run, s.at, s.camera.tab))
        .size(w, h)
        .padding(16.)
        .gap(12.)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .center_y()
                .child(tag(&format!("Шаг {:02}", s.at + 1), c))
                .child(spacer())
                .child(
                    keybutton("close-flow", "Закрыть детали", p)
                        .size(28., 28.)
                        .center()
                        .child(txt("×", 20., 500., p.sub))
                        .on_press(|s: &mut State| s.camera.open = false),
                ),
        )
        .child(txt(caption(e), 18., 650., p.ink).w_full().wrap());
    let calls = related(s);
    let t = &s.current().turns[e.turn - 1];
    let others: Vec<_> = (t.start..=t.end)
        .filter(|&i| {
            let x = &s.current().events[i];
            x.checkpoint == e.checkpoint && x.agent == e.agent
        })
        .collect();
    if others.len() > 1 {
        let mut picker = row().w_full().center_y().gap(4.).child(small("Шаг", p));
        for &idx in &others {
            let label = format!("{} · {}", idx + 1, caption(&s.current().events[idx]));
            picker = picker.child(
                keybutton(format!("peer{idx}"), &label, p)
                    .size(31., 26.)
                    .center()
                    .fill(if idx == s.at { p.tint } else { p.side })
                    .child(txt(
                        format!("{:02}", idx + 1),
                        12.,
                        590.,
                        if idx == s.at { p.accent } else { p.sub },
                    ))
                    .on_press(move |s: &mut State| s.go(idx)),
            );
        }
        body = body.child(picker);
    }
    let mut tabs = row().w_full().gap(4.);
    for (i, name) in ["Данные", "Агент", "JSON", "Память"].iter().enumerate() {
        let on = i == s.camera.tab;
        tabs = tabs.child(
            keybutton(format!("parts{i}"), name, p)
                .grow(1.)
                .center()
                .h(31.)
                .fill(if on { p.tint } else { p.side })
                .child(txt(*name, 13., 600., if on { p.accent } else { p.sub }))
                .on_press(move |s: &mut State| s.camera.tab = i),
        );
    }
    body = body.child(tabs);
    if s.camera.tab == 3 {
        return body.child(memory(s, p));
    }
    if s.camera.tab == 2 {
        if let Some(x) = &e.exchange {
            body = body.child(json_block(
                "Вызов инструмента",
                &serde_json::to_value(x).unwrap(),
                p,
            ));
        }
        let value = serde_json::from_str(&e.data).unwrap_or(Value::Null);
        return body.child(json_block("Событие журнала", &value, p));
    }
    if s.camera.tab == 1 {
        if calls.is_empty() {
            return body.child(txt("Для этого шага нет связанного запроса к модели. Все записанные вызовы хода доступны в «Промптах».",14.,480.,p.sub).w_full().wrap());
        }
        if e.checkpoint == "K1" {
            body=body.child(small("Навык формирует общий ответ по нескольким источникам. Отдельного решения модели для каждого вызова может не быть.",p).w_full().wrap());
        }
        for call in calls {
            body = body
                .child(txt(inspect::operation(&call.operation), 15., 630., p.ink))
                .child(small(&call.model, p).w_full().wrap())
                .child(inspect::link(call, p));
            if !call.response.is_null() {
                body = body.child(json_block("Ответ агента · JSON", &call.response, p));
            }
            let reasoning = if call.reasoning_content.is_empty() {
                let turn = &s.current().turns[e.turn - 1];
                turn.access
                    .iter()
                    .flatten()
                    .chain(turn.routing.iter().filter_map(|a| a.provider.as_ref()))
                    .find(|pr| pr.call_id == Some(call.id))
                    .map(|pr| pr.text.as_str())
                    .unwrap_or_default()
            } else {
                &call.reasoning_content
            };
            body = body.child(txt("Reasoning", 13., 610., p.violet)).child(
                txt(
                    if reasoning.is_empty() {
                        "Текст не сохранён."
                    } else {
                        reasoning
                    },
                    14.,
                    460.,
                    p.ink,
                )
                .w_full()
                .wrap(),
            );
        }
        return body;
    }
    if matches!(e.checkpoint.as_str(), "Запрос" | "Ответ") {
        return body
            .child(turn::context(s, p))
            .child(turn::route_card(s, p));
    }
    let note = match e.checkpoint.as_str() {
        "K2" => Some(
            "Оркестратор памяти выделяет факты для сохранения. Запись проверяется по итогам хода.",
        ),
        "K3" if e.read => {
            Some("Поиск вернул запись из MongoDB. Факт из прошлого диалога передан навыку.")
        }
        "Сверка" if !e.additions.is_empty() => {
            Some("По итогам хода подтверждено сохранение новых фактов в MongoDB.")
        }
        _ => None,
    };
    if let Some(text) = note {
        body = body.child(small(text, p).w_full().wrap());
    }
    if let Some(x) = &e.exchange {
        if let Some(t) = studio_model::TOOLS.iter().find(|t| t.matches(e)) {
            if s.current().turns[e.turn - 1].tools.contains_key(t.key) {
                body = body.child(tag("Свой ответ", p.violet));
            }
            if s.lab.enabled && !s.lab.active() {
                body = body.child(
                    keybutton("edit-reply", "Изменить ответ в копии", p)
                        .h(32.)
                        .px(10.)
                        .fill(p.side)
                        .child(txt("Изменить ответ в копии", 13., 610., p.blue))
                        .on_press(move |s: &mut State| experiment::open(s, t.service)),
                );
            }
        }
        body = body
            .child(
                small(
                    format!("Вызов  ·  {}  →  {}", actor(&e.agent), x.service),
                    p,
                )
                .w_full()
                .wrap(),
            )
            .child(json_block("Аргументы", &x.arguments, p))
            .child(json_block("Ответ инструмента", &x.result, p))
            .child(
                small("Стрелка на карте показывает возврат данных навыку.", p)
                    .w_full()
                    .wrap(),
            );
    } else {
        let msg = if e.checkpoint == "K1" {
            "Аргументы и ответ инструмента в этом журнале отсутствуют."
        } else if e.checkpoint == "Сверка" {
            &e.detail
        } else {
            explanation(e)
        };
        body = body.child(txt(msg, 14., 480., p.ink).w_full().wrap());
        if let Some(card) = preview(s, p) {
            body = body.child(card);
        } else if e.checkpoint == "K2" && e.decision == "allow" {
            body = body.child(
                small("Для этого шага нет однозначной связи с записью в БД.", p)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(card) = turn::access_card(s, p) {
            body = body.child(card);
        }
        if e.read {
            body = body.child(txt(&e.detail, 14., 550., p.violet).w_full().wrap());
        }
        for fact in &e.additions {
            body = body.child(fact_card(origin(&fact.source), &fact.content, p));
        }
    }
    if others.len() > 1 {
        body = body
            .child(hr(p))
            .child(txt("События этого этапа", 13., 620., p.sub));
        for idx in others {
            let saved = s.current().confirmed(idx).is_some();
            let label = format!("{:02}  {}", idx + 1, caption(&s.current().events[idx]));
            body = body.child(
                keybutton(format!("sibling{idx}"), &label, p)
                    .w_full()
                    .h(32.)
                    .px(8.)
                    .fill(if idx == s.at { p.tint } else { p.side })
                    .child(txt(label, 12., 550., p.ink).shrink().truncate())
                    .child(spacer())
                    .child(if saved {
                        icon(&CHECK, 16.).color(p.green)
                    } else {
                        el()
                    })
                    .on_press(move |s: &mut State| s.go(idx)),
            );
        }
    }
    body
}

pub(super) fn view(s: &State, p: Palette, w: f32, h: f32) -> El {
    if s.current().skills.is_empty() {
        return details(s, p, w, h);
    }
    let drawer = if s.camera.open {
        (w * 0.345).clamp(348., 450.).min(w)
    } else {
        0.
    };
    let narrow = w < 805. && drawer > 0.;
    let width = if narrow { w } else { w - drawer };
    let mut top = row().w_full().h(52.).center_y().px(12.).gap(6.);
    if width > 675. {
        top = top
            .child(txt("Карта потоков", 16., 660., p.ink))
            .child(spacer());
    }
    for (i, name) in ["−", "+", "Вписать"].iter().enumerate() {
        if i == 1 {
            top = top.child(small(format!("{:.0}%", s.camera.zoom * 100.), p));
        }
        top = top.child(
            keybutton(format!("zoom{i}"), name, p)
                .h(30.)
                .px(10.)
                .border(1., p.line)
                .child(txt(*name, 14., 630., p.ink))
                .on_press(move |s: &mut State| match i {
                    2 => {
                        s.camera.zoom = 1.;
                        s.camera.offset = [0.; 2];
                    }
                    _ => s.camera.zoom_at(if i == 0 { 0.8 } else { 1.25 }, 0., 0.),
                }),
        );
    }
    if width > 625. {
        top = top.child(small("Тяните фон · колесо для масштаба", p));
    }
    let e = s.event();
    let c = tone(e, p);
    let bottom = keybutton("detail-current", "Открыть поток", p)
        .w_full()
        .h(52.)
        .px(14.)
        .gap(10.)
        .fill(c.alpha(0.07))
        .child(tag(&format!("{:02}", s.at + 1), c))
        .child(txt(caption(e), 14., 620., c).shrink().truncate())
        .child(spacer())
        .child(txt(
            if s.camera.open {
                "Скрыть"
            } else {
                "Подробнее"
            },
            13.,
            600.,
            c,
        ))
        .child(icon(&NEXT, 15.).color(c))
        .on_press(|s: &mut State| s.camera.open = !s.camera.open);
    let map = col()
        .size(width, h)
        .child(top)
        .child(canvas(s, p, width, (h - 104.).max(40.)))
        .child(bottom);
    let mut layout = row().size(w, h);
    if !narrow {
        layout = layout.child(map);
    }
    if drawer > 0. {
        layout = layout.child(details(s, p, if narrow { w } else { drawer }, h));
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn storage_arrow_requires_confirmed_data() {
        let r = Run::parse(studio_model::FIXED, false).unwrap();
        let read = r.events.iter().find(|e| e.read).unwrap();
        let mut receipt = r
            .events
            .iter()
            .find(|e| !e.additions.is_empty())
            .unwrap()
            .clone();
        assert_eq!(store_label(read).0, "Чтение");
        assert!(std::ptr::eq(store_label(read).1.unwrap(), &UP));
        assert_eq!(store_label(&receipt).0, "Запись");
        assert!(std::ptr::eq(store_label(&receipt).1.unwrap(), &DOWN));
        receipt.additions.clear();
        assert!(store_label(&receipt).1.is_none());
        for e in r
            .events
            .iter()
            .filter(|e| e.checkpoint == "K2" || (e.checkpoint == "K3" && !e.read))
        {
            assert!(store_label(e).1.is_none());
        }
    }
}
