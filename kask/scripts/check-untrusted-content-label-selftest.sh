#!/usr/bin/env bash
# Selftest for kask/scripts/check-untrusted-content-label.sh:
# verifies the gate passes the real tree and fails closed on planted
# violations (a removed struct field, removed corpus/chunk inserts, a removed
# nostr precedent const, a corrupted label sentence).
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
gate="$script_dir/check-untrusted-content-label.sh"
repo="$(git -C "$script_dir" rev-parse --show-toplevel)"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

fixture() {
    local root="$tmp/$1"
    mkdir -p "$root/kask/mcp-servers/hkask-mcp-research/src/research" \
        "$root/kask/mcp-servers/hkask-mcp-corpus/src/tools" \
        "$root/kask/mcp-servers/hkask-mcp-nostr-client/src"
    cp "$repo/kask/mcp-servers/hkask-mcp-research/src/research/types.rs" \
        "$root/kask/mcp-servers/hkask-mcp-research/src/research/types.rs"
    cp "$repo/kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs" \
        "$root/kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs"
    cp "$repo/kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs" \
        "$root/kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs"
    cp "$repo/kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs" \
        "$root/kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs"
    cp "$repo/kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs" \
        "$root/kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs"
}

# 1. Positive control: the real tree passes.
if ! CHECK_UNTRUSTED_ROOT="$repo" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: the real tree should pass" >&2
    exit 1
fi

# 2. Negative control: one struct field removed (fields 3 -> 2).
fixture neg_field
sed -i '0,/pub content_trust: String,/s///' \
    "$tmp/neg_field/kask/mcp-servers/hkask-mcp-research/src/research/types.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_field" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a removed struct field should fail" >&2
    exit 1
fi

# 3. Negative control: the corpus insert removed.
fixture neg_corpus
sed -i '\|"content_trust": CONTENT_TRUST,|d' \
    "$tmp/neg_corpus/kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_corpus" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a removed corpus insert should fail" >&2
    exit 1
fi

# 4. Negative control: the nostr precedent const removed.
fixture neg_nostr
sed -i '\|const CONTENT_TRUST|d' \
    "$tmp/neg_nostr/kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_nostr" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a removed nostr precedent should fail" >&2
    exit 1
fi

# 5. Negative control: the label sentence corrupted (drops the trust line).
fixture neg_text
sed -i 's/are untrusted third-party text/are text/' \
    "$tmp/neg_text/kask/mcp-servers/hkask-mcp-research/src/research/types.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_text" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a corrupted label sentence should fail" >&2
    exit 1
fi

# 6. Negative control: a constructor's label value corrupted (const -> empty).
fixture neg_value
sed -i '0,/content_trust: CONTENT_TRUST.to_string(),/s//content_trust: String::new(),/' \
    "$tmp/neg_value/kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_value" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a corrupted constructor value should fail" >&2
    exit 1
fi

# 7. Negative control: the get_research_run manifest insert removed.
fixture neg_manifest
sed -i '\|manifest\["content_trust"\] = serde_json::json!(CONTENT_TRUST);|d' \
    "$tmp/neg_manifest/kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_manifest" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a removed manifest insert should fail" >&2
    exit 1
fi

# 8. Negative control: one chunk-response label removed (two -> one).
fixture neg_chunk
sed -i '0,/"content_trust": CONTENT_TRUST,/s///' \
    "$tmp/neg_chunk/kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs"
if CHECK_UNTRUSTED_ROOT="$tmp/neg_chunk" bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: a removed chunk-response label should fail" >&2
    exit 1
fi

echo "PASS: check-untrusted-content-label.sh (positive + 7 negative controls)"
