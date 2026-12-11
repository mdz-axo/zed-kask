#!/usr/bin/env bash
# P2.9 / SR-2026-009 ratchet: video dimensions are validated before scaler or
# frame allocation, and frame allocation is checked and fallible.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

LIMITS="$KASK_ROOT/crates/hkask-media/src/media_limits.rs"
DECODER="$REPO_ROOT/crates/hkask-media-widget/src/video_decoder.rs"

require_nonzero_constant "$LIMITS" 'MAX_VIDEO_FRAME_DIMENSION' 'u32'
require_nonzero_constant "$LIMITS" 'MAX_VIDEO_FRAME_BYTES' 'usize'
require_pattern "$DECODER" 'fn validate_video_dimensions' \
    "video dimension validation must remain"
require_pattern "$DECODER" 'fn packed_frame_bytes' \
    "checked frame-size computation must remain"
require_pattern "$DECODER" 'try_reserve_exact' \
    "frame allocation must be fallible"
require_pattern "$DECODER" 'video_dimensions_are_budgeted_before_allocation' \
    "dimension-budget regression test must remain"

echo "OK: video-dimension ratchet (oversized frames fail before allocation)."