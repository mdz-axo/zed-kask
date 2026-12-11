#!/usr/bin/env bash
# Fixture support for the P2.9 security-ratchet selftests. This file is not a
# CI gate; it is sourced by each check-*-selftest.sh beside it.
set -uo pipefail

fixture_write() {
    local path="$1"
    mkdir -p "$(dirname "$path")"
    cat > "$path"
}

make_security_ratchet_fixture() {
    local root="$1"
    mkdir -p "$root"

    fixture_write "$root/kask/crates/kask_bridge/src/wallet_runtime.rs" <<'EOF'
pub fn verify_approval_receipt() {}
#[test]
fn keyed_approval_requires_mac_expiry_and_single_use() {}
#[test]
fn wallet_tool_call_requires_the_parent_grant() {}
EOF

    fixture_write "$root/kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs" <<'EOF'
pub fn proxy_only() {}
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-wallet/src/engine.rs" <<'EOF'
fn verify_approval_keyed() { verify_approval_receipt(); }
#[test]
fn keyed_approval_requires_mac_expiry_and_single_use() {}
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-wallet/tests/proxy.rs" <<'EOF'
#[test]
fn wallet_status_is_proxied_without_key_material() {}
EOF

    fixture_write "$root/kask/crates/hkask-ipc-wire/src/wallet_wire.rs" <<'EOF'
pub struct WalletSpendRequestWire {
    pub p2pk_pubkey: Option<String>,
}
EOF
    fixture_write "$root/kask/crates/kask_bridge/src/wallet_approval.rs" <<'EOF'
pub fn admit_spend() {
    let _ = is_ecash_send;
    let _ = wire.p2pk_pubkey;
    let destination_summary = match p2pk { _ => String::new() };
    let _ = destination_summary;
}
pub fn handle() {
    let _ = check_policy(&policy, &won.intent, now);
    let _ = WalletApprovalOperation::WonSettlementApprove;
    finalize_won_after_approval();
}
pub fn persistence() {
    let _ = "spend-reservations.json";
    let _ = load_spend_ledger();
    let _ = persist_spend_ledger();
    let _ = RollingSpendLedger::from_records(records);
}
static SPEND_LEDGER: LazyLock<Mutex<RollingSpendLedger>> =
    LazyLock::new(|| Mutex::new(load_spend_ledger()));
fn load_spend_ledger() {}
fn persist_spend_ledger() {}
#[test]
fn ecash_send_binds_editor_derived_p2pk_destination() {}
#[test]
fn won_finalization_enforces_spend_caps_and_reserves() {}
EOF
    fixture_write "$root/kask/crates/hkask-wallet-core/src/policy.rs" <<'EOF'
pub fn records() {}
pub fn from_records() {}
#[test]
fn spend_ledger_snapshot_round_trips_and_preserves_window() {}
EOF

    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/ocr/triage.rs" <<'EOF'
pub(crate) const MAX_TARGET_PAGES: usize = 512;
pub(crate) const MAX_TARGET_PAGE_RANGE_SPAN: usize = 512;
pub(crate) struct PageSelection;
pub(crate) enum TriageError { PageBudgetExceeded {} }
#[test]
fn target_page_count_and_range_span_fail_before_allocation() {}
#[test]
fn sparse_target_pages_do_not_expand_their_intervening_span() {}
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/ocr/decimation.rs" <<'EOF'
fn contiguous_runs() {}
fn render_run() {}
#[test]
fn sparse_indices_become_separate_render_runs() {}
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/backend/archive.rs" <<'EOF'
pub(super) const MAX_ARCHIVE_ENTRIES: usize = 4096;
pub(super) const MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;
fn preflight_reader() { entry.take(limit); }
#[test]
fn ordinary_archive_passes_the_budget() {}
#[test]
fn entry_count_is_rejected_before_expansion() {}
#[test]
fn high_compression_entry_is_rejected_by_expansion_budget() {}
#[test]
fn total_declared_expansion_is_rejected_before_parsing() {}
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/backend/docx.rs" <<'EOF'
fn parse() { preflight_bytes(); }
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/backend/pptx.rs" <<'EOF'
fn parse() { preflight_path(); }
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-corpus/src/backend/xlsx.rs" <<'EOF'
fn parse() { preflight_path_if_zip(); }
EOF

    fixture_write "$root/kask/crates/hkask-media/src/media_limits.rs" <<'EOF'
pub const MAX_VISION_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_VIDEO_FRAME_DIMENSION: u32 = 8192;
pub const MAX_VIDEO_FRAME_BYTES: usize = 512 * 1024 * 1024;
pub const YT_DLP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
pub const YT_DLP_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
EOF
    fixture_write "$root/kask/mcp-servers/hkask-mcp-media/src/gallery/vision.rs" <<'EOF'
fn load_image_as_png_base64() {
    let _ = MAX_VISION_IMAGE_BYTES;
    let _ = max_encoded_bytes;
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes);
}
#[test]
fn oversized_local_file_is_refused_by_byte_budget() {}
#[test]
fn oversized_data_uri_is_refused_before_base64_decode() {}
EOF
    fixture_write "$root/crates/hkask-media-widget/src/video_decoder.rs" <<'EOF'
