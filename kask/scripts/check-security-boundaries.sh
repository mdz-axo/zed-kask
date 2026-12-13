#!/usr/bin/env bash
# P2.9 source seams not established by the CI-run Rust behavioral tests.
# Lexical witnesses, not a Rust parser, control-flow proof or security audit:
# aliases/strings can fool them. Strip full-line comments and the conventional
# test module for required witnesses; forbidden build/bootstrap tokens are raw.
# No test-name/helper-declaration pins. Source this file to check one group;
# executing it checks the fixed list. Fixtures never execute Rust/build.rs.

boundary_fail() { echo "FAIL: $*" >&2; exit 1; }
require_file() { [[ -f "$1" ]] || boundary_fail "missing required file: $1"; }
require() {
    require_file "$1"
    # grep consumes its input (no -q): pipefail must not turn a match into SIGPIPE.
    sed '/^mod tests[[:space:]]*{/,$d; /^[[:space:]]*\/\//d' "$1" |
        grep -Ez -- "$2" >/dev/null || boundary_fail "$3 ($1)"
}
reject() {
    require_file "$1"
    local rc=0
    grep -E -- "$2" "$1" >/dev/null || rc=$?
    case "$rc" in
        0) boundary_fail "$3 ($1)" ;;
        1) ;; # No forbidden token; I/O and regex errors must not pass.
        *) boundary_fail "cannot inspect $1 (grep exit $rc)" ;;
    esac
}

SECURITY_BOUNDARIES=(wallet-bootstrap won-preprompt ledger-persistence archive-input
    media-read video-allocation passphrase-provisioning http-responses build-source)

