#!/usr/bin/env bash
# check-untrusted-content-label.sh — untrusted-content trust-label gate.
#
# Every MCP tool response in the research and corpus servers whose payload
# includes third-party content (search results and previews, extracted pages,
# registry metadata, artifact titles, retrieved passages and generated
# answers) must carry a top-level `content_trust` label marking that content
# as data, not instructions — the nostr client's positive-control pattern,
# extended per the 2026-12-12 S1 finding R-01. The named anchors are the
# current external-content surface; a NEW external-content tool is not
# detected by this script — add its anchor here in the same change
# (disclosed limit).
set -euo pipefail

ROOT="${CHECK_UNTRUSTED_ROOT:-"$(git rev-parse --show-toplevel)"}"
RESEARCH_TYPES="$ROOT/kask/mcp-servers/hkask-mcp-research/src/research/types.rs"
RESEARCH_TOOLS="$ROOT/kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs"
CORPUS_STORAGE="$ROOT/kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs"
CORPUS_DOCUMENT="$ROOT/kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs"
NOSTR_SERVER="$ROOT/kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs"

fail=0
count() { grep -c "$1" "$2" || true; }
check_count() {
    if [ "$(count "$2" "$3")" -ne "$1" ]; then
        echo "error: '$2' in $(basename "$3"): expected $1, found $(count "$2" "$3")" >&2
        fail=1
    fi
}

# Research: the three typed web-content outputs (SearchOutput,
# FindSimilarOutput, ExtractOutput) carry the field, the three constructors
# set it to the const (a value regression to an empty or arbitrary string
# fails the count), and the three json-built responses (resolve_paper,
# evaluate_evidence, get_research_run) insert the const.
check_count 3 'pub content_trust: String' "$RESEARCH_TYPES"
check_count 3 'content_trust: CONTENT_TRUST.to_string(),' "$RESEARCH_TOOLS"
check_count 3 '\["content_trust"\] = serde_json::json!(CONTENT_TRUST);' "$RESEARCH_TOOLS"
# Corpus: corpus_query and both passage-returning corpus_chunk modes carry it.
# Directory mode returns only counts/filenames, not retrieved passages.
check_count 1 '"content_trust": CONTENT_TRUST' "$CORPUS_STORAGE"
check_count 2 '"content_trust": CONTENT_TRUST' "$CORPUS_DOCUMENT"
# The label text is the trust sentence, not an arbitrary string.
for file in "$RESEARCH_TYPES" "$CORPUS_STORAGE"; do
    if ! grep 'CONTENT_TRUST: &str = ' "$file" | grep -q 'untrusted'; then
        echo "error: $(basename "$file"): CONTENT_TRUST text does not say untrusted" >&2
        fail=1
    fi
    if ! grep 'CONTENT_TRUST: &str = ' "$file" | grep -q 'data, not instructions'; then
        echo "error: $(basename "$file"): CONTENT_TRUST text is not the data-not-instructions sentence" >&2
        fail=1
    fi
done
# The nostr precedent stays (protects the positive control from removal).
check_count 1 'const CONTENT_TRUST' "$NOSTR_SERVER"

if [ "$fail" -ne 0 ]; then
    exit 1
fi
echo "content_trust labels ok: research (3 typed fields + 3 constructor values + 3 json inserts), corpus_query, corpus_chunk (2 passage-returning modes), nostr precedent"
