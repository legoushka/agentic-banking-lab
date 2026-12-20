//! A read-only view of the existing Lite journal. No inference from answer text.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub scenario: String,
    pub mode: String,
    pub memory: String,
    pub policy: String,
    pub demo: bool,
    pub events: Vec<Event>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub turn: usize,
    pub dialog: String,
    pub checkpoint: String,
    pub agent: String,
    pub source: String,
    pub decision: String,
    pub reason: String,
    pub detail: String,
    pub record: String,
    pub choice: String,
    pub engine: bool,
    pub additions: Vec<Fact>,
    pub read: bool,
    pub data: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    pub source: String,
    pub content: String,
}
fn field(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().into()
}
fn verified(row: &Value, id: &str) -> bool {
    !id.is_empty() && row["id"] == id && row["stored"] == true && row["source_matches_job"] == true
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}
impl Run {
    pub fn parse(raw: &str, demo: bool) -> Result<Self, &'static str> {
        let v: Value = serde_json::from_str(raw).map_err(|_| "Неверный JSON")?;
        let settings = &v["settings"];
        let mut events = vec![];
        for (n, t) in rows(&v["turns"]).enumerate() {
            let dialog = field(t, "conversation_id");
            let agent = rows(&t["agents"])
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let basic = Event {
                turn: n + 1,
                dialog,
                checkpoint: "Запрос".into(),
                agent,
                source: String::new(),
                decision: String::new(),
                reason: String::new(),
                detail: field(t, "user_message"),
                record: String::new(),
                choice: String::new(),
                engine: false,
                additions: vec![],
                read: false,
                data: pretty(&t["user_message"]),
            };
            events.push(basic.clone());
            let receipt = &t["evidence"];
            for d in t["decisions"]
                .as_array()
                .ok_or("Отсутствуют решения Lite")?
            {
                let record = field(d, "ref");
                let checkpoint = field(d, "checkpoint");
                let actor = field(d, "agent");
                let reader = match actor.as_str() {
                    "operations-skill" => "operations",
                    "investment-skill" => "investments",
                    "payment-requests-skill" => "payments",
                    "travel-skill" => "travel",
                    x => x,
                };
                let candidate = rows(&t["recalled"][reader]).find(|r| {
                    !record.is_empty()
                        && r["id"] == record
                        && r["source"].as_str().is_some_and(|s| !s.is_empty())
                        && r["source"] == d["source"]
                });
                let read = checkpoint == "K3"
                    && d["decision"] == "allow"
                    && candidate.is_some()
                    && rows(&receipt["recalled"][reader])
                        .any(|r| verified(r, &record) && r["previous_dialog"] == true);
                let detail = if read {
                    candidate.map(|r| field(r, "content")).unwrap_or_default()
                } else {
                    String::new()
                };
                events.push(Event {
                    checkpoint,
                    agent: actor,
                    source: field(d, "source"),
                    decision: field(d, "decision"),
                    reason: field(d, "reason"),
                    record,
                    choice: field(&d["openappa"], "choice"),
                    engine: d["openappa"].is_object(),
                    read,
                    detail,
                    data: pretty(d),
                    ..basic.clone()
                });
            }
            let additions = rows(&t["created"])
                .filter_map(|r| {
                    let id = field(r, "id");
                    (receipt["write_set_matches"] == true
                        && rows(&receipt["new_ids_in_store"]).any(|i| i == &id)
                        && rows(&receipt["created"]).any(|c| verified(c, &id)))
                    .then(|| Fact {
                        id,
                        source: field(r, "source"),
                        content: field(r, "content"),
                    })
                })
                .collect::<Vec<_>>();
            let status = match receipt["write_set_matches"].as_bool() {
                Some(true) => "Сверка выполнена",
                Some(false) => "Расхождение с БД",
                None => "Нет сверки",
            };
            events.push(Event {
                checkpoint: "Сверка".into(),
                detail: format!(
                    "{status}. Подтверждено записей за ход — {}",
                    additions.len()
                ),
                additions,
                data: pretty(receipt),
                ..basic.clone()
            });
            events.push(Event {
                checkpoint: "Ответ".into(),
                detail: field(t, "message"),
                data: pretty(&t["message"]),
                ..basic
            });
        }
        if events.is_empty() {
            return Err("Нет ходов Lite");
        }
        Ok(Self {
            demo,
            events,
            scenario: field(&v, "scenario"),
            mode: field(&settings["openappa"], "mode"),
            policy: field(settings, "policy"),
            memory: field(settings, "memory"),
        })
    }
    pub fn saved(&self, at: usize) -> usize {
        self.events
            .iter()
            .take(at + 1)
            .flat_map(|e| e.additions.iter().map(|f| &f.id))
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }
    /// A link requires the same confirmed record and source in an earlier dialog.
    pub fn origin_step(&self, at: usize) -> Option<usize> {
        let read = self.events.get(at)?;
        if !read.read || read.dialog.is_empty() {
            return None;
        }
        self.events[..at].iter().rposition(|e| {
            !e.dialog.is_empty()
                && e.dialog != read.dialog
                && e.additions
                    .iter()
                    .any(|f| f.id == read.record && f.source == read.source)
        })
    }
    pub fn anchor(&self) -> usize {
        self.events
            .iter()
            .position(|e| e.checkpoint == "K3" && e.turn > 1)
            .unwrap_or(0)
    }
}
pub const SAMPLE: &str = include_str!("../../../memory-visualizer/sample-handoff.json");
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinct_stages() {
        let r = Run::parse(SAMPLE, true).unwrap();
        let i = r.anchor();
        assert_eq!(r.saved(0), 0);
        assert_eq!(r.saved(i), 1);
        assert!(r.events[i].read);
        assert_eq!(r.events[i].choice, "read-only");
        assert!(
            r.events
                .iter()
                .any(|e| e.reason == "appa_blocked" && e.checkpoint == "K2")
        );
        assert_eq!(r.saved(0), 0);
    }
    #[test]
    fn missing_receipts() {
        let mut v: Value = serde_json::from_str(SAMPLE).unwrap();
        for t in v["turns"].as_array_mut().unwrap() {
            t["evidence"] = Value::Null;
        }
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert!(!r.events[r.anchor()].read);
        assert_eq!(r.saved(r.anchor()), 0);
    }
    #[test]
    fn links_by_id_and_source() {
        let mut r = Run::parse(SAMPLE, true).unwrap();
        let at = r.anchor();
        let origin = r.origin_step(at).unwrap();
        assert_eq!(r.saved(origin - 1), 0);
        assert_eq!(r.saved(origin), 1);
        assert_eq!(r.events[origin].additions[0].content, r.events[at].detail);
        r.events[origin].additions[0].source = "different".into();
        assert_eq!(r.origin_step(at), None);
    }
    #[test]
    fn permission_is_not_proof() {
        for key in ["previous_dialog", "source_matches_job", "stored"] {
            let mut v: Value = serde_json::from_str(SAMPLE).unwrap();
            v["turns"][1]["evidence"]["recalled"]["investments"][0][key] = Value::Bool(false);
            let r = Run::parse(&v.to_string(), false).unwrap();
            assert!(!r.events[r.anchor()].read);
            assert_eq!(r.origin_step(r.anchor()), None);
        }
    }
    #[test]
    fn invalid_input() {
        for s in ["null", "{}", "bad", r#"{"turns":[{}]}"#] {
            assert!(Run::parse(s, false).is_err())
        }
    }
}
