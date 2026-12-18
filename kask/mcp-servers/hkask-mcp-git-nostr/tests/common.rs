// test-pattern: shared-fixture
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Shared test fixture for the Git-Nostr integration suites.
//!
//! Both the operation-lifecycle suite and the tool-contract suite need the
//! same engine and store wiring. The Rust book's `tests/common/mod.rs`
//! convention would avoid a zero-test binary, but this repository's
//! `check-no-mod-rs.sh` gate forbids `mod.rs`; `tests/common.rs` is the
//! accepted tradeoff, shared by both test crates.

use std::sync::Arc;

use hkask_mcp_git_nostr::engine::{Engine, RuntimeSettings};
use hkask_mcp_git_nostr::hosting::HostingSettings;
use hkask_mcp_git_nostr::nostr::Nostr;
use hkask_mcp_git_nostr::server::{GitNostrServer, OperationRunner};
use hkask_mcp_git_nostr::store::OperationStore;
use hkask_mcp_nostr_client::config::Config;
use hkask_mcp_nostr_client::server::NostrClientServer;
use hkask_types::WebID;

pub fn server() -> (GitNostrServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Arc::new(
        OperationStore::open(dir.path().join("operations.json")).expect("operation store"),
    );
    let client = Arc::new(NostrClientServer::new(
        WebID::new(),
        Arc::new(Config::from_values(None, None)),
    ));
    let engine = Arc::new(Engine::new(
        Nostr::new(client),
        store,
        RuntimeSettings {
            visibility: hkask_git_nostr::ConnectionVisibility::Private,
            visibility_label: "private".to_string(),
            hosting: HostingSettings::default(),
        },
    ));
    (
        GitNostrServer {
            webid: WebID::new(),
            runner: Arc::new(OperationRunner::new(engine)),
        },
        dir,
    )
}
