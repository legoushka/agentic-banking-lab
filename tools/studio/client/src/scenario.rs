//! The scenario overview is a navigation map. It never advances the memory cursor.
use super::*;

glyph!(BRANCH, "M5 2V7Q5 12 10 12H20M16 8L20 12L16 16M5 8V22");
glyph!(DOWN, "M12 2V21M6 15L12 21L18 15");

fn stage(s: &State, p: Palette, at: usize, label: &str, ic: &'static Icon, sub: bool) -> El {
    let e = &s.current().events[at];
    let active = at == s.at;
    let saved = !e.additions.is_empty();
    let color = if saved {
        p.green
    } else if active {
        p.accent
    } else if sub {
        p.sub
    } else {
        p.ink
    };
    let mut button = keybutton(format!("map{at}"), &format!("Шаг {}. {label}", at + 1), p)
        .w_full()
        .h(if sub { 25. } else { 27. })
        .px(8.)
        .gap(7.)
        .fill(if saved {
            p.green.alpha(if active { 0.17 } else { 0.075 })
        } else if active {
            p.tint
        } else {
            Color::TRANSPARENT
        })
        .on_press(move |s: &mut State| {
            s.go(at);
            s.full_map = false;
        });
    if sub {
        button = button.child(icon(&BRANCH, 15.).color(p.sub.alpha(0.55)))
    }
    let mut content = button
        .child(icon(ic, 15.).color(color))
        .child(
            txt(label, 12.5, if active || !sub { 610. } else { 490. }, color)
                .shrink()
                .truncate(),
        )
        .child(spacer());
    if !e.decision.is_empty() {
        content = content.child(dot(result(e, p).1))
    }
    content.child(txt(
        format!("{:02}", at + 1),
        11.,
        550.,
        if active { p.accent } else { p.sub },
    ))
}

