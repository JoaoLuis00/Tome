use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use chrono::Duration;
use serde_json::Value;
use tower::ServiceExt;

use crate::app::storage::Store;
use crate::market_data::MockProvider;

use super::AppState;

pub(super) fn test_state() -> AppState<MockProvider> {
    let store = Store::open_in_memory().expect("in-memory store");
    AppState::new(store, MockProvider::new(), Duration::seconds(60))
}

pub(super) async fn body_json(resp: Response) -> Value {
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }
}

pub(super) async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let builder = Request::builder().method(method).uri(uri);
    let req = match body {
        Some(v) => builder
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    (status, body_json(resp).await)
}

#[allow(dead_code)]
pub(super) async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    send_json(app, Method::GET, uri, None).await
}

#[allow(dead_code)]
pub(super) async fn post_json(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    send_json(app, Method::POST, uri, Some(body)).await
}

#[allow(dead_code)]
pub(super) async fn post_empty(app: &Router, uri: &str) -> (StatusCode, Value) {
    send_json(app, Method::POST, uri, None).await
}

#[allow(dead_code)]
pub(super) async fn put_json(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    send_json(app, Method::PUT, uri, Some(body)).await
}

#[allow(dead_code)]
pub(super) async fn patch_json(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    send_json(app, Method::PATCH, uri, Some(body)).await
}

#[allow(dead_code)]
pub(super) async fn delete_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    send_json(app, Method::DELETE, uri, None).await
}
