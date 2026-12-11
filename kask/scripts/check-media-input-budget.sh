#!/usr/bin/env bash
# P2.9 / SR-2026-008 ratchet: local images and data URIs are refused before
# allocation when they exceed the vision byte budget.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

LIMITS="$KASK_ROOT/crates/hkask-media/src/media_limits.rs"
VISION="$KASK_ROOT/mcp-servers/hkask-mcp-media/src/gallery/vision.rs"

require_nonzero_constant "$LIMITS" 'MAX_VISION_IMAGE_BYTES' 'usize'
require_pattern "$VISION" 'MAX_VISION_IMAGE_BYTES' \
    "vision loader must use the shared byte budget"
require_pattern "$VISION" 'max_encoded_bytes' \
    "data-URI encoded-length check must remain"
require_pattern "$VISION" '\.take\(' \
    "local image reads must be bounded"
require_pattern "$VISION" 'oversized_local_file_is_refused_by_byte_budget' \
    "local-file budget regression test must remain"
require_pattern "$VISION" 'oversized_data_uri_is_refused_before_base64_decode' \
    "data-URI budget regression test must remain"

echo "OK: media-input ratchet (local files and data URIs are pre-checked and bounded)."