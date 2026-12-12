#!/usr/bin/env bash
# Lexical checker tests only: each group gets minimal source strings, never a
# compiled fake crate or an executed build script. Rust behavioral tests stay
# in kask/scripts/test. Each bad case starts from its group's valid inputs.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/check-security-boundaries.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
put() { mkdir -p "$(dirname "$1")"; printf '%s\n' "$2" > "$1"; }
valid() { (check_boundary "$group" "$root"); }
invalid() {
    local output rc
    if output="$( (check_boundary "$group" "$root") 2>&1)"; then
        boundary_fail "$group accepted invalid case: $1"
    else
        rc=$?
    fi
    [[ "$rc" == 1 && "$output" == *"FAIL: $1"* ]] || boundary_fail "$group wrong failure ($rc): $output"
}
bad() {
    local saved
    saved="$(cat "$1")"
    put "$1" "$2"
    invalid "$3"
    put "$1" "$saved"
}

for group in "${SECURITY_BOUNDARIES[@]}"; do
    root="$tmp/$group"
    kask="$root/kask"
    case "$group" in
        wallet-bootstrap)
            file="$kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs"
            put "$file" 'WalletServer::new_remote(ctx.webid, client, approval.clone());'
            valid
            for token in WalletDbUnlock WalletDbKey request_db_unlock admit_db_unlock derive_nut13 HKASK_DB_PASSPHRASE; do
                bad "$file" "$token" 'wallet bootstrap must not regain child key/seed unlock surfaces'
            done
            ;;
        won-preprompt)
            file="$kask/crates/kask_bridge/src/wallet_approval.rs"
            put "$file" 'ledger.check_policy(&policy, &won.intent, now)?;
let message = won_settlement_approval_message(&won);'
            valid
            bad "$file" 'let message = won_settlement_approval_message(&won);' 'WoN policy witness must precede the settlement prompt message'
            bad "$file" 'let message = won_settlement_approval_message(&won);
ledger.check_policy(&policy, &won.intent, now)?;' 'WoN policy witness must precede the settlement prompt message'
            # Supported multiline call; unrelated policy checks cannot satisfy it.
            put "$file" 'ledger.check_policy(
    &policy, &won.intent, now)?;
let message = won_settlement_approval_message(&won);'
            valid
            bad "$file" 'ledger.check_policy(&policy, &intent, now)?;
let message = won_settlement_approval_message(&won);' 'WoN policy witness must precede the settlement prompt message'
            ;;
        ledger-persistence)
            file="$kask/crates/kask_bridge/src/wallet_approval.rs"
            good='"spend-reservations.json";
LazyLock::new(|| Mutex::new(load_spend_ledger()));
persist_spend_ledger(ledger_guard)?;
persist_spend_ledger(won_ledger_guard)?;'
            put "$file" "$good"
            valid
            bad "$file" '"spend-reservations.json";
LazyLock::new(|| Mutex::new(RollingSpendLedger::new()));
persist_spend_ledger(ledger_guard)?;
persist_spend_ledger(won_ledger_guard)?;' 'process ledger must initialize from persisted reservations'
            bad "$file" 'LazyLock::new(|| Mutex::new(load_spend_ledger()));' 'production ledger path is missing'
            bad "$file" '"spend-reservations.json";
LazyLock::new(|| Mutex::new(load_spend_ledger()));
persist_spend_ledger(won_ledger_guard)?;' 'ordinary spend persistence call is missing'
            bad "$file" '"spend-reservations.json";
LazyLock::new(|| Mutex::new(load_spend_ledger()));
persist_spend_ledger(ledger_guard)?;' 'WoN persistence call is missing'
            ;;
        archive-input)
            file="$kask/mcp-servers/hkask-mcp-corpus/src/backend/archive.rs"
            budgets=''
            for field in entries entry_uncompressed_bytes total_uncompressed_bytes; do
                constant="MAX_ARCHIVE_${field^^}"
                budgets+="const $constant: u64 = 1_024 * 64; max_$field: $constant;"$'\n'
            done
            reads='file.take(budget.max_compressed_bytes.saturating_add(1));