fn validate_video_dimensions() {}
fn packed_frame_bytes() {}
fn scale_frame() { bgra.try_reserve_exact(frame_bytes); }
#[test]
fn video_dimensions_are_budgeted_before_allocation() {}
EOF
    fixture_write "$root/crates/hkask-media-widget/src/streaming.rs" <<'EOF'
fn run_bounded_command() { kill_on_drop(true); }
#[test]
fn yt_dlp_timeout_kills_the_child() {}
#[test]
fn yt_dlp_output_over_budget_is_refused() {}
EOF

    fixture_write "$root/kask/crates/hkask-keystore/src/keychain.rs" <<'EOF'
static DB_PASSPHRASE_PROVISION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn provision_db_passphrase_string() {
    let _ = DB_PASSPHRASE_PROVISION_LOCK.lock();
    Keychain.store_new_by_key(KEY_DB_PASSPHRASE, passphrase.as_bytes());
    let _ = resolve_db_passphrase_string();
}
#[test]
fn store_new_by_key_preserves_an_existing_secret() {}
#[test]
fn concurrent_first_run_provisioning_elects_one_stored_value() {}
EOF

    fixture_write "$root/kask/mcp-servers/hkask-mcp-research/src/research/providers.rs" <<'EOF'
pub(super) async fn read_provider_response_text_with_limit() {
    hkask_mcp_server::http_guard::read_response_bytes_bounded(response, max_bytes)
}
#[test]
fn provider_response_reader_bounds_the_body_before_parsing() {}
EOF
    for provider in crossref firecrawl openalex semantic_scholar serapi; do
        fixture_write "$root/kask/mcp-servers/hkask-mcp-research/src/research/providers/${provider}.rs" <<'EOF'
fn parse_provider() { let _ = read_provider_response_text; }
EOF
    done
    fixture_write "$root/kask/crates/hkask-inference/src/media_providers.rs" <<'EOF'
const MAX_MEDIA_PROVIDER_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
async fn read_response_text_bounded() { response.chunk().await; }
#[test]
fn provider_response_reader_rejects_an_oversized_body() {}
EOF

    # Build-code fixtures: the canonical server list and one shared generator.
    fixture_write "$root/kask/scripts/build/mcp-servers.txt" <<'EOF'
hkask-mcp-research
hkask-mcp-corpus
hkask-mcp-kata-kanban
hkask-mcp-curator
hkask-mcp-scenarios
hkask-mcp-media
hkask-mcp-experimentation
hkask-mcp-nostr-relay
hkask-mcp-nostr-client
hkask-mcp-nostr-blossom
hkask-mcp-wallet
EOF
    while IFS= read -r server; do
        case "$server" in ''|'#'*) continue ;; esac
        fixture_write "$root/kask/mcp-servers/$server/build.rs" <<'EOF'
#[path = "../../crates/hkask-mcp-server/build_support/tool_names.rs"]
mod tool_names;
fn main() { tool_names::generate_tool_names(); }
EOF
    done < "$root/kask/scripts/build/mcp-servers.txt"
    fixture_write "$root/kask/crates/hkask-mcp-server/build_support/tool_names.rs" <<'EOF'
use std::collections::BTreeSet;
pub fn scan_tool_fns() {}
pub fn write_if_changed() {
    println!("cargo:rerun-if-changed=src");
    let _ = std::env::var("OUT_DIR");
}
pub fn generate_tool_names() { let mut names = BTreeSet::new(); }
EOF
}

