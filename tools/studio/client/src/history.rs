//! Recorded parent keys are the only source of edges. Numbers are local to the loaded list.
use super::*;
use std::collections::{HashMap, HashSet};
use studio_model::Plan;

glyph!(
    FORK,
    "M6 3V16M6 16C6 10 18 13 18 7V6 M3 19A3 3 0 1 0 9 19A3 3 0 1 0 3 19 M15 4A3 3 0 1 0 21 4A3 3 0 1 0 15 4"
);
struct Item {
    id: usize,
    parent: Option<usize>,
    rails: Vec<bool>,
    children: bool,
}
fn order(runs: &[Run]) -> Vec<Item> {
    let ids: HashMap<_, _> = runs
        .iter()
        .enumerate()
        .map(|(i, r)| (r.key.as_str(), i))
        .collect();
    let mut children = vec![Vec::new(); runs.len()];
    let mut roots = vec![];
    for (i, r) in runs.iter().enumerate() {
        if let Some(&j) = ids
            .get(r.parent.as_str())
            .filter(|&&j| !r.parent.is_empty() && j != i)
        {
            children[j].push(i);
        } else {
            roots.push(i);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    // The fallback pass also covers malformed cycles without looping.
    for root in roots.into_iter().chain(0..runs.len()) {
        let mut stack = vec![(root, None, Vec::new())];
        while let Some((id, parent, rails)) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let mut has_children = false;
            for (pos, &child) in children[id].iter().enumerate().rev() {
                if seen.contains(&child) {
                    continue;
                }
                let mut next = rails[rails.len().saturating_sub(6)..].to_vec();
                next.push(pos + 1 < children[id].len());
                stack.push((child, Some(id), next));
                has_children = true;
            }
            out.push(Item {
                id,
                parent,
                rails,
                children: has_children,
            });
        }
    }
    out
}
impl State {
    pub(super) fn show_history(&mut self, tree: bool, tx: &mut Tx) {
        self.list = true;
        self.tree = tree;
        self.full_map = false;
        tx.instant();
        tx.scroll_to_y(format!("history-{tree}"), self.history_y[tree as usize]);
    }
}

const H: f32 = 76.;
fn branch(it: &Item, active: bool, highlight: bool, p: Palette, max: usize) -> El {
    let rails = &it.rails[it.rails.len().saturating_sub(max)..];
    let x = 14. + rails.len() as f32 * 23.;
    let c = if active {
        p.accent
    } else if highlight {
        p.blue
    } else {
        p.sub
    };
    let line = p.sub.alpha(0.35);
    let mut rail = el().size(x + 16., H);
    for (depth, &continues) in rails.iter().enumerate() {
        let left = 14. + depth as f32 * 23.;
        let end = depth + 1 == rails.len();
        if continues || end {
            rail = rail.child(
                el().absolute(left - 1., 0.)
                    .size(2., if continues { H } else { H / 2. + 1. })
                    .fill(line),
            );
        }
        if end {
            rail = rail.child(
                el().absolute(left - 1., H / 2. - 1.)
                    .size(24., 2.)
                    .fill(line),
            );
        }
    }
    if it.children {
        rail = rail.child(el().absolute(x - 1., H / 2.).size(2., H / 2.).fill(line));
    }
    if active {
        rail = rail.child(
            el().absolute(x - 10., H / 2. - 10.)
                .size(20., 20.)
                .radius(10.)
                .fill(p.accent.alpha(0.13)),
        );
    }
    rail.child(
        el().absolute(x - 5., H / 2. - 5.)
            .size(10., 10.)
            .radius(5.)
            .border(2., c)
            .fill(if active || highlight { c } else { p.bg }),
    )
}
pub(super) fn view(s: &State, p: Palette, w: f32, h: f32) -> El {
    let pad = ((w - 1190.) / 2.).max(12.);
    let width = w - 2. * pad;
    let mut items = order(&s.runs);
    let roots = items.iter().filter(|x| x.parent.is_none()).count();
    let mut path = HashSet::from([s.run]);
    for item in items.iter().rev() {
        if path.contains(&item.id)
            && let Some(parent) = item.parent
        {
            path.insert(parent);
        }
    }
    if !s.tree {
        items.sort_by_key(|x| std::cmp::Reverse(x.id));
    }
    let mut tabs = row().padding(3.).gap(2.).radius(8.).fill(p.side);
    for (tree, name) in [(true, "Ветки"), (false, "Список")] {
        let on = tree == s.tree;
        tabs = tabs.child(
            keybutton(format!("tree-{tree}"), name, p)
                .px(12.)
                .h(29.)
                .gap(6.)
                .fill(if on { p.bg } else { p.side })
                .child(icon(if tree { &FORK } else { &QUEUE }, 15.).color(if on {
                    p.accent
                } else {
                    p.sub
                }))
                .child(txt(name, 13., 600., if on { p.accent } else { p.sub }))
                .on_press(move |s: &mut State, tx: &mut Tx| s.show_history(tree, tx)),
        );
    }
    let mut head = row()
        .w_full()
        .h(68.)
        .center_y()
        .gap(12.)
        .child(tabs)
        .child(spacer());
    if w > 610. {
        head = head.child(small(
            format!(
                "Всего {}    /    Корневых {}    /    Копий {}",
                s.runs.len(),
                roots,
                s.runs.len() - roots
            ),
            p,
        ));
    }
    let tree = s.tree;
    let mut list = col()
        .key(format!("history-{}", s.tree))
        .w_full()
        .h((h - 70.).max(32.))
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(move |s: &mut State, pos, tx| {
            s.history_y[tree as usize] = pos.offset[1];
            tx.live_only();
        });
    for item in items {
        let i = item.id;
        let r = &s.runs[i];
        let active = i == s.run;
        let parent = item.parent;
        let live = matches!(r.status.as_str(), "starting" | "running");
        let kind = if let Some(j) = parent {
            let d = s.runs[j].differences(r);
            let name = if d.is_empty() {
                "повтор".into()
            } else {
                d.join(", ")
            };
            format!("От №{}   ·   {name}", j + 1)
        } else if !r.parent.is_empty() {
            "Исходный прогон недоступен".into()
        } else if r.status.is_empty() {
            "Импорт".into()
        } else {
            "С нуля".into()
        };
        let mut line = row()
            .key(format!("history-row-{i}"))
            .instant_changes()
            .hover_group_pointer()
            .w_full()
            .h(H)
            .center_y()
            .gap(9.)
            .px(10.)
            .radius(9.)
            .child(
                el().absolute(0., 0.)
                    .size(width, H)
                    .radius(9.)
                    .fill(if active { p.tint } else { p.bg })
                    .group_fill(if active { p.tint } else { p.side }),
            );
        // Selection and hover share one background, including the action columns.
        let mut open = row()
            .key(format!("run{i}"))
            .label(format!("Прогон {}", i + 1))
            .role("button")
            .focusable(true)
            .center_y()
            .h(H)
            .w(0.)
            .grow(1.)
            .gap(9.);
        if s.tree {
            open = open.child(branch(
                &item,
                active,
                path.contains(&i),
                p,
                if width > 860. { 7 } else { 3 },
            ));
        }
        let mut name = row()
            .w_full()
            .center_y()
            .gap(8.)
            .child(txt(
                format!("№{}", i + 1),
                12.,
                590.,
                if active { p.accent } else { p.sub },
            ))
            .child(
                txt(
                    if r.scenario.is_empty() {
                        "Без названия"
                    } else {
                        &r.scenario
                    },
                    15.,
                    630.,
                    p.ink,
                )
                .shrink()
                .truncate(),
            );
        if active && width > 740. {
            name = name.child(tag("Открыт", p.accent));
        }
        let subtitle = if width < 790. {
            format!("{kind}  ·  {}", r.protection())
        } else {
            kind
        };
        open = open.child(
            col()
                .w(0.)
                .grow(1.)
                .gap(5.)
                .child(name)
                .child(small(subtitle, p).w_full().truncate()),
        );
        if width >= 790. {
            let model = match r.model.as_str() {
                "real" => "Модель",
                "fixed" => "По правилам",
                _ => "Архив",
            };
            open = open.child(
                col()
                    .w(180.)
                    .gap(5.)
                    .child(txt(r.protection(), 13., 590., p.ink).truncate())
                    .child(small(format!("{model}  ·  {} ход.", r.turns.len()), p)),
            );
        }
        if width >= 980. {
            let color = match r.status.as_str() {
                "done" => p.green,
                "failed" | "interrupted" => p.accent,
                "running" | "starting" => p.blue,
                _ => p.sub,
            };
            let label = if r.status.is_empty() {
                "Журнал"
            } else {
                experiment::status(&r.status)
            };
            open = open.child(
                row()
                    .w(135.)
                    .center_y()
                    .gap(6.)
                    .child(dot(color))
                    .child(txt(label, 12., 570., color).shrink().truncate()),
            );
        }
        line = line.child(open.on_press(move |s: &mut State| s.load(i)));
        if parent.is_some() && !live {
            line = line.child(
                keybutton(
                    format!("diff{i}"),
                    &format!("Сравнить прогон {} с родителем", i + 1),
                    p,
                )
                .w(83.)
                .px(12.)
                .h(31.)
                .border(1., p.line)
                .child(txt("Сравнить", 12.5, 600., p.violet))
                .on_press(move |s: &mut State| {
                    s.load(i);
                    s.list = true;
                    s.lab.comparing = true;
                }),
            );
        } else if width >= 790. {
            line = line.child(el().w(83.));
        }
        if s.lab.enabled && !s.lab.active() {
            line = line.child(
                keybutton(
                    format!("fork{i}"),
                    &format!("Создать копию прогона {}", i + 1),
                    p,
                )
                .h(31.)
                .px(9.)
                .gap(6.)
                .border(1., p.line)
                .child(icon(&FORK, 15.).color(p.ink))
                .child(txt("Копия", 12.5, 600., p.ink))
                .on_press(move |s: &mut State| {
                    s.lab.fill(Plan::from_run(&s.runs[i]));
                }),
            );
        }
        list = list.child(line);
    }
    col()
        .size(w, h)
        .px(pad)
        .child(head)
        .child(hr(p))
        .child(list)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interleaved_families_missing_parents_and_cycles() {
        let sample = Run::parse(studio_model::FIXED, false).unwrap();
        let runs: Vec<_> = ["", "", "0", "0", "2", "missing", "7", "6"]
            .iter()
            .enumerate()
            .map(|(i, &parent)| Run {
                key: i.to_string(),
                parent: parent.to_string(),
                ..sample.clone()
            })
            .collect();
        let rows = order(&runs);
        assert_eq!(
            rows.iter().map(|n| n.id).collect::<Vec<_>>(),
            [0, 2, 4, 3, 1, 5, 6, 7]
        );
        assert_eq!(rows[2].rails, [true, false]);
        assert_eq!(rows[2].parent, Some(2));
        assert_eq!(rows[5].parent, None);
    }
}