entry.take(entry_limit.saturating_add(1));'
            put "$file" "$budgets$reads"
            backend="$(dirname "$file")"
            put "$backend/docx.rs" 'archive::read_compressed(path)?; archive::preflight_bytes(&bytes, path, "docx")?;'
            put "$backend/pptx.rs" 'archive::preflight_path(path, "pptx")?;'
            put "$backend/xlsx.rs" 'archive::preflight_path_if_zip(path, "xlsx")?;'
            valid
            for field in entries entry_uncompressed_bytes total_uncompressed_bytes; do
                constant="MAX_ARCHIVE_${field^^}"
                # Each invalid input retains every other valid default/read.
                declaration="const $constant: u64 = 1_024 * 64;"
                bad "$file" "${budgets/"$declaration"/"const $constant: u64 = 0;"}$reads" "$constant must be a positive literal/product"
                bad "$file" "${budgets/"$declaration"/"const $constant: u64 = 1 * 0;"}$reads" "$constant must be a positive literal/product"
                binding="max_$field: $constant;"
                bad "$file" "${budgets/"$binding"/"max_$field: 64;"}$reads" "production budget must use $constant"
            done
            bad "$file" "${budgets}entry.take(entry_limit.saturating_add(1));" 'compressed archive read must be bounded'
            bad "$file" "${budgets}file.take(budget.max_compressed_bytes.saturating_add(1));" 'expanded archive entry read must be bounded'
            bad "$backend/docx.rs" 'archive::preflight_bytes(&bytes, path, "docx")?;' 'DOCX compressed read must use the bound'
            bad "$backend/docx.rs" 'archive::read_compressed(path)?;' 'DOCX archive preflight is missing'
            bad "$backend/pptx.rs" 'PptxContainer::open(path)?;' 'PPTX archive preflight is missing'
            bad "$backend/xlsx.rs" 'open_workbook_auto(path)?;' 'XLSX archive preflight is missing'
            ;;
        media-read)
            file="$kask/mcp-servers/hkask-mcp-media/src/gallery/vision.rs"
            put "$file" 'file.take(max_bytes as u64 + 1).read_to_end(&mut bytes).await?;'
            valid
            bad "$file" 'file.read_to_end(&mut bytes).await?;' 'local image read must remain bounded after stat'
            bad "$file" '// file.take(max_bytes as u64 + 1)
mod tests { file.take(max_bytes as u64 + 1); }' 'local image read must remain bounded after stat'
            ;;
        video-allocation)
            file="$root/crates/hkask-media-widget/src/video_decoder.rs"
            put "$file" 'bgra.try_reserve_exact(frame_bytes)?;'
            valid
            bad "$file" 'bgra.reserve_exact(frame_bytes);' 'video frame reservation must remain fallible'
            put "$file" 'bgra.try_reserve(frame_bytes)?;'
            valid
            ;;
        passphrase-provisioning)
            file="$kask/crates/hkask-keystore/src/keychain.rs"
            put "$file" 'DB_PASSPHRASE_PROVISION_LOCK
    .lock();
Keychain.store_new_by_key(KEY_DB_PASSPHRASE, passphrase.as_bytes())?;'
            valid
            bad "$file" 'DB_PASSPHRASE_PROVISION_LOCK.lock();
Keychain.store_by_key(KEY_DB_PASSPHRASE, passphrase.as_bytes())?;' 'provisioning must use create-if-absent storage'
            bad "$file" 'static DB_PASSPHRASE_PROVISION_LOCK: Mutex<()> = Mutex::new(());
Keychain.store_new_by_key(KEY_DB_PASSPHRASE, passphrase.as_bytes())?;' 'provisioning lock must be acquired'
            ;;
        http-responses)
            providers="$kask/mcp-servers/hkask-mcp-research/src/research/providers"
            file="$providers.rs"
            put "$file" 'read_response_bytes_bounded(response, max_bytes).await?;'
            for provider in crossref firecrawl openalex semantic_scholar serapi; do
                put "$providers/$provider.rs" 'super::read_provider_response_text(resp, "provider").await?;'
            done
            media="$kask/crates/hkask-inference/src/media_providers.rs"
            cap='const MAX_MEDIA_PROVIDER_RESPONSE_BYTES: usize = 8 * 1024 * 1024;'
            stream='response.chunk().await?;