mutate_security_ratchet_fixture() {
    local mutation="$1"
    local root="$2"
    case "$mutation" in
        wallet_unlock_reintroduced)
            printf '\nWalletDbUnlock\n' >> "$root/kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs"
            ;;
        destination_child_asserted)
            sed -i 's/let destination_summary = match p2pk/let destination_summary = wire.destination_summary.clone()/' \
                "$root/kask/crates/kask_bridge/src/wallet_approval.rs"
            ;;
        won_policy_removed)
            sed -i 's/check_policy(&policy, &won.intent/let _ = (\&policy, \&won.intent/' \
                "$root/kask/crates/kask_bridge/src/wallet_approval.rs"
            ;;
        cap_persistence_removed)
            sed -i 's/LazyLock::new(|| Mutex::new(load_spend_ledger()))/LazyLock::new(|| Mutex::new(RollingSpendLedger::new()))/' \
                "$root/kask/crates/kask_bridge/src/wallet_approval.rs"
            ;;
        target_pages_zero)
            sed -i 's/MAX_TARGET_PAGES: usize = 512/MAX_TARGET_PAGES: usize = 0/' \
                "$root/kask/mcp-servers/hkask-mcp-corpus/src/ocr/triage.rs"
            ;;
        archive_entries_zero)
            sed -i 's/MAX_ARCHIVE_ENTRIES: usize = 4096/MAX_ARCHIVE_ENTRIES: usize = 0/' \
                "$root/kask/mcp-servers/hkask-mcp-corpus/src/backend/archive.rs"
            ;;
        media_budget_zero)
            sed -i 's/MAX_VISION_IMAGE_BYTES: usize = 20/MAX_VISION_IMAGE_BYTES: usize = 0/' \
                "$root/kask/crates/hkask-media/src/media_limits.rs"
            ;;
        video_budget_zero)
            sed -i 's/MAX_VIDEO_FRAME_DIMENSION: u32 = 8192/MAX_VIDEO_FRAME_DIMENSION: u32 = 0/' \
                "$root/kask/crates/hkask-media/src/media_limits.rs"
            ;;
        passphrase_overwrites_existing)
            sed -i 's/Keychain.store_new_by_key(KEY_DB_PASSPHRASE/Keychain.store_by_key(KEY_DB_PASSPHRASE/' \
                "$root/kask/crates/hkask-keystore/src/keychain.rs"
            ;;
        http_response_unbounded)
            printf '\nfn regression() { resp.text().await; }\n' >> \
                "$root/kask/mcp-servers/hkask-mcp-research/src/research/providers/firecrawl.rs"
            ;;
        build_codegen_replaced)
            sed -i 's#tool_names::generate_tool_names();#std::process::Command::new("curl");#' \
                "$root/kask/mcp-servers/hkask-mcp-corpus/build.rs"
            ;;
        *) echo "unknown mutation: $mutation" >&2; return 2 ;;
    esac
}

run_security_ratchet_selftest() {
    local gate="$1"
    local mutation="$2"
    local script_dir
    script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    RATCHET_FIXTURE="$(mktemp -d)"
    trap 'rm -rf "$RATCHET_FIXTURE"' EXIT

    make_security_ratchet_fixture "$RATCHET_FIXTURE"
    if ! REPO_ROOT="$RATCHET_FIXTURE" KASK_ROOT="$RATCHET_FIXTURE/kask" \
        bash "$script_dir/$gate" >"$RATCHET_FIXTURE/valid.out" 2>&1
    then
        echo "FAIL: $gate rejected its valid fixture" >&2
        cat "$RATCHET_FIXTURE/valid.out" >&2
        exit 1
    fi

    mutate_security_ratchet_fixture "$mutation" "$RATCHET_FIXTURE"
    if REPO_ROOT="$RATCHET_FIXTURE" KASK_ROOT="$RATCHET_FIXTURE/kask" \
        bash "$script_dir/$gate" >"$RATCHET_FIXTURE/mutant.out" 2>&1
    then
        echo "FAIL: $gate accepted the planted mutation ($mutation)" >&2
        cat "$RATCHET_FIXTURE/mutant.out" >&2
        exit 1
    fi
    if ! grep -q 'FAIL:' "$RATCHET_FIXTURE/mutant.out"; then
        echo "FAIL: $gate failed without a FAIL diagnostic ($mutation)" >&2
        cat "$RATCHET_FIXTURE/mutant.out" >&2
        exit 1
    fi
    echo "OK: $gate (valid fixture passes; $mutation refused)"
}