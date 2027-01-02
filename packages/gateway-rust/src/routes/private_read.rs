//! Opt-in cache policy for routers that return private data on GET and HEAD.
use axum::{
    http::{HeaderValue, Method, header},
    response::Response,
};

pub(super) async fn prevent_storage(method: Method, mut response: Response) -> Response {
    if matches!(method, Method::GET | Method::HEAD) {
        // Preserve explicit policies, including the download contract's exact no-store.
        response
            .headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("private, no-store"));
    }
    response
}