pub(super) fn overview(s: &State, p: Palette, w: f32, h: f32) -> El {
    let r = s.current();
    let mut panel = col()
        .size(w, h)
        .fill(p.side)
        .padding(9.)
        .gap(5.)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .center_y()
                .px(7.)
                .child(txt("Сценарий", 14., 650., p.ink))
                .child(spacer())
                .child(small(format!("Ходов · {}", r.turns.len()), p)),
        );
    for (n, t) in r.turns.iter().enumerate() {
        let req = &r.events[t.start];
        let start = t.start;
        let current = (t.start..=t.end).contains(&s.at);
        if n > 0 {
            let prev = &r.events[r.turns[n - 1].start];
            let line = if req.dialog.is_empty() || prev.dialog.is_empty() {
                "Следующий ход"
            } else if req.dialog != prev.dialog {
                "Новый диалог"
            } else {
                "Тот же диалог"
            };
            let link = (t.start..=t.end).find_map(|at| r.origin_step(at).map(|from| (at, from)));
            if let Some((at, from)) = link {
                let name = format!("{line} · память {} → {}", from + 1, at + 1);
                panel = panel.child(
                    keybutton(format!("jump{at}"), &name, p)
                        .w_full()
                        .px(9.)
                        .gap(6.)
                        .h(24.)
                        .fill(p.violet.alpha(0.06))
                        .child(icon(&DOWN, 14.).color(p.violet))
                        .child(txt(name, 11.5, 560., p.violet).shrink().truncate())
                        .on_press(move |s: &mut State| {
                            s.go(at);
                            s.full_map = false;
                            s.raw = false;
                        }),
                );
            } else {
                panel = panel.child(
                    row()
                        .center_y()
                        .gap(6.)
                        .px(10.)
                        .child(icon(&DOWN, 15.).color(p.violet))
                        .child(small(line, p)),
                );
            }
        }
        let mut card = col()
            .w_full()
            .padding(6.)
            .radius(10.)
            .fill(p.bg)
            .border(
                1.,
                if current {
                    p.accent.alpha(0.52)
                } else {
                    p.line
                },
            )
            .child(
                row()
                    .w_full()
                    .h(25.)
                    .center_y()
                    .px(8.)
                    .gap(7.)
                    .child(txt(
                        format!("ХОД {:02}", n + 1),
                        11.,
                        650.,
                        if current { p.accent } else { p.sub },
                    ))
                    .child(small(&req.dialog, p).shrink().truncate()),
            )
            .child(stage(s, p, t.start, "Запрос клиента", &CLIENT, false));
        let agent = if req.agent.is_empty() {
            "Оркестратор".to_string()
        } else {
            actors(&req.agent)
        };
        card = card.child(
            keybutton(format!("to-route{n}"), &agent, p)
                .w_full()
                .h(27.)
                .px(8.)
                .gap(6.)
                .child(icon(&LAYERS, 15.).color(p.accent))
                .child(icon(&ARROW, 13.).color(p.sub))
                .child(txt(agent, 12.5, 610., p.ink).shrink().truncate())
                .on_press(move |s: &mut State| {
                    s.go(start);
                    s.full_map = false;
                    s.raw = false;
                    s.selected = Some(1);
                }),
        );
        let mut i = t.start + 1;
        let incomplete = r.partial && n + 1 == r.turns.len();
        let limit = t.end + usize::from(r.decision_check || incomplete);
        while i < limit {
            let e = &r.events[i];
            let mut j = i + 1;
            // Group consecutive checks visually, keeping every individual node clickable.
            while j < limit && r.events[j].checkpoint == e.checkpoint {
                j += 1
            }
            let icon_id = match e.checkpoint.as_str() {
                "K1" => &SOURCE,
                "K3" => &DB,
                "K2" if e.memory_off => &QUEUE,
                "K2" => &POLICY,
                "Сверка" => &CHECK,
                _ => &QUEUE,
            };
            if j - i > 1 {
                let expanded = s.expanded == Some(i);
                let label = format!("{} · {}", title(e), j - i);
                let here = (i..j).contains(&s.at);
                let mut group = keybutton(format!("group{i}"), &label, p)
                    .w_full()
                    .h(28.)
                    .px(8.)
                    .gap(6.)
                    .fill(if here { p.tint } else { Color::TRANSPARENT })
                    .child(icon(if expanded { &DOWN } else { &NEXT }, 14.).color(p.sub))
                    .child(icon(icon_id, 14.).color(p.sub))
                    .child(
                        txt(label, 12., 560., if here { p.accent } else { p.ink })
                            .shrink()
                            .truncate(),
                    )
                    .child(spacer());
                if !expanded {
                    group = group.child(small(format!("{}–{}", i + 1, j), p));
                }
                let first = i;
                card = card.child(group.on_press(move |s: &mut State| {
                    s.expanded = if expanded { None } else { Some(first) }
                }));
                if !expanded {
                    i = j;
                    continue;
                }
            }
            for at in i..j {
                let x = &r.events[at];
                let label = if x.checkpoint == "K3" && x.read {
                    match r.origin_step(at) {
                        Some(first) => {
                            format!("Из хода {} · {}", r.events[first].turn, origin(&x.source))
                        }
                        None => "Из другого диалога".into(),
                    }
                } else if j - i > 1 {
                    origin(&x.source).to_owned()
                } else if x.checkpoint == "K3" && !x.choice.is_empty() {
                    format!("Доступ · {}", x.choice)
                } else if x.checkpoint == "Сверка" {
                    if x.additions.is_empty() {
                        "Сверка с БД".into()
                    } else {
                        format!("Сохранено · +{}", x.additions.len())
                    }
                } else {
                    title(x).into()
                };
                card = card.child(stage(s, p, at, &label, icon_id, true));
            }
            i = j;
        }
        if !r.decision_check && !incomplete {
            card = card.child(stage(s, p, t.end, "Ответ клиенту", &CLIENT, false));
        }
        panel = panel.child(card);
    }
    panel.child(
        small(
            if r.decision_check {
                "Только два вызова. База и итоговый ответ не проверялись."
            } else {
                "Нажмите на ветвь, чтобы увидеть шаги."
            },
            p,
        )
        .w_full()
        .wrap(),
    )
}

pub(super) fn navigation(s: &State, p: Palette, w: f32, h: f32) -> El {
    let mut tabs = row().w_full().h(48.).px(12.).gap(6.).center_y();
    for (map, label) in [(true, "Граф"), (false, "События")] {
        tabs = tabs.child(
            keybutton(format!("overview-{map}"), label, p)
                .w(0.)
                .grow(1.)
                .center()
                .h(30.)
                .fill(if map == s.map {
                    p.bg
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.,
                    if map == s.map {
                        p.line
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .child(txt(
                    label,
                    13.,
                    600.,
                    if map == s.map { p.ink } else { p.sub },
                ))
                .on_press(move |s: &mut State| s.map = map),
        );
    }
    col().size(w, h).fill(p.side).child(tabs).child(if s.map {
        overview(s, p, w, h - 48.)
    } else {
        sidebar(s, p, w, h - 48.)
    })
}
