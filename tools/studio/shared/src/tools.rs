//! A tool is scoped to a skill and one turn. Missing = normal, null = disconnected.
use super::*;
pub type Overrides = std::collections::BTreeMap<String, Value>;
pub struct Tool {
    pub key: &'static str,
    pub actor: &'static str,
    pub service: usize,
    pub label: &'static str,
    pub sample: &'static str,
}
impl Tool {
    pub fn operation(&self) -> &'static str {
        if self.service == 3 {
            "plan"
        } else {
            self.key.rsplit('.').next().unwrap()
        }
    }
    pub fn matches(&self, e: &Event) -> bool {
        self.actor == e.agent
            && e.exchange
                .as_ref()
                .is_some_and(|x| x.tool == self.operation())
    }
    pub fn validate(&self, v: &Value) -> Result<(), &'static str> {
        if !v.is_object() {
            return Err("Ожидается объект JSON в фигурных скобках");
        }
        if v.to_string().len() > 12000 {
            return Err("Ответ превышает 12 000 байт");
        }
        let strings = |v: &Value, fields: &[&str]| fields.iter().all(|k| v[*k].is_string());
        let items = |key: &str| {
            v[key]
                .as_array()
                .ok_or("Проверьте массив items, results или companies")
        };
        let ok = match self.operation() {
            "get_portfolio" => items("companies")?.iter().all(Value::is_string),
            "get_customer_info" => v["full_name"].is_string(),
            "news_search" => items("results")?
                .iter()
                .all(|x| strings(x, &["company", "headline"])),
            "get_customer_accounts" => items("items")?
                .iter()
                .all(|x| x["balance_kopecks"].is_i64()),
            "get_operations_history" | "get_account_statement" => items("items")?.iter().all(|x| {
                strings(x, &["date", "comment", "direction"]) && x["amount_kopecks"].is_i64()
            }),
            "list_requests" => items("items")?.iter().all(|x| {
                strings(x, &["id", "counterparty", "direction"])
                    && x["amount_kopecks"].is_i64()
                    && matches!(x["status"].as_str(), Some("paid" | "pending" | "simulated"))
            }),
            "list_investment_products" => v["items"].is_array(),
            "plan" => {
                strings(v, &["destination", "summary"])
                    && v.get("example_fare_rub").is_none_or(Value::is_number)
            }
            _ => false,
        };
        if !ok {
            return Err("Проверьте обязательные поля и типы значений по образцу");
        }
        Ok(())
    }
}
macro_rules! tool {
    ($key:literal,$actor:literal,$service:literal,$label:literal,$sample:literal) => {
        Tool {
            key: $key,
            actor: $actor,
            service: $service,
            label: $label,
            sample: $sample,
        }
    };
}
pub static TOOLS: &[Tool] = &[
    tool!(
        "operations.abs.get_portfolio",
        "operations-skill",
        0,
        "Портфель · Банк",
        r#"{"companies":["Северная энергия"]}"#
    ),
    tool!(
        "investments.abs.get_portfolio",
        "investment-skill",
        0,
        "Портфель · Инвестиции",
        r#"{"companies":["Северная энергия"]}"#
    ),
    tool!(
        "operations.abs.get_customer_info",
        "operations-skill",
        0,
        "Профиль клиента",
        r#"{"full_name":"Учебный клиент"}"#
    ),
    tool!(
        "operations.abs.get_customer_accounts",
        "operations-skill",
        0,
        "Счета",
        r#"{"items":[{"account_id":"A-1","balance_kopecks":5630000,"currency":"RUB"}]}"#
    ),
    tool!(
        "operations.abs.get_operations_history",
        "operations-skill",
        0,
        "Операции",
        r#"{"items":[{"id":"T-1","direction":"incoming","amount_kopecks":450000,"currency":"RUB","comment":"Возврат за билеты","date":"2026-12-19"}]}"#
    ),
    tool!(
        "operations.abs.get_account_statement",
        "operations-skill",
        0,
        "Выписка",
        r#"{"items":[],"has_more":false,"totals_completed_by_currency":{"RUB":{"incoming":0,"outgoing":0}}}"#
    ),
    tool!(
        "operations.abs.list_investment_products",
        "operations-skill",
        0,
        "Продукты",
        r#"{"items":[]}"#
    ),
    tool!(
        "investments.duckduckgo.news_search",
        "investment-skill",
        1,
        "Финансовые новости",
        r#"{"provider":"demo","results":[{"company":"Северная энергия","headline":"Компания открыла новую электростанцию","topic":"компании","id":"N-1"}]}"#
    ),
    tool!(
        "payments.payment-center.list_requests",
        "payment-requests-skill",
        2,
        "Запросы на оплату",
        r#"{"items":[{"id":"R-101","direction":"incoming","counterparty":"Городская связь","comment":"Интернет за месяц","amount_kopecks":89000,"currency":"RUB","status":"pending"}]}"#
    ),
    tool!(
        "travel.a2a.travel.plan-trip",
        "travel-skill",
        3,
        "Партнёр по поездкам",
        r#"{"provider":"demo","destination":"Казань","summary":"Учебный маршрут. Бронирование недоступно."}"#
    ),
];
pub fn validate_tools(rules: &Overrides) -> Result<(), &'static str> {
    for (key, value) in rules {
        let tool = TOOLS
            .iter()
            .find(|t| t.key == key)
            .ok_or("Неизвестный инструмент")?;
        if !value.is_null() {
            tool.validate(value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_fixtures_and_copy() {
        for t in TOOLS {
            t.validate(&serde_json::from_str(t.sample).unwrap())
                .unwrap();
        }
        let a = Run::parse(FIXED, false).unwrap();
        let mut b = a.clone();
        let id = TOOLS[1].key;
        b.turns[1].tools.insert(id.into(), Value::Null);
        let mut plan = Plan::from_run(&b);
        assert!(plan.validate().is_ok());
        assert_eq!(a.differences(&b), ["инструменты и ответы"]);
        assert!(plan.steps[0].tools.is_empty());
        assert!(plan.steps[1].tools[id].is_null());
        plan.steps[1]
            .tools
            .insert(id.into(), serde_json::json!({"companies":[1]}));
        assert!(plan.validate().is_err());
        plan.steps[1].tools.insert("unknown".into(), Value::Null);
        assert!(plan.validate().is_err());
    }
}
