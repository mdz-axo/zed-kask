//! Bundled fixture pages, served to the engine over a fixed synthetic route.
//!
//! The engine is never given `file:` access: `murmur-fixture://bundled/…` resolves to
//! bytes compiled into the binary, so the page and its link target need no
//! network, credentials or working-directory files.

use std::borrow::Cow;

use wry::WebViewId;
use wry::http::header::{HeaderName, HeaderValue};
use wry::http::{Request, Response};

/// The synthetic scheme the engine is allowed to navigate.
pub const SCHEME: &str = "murmur-fixture";

/// The panel's start page.
pub const HOME: &str = "murmur-fixture://bundled/index.html";

const INDEX: &[u8] = include_bytes!("../fixtures/index.html");
const SECOND: &[u8] = include_bytes!("../fixtures/second.html");

/// True for the URIs the panel may navigate to: only its own synthetic route.
pub fn is_fixture_uri(url: &str) -> bool {
    url.starts_with(SCHEME) && url.as_bytes().get(SCHEME.len()) == Some(&b':')
}

/// Resolve one fixture request. The scheme, not a filesystem path, is the
/// authority: a path that is not one of the bundled pages is a 404.
pub fn serve(_webview: WebViewId<'_>, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let (status, content_type, body): (u16, &'static str, Cow<'static, [u8]>) =
        match request.uri().path() {
            "/index.html" => (200, "text/html; charset=utf-8", Cow::Borrowed(INDEX)),
            "/second.html" => (200, "text/html; charset=utf-8", Cow::Borrowed(SECOND)),
            _ => (
                404,
                "text/plain; charset=utf-8",
                Cow::Borrowed(NOT_FOUND.as_bytes()),
            ),
        };
    let mut response = Response::new(body);
    response.headers_mut().insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_static(content_type),
    );
    *response.status_mut() =
        wry::http::StatusCode::from_u16(status).unwrap_or(wry::http::StatusCode::NOT_FOUND);
    response
}

const NOT_FOUND: &str = "No such bundled page.";
