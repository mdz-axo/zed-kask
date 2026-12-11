#!/usr/bin/env bash
# P2.9 / SR-2026-013 ratchet: provider response bodies are read through
# bounded readers, never an unbounded `.text()`/`.bytes()` before parsing.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

PROVIDERS="$KASK_ROOT/mcp-servers/hkask-mcp-research/src/research/providers.rs"
MEDIA_PROVIDERS="$KASK_ROOT/crates/hkask-inference/src/media_providers.rs"

require_pattern "$PROVIDERS" 'read_provider_response_text_with_limit' \
    "shared research response bound must remain"
require_pattern "$PROVIDERS" 'read_response_bytes_bounded' \
    "research responses must use the HTTP guard"
require_pattern "$PROVIDERS" 'provider_response_reader_bounds_the_body_before_parsing' \
    "research bounded-response regression test must remain"
for provider in "$KASK_ROOT"/mcp-servers/hkask-mcp-research/src/research/providers/*.rs; do
    [[ -f "$provider" ]] || continue
    forbid_pattern "$provider" '\.text\(\)\.await' \
        "provider must not read an unbounded response body"
done

require_nonzero_constant "$MEDIA_PROVIDERS" 'MAX_MEDIA_PROVIDER_RESPONSE_BYTES' 'usize'
require_pattern "$MEDIA_PROVIDERS" 'fn read_response_text_bounded' \
    "media-provider bounded reader must remain"
require_pattern "$MEDIA_PROVIDERS" 'response\.chunk\(\)' \
    "media-provider response must be read in bounded chunks"
forbid_pattern "$MEDIA_PROVIDERS" '\.text\(\)\.await' \
    "media provider must not read an unbounded response body"
require_pattern "$MEDIA_PROVIDERS" 'provider_response_reader_rejects_an_oversized_body' \
    "media-provider bounded-response regression test must remain"

echo "OK: HTTP response-bounds ratchet (research and inference/media providers)."