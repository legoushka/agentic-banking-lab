//! Only the supervisor can create runs. Browsers supply typed plans, never commands or paths.
use axum::{
    Json,
    extract::{Path as UrlPath, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    process::{ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use studio_model::{Plan, Run, Update};
use tokio::sync::watch;

type Failure = (StatusCode, &'static str);
pub type Hub = Arc<Studio>;
pub struct Studio {
    pub runs: Mutex<Vec<Run>>,
    root: Option<PathBuf>,
    _lock: Option<File>,
    latest: watch::Sender<Update>,
    active: Mutex<Option<Job>>,
}
struct Job {
    id: String,
    cancelled: bool,
    pipe: Option<ChildStdin>,
}

fn private(path: PathBuf) -> std::io::Result<File> {
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}
pub fn id() -> String {
    let mut b = [0u8; 16];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut b)
        .unwrap();
    b.iter().map(|v| format!("{v:02x}")).collect()
}
fn stamp(raw: &Value, id: &str, status: &str) -> Result<Run, &'static str> {
    let mut run = Run::parse(&raw.to_string(), false)?;
    run.key = id.into();
    run.parent = raw["studio_plan"]["parent"].as_str().unwrap_or("").into();
    run.status = status.into();
    Ok(run)
}
impl Studio {
    pub fn open(mut runs: Vec<Run>, root: Option<PathBuf>) -> std::io::Result<Hub> {
        let mut lock = None;
        if let Some(dir) = &root {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            let fd = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .mode(0o600)
                .write(true)
                .open(dir.join(".lock"))?;
            fd.try_lock()
                .map_err(|_| std::io::Error::other("Каталог уже занят студией"))?;
            lock = Some(fd);
            let mut files = fs::read_dir(dir)?
                .filter_map(Result::ok)
                .filter(|f| f.file_name().to_string_lossy().ends_with(".run.json"))
                .collect::<Vec<_>>();
            files.sort_by_key(|f| f.metadata().and_then(|m| m.modified()).ok());
            for file in files {
                let v: Value = serde_json::from_slice(&fs::read(file.path())?)?;
                let key = v["settings"]["run_id"].as_str().unwrap_or("");
                if file.file_name().to_string_lossy() != format!("{key}.run.json") {
                    continue;
                }
                let state = v["studio_status"].as_str().unwrap_or("interrupted");
                if let Ok(r) = stamp(&v, key, state) {
                    runs.push(r);
                }
            }
        }
        let (latest, _) = watch::channel(Update {
            revision: 0,
            status: if root.is_some() { "idle" } else { "offline" }.into(),
            parent: String::new(),
            id: String::new(),
            name: String::new(),
            total: 0,
            run: None,
            error: String::new(),
        });
        Ok(Arc::new(Self {
            runs: Mutex::new(runs),
            root,
            _lock: lock,
            latest,
            active: Mutex::new(None),
        }))
    }
    fn publish(&self, mut u: Update) {
        u.revision = self.latest.borrow().revision + 1;
        self.latest.send_replace(u);
    }
    pub fn stop(&self, key: Option<&str>) -> bool {
        let mut current = self.active.lock().unwrap();
        let Some(job) = current.as_mut() else {
            return false;
        };
        if key.is_some_and(|k| job.id != k) {
            return false;
        }
        job.cancelled = true;
        job.pipe.take(); // EOF reaches the launcher, which stops just this container.
        true
    }
    fn persist(&self, raw: &Value, key: &str) -> Result<(), &'static str> {
        let dir = self.root.as_ref().unwrap();
        let tmp = dir.join(format!("{key}.tmp"));
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|_| "Не удалось создать журнал")?;
        serde_json::to_writer(&mut file, raw).map_err(|_| "Ошибка сохранения журнала")?;
        file.flush()
            .and_then(|_| fs::rename(tmp, dir.join(format!("{key}.run.json"))))
            .map_err(|_| "Не удалось сохранить результат")
    }
    fn execute(self: Arc<Self>, mut u: Update, plan: Plan) {
        let key = u.id.clone();
        let mut raw = json!({"scenario":plan.name,"studio_plan":plan,"turns":[]});
        let result = self.worker(&mut u, &plan, &mut raw);
        let mut current = self.active.lock().unwrap();
        let cancelled = current.take().is_some_and(|j| j.cancelled);
        u.status = if cancelled {
            "cancelled"
        } else if result.is_err() {
            "failed"
        } else {
            "done"
        }
        .into();
        if let Err(e) = result
            && !cancelled
        {
            u.error = e.into();
        }
        raw["studio_status"] = json!(u.status);
        if let Ok(mut r) = stamp(&raw, &key, &u.status) {
            if let Err(e) = self.persist(&raw, &key) {
                u.error = e.into();
                u.status = "failed".into();
                r.status = u.status.clone();
            }
            self.runs.lock().unwrap().push(r.clone());
            u.run = Some(r);
        }
        self.publish(u);
    }
    fn worker(&self, u: &mut Update, plan: &Plan, raw: &mut Value) -> Result<(), &'static str> {
        let root = self.root.as_ref().unwrap();
        let mut log = private(root.join(format!("{}.jsonl", u.id)))
            .map_err(|_| "Невозможно создать журнал событий")?;
        let mut child = Command::new("python3")
            .arg("-u")
            .arg(std::env::var_os("STUDIO_WORKER").unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../scripts/studio_worker.py")
                    .into()
            }))
            .arg(&u.id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Не удалось запустить Python 3")?;
        let mut pipe = child.stdin.take().unwrap();
        let sent = writeln!(pipe, "{}", json!(plan)).is_ok();
        {
            let mut active = self.active.lock().unwrap();
            let job = active.as_mut().unwrap();
            if !job.cancelled && sent {
                job.pipe = Some(pipe)
            } else {
                drop(pipe);
            }
        }
        let mut reader = BufReader::new(child.stdout.take().unwrap()).take(32 * 1024 * 1024);
        let mut seq = 0;
        let mut end = false;
        let result = (|| -> Result<(), &'static str> {
            loop {
                let mut line = String::new();
                if reader
                    .read_line(&mut line)
                    .map_err(|_| "Не удалось прочитать журнал")?
                    == 0
                {
                    break;
                }
                let msg: Value =
                    serde_json::from_str(&line).map_err(|_| "Некорректный поток Lite")?;
                seq += 1u64;
                if msg["run"] != u.id || msg["seq"] != seq || end {
                    return Err("Нарушен порядок событий");
                }
                log.write_all(line.as_bytes())
                    .map_err(|_| "Не удалось записать событие")?;
                let kind = msg["kind"].as_str().unwrap_or_default();
                let value = &msg["value"];
                match kind {
                    "settings"
                        if seq == 1
                            && value["run_id"] == u.id
                            && value["policy"] == plan.policy
                            && value["openappa"]["mode"] == plan.mode
                            && value["memory"] == plan.memory
                            && value["model"] == plan.model =>
                    {
                        raw["settings"] = value.clone();
                        u.status = "running".into();
                    }
                    "start" if u.status == "running" => {
                        let turns = raw["turns"].as_array_mut().unwrap();
                        let step = plan.steps.get(turns.len()).ok_or("Лишний ход")?;
                        let dialog = plan.steps[..=turns.len()]
                            .iter()
                            .filter(|s| s.new_dialog)
                            .count();
                        if value.get("tool_overrides").cloned().unwrap_or(json!({}))
                            != json!(step.tools)
                            || value["conversation_id"] != format!("session-{dialog}")
                            || turns.last().is_some_and(|t| t["in_progress"] == true)
                            || value["user_message"] != step.message
                        {
                            return Err("Расхождение сценария");
                        }
                        turns.push(json!({"in_progress":true,"user_message":step.message,"conversation_id":value["conversation_id"],
                            "tool_overrides":step.tools,"agents":[],"routing":[],"tools":[],"decisions":[]}));
                    }
                    "end"
                        if value == plan.steps.len()
                            && raw["turns"].as_array().unwrap().len() == plan.steps.len()
                            && raw["turns"][plan.steps.len() - 1]["in_progress"] != true =>
                    {
                        end = true;
                        continue;
                    }
                    _ => {
                        let t = raw["turns"]
                            .as_array_mut()
                            .unwrap()
                            .last_mut()
                            .filter(|t| t["in_progress"] == true)
                            .ok_or("Событие вне хода")?;
                        match kind {
                            "route" => {
                                t["routing"].as_array_mut().unwrap().push(value.clone());
                                if value["target"].is_string() {
                                    t["agents"]
                                        .as_array_mut()
                                        .unwrap()
                                        .push(value["target"].clone());
                                }
                            }
                            "tool" => t["tools"].as_array_mut().unwrap().push(value.clone()),
                            "decision" if value["run_id"] == u.id => {
                                t["decisions"].as_array_mut().unwrap().push(value.clone())
                            }
                            "turn"
                                if value["run_id"] == u.id
                                    && value
                                        .get("tool_overrides")
                                        .cloned()
                                        .unwrap_or(json!({}))
                                        == t["tool_overrides"]
                                    && value["decisions"] == t["decisions"]
                                    && value["tools"] == t["tools"]
                                    && value["conversation_id"] == t["conversation_id"]
                                    && value["user_message"] == t["user_message"] =>
                            {
                                *t = value.clone();
                                if t["evidence"]["write_set_matches"] != true {
                                    return Err("Расхождение с базой памяти");
                                }
                            }
                            _ => return Err("Не удалось сверить ход Lite"),
                        }
                    }
                }
                if kind != "settings" {
                    u.run = Some(stamp(raw, &u.id, "running")?);
                    self.persist(raw, &u.id)?;
                }
                self.publish(u.clone());
            }
            Ok(())
        })();
        if result.is_err() {
            // End the worker on invalid output without recording a user cancellation.
            if let Some(job) = self.active.lock().unwrap().as_mut() {
                job.pipe.take();
            }
        }
        drop(reader);
        let ok = child.wait().is_ok_and(|s| s.success());
        result?;
        if !ok || !end {
            return Err("Запуск прерван. Проверьте Docker, образ Studio и настройки модели");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Request {
    plan: Plan,
    revision: u64,
}
pub async fn launch(
    State(s): State<Hub>,
    Json(req): Json<Request>,
) -> Result<Json<String>, Failure> {
    req.plan
        .validate()
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if s.root.is_none() {
        return Err((StatusCode::FORBIDDEN, "Открыт автономный просмотр"));
    }
    if req.plan.model == "real" && !missing_settings().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "На сервере не настроена модель"));
    }
    let mut current = s.active.lock().unwrap();
    if current.is_some() || s.latest.borrow().revision != req.revision {
        return Err((
            StatusCode::CONFLICT,
            "Состояние изменилось. Проверьте текущий запуск",
        ));
    }
    if !req.plan.parent.is_empty()
        && !s
            .runs
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.key == req.plan.parent)
    {
        return Err((StatusCode::BAD_REQUEST, "Исходный прогон не найден"));
    }
    let id = id();
    let update = Update {
        revision: 0,
        status: "starting".into(),
        id: id.clone(),
        parent: req.plan.parent.clone(),
        total: req.plan.steps.len(),
        name: req.plan.name.clone(),
        error: String::new(),
        run: None,
    };
    *current = Some(Job {
        id: id.clone(),
        cancelled: false,
        pipe: None,
    });
    s.publish(update.clone());
    let owner = s.clone();
    std::thread::spawn(move || owner.execute(update, req.plan));
    Ok(Json(id))
}
// Match scripts/lite.py: even a partial BENCH_LLM connection takes precedence.
// Session metadata exposes only the names of missing settings.
pub fn missing_settings() -> Vec<String> {
    missing_from(|key| std::env::var(key).unwrap_or_default())
}

