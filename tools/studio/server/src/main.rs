mod live;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request},
    http::{Method, StatusCode},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::hash::{DefaultHasher, Hash, Hasher};
fn key(r: &Run) -> String {
    let mut h = DefaultHasher::new();
    serde_json::to_string(r).unwrap().hash(&mut h);
    format!("source-{:016x}", h.finish())
}
use std::{io::Read, path::PathBuf};
use studio_model::{FIXED, Run, SAMPLE};
use tower_http::services::ServeDir;
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files = std::env::args_os().skip(1);
    let mut runs = vec![];
    for file in files.by_ref().take(8) {
        let mut raw = String::new();
        let mut input = std::fs::File::open(&file)?.take(4_194_305);
        input.read_to_string(&mut raw)?;
        if raw.len() > 4_194_304 {
            return Err("Лимит файла 4 МиБ".into());
        }
        runs.push(Run::parse(&raw, false)?);
    }
    if files.next().is_some() {
        return Err("Укажите до 8 журналов".into());
    }
    if runs.is_empty() {
        runs.push(Run::parse(FIXED, true)?);
        runs.push(Run::parse(SAMPLE, true)?)
    }
    let dist = std::env::var_os("STUDIO_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist"));
    if !dist.join("app_bg.wasm").is_file() {
        return Err("Сначала соберите веб-клиент".into());
    }
    for r in &mut runs {
        r.key = key(r);
    }
    let hub = live::Studio::open(runs, std::env::var_os("STUDIO_DATA").map(PathBuf::from))?;
    let port = std::env::var("STUDIO_PORT")
        .unwrap_or("8787".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?.to_string();
    println!("Banking Lab · http://{addr}");
    let token = live::id();
    let access = token.clone();
    let state = hub.clone();
    let initial = hub.clone();
    let app = Router::new()
        .route(
            "/api/runs",
            get(move || async move { Json(initial.runs.lock().unwrap().clone()) }),
        )
        .route(
            "/api/session",
            get(move || async move {
                let missing = live::missing_settings();
                Json(serde_json::json!({"token":token,"real":missing.is_empty(),"missing":missing}))
            }),
        )
        .route("/api/live", get(live::follow))
        .route("/api/launch", post(live::launch))
        .route("/api/cancel/{id}", post(live::cancel))
        .with_state(state)
        .fallback_service(ServeDir::new(dist))
        .layer(DefaultBodyLimit::max(512 * 1024))
        .layer(from_fn(move |req: Request, next: Next| {
            let origin = format!("http://{addr}");
            let local = req
                .headers()
                .get("host")
                .is_some_and(|h| h == addr.as_str());
            let ok = req.method() == Method::GET
                || req.method() == Method::HEAD
                || (req
                    .headers()
                    .get("x-studio")
                    .is_some_and(|h| h == access.as_str())
                    && req
                        .headers()
                        .get("origin")
                        .is_some_and(|h| h == origin.as_str()));
            async move {
                if !local || !ok {
                    return StatusCode::FORBIDDEN.into_response();
                }
                let mut out: Response = next.run(req).await;
                for (key, value) in [
                    ("cache-control", "no-store"),
                    ("x-frame-options", "DENY"),
                    ("cross-origin-resource-policy", "same-origin"),
                    ("x-content-type-options", "nosniff"),
                ] {
                    out.headers_mut().insert(key, value.parse().unwrap());
                }
                out
            }
        }));

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            hub.stop(None);
        })
        .await?;
    Ok(())
}
