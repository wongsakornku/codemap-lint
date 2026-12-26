use axum::{routing::get, Router};

async fn health() -> &'static str {
    let x = Some(1);
    let y = Some(2);
    if let Some(_a) = x && let Some(_b) = y {
        let task = async || "ok";
        return task();
    }
    "ok"
}

pub fn router() -> Router {
    Router::new().route("/api/rs/health", get(health))
}
