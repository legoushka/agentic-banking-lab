use super::*;
use serde_json::Value;

pub(crate) struct Editor {
    turn: usize,
    index: usize,
    mode: &'static str,
    source: &'static str,
    initial: String,
    text: TextEdit,
}
pub(crate) fn open(s: &mut State, service: usize) {
    let turn = s.event().turn - 1;
    let index = TOOLS
        .iter()
        .position(|t| t.service == service && t.matches(s.event()))
        .or_else(|| {
            TOOLS.iter().position(|t| {
                t.service == service
                    && s.event()
                        .agent
                        .split(", ")
                        .any(|a| a == t.actor || t.key.starts_with(&format!("{a}.")))
            })
        })
        .or_else(|| TOOLS.iter().position(|t| t.service == service))
        .unwrap();
    s.lab.fill(Plan::from_run(s.current()));
    select(s, turn, index);
}
pub(super) fn select(s: &mut State, turn: usize, index: usize) {
    let t = &TOOLS[index];
    let saved = s.lab.draft.steps[turn].tools.get(t.key);
    let r = s
        .runs
        .iter()
        .find(|r| r.key == s.lab.draft.parent)
        .unwrap_or_else(|| s.current());
    let result = (s.lab.draft.parent == r.key && !r.key.is_empty())
        .then_some(r)
        .and_then(|r| {
            r.turns
                .get(turn)
                .and_then(|u| r.events[u.start..=u.end].iter().find(|e| t.matches(e)))
                .and_then(|e| e.exchange.as_ref())
                .map(|x| &x.result)
        });
    let (source, value) = if let Some(v) = result {
        ("Из исходного хода", v.clone())
    } else {
        ("Пример формата", serde_json::from_str(t.sample).unwrap())
    };
    let initial = serde_json::to_string_pretty(&value).unwrap();
    let text = saved
        .filter(|v| !v.is_null())
        .map(|v| serde_json::to_string_pretty(v).unwrap())
        .unwrap_or_else(|| initial.clone());
    let mode = match saved {
        None => "default",
        Some(Value::Null) => "off",
        _ => "custom",
    };
    s.lab.tools = Some(Editor {
        turn,
        index,
        mode,
        source,
        text: TextEdit::new(&text),
        initial,
    });
}
impl Editor {
    fn value(&self) -> Result<Option<Value>, String> {
        match self.mode {
            "off" => Ok(Some(Value::Null)),
            "custom" => {
                let v = serde_json::from_str(&self.text.text).map_err(|e| {
                    format!("Ошибка JSON · строка {}, столбец {}", e.line(), e.column())
                })?;
                TOOLS[self.index].validate(&v)?;
                Ok(Some(v))
            }
            _ => Ok(None),
        }
    }
    fn save(&self, plan: &mut Plan) -> bool {
        let Ok(value) = self.value() else {
            return false;
        };
        let rules = &mut plan.steps[self.turn].tools;
        let key = TOOLS[self.index].key;
        if let Some(value) = value {
            rules.insert(key.into(), value);
        } else {
            rules.remove(key);
        }
        true
    }
    fn changed(&self, s: &State) -> bool {
        self.value().map_or(true, |v| {
            v.as_ref()
                != s.lab.draft.steps[self.turn]
                    .tools
                    .get(TOOLS[self.index].key)
        })
    }
}
pub(super) fn view(s: &State, ed: &Editor, p: Palette, w: f32, h: f32) -> El {
    let t = &TOOLS[ed.index];
    let turn = ed.turn;
    let step = &s.lab.draft.steps[turn];
    let pending = ed.changed(s);
    let value = ed.value();
    let invalid = value.is_err();
    let wide = w >= 840.;
    let width = (w - 32.).min(1140.);
    let side = if wide { 295. } else { width };
    let mut menu = card(p)
        .w(side)
        .gap(5.)
        .child(label("Инструменты и сервисы", p));
    for (i, item) in TOOLS.iter().enumerate() {
        let selected = i == ed.index;
        let change = if selected {
            value.as_ref().ok().and_then(|v| v.as_ref())
        } else {
            step.tools.get(item.key)
        };
        let color = if selected { p.blue } else { p.ink };
        let name = if let Some(v) = change {
            if v.is_null() { "Выкл." } else { "JSON" }
        } else {
            ""
        };
        menu = menu.child(
            keybutton(format!("choice{i}"), item.label, p)
                .w_full()
                .h(36.)
                .px(8.)
                .gap(5.)
                .fill(if selected { p.blue.alpha(0.09) } else { p.bg })
                .child(
                    txt(item.label, 13., if selected { 650. } else { 510. }, color)
                        .shrink()
                        .truncate(),
                )
                .child(spacer())
                .child(txt(name, 11., 600., p.violet))
                .disabled(invalid)
                .on_press(move |s: &mut State| {
                    if let Some(editor) = &s.lab.tools
                        && editor.index != i
                        && editor.save(&mut s.lab.draft)
                    {
                        select(s, turn, i);
                    }
                }),
        );
    }
    let mut modes = row().w_full().h(39.).padding(3.).radius(8.).fill(p.side);
    for (id, name) in [
        ("default", "По умолчанию"),
        ("off", "Отключить"),
        ("custom", "Свой JSON"),
    ] {
        let selected = ed.mode == id;
        modes = modes.child(
            keybutton(id, name, p)
                .grow(1.)
                .center()
                .h(33.)
                .fill(if selected { p.bg } else { p.side })
                .child(txt(name, 13., 620., if selected { p.blue } else { p.sub }))
                .on_press(move |s: &mut State| {
                    if let Some(ed) = &mut s.lab.tools {
                        ed.mode = id;
                    }
                }),
        );
    }
    let mut content = card(p)
        .w(if wide { width - side - 16. } else { width })
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.)
                .child(tag(if t.service == 3 { "A2A" } else { "MCP" }, p.violet))
                .child(txt(t.label, 17., 650., p.ink))
                .child(spacer())
                .child(small(t.operation(), p)),
        )
        .child(
            small(
                format!(
                    "Ход {}  /  {}  /  {}",
                    turn + 1,
                    actor(t.actor),
                    s.lab.messages[turn].text
                ),
                p,
            )
            .w_full()
            .wrap(),
        )
        .child(modes);
    if ed.mode == "custom" {
        content=content.child(row().w_full().center_y().child(label("Ответ сервиса · JSON",p)).child(spacer())
             .child(button("reset-json",ed.source,p).on_press(|s:&mut State|if let Some(e)=&mut s.lab.tools {e.text=TextEdit::new(&e.initial);})))
            .child(text_input(&ed.text,TextStyle::new(14.,490.).lh(21.)).label("JSON ответа").key(format!("json-{}-{turn}",ed.index))
                .w_full().h((h-420.).clamp(170.,390.)).padding(12.).color(p.ink).fill(p.side).radius(9.)
                .on_edit_opt(|s:&mut State|s.lab.tools.as_mut().map(|e|&mut e.text)))
            .child(small("Ответ целиком заменит данные сервиса, если навык вызовет его на этом ходу. Используйте учебные данные.",p).w_full().wrap());
    } else {
        content=content.child(txt(if ed.mode=="off"{"Навык пропустит этот вызов. Другие инструменты и чтение из памяти останутся доступны."}
            else{"Сервис сформирует ответ по обычным правилам стенда. Для подстановки своего ответа выберите «Свой JSON»."},14.,480.,p.ink).w_full().wrap());
        if ed.mode == "default" {
            content = content
                .child(small(ed.source, p))
                .child(txt(&ed.initial, 13., 490., p.sub).w_full().wrap());
        }
    }

    if let Err(message) = value {
        content = content.child(txt(message, 13., 580., p.accent).w_full().wrap());
    }
    let controls = row()
        .w_full()
        .center_y()
        .gap(8.)
        .child(button("cancel-tools", "Отменить", p).on_press(|s: &mut State| s.lab.tools = None))
        .child(spacer())
        .child(
            primary("save-tools", "К сценарию", p)
                .disabled(invalid)
                .on_press(move |s: &mut State| {
                    if let Some(editor) = &s.lab.tools
                        && editor.save(&mut s.lab.draft)
                    {
                        s.lab.tools = None;
                    }
                }),
        );
    if pending {
        menu = menu.child(
            small(
                "Переход к другому инструменту сохранит правку в сценарии. «Отменить» сбросит текущую правку.",
                p,
            )
            .w_full()
            .wrap(),
        );
    }
    let mut body = if wide { row() } else { col() };
    body = body.w(width).gap(16.);
    body = if wide {
        body.child(menu).child(content)
    } else {
        body.child(content).child(menu)
    };
    col()
        .size(w, h)
        .fill(p.side)
        .child(
            row()
                .w_full()
                .h(62.)
                .center_y()
                .px(18.)
                .gap(12.)
                .child(txt(
                    format!("Инструменты   /   Ход {}", turn + 1),
                    16.,
                    640.,
                    p.ink,
                ))
                .child(spacer())
                .child(controls.w(250.)),
        )
        .child(hr(p))
        .child(
            col()
                .key(format!("tools-scroll-{}", ed.index))
                .w_full()
                .h(h - 63.)
                .padding(16.)
                .px((w - width) / 2.)
                .scroll(ScrollSpec::default())
                .child(body),
        )
}