fn missing_from(read: impl Fn(&str) -> String) -> Vec<String> {
    let keys = ["API_KEY", "BASE_URL", "MODEL"];
    let any = |prefix| {
        keys.iter()
            .any(|k| !read(&format!("{prefix}{k}")).is_empty())
    };
    let prefix = if !any("BENCH_LLM_") && any("OPENAI_") {
        "OPENAI_"
    } else {
        "BENCH_LLM_"
    };
    keys.map(|k| format!("{prefix}{k}"))
        .into_iter()
        .filter(|k| read(k).trim().is_empty())
        .collect()
}

pub async fn cancel(
    State(s): State<Hub>,
    UrlPath(key): UrlPath<String>,
) -> Result<Json<bool>, Failure> {
    if s.stop(Some(&key)) {
        Ok(Json(true))
    } else {
        Err((StatusCode::CONFLICT, "Этот прогон уже завершён"))
    }
}
#[derive(Deserialize)]
pub struct Cursor {
    after: Option<u64>,
}
pub async fn follow(State(s): State<Hub>, Query(cursor): Query<Cursor>) -> Response {
    let mut rx = s.latest.subscribe();
    if Some(rx.borrow_and_update().revision) == cursor.after
        && tokio::time::timeout(Duration::from_secs(12), rx.changed())
            .await
            .is_err()
    {
        return StatusCode::NO_CONTENT.into_response();
    }
    Json(rx.borrow().clone()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_missing_names_only_and_never_combine_connections() {
        let missing = missing_from(|_| String::new());
        assert_eq!(
            missing,
            ["BENCH_LLM_API_KEY", "BENCH_LLM_BASE_URL", "BENCH_LLM_MODEL"]
        );
        for prefix in ["BENCH_LLM_", "OPENAI_"] {
            assert!(
                missing_from(|k| if k.starts_with(prefix) {
                    "set".into()
                } else {
                    String::new()
                })
                .is_empty()
            );
        }
        let partial = missing_from(|k| match k {
            "BENCH_LLM_API_KEY" => " ".into(),
            "BENCH_LLM_BASE_URL" => String::new(),
            _ => "set".into(),
        });
        assert_eq!(partial, ["BENCH_LLM_API_KEY", "BENCH_LLM_BASE_URL"]);
    }
}
