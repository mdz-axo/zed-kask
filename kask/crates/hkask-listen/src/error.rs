use thiserror::Error;

#[derive(Debug, Error)]
pub enum ListenError {
    #[error("unsafe URL `{url}`: {reason}")]
    UnsafeUrl { url: String, reason: String },

    #[error("HTTP error for `{url}`: {message}")]
    Http { url: String, message: String },

    #[error("response body for `{url}` exceeded {max_bytes} bytes")]
    BodyTooLarge { url: String, max_bytes: usize },

    #[error("XML parse error: {0}")]
    Xml(String),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}
