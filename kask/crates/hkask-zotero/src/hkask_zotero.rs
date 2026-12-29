#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! Deep domain crate for Zotero Local API v3 and Web API v3.
//!
//! Designed under Ousterhout's deep-module discipline (`DM-2`):
//! - 1 validated config struct (`ZoteroConfig`)
//! - 1 unified error enum (`ZoteroError`)
//! - 5 public operations on `ZoteroClient`:
//!   1. `search_items`
//!   2. `get_item_with_annotations`
//!   3. `sync_collection_delta`
//!   4. `export_citations`
//!   5. `publish_manifest_batch`

pub mod client;
pub mod manifest;
pub mod subscription;
pub mod types;

pub use client::ZoteroClient;
pub use manifest::{ManifestBuildSummary, build_zk_ref_open_manifest};
pub use subscription::{SubscriptionStore, validate_subscription_id};
pub use types::{
    CitationFormat, CorpusBinding, DeltaSyncResult, EndpointMode, ItemWithAnnotations,
    LibraryTarget, MAX_SYNC_PAGES, PublishItemPayload, PublishManifestRequest, PublishMode,
    PublishReport, SearchQuery, SearchResponse, ZoteroCollectionSummary, ZoteroConfig, ZoteroError,
    ZoteroItemSummary, ZoteroSubscription, validate_zotero_key,
};
