#![forbid(unsafe_code)]
//! Thin deterministic transport layer for the `listening` skill.
//!
//! Rust owns only the I/O and security boundary that `lisp_eval` cannot cross:
//! SSRF-checked public-HTTPS fetching, `quick-xml` RSS/Atom parsing, and
//! keychain-backed raw JSON projection for GitHub and HuggingFace. All
//! filtering, lane classification, convergence thresholds, and scoring policy
//! live in adaptive `.lisp` forms under `.agents/skills/listening/filters/`.

pub mod error;
pub mod rss;
pub mod ssrf;
pub mod store;

pub use error::ListenError;
pub use rss::{AccessLabel, EvidenceItem, ParsedFeed, ParsedFeedItem, parse_feed_xml};
pub use ssrf::{FeedCacheEntry, FetchOutcome, fetch_public_https, validate_public_https_url};
pub use store::{
    LoadedListeningSession, load_latest_listening_items, stage_item_for_corpus, update_post_state,
};