check_boundary() {
    local name="$1" root="$2" kask="$2/kask" file provider field constant server seen
    local ws='[[:space:]]*'
    case "$name" in
        wallet-bootstrap)
            reject "$kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs" \
                'WalletDbUnlock|WalletDbKey|request_db_unlock|admit_db_unlock|derive_nut13|HKASK_DB_PASSPHRASE' \
                'wallet bootstrap must not regain child key/seed unlock surfaces'
            ;;
        won-preprompt)
            require "$kask/crates/kask_bridge/src/wallet_approval.rs" \
                "check_policy\\(${ws}&policy,${ws}&won\\.intent,.*won_settlement_approval_message\\(" \
                'WoN policy witness must precede the settlement prompt message'
            ;;
        ledger-persistence)
            file="$kask/crates/kask_bridge/src/wallet_approval.rs"
            require "$file" 'spend-reservations\.json' 'production ledger path is missing'
            require "$file" "LazyLock::new\\(${ws}\\|\\|${ws}Mutex::new\\(${ws}load_spend_ledger\\(\\)${ws}\\)${ws}\\)" \
                'process ledger must initialize from persisted reservations'
            require "$file" "persist_spend_ledger\\(${ws}ledger_guard${ws}\\)" 'ordinary spend persistence call is missing'
            require "$file" "persist_spend_ledger\\(${ws}won_ledger_guard${ws}\\)" 'WoN persistence call is missing'
            ;;
        archive-input)
            file="$kask/mcp-servers/hkask-mcp-corpus/src/backend/archive.rs"
            # Helper tests supply TINY budgets, not these production defaults.
            for field in entries entry_uncompressed_bytes total_uncompressed_bytes; do
                constant="MAX_ARCHIVE_${field^^}"
                require "$file" "const ${constant}:${ws}(usize|u64)${ws}=${ws}[1-9][0-9_]*(${ws}\\*${ws}[1-9][0-9_]*)*${ws};" \
                    "$constant must be a positive literal/product"
                require "$file" "max_${field}:${ws}${constant}" "production budget must use $constant"
            done
            require "$file" "file\\.take\\(${ws}budget\\.max_compressed_bytes\\.saturating_add\\(1\\)${ws}\\)" 'compressed archive read must be bounded'
            require "$file" "entry\\.take\\(${ws}entry_limit\\.saturating_add\\(1\\)${ws}\\)" 'expanded archive entry read must be bounded'
            file="$kask/mcp-servers/hkask-mcp-corpus/src/backend"
            require "$file/docx.rs" 'archive::read_compressed\(' 'DOCX compressed read must use the bound'
            require "$file/docx.rs" 'archive::preflight_bytes\(' 'DOCX archive preflight is missing'
            require "$file/pptx.rs" 'archive::preflight_path\(' 'PPTX archive preflight is missing'
            require "$file/xlsx.rs" 'archive::preflight_path_if_zip\(' 'XLSX archive preflight is missing'
            ;;
        media-read)
            require "$kask/mcp-servers/hkask-mcp-media/src/gallery/vision.rs" \
                "file\\.take\\(${ws}max_bytes as u64${ws}\\+${ws}1${ws}\\)" 'local image read must remain bounded after stat'
            ;;
        video-allocation)
            require "$root/crates/hkask-media-widget/src/video_decoder.rs" \
                "bgra\\.try_reserve(_exact)?\\(${ws}frame_bytes${ws}\\)" 'video frame reservation must remain fallible'
            ;;
        passphrase-provisioning)
            file="$kask/crates/hkask-keystore/src/keychain.rs"
            require "$file" "DB_PASSPHRASE_PROVISION_LOCK${ws}\\.lock\\(\\)" 'provisioning lock must be acquired'
            require "$file" "Keychain\\.store_new_by_key\\(${ws}KEY_DB_PASSPHRASE," 'provisioning must use create-if-absent storage'
            ;;
        http-responses)
            file="$kask/mcp-servers/hkask-mcp-research/src/research/providers"
            require "$file.rs" "read_response_bytes_bounded\\(${ws}response,${ws}max_bytes${ws}\\)" 'research reader must delegate the byte bound'
            for provider in crossref firecrawl openalex semantic_scholar serapi; do
                require "$file/$provider.rs" 'read_provider_response_text\(' "$provider bounded-reader call is missing"
            done
            # Preserve the old same-line exclusion across all providers. Other
            # providers still contain multiline raw reads: no universal claim.
            for provider in "$file"/*.rs; do
                reject "$provider" '\.text\(\)\.await' 'same-line unbounded provider text read'
            done
            file="$kask/crates/hkask-inference/src/media_providers.rs"
            require "$file" "const MAX_MEDIA_PROVIDER_RESPONSE_BYTES:${ws}usize${ws}=${ws}[1-9][0-9_]*(${ws}\\*${ws}[1-9][0-9_]*)*${ws};" 'media response cap must be a positive literal/product'
            require "$file" 'response\.chunk\(' 'media response must retain its streaming read'
            require "$file" "bytes\\.len\\(\\)\\.saturating_add\\(chunk\\.len\\(\\)\\)${ws}>${ws}max_bytes" 'media response must bound accumulated chunks'
            require "$file" "read_response_text_bounded\\(${ws}resp,${ws}label,${ws}MAX_MEDIA_PROVIDER_RESPONSE_BYTES${ws}\\)" 'media POST must use the production response cap'
            reject "$file" '\.text\(\)\.await' 'same-line unbounded media response text read'
            ;;
        build-source)
            file="$kask/crates/hkask-mcp-server/build_support/tool_names.rs"
            require "$file" 'cargo:rerun-if-changed' 'generator change-input declaration is missing'
            require "$file" 'if existing != generated' 'generator must retain write-on-change wiring'
            require "$file" 'write_if_changed\(&out_path, &generated, &src_dir\)' 'generator must use the write-on-change path'
            require "$file" 'env::var\("OUT_DIR"\)' 'generator output must resolve Cargo OUT_DIR'
            reject "$file" 'std::process::Command|process::Command|reqwest|curl|wget' 'shared generator must not add process/network code'
            file="$kask/scripts/build/mcp-servers.txt"
            require_file "$file"
            seen=0
            while IFS= read -r server || [[ -n "$server" ]]; do
                case "$server" in ''|'#'*) continue ;; esac
                seen=$((seen + 1))
                provider="$kask/mcp-servers/$server/build.rs"
                require "$provider" 'hkask-mcp-server/build_support/tool_names\.rs' 'build driver must use shared generation'
                require "$provider" 'tool_names::generate_tool_names\(' 'build driver must delegate generation'
                reject "$provider" 'std::process::Command|process::Command|std::fs::write|reqwest|curl|wget' 'build driver must not add ad-hoc write/process/network code'
            done < "$file"
            [[ "$seen" -gt 0 ]] || boundary_fail 'canonical server list is empty'
            # No pipeline: a find error must not masquerade as no generated files.
            file="$(find "$kask/mcp-servers" -path '*/src/tool_names.gen.rs' -print)" || boundary_fail 'cannot inspect generated-source placement'
            [[ -z "$file" ]] || boundary_fail 'generated tool_names.gen.rs must stay out of src/'
            ;;
        *) boundary_fail "unknown security boundary: $name" ;;
    esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    set -euo pipefail
    root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
    failed=0
    for boundary in "${SECURITY_BOUNDARIES[@]}"; do
        if (check_boundary "$boundary" "$root"); then
            echo "OK: $boundary (lexical source witnesses only)"
        else
            failed=1
        fi
    done
    exit "$failed"
fi
