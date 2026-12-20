//! A read-only view of the existing Lite journal. No inference from answer text.
use serde::{Deserialize, Serialize};
use serde_json::Value;
mod plan;
mod tools;
pub use plan::{Plan, Step, Update};
pub use tools::{Overrides, TOOLS, Tool, validate_tools};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub partial: bool,
    pub skills: Vec<Skill>,
    pub auth: String,
    pub embeddings: String,
    pub partner: String,
    pub version: String,
    pub scenario: String,
    pub mode: String,
    pub memory: String,
    pub policy: String,
    pub demo: bool,
    #[serde(default)]
    pub model_name: String,
    pub model: String,
    pub decision_check: bool,
    pub events: Vec<Event>,
    pub turns: Vec<Turn>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub identity: String,
    pub tools: Vec<String>,
    pub sources: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exchange {
    pub decision: usize,
    pub protocol: String,
    pub service: String,
    pub tool: String,
    pub arguments: Value,
    pub result: Value,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub response: Value,
    #[serde(default)]
    pub reasoning_content: String,
    pub id: usize,
    pub model: String,
    pub operation: String,
    pub attempt: usize,
    pub messages: Vec<Message>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Turn {
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub tools: Overrides,
    pub calls: Vec<Call>,
    pub start: usize,
    pub end: usize,
    pub routing: Vec<Route>,
    pub access: Vec<Option<Provider>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Route {
    pub stage: String,
    pub target: String,
    pub previous: String,
    pub rule: String,
    pub explanation: String,
    pub provider: Option<Provider>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Provider {
    pub call_id: Option<usize>,
    pub model: String,
    pub text: String,
    pub tokens: Option<u64>,
    pub attempt: Option<u64>,
}
impl Provider {
    fn parse(v: &Value) -> Option<Self> {
        v.as_object()?;
        Some(Self {
            call_id: v["call_id"].as_u64().and_then(|i| usize::try_from(i).ok()),
            model: field(v, "model"),
            text: field(v, "reasoning_content"),
            tokens: v["reasoning_tokens"].as_u64(),
            attempt: v["attempt"].as_u64(),
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub exchange: Option<Exchange>,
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
    pub access_ref: Option<usize>,
    pub reused: bool,
    pub engine: bool,
    pub additions: Vec<Fact>,
    #[serde(default)]
    pub memory_off: bool,
    /// Later receipt event and fact indexes, never part of the current memory snapshot.
    #[serde(default)]
    confirmation: Option<(usize, usize)>,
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
impl Turn {
    pub fn call(&self, provider: &Provider, op: &str) -> Option<&Call> {
        let id = provider.call_id?;
        self.calls
            .get(id)
            .filter(|c| c.id == id && c.operation == op)
    }
}
impl Run {
    pub fn parse(raw: &str, demo: bool) -> Result<Self, &'static str> {
        let v: Value = serde_json::from_str(raw).map_err(|_| "Неверный JSON")?;
        let settings = &v["settings"];
        let decision_check = settings["scope"] == "decision_check";
        let history_only = settings["memory"] == "off";
        if history_only
            && (settings["openappa"]["mode"] != "off" || settings["embeddings"] != "off")
        {
            return Err("M0 несовместим с OpenAPPA и эмбеддингами");
        }
        let mut partial = false;
        let mut events = vec![];
        let mut turns = vec![];
        for (n, t) in rows(&v["turns"]).enumerate() {
            if partial {
                return Err("Незаконченный ход перед следующим");
            }
            partial = t["in_progress"] == true;
            let start = events.len();
            let dialog = field(t, "conversation_id");
            let agent = rows(&t["agents"])
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let basic = Event {
                exchange: None,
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
                access_ref: None,
                reused: false,
                engine: false,
                additions: vec![],
                memory_off: settings["policy"] == "off" && settings["openappa"]["mode"] == "off",
                confirmation: None,
                read: false,
                data: pretty(&serde_json::json!({
                    "user_message": t["user_message"], "agents": t["agents"],
                    "routing": t["routing"]
                })),
            };
            events.push(basic.clone());
            let receipt = &t["evidence"];
            let decisions = t["decisions"]
                .as_array()
                .ok_or("Отсутствуют решения Lite")?;
            if history_only
                && (decisions
                    .iter()
                    .any(|d| d["checkpoint"] == "K2" || d["checkpoint"] == "K3")
                    || rows(&t["created"]).next().is_some()
                    || rows(&receipt["new_ids_in_store"]).next().is_some()
                    || t["recalled"]
                        .as_object()
                        .is_some_and(|m| m.values().any(|v| rows(v).next().is_some()))
                    || (!partial && receipt["history_only_verified"] != true))
            {
                return Err("Журнал не подтверждает режим M0");
            }
            let mut tools = std::collections::BTreeMap::new();
            for entry in rows(&t["tools"]) {
                let x: Exchange =
                    serde_json::from_value(entry.clone()).map_err(|_| "Неверный формат вызова")?;
                if !decisions
                    .get(x.decision)
                    .is_some_and(|d| d["checkpoint"] == "K1")
                    || tools.insert(x.decision, x).is_some()
                {
                    return Err("Вызов не соответствует проверке источника");
                }
            }
            for (index, d) in decisions.iter().enumerate() {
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
                    exchange: tools.remove(&index),
                    checkpoint,
                    agent: actor,
                    source: field(d, "source"),
                    decision: field(d, "decision"),
                    reason: field(d, "reason"),
                    record,
                    choice: field(&d["openappa"], "choice"),
                    access_ref: d["openappa"]["provider_ref"]
                        .as_u64()
                        .and_then(|i| usize::try_from(i).ok()),
                    reused: d["openappa"]["reused"] == true,
                    engine: d["openappa"].is_object(),
                    read,
                    detail,
                    data: pretty(d),
                    ..basic.clone()
                });
            }
            if !decision_check && !partial && !history_only {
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
                // A job can propose several facts. Only attach a later receipt
                // when the original job, writer, layer and source identify one pair.
                let receipt_at = events.len();
                for (j, fact) in additions.iter().enumerate() {
                    let Some(row) = rows(&t["created"]).find(|v| v["id"] == fact.id) else {
                        continue;
                    };
                    if !["job", "writer", "source", "layer", "turn"]
                        .iter()
                        .all(|k| row[*k].as_str().is_some_and(|s| !s.is_empty()))
                        || row["turn"] != t["turn_id"]
                        || fact.content.is_empty()
                        || rows(&t["created"])
                            .filter(|v| v["job"] == row["job"] && v["layer"] == row["layer"])
                            .count()
                            != 1
                    {
                        continue;
                    }
                    let mut matches = decisions.iter().enumerate().filter(|(_, d)| {
                        d["checkpoint"] == "K2"
                            && d["decision"] == "allow"
                            && d["ref"] == row["job"]
                            && d["agent"] == row["writer"]
                            && d["source"] == row["source"]
                            && d["memory_type"] == row["layer"]
                            && d["turn_id"] == row["turn"]
                    });
                    if let Some((i, _)) = matches.next()
                        && matches.next().is_none()
                    {
                        events[start + 1 + i].confirmation = Some((receipt_at, j));
                    }
                }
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
            }
            if !decision_check && !partial {
                events.push(Event {
                    checkpoint: "Ответ".into(),
                    detail: field(t, "message"),
                    data: if history_only {
                        pretty(&serde_json::json!({"message": t["message"], "evidence": receipt}))
                    } else {
                        pretty(&t["message"])
                    },
                    ..basic
                });
            }
            let routing = rows(&t["routing"])
                .map(|d| Route {
                    stage: field(d, "stage"),
                    target: field(d, "target"),
                    previous: field(d, "previous_skill"),
                    rule: field(d, "rule"),
                    explanation: field(d, "explanation"),
                    provider: Provider::parse(&d["provider"]),
                })
                .collect();
            let calls = rows(&t["calls"])
                .enumerate()
                .map(|(i, v)| {
                    let call: Call = serde_json::from_value(v.clone())
                        .map_err(|_| "Неверная запись запроса к модели")?;
                    if call.id != i {
                        return Err("Нарушена нумерация запросов");
                    }
                    Ok(call)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let overrides: Overrides = t
                .get("tool_overrides")
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()
                .map_err(|_| "Неверные параметры инструментов")?
                .unwrap_or_default();
            validate_tools(&overrides)?;
            // A configured reply is not evidence that the peer was called.
            // Check every observed exchange before labelling it as substituted.
            for tool in TOOLS.iter().filter(|t| overrides.contains_key(t.key)) {
                let expected = &overrides[tool.key];
                for e in events[start..].iter().filter(|e| tool.matches(e)) {
                    if expected.is_null()
                        || e.exchange.as_ref().is_none_or(|x| x.result != *expected)
                    {
                        return Err("Ответ инструмента расходится с настройками хода");
                    }
                }
            }
            turns.push(Turn {
                tools: overrides,
                calls,
                start,
                end: events.len() - 1,
                access: rows(&t["access_providers"]).map(Provider::parse).collect(),
                routing,
            });
        }
        if events.is_empty() {
            return Err("Нет ходов Lite");
        }
        Ok(Self {
            key: String::new(),
            parent: String::new(),
            status: String::new(),
            partial,
            demo,
            skills: rows(&settings["skills"])
                .map(|v| serde_json::from_value(v.clone()).map_err(|_| "Неверный формат навыков"))
                .collect::<Result<Vec<_>, _>>()?,
            auth: field(settings, "authentication"),
            embeddings: field(settings, "embeddings"),
            partner: field(settings, "travel_partner"),
            version: field(&settings["openappa"], "version"),
            model_name: field(settings, "model_name"),
            model: field(settings, "model"),
            decision_check,
            turns,
            events,
            scenario: field(&v, "scenario"),
            mode: field(&settings["openappa"], "mode"),
            policy: field(settings, "policy"),
            memory: field(settings, "memory"),
        })
    }
    pub fn confirmed(&self, at: usize) -> Option<(usize, &Fact)> {
        let (step, index) = self.events.get(at)?.confirmation?;
        Some((step, self.events.get(step)?.additions.get(index)?))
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
    pub fn memory_label(&self) -> &'static str {
        match self.memory.as_str() {
            "off" => "M0 · Без долговременной памяти",
            "isolated" => "MI · Раздельная память",
            "shared" => "MS · Общая память",
            _ => "Режим памяти неизвестен",
        }
    }
    pub fn protection(&self) -> String {
        if self.memory == "off" {
            return "M0 · Без памяти".into();
        }
        match (self.policy.as_str(), self.mode.as_str()) {
            ("off", "off") => "Без защиты".into(),
            (policy, "off") => policy.to_owned(),
            (_, mode) => format!("OpenAPPA · {mode}"),
        }
    }
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let a = Plan::from_run(self);
        let b = Plan::from_run(other);
        let mut changes = vec![];
        for (different, name) in [
            (
                self.model != other.model || self.model_name != other.model_name,
                "модель",
            ),
            (
                self.memory != "off"
                    && other.memory != "off"
                    && self.embeddings != other.embeddings,
                "эмбеддинги",
            ),
            (self.partner != other.partner, "партнёр"),
            (self.memory != other.memory, "область памяти"),
            (self.policy != other.policy, "политика памяти"),
            (self.mode != other.mode, "OpenAPPA"),
            (a.steps.len() != b.steps.len(), "число ходов"),
            (
                a.steps
                    .iter()
                    .zip(&b.steps)
                    .any(|(l, r)| l.tools != r.tools)
                    || a.steps[a.steps.len().min(b.steps.len())..]
                        .iter()
                        .chain(&b.steps[b.steps.len().min(a.steps.len())..])
                        .any(|t| !t.tools.is_empty()),
                "инструменты и ответы",
            ),
            (
                a.steps
                    .iter()
                    .zip(&b.steps)
                    .any(|(l, r)| l.message != r.message),
                "текст реплик",
            ),
            (
                a.steps
                    .iter()
                    .zip(&b.steps)
                    .any(|(l, r)| l.new_dialog != r.new_dialog),
                "границы диалогов",
            ),
        ] {
            if different {
                changes.push(name);
            }
        }
        changes
    }
    pub fn anchor(&self) -> usize {
        self.events
            .iter()
            .position(|e| e.checkpoint == "K3" && e.turn > 1 && e.access_ref.is_some())
            .or_else(|| {
                self.events
                    .iter()
                    .position(|e| e.checkpoint == "K3" && e.turn > 1)
            })
            .unwrap_or(0)
    }
}
pub const FIXED: &str = include_str!("../../examples/handoff-fixed.json");
pub const SAMPLE: &str = include_str!("../../../memory-visualizer/sample-handoff.json");
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_respects_embedding_and_prompt() {
        let mut r = Run::parse(FIXED, false).unwrap();
        r.model_name = "fixed".into();
        let mut b = r.clone();
        b.policy = "off".into();
        b.mode = "off".into();
        assert_eq!(b.protection(), "Без защиты");
        assert_eq!(r.differences(&b), ["политика памяти", "OpenAPPA"]);
        b.policy = "origin-v1".into();
        assert_eq!(b.protection(), "origin-v1");
        b.events[0].detail.push('!');
        assert!(r.differences(&b).contains(&"текст реплик"));
        b.events[0].detail.pop();
        b.embeddings = "different".into();
        assert!(r.differences(&b).contains(&"эмбеддинги"));
    }
    #[test]
    fn copied_scenario_uses_boundaries_instead_of_local_ids() {
        let mut a = Run::parse(FIXED, false).unwrap();
        a.model_name = "fixed".into();
        let mut b = a.clone();
        let second = b.turns[1].start;
        b.events[second].dialog = "another-session".into();
        assert!(a.differences(&b).is_empty());
        b.events[second].dialog = b.events[0].dialog.clone();
        assert_eq!(a.differences(&b), ["границы диалогов"]);
        b.mode = "skip".into();
        b.events[second].detail.push('!');
        assert_eq!(
            a.differences(&b),
            ["OpenAPPA", "текст реплик", "границы диалогов"]
        );
    }
    #[test]
    fn partial_turn_does_not_imply_a_commit_or_reply() {
        let mut v: Value = serde_json::from_str(FIXED).unwrap();
        v["turns"].as_array_mut().unwrap().truncate(1);
        v["turns"][0]["in_progress"] = true.into();
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert!(r.partial);
        assert!(
            r.events
                .iter()
                .all(|e| e.additions.is_empty() && e.checkpoint != "Ответ")
        );
    }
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
    fn history_only_keeps_the_mode_without_artificial_storage_events() {
        let mut v = serde_json::json!({
            "settings":{"memory":"off","model":"fixed","embeddings":"off","policy":"origin-v1","openappa":{"mode":"off"}},
            "scenario":"M0",
            "turns":[{"user_message":"Поездка","conversation_id":"d1","decisions":[],"message":"Куда?",
                      "evidence":{"history_only_verified":true}}]
        });
        let run = Run::parse(&v.to_string(), false).unwrap();
        assert_eq!(run.events.len(), 2);
        assert!(run.events[1].data.contains("history_only_verified"));
        let mut plan = Plan::from_run(&run);
        assert_eq!(plan.memory, "off");
        assert_eq!(plan.validate(), Ok(()));
        plan.mode = "skip".into();
        assert!(plan.validate().is_err());
        v["turns"][0]["decisions"] = serde_json::json!([{"checkpoint":"K3"}]);
        assert!(Run::parse(&v.to_string(), false).is_err());
        v["turns"][0]["decisions"] = serde_json::json!([]);
        v["turns"][0]["evidence"]["history_only_verified"] = false.into();
        assert!(Run::parse(&v.to_string(), false).is_err());
    }
    #[test]
    fn preview_links_to_receipt_without_advancing_memory() {
        let r = Run::parse(FIXED, false).unwrap();
        let (at, f) = r.confirmed(11).unwrap();
        assert_eq!(at, 14);
        assert_eq!(f.source, "bank-portfolio");
        assert_eq!(r.saved(11), 0);
        assert_eq!(r.saved(at), 1);
        assert!(r.confirmed(10).is_none());
        assert!(r.confirmed(20).is_none());
    }
    #[test]
    fn ambiguous_unverified_or_wrong_job_has_no_preview() {
        for k in [
            "job",
            "source",
            "writer",
            "turn",
            "layer",
            "receipt",
            "duplicate",
            "deny",
        ] {
            let mut v: Value = serde_json::from_str(FIXED).unwrap();
            let t = &mut v["turns"][0];
            match k {
                "receipt" => t["evidence"]["write_set_matches"] = false.into(),
                "duplicate" => {
                    let copy = t["created"][0].clone();
                    t["created"].as_array_mut().unwrap().push(copy);
                }
                "deny" => t["decisions"][10]["decision"] = "deny".into(),
                _ => t["created"][0][k] = "other".into(),
            }
            assert!(
                Run::parse(&v.to_string(), false)
                    .unwrap()
                    .confirmed(11)
                    .is_none(),
                "{k}"
            );
        }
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
    fn graph_covers_every_step_and_tracks_handoffs() {
        let r = Run::parse(SAMPLE, true).unwrap();
        assert_eq!(r.turns.len(), 2);
        let all: Vec<_> = r.turns.iter().flat_map(|t| t.start..=t.end).collect();
        assert_eq!(all, (0..r.events.len()).collect::<Vec<_>>());
        assert_eq!(r.events[r.turns[1].start].agent, "investments");
        assert_eq!(r.origin_step(r.anchor()), Some(r.turns[0].end - 1));
    }
    #[test]
    fn routing_is_optional_and_never_derived_from_a_reply() {
        let mut v: Value = serde_json::from_str(SAMPLE).unwrap();
        let turns = v["turns"].as_array_mut().unwrap();
        turns[0].as_object_mut().unwrap().remove("user_message");
        turns[1]["routing"] = serde_json::json!([
            {"stage":"route","target":"investments","explanation":"Обзор рынка"},
            {"stage":"answer","target":null,"rule":"combine"}
        ]);
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert!(r.turns[0].routing.is_empty());
        assert!(r.events[0].detail.is_empty());
        assert_eq!(r.turns[1].routing[0].explanation, "Обзор рынка");
        assert_eq!(r.turns[1].routing[1].rule, "combine");
    }
    #[test]
    fn demo_has_both_fixed_rules_and_a_verified_link() {
        let r = Run::parse(FIXED, true).unwrap();
        assert_eq!(r.model, "fixed");
        assert_eq!(r.turns[0].routing[0].rule, "default");
        assert_eq!(r.turns[1].routing[0].rule, "investments_keyword");
        assert_eq!(r.origin_step(r.anchor()), Some(14));
        assert_eq!(r.anchor(), 17);
        assert_eq!(r.events[20].reason, "appa_blocked");
    }
    #[test]
    fn provider_text_is_scoped_to_turn_and_decision() {
        let mut v: Value = serde_json::from_str(FIXED).unwrap();
        let t = &mut v["turns"][1];
        t["routing"][0]["provider"] =
            serde_json::json!({"model":"fixture","reasoning_content":"route-only"});
        t["access_providers"] = serde_json::json!([{"model":"fixture","reasoning_content":"access-only","reasoning_tokens":21}]);
        t["decisions"][0]["openappa"]["provider_ref"] = serde_json::json!(0);
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert!(r.turns[0].access.is_empty());
        let access = r.events[r.anchor()].access_ref.unwrap();
        let chosen = r.turns[1].access[access].as_ref().unwrap();
        assert_eq!(chosen.text, "access-only");
        assert_eq!(chosen.tokens, Some(21));
        assert_eq!(
            r.turns[1].routing[0].provider.as_ref().unwrap().text,
            "route-only"
        );
        assert!(r.turns[0].routing[0].provider.is_none());
        assert!(!r.events[r.anchor()].data.contains("access-only"));
    }
    #[test]
    fn partial_checks_do_not_invent_storage_and_replies() {
        let r = Run::parse(r#"{"settings":{"scope":"decision_check"},"turns":[{"decisions":[{"checkpoint":"K3"}]}]}"#,false).unwrap();
        assert_eq!(r.events.len(), 2);
        assert_eq!(r.turns[0].end, 1);
        assert_eq!(r.events[1].checkpoint, "K3");
    }
    #[test]
    fn invalid_input() {
        for s in ["null", "{}", "bad", r#"{"turns":[{}]}"#] {
            assert!(Run::parse(s, false).is_err())
        }
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;
    #[test]
    fn exact_messages_are_turn_local_and_operation_checked() {
        let mut v: Value = serde_json::from_str(FIXED).unwrap();
        let body = "Реши.\n\nJSON Schema: {}";
        v["turns"][1]["calls"] = serde_json::json!([{
            "id":0,"model":"test","attempt":1,"operation":"choose_memory_access",
            "messages":[{"role":"system","content":body},{"role":"user","content":"{}"}]
        }]);
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert_eq!(r.skills.len(), 4);
        let provider = Provider::parse(&serde_json::json!({"call_id":0})).unwrap();
        assert!(r.turns[0].call(&provider, "choose_memory_access").is_none());
        assert!(r.turns[1].call(&provider, "route_skill").is_none());
        let c = r.turns[1].call(&provider, "choose_memory_access").unwrap();
        assert_eq!(c.messages[0].content, body);
        v["turns"][1]["calls"][0]["id"] = 1.into();
        assert!(Run::parse(&v.to_string(), false).is_err());
    }
    #[test]
    fn old_file_does_not_inherit_skills_or_prompts() {
        let r = Run::parse(SAMPLE, true).unwrap();
        assert!(r.skills.is_empty());
        assert!(r.turns.iter().all(|t| t.calls.is_empty()));
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    #[test]
    fn tool_identity_is_local_to_a_decision_and_turn() {
        let mut v: Value = serde_json::from_str(FIXED).unwrap();
        v["turns"][0]["tools"].as_array_mut().unwrap().reverse();
        let r = Run::parse(&v.to_string(), false).unwrap();
        assert_eq!(r.events.iter().filter(|e| e.exchange.is_some()).count(), 8);
        for i in [5, 18] {
            let x = r.events[i].exchange.as_ref().unwrap();
            assert_eq!(x.tool, "get_portfolio");
            assert_eq!(x.result["companies"][0], "Северная энергия");
        }
        assert_eq!(
            r.events[4].exchange.as_ref().unwrap().arguments["limit"],
            100
        );
        assert!(r.events[17].exchange.is_none());
        assert_eq!(
            r.events[19].exchange.as_ref().unwrap().service,
            "financial-news"
        );
        assert_ne!(r.events[5].agent, r.events[18].agent);
    }
    #[test]
    fn invalid_or_duplicate_check_is_rejected() {
        for index in [0, 2, 900] {
            let mut v: Value = serde_json::from_str(FIXED).unwrap();
            v["turns"][0]["tools"][0]["decision"] = index.into();
            assert!(Run::parse(&v.to_string(), false).is_err());
        }
    }
}
