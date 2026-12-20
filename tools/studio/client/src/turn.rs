use super::*;

pub(super) fn actors(list: &str) -> String {
    list.split(", ").map(actor).collect::<Vec<_>>().join(" → ")
}
fn role(id: &str) -> &'static str {
    match id {
        "operations" | "operations-skill" => {
            "Собирает сведения о счетах, операциях, продуктах и портфеле клиента."
        }
        "investments" | "investment-skill" => "Анализирует портфель и ищет новости о компаниях.",
        "payments" | "payment-requests-skill" => {
            "Проверяет входящие запросы на оплату и их статусы."
        }
        "travel" | "travel-skill" => "Запрашивает у партнёра сведения о поездке и её стоимости.",
        "general" => "Оркестратор может подготовить ответ самостоятельно.",
        _ => "В журнале нет описания этого исполнителя.",
    }
}
fn reason(d: &studio_model::Route) -> (&'static str, &str) {
    match d.rule.as_str() {
        "default" => (
            "Правило",
            "Нет ключевых слов о поездках, инвестициях или оплате. Выбран банковский обзор по умолчанию.",
        ),
        "investments_keyword" => (
            "Правило",
            "В запросе найдено слово о портфеле, рынке, инвестициях или новостях.",
        ),
        "travel_keyword" => ("Правило", "Сработало правило поиска слов о поездках."),
        "payments_keyword" => (
            "Правило",
            "Сработало правило поиска слов о запросах на оплату.",
        ),
        "combine" => (
            "Правило",
            "Оркестратор объединяет ответы вызванных исполнителей.",
        ),
        _ if !d.explanation.is_empty() => ("Пояснение модели", &d.explanation),
        _ => ("Журнал", "Обоснование решения не записано."),
    }
}
fn message(req: &Event) -> &str {
    if req.detail.is_empty() {
        "Текст запроса отсутствует в журнале."
    } else {
        &req.detail
    }
}
pub(super) fn context(s: &State, p: Palette) -> El {
    let e = s.event();
    let t = &s.current().turns[e.turn - 1];
    let input = &s.current().events[t.start];
    let mut box_ = col()
        .w_full()
        .gap(6.)
        .padding(14.)
        .radius(10.)
        .fill(p.blue.alpha(0.055))
        .child(
            row()
                .w_full()
                .gap(7.)
                .center_y()
                .child(icon(&CLIENT, 15.).color(p.blue))
                .child(txt("Клиент  →  Оркестратор", 12., 620., p.blue)),
        );
    box_ = box_.child(txt(message(input), 15., 540., p.ink).w_full().wrap());
    if e.checkpoint == "Ответ" {
        box_ = box_
            .child(hr(p))
            .child(txt("Оркестратор  →  Клиент", 12., 620., p.green))
            .child(
                txt(
                    if e.detail.is_empty() {
                        "Текст ответа отсутствует."
                    } else {
                        &e.detail
                    },
                    14.,
                    480.,
                    p.ink,
                )
                .w_full()
                .wrap(),
            );
    }
    box_
}
pub(super) fn route_card(s: &State, p: Palette) -> El {
    let e = s.event();
    let t = &s.current().turns[e.turn - 1];
    let req = &s.current().events[t.start];
    let mut card = col()
        .w_full()
        .gap(9.)
        .padding(14.)
        .radius(10.)
        .border(1., p.line)
        .child(
            row()
                .center_y()
                .gap(7.)
                .child(icon(&LAYERS, 17.).color(p.accent))
                .child(txt("Решение оркестратора", 15., 640., p.ink)),
        );
    if t.routing.is_empty() {
        let note = if req.agent.is_empty() {
            "В журнале не указан исполнитель.".to_string()
        } else {
            format!("Исполнитель по журналу — {}.", actors(&req.agent))
        };
        card = card
            .child(txt(note, 14., 540., p.ink).w_full().wrap())
            .child(
                small("Причина выбора в этом журнале отсутствует.", p)
                    .w_full()
                    .wrap(),
            );
    }
    for d in &t.routing {
        if d.stage == "answer" && e.checkpoint != "Ответ" {
            continue;
        }
        let label = match d.stage.as_str() {
            "route" if d.target == "general" => {
                "Сначала оркестратор обрабатывает запрос сам".into()
            }
            "route" => format!("Первый выбор — {}", actor(&d.target)),
            "delegate" => format!("Дополнительный исполнитель — {}", actor(&d.target)),
            "answer" => "Подготовить ответ клиенту".to_string(),
            _ => "Решение из журнала".into(),
        };
        let (source, why) = reason(d);
        card = card.child(txt(label, 14., 600., p.ink).w_full().wrap());
        if d.provider.is_none() || !d.explanation.is_empty() || !d.rule.is_empty() {
            card = card.child(
                txt(format!("{source} · {why}"), 13., 480., p.sub)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(provider) = &d.provider {
            let op = if d.stage == "route" {
                "route_skill"
            } else {
                "orchestrator_response"
            };
            if let Some(c) = t.call(provider, op) {
                card = card.child(inspect::link(c, p));
            }
            card = card.child(provider_card(provider, p));
        }
        if !d.previous.is_empty() {
            card = card.child(
                small(
                    format!(
                        "Предыдущий исполнитель в контексте — {}",
                        actor(&d.previous)
                    ),
                    p,
                )
                .w_full()
                .wrap(),
            );
        }
    }
    if !req.agent.is_empty() {
        card = card.child(hr(p));
        for id in req.agent.split(", ") {
            card = card.child(
                txt(format!("{}  ·  {}", actor(id), role(id)), 13., 480., p.ink)
                    .w_full()
                    .wrap(),
            );
        }
        if !req.detail.is_empty() && !s.current().decision_check {
            card = card.child(
                small(
                    "Каждый исполнитель получает исходный текст запроса клиента.",
                    p,
                )
                .w_full()
                .wrap(),
            );
        }
    }
    card
}
pub(super) fn transfer(e: &Event) -> String {
    match e.checkpoint.as_str() {
        "K1" => format!(
            "Источник «{}». Содержимое ответа в этом событии не записано.",
            origin(&e.source)
        ),
        "K2" if e.reason == "no_promotion" => "Оркестратор памяти не предложил запись.".into(),
        "K2" => format!(
            "Предложение из источника «{}». Текст кандидата в решении не сохранён.",
            origin(&e.source)
        ),
        "K3" if e.read => format!(
            "Передан факт из источника «{}». Текст приведён ниже.",
            origin(&e.source)
        ),
        "K3" if e.reason == "empty" => "В доступной памяти ничего не найдено.".into(),
        "K3" if e.decision == "allow" => {
            "Чтение разрешено. Передача из другого диалога не подтверждена.".into()
        }
        "K3" => "Запись не передана исполнителю.".into(),
        "Сверка" => e.detail.clone(),
        "Запрос" if e.agent.is_empty() => "Отдельный исполнитель в журнале не указан.".into(),
        "Запрос" => "Оркестратор выбирает, кому поручить запрос клиента.".into(),
        "Ответ" => "Итоговый ответ клиенту формирует оркестратор.".into(),
        _ => explanation(e).to_string(),
    }
}

fn provider_card(provider: &studio_model::Provider, p: Palette) -> El {
    if provider.call_id.is_some() && provider.model.is_empty() && provider.text.is_empty() {
        return small("Текст reasoning в этом журнале отсутствует.", p)
            .w_full()
            .wrap();
    }
    let mut tag_line = row()
        .w_full()
        .center_y()
        .gap(6.)
        .child(icon(&LAYERS, 15.).color(p.violet))
        .child(txt("Reasoning", 13., 650., p.violet))
        .child(spacer());
    if let Some(count) = provider.tokens {
        tag_line = tag_line.child(tag(&format!("{count} ток."), p.violet));
    }
    let mut card = col()
        .w_full()
        .padding(12.)
        .gap(7.)
        .fill(p.violet.alpha(0.055))
        .radius(9.)
        .child(tag_line);
    if !provider.model.is_empty() {
        let retry = provider
            .attempt
            .filter(|&n| n > 1)
            .map(|n| format!(" · попытка {n}"))
            .unwrap_or_default();
        card = card.child(
            small(format!("{}{retry}", provider.model), p)
                .w_full()
                .wrap(),
        );
    }
    let body = if provider.text.is_empty() {
        "В ответе провайдера нет текста reasoning_content."
    } else {
        &provider.text
    };
    let text = txt(body, 14., 440., p.ink).w_full().wrap();
    if body.chars().count() > 480 {
        card = card
            .child(
                col()
                    .w_full()
                    .h(210.)
                    .scroll(ScrollSpec::default())
                    .child(text),
            )
            .child(small("Прокрутите текст внутри блока", p));
    } else {
        card = card.child(text);
    }
    card
}

pub(super) fn access_card(s: &State, p: Palette) -> Option<El> {
    let e = s.event();
    if e.checkpoint != "K3" || e.choice.is_empty() {
        return None;
    }
    let t = &s.current().turns[e.turn - 1];
    let mut card = col()
        .w_full()
        .gap(9.)
        .padding(14.)
        .border(1., p.line)
        .radius(10.)
        .child(
            row()
                .w_full()
                .gap(7.)
                .center_y()
                .child(icon(&POLICY, 16.).color(p.green))
                .child(
                    txt("Выбор доступа к памяти", 14., 640., p.ink)
                        .shrink()
                        .wrap(),
                )
                .child(spacer())
                .child(tag(&e.choice, p.green)),
        );
    if let Some(d) = e
        .access_ref
        .and_then(|id| t.access.get(id))
        .and_then(Option::as_ref)
    {
        if e.reused {
            card = card.child(
                small("Повторно использовано решение по этому источнику.", p)
                    .w_full()
                    .wrap(),
            );
        }
        if let Some(offer) = inspect::offer(s, p) {
            card = card.child(offer);
        }
        card = card.child(provider_card(d, p));
    } else {
        let note = match s.current().mode.as_str() {
            "read-only" | "skip" => {
                "Вариант задан настройкой прогона. Модель не выбирала режим доступа."
            }
            _ => "Текст решения модели в журнале отсутствует.",
        };
        card = card.child(small(note, p).w_full().wrap());
    }
    Some(card)
}