if bytes.len().saturating_add(chunk.len()) > max_bytes { return Err(error); }'
            post='read_response_text_bounded(resp, label, MAX_MEDIA_PROVIDER_RESPONSE_BYTES).await?;'
            put "$media" "$cap$stream$post"
            valid
            bad "$file" 'response.text().await?;' 'research reader must delegate the byte bound'
            for provider in crossref firecrawl openalex semantic_scholar serapi; do
                bad "$providers/$provider.rs" 'resp.text().await?;' "$provider bounded-reader call is missing"
            done
            # A new provider still receives the inherited same-line exclusion.
            put "$providers/new.rs" 'resp.text().await?;'
            invalid 'same-line unbounded provider text read'
            rm "$providers/new.rs"
            bad "$media" "const MAX_MEDIA_PROVIDER_RESPONSE_BYTES: usize = 0; $stream$post" 'media response cap must be a positive literal/product'
            bad "$media" "$cap$post" 'media response must retain its streaming read'
            bad "$media" "$cap response.chunk().await?; $post" 'media response must bound accumulated chunks'
            bad "$media" "$cap$stream" 'media POST must use the production response cap'
            bad "$media" "$cap$stream$post resp.text().await?;" 'same-line unbounded media response text read'
            ;;
        build-source)
            file="$kask/crates/hkask-mcp-server/build_support/tool_names.rs"
            generator='println!("cargo:rerun-if-changed=src");
if existing != generated { fs::write(out_path, generated)?; }
write_if_changed(&out_path, &generated, &src_dir);
let out_dir = env::var("OUT_DIR")?;'
            put "$file" "$generator"
            roster="$kask/scripts/build/mcp-servers.txt"
            put "$roster" 'hkask-mcp-corpus'
            driver="$kask/mcp-servers/hkask-mcp-corpus/build.rs"
            good='#[path = "../../crates/hkask-mcp-server/build_support/tool_names.rs"]
mod tool_names;
tool_names::generate_tool_names();'
            put "$driver" "$good"
            valid
            for token in 'std::process::Command::new("curl")' 'process::Command::new("helper")' reqwest curl wget; do
                bad "$file" "$generator $token;" 'shared generator must not add process/network code'
                bad "$driver" "$good $token;" 'build driver must not add ad-hoc write/process/network code'
            done
            bad "$driver" "$good std::fs::write(path, bytes);" 'build driver must not add ad-hoc write/process/network code'
            bad "$driver" 'tool_names::generate_tool_names();' 'build driver must use shared generation'
            bad "$driver" '#[path = "../../crates/hkask-mcp-server/build_support/tool_names.rs"]' 'build driver must delegate generation'
            bad "$file" '' 'generator change-input declaration is missing'
            bad "$file" 'println!("cargo:rerun-if-changed=src");' 'generator must retain write-on-change wiring'
            bad "$file" 'println!("cargo:rerun-if-changed=src"); if existing != generated {}' 'generator must use the write-on-change path'
            bad "$file" 'println!("cargo:rerun-if-changed=src"); if existing != generated {}
write_if_changed(&out_path, &generated, &src_dir);' 'generator output must resolve Cargo OUT_DIR'
            bad "$roster" '# empty roster' 'canonical server list is empty'
            put "$(dirname "$driver")/src/tool_names.gen.rs" 'pub const TOOL_NAMES: &[&str] = &[];'
            invalid 'generated tool_names.gen.rs must stay out of src/'
            rm "$(dirname "$driver")/src/tool_names.gen.rs"
            # A roster without a final newline is also a supported input.
            printf '%s' hkask-mcp-corpus > "$roster"
            valid
            ;;
        *) boundary_fail "no selftest for $group" ;;
    esac
    # Every group's first required file must fail closed when absent.
    saved="$(cat "$file")"
    rm "$file"
    invalid 'missing required file:'
    put "$file" "$saved"
    valid
    echo "OK: $group isolated lexical positive/negative controls"
done
