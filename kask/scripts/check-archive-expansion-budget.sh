#!/usr/bin/env bash
# P2.9 / SR-2026-007 ratchet: Office ZIP containers are preflighted for entry
# count and declared/actual expansion before the third-party parsers run.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

ARCHIVE="$KASK_ROOT/mcp-servers/hkask-mcp-corpus/src/backend/archive.rs"

require_nonzero_constant "$ARCHIVE" 'MAX_ARCHIVE_ENTRIES' 'usize'
require_nonzero_constant "$ARCHIVE" 'MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES' 'u64'
require_nonzero_constant "$ARCHIVE" 'MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES' 'u64'
require_pattern "$ARCHIVE" 'fn preflight_reader' \
    "bounded archive reader must remain"
require_pattern "$ARCHIVE" '\.take\(' \
    "archive preflight must read through a bounded adapter"
require_pattern "$ARCHIVE" 'entry_count_is_rejected_before_expansion' \
    "entry-count regression test must remain"
require_pattern "$ARCHIVE" 'high_compression_entry_is_rejected_by_expansion_budget' \
    "high-compression regression test must remain"
require_pattern "$ARCHIVE" 'total_declared_expansion_is_rejected_before_parsing' \
    "total-expansion regression test must remain"
for backend in docx pptx xlsx; do
    require_pattern \
        "$KASK_ROOT/mcp-servers/hkask-mcp-corpus/src/backend/$backend.rs" \
        'preflight_' \
        "$backend backend must preflight archive expansion"
done

echo "OK: archive-expansion ratchet (entry/size budgets precede Office parsing)."