//! Test helpers: local axum servers standing in for the portal and for Firecrawl.

use std::sync::Arc;

use axum::Router;
use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;

pub type Handler = Arc<dyn Fn(&str) -> (StatusCode, String) + Send + Sync>;

/// Serve `handler(path) -> (status, body)` on a free local port. The task ends with the test runtime.
pub async fn serve(handler: Handler) -> String {
    let app = Router::new().fallback(move |uri: Uri| {
        let h = handler.clone();
        async move {
            let (s, b) = h(uri.path());
            (s, [("content-type", "text/html; charset=utf-8")], b).into_response()
        }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

/// A portal server that renders the real synthetic pages, with an optional HTML rewrite per path.
pub async fn portal_server(rewrite: impl Fn(&str, String) -> String + Send + Sync + 'static) -> String {
    serve(Arc::new(move |path| match crate::portal::render(path) {
        Some(h) => (StatusCode::OK, rewrite(path, h)),
        None => (StatusCode::NOT_FOUND, "not found".into()),
    }))
    .await
}

