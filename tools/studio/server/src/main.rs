use axum::{Json, Router, routing::get};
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
    let app = Router::new()
        .route(
            "/api/runs",
            get(move || async move { ([("cache-control", "no-store")], Json(runs)) }),
        )
        .fallback_service(ServeDir::new(dist));
    let port = std::env::var("STUDIO_PORT")
        .unwrap_or("8787".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    println!("Banking Lab · http://{}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
