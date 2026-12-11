#!/usr/bin/env bash
# P2.9 / SR-2026-006 ratchet: target-page selectors have count/span budgets
# and the renderer never expands a sparse selection to a first-to-last range.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

TRIAGE="$KASK_ROOT/mcp-servers/hkask-mcp-corpus/src/ocr/triage.rs"
DECIMATION="$KASK_ROOT/mcp-servers/hkask-mcp-corpus/src/ocr/decimation.rs"

require_nonzero_constant "$TRIAGE" 'MAX_TARGET_PAGES' 'usize'
require_nonzero_constant "$TRIAGE" 'MAX_TARGET_PAGE_RANGE_SPAN' 'usize'
require_pattern "$TRIAGE" 'pub\(crate\) struct PageSelection' \
    "bounded PageSelection type must remain"
require_pattern "$TRIAGE" 'PageBudgetExceeded' \
    "typed over-budget error must remain"
require_pattern "$TRIAGE" 'target_page_count_and_range_span_fail_before_allocation' \
    "page-budget regression test must remain"
require_pattern "$TRIAGE" 'sparse_target_pages_do_not_expand_their_intervening_span' \
    "sparse-selection regression test must remain"
require_pattern "$DECIMATION" 'fn contiguous_runs' \
    "contiguous-run renderer must remain"
require_pattern "$DECIMATION" 'sparse_indices_become_separate_render_runs' \
    "contiguous-run regression test must remain"

echo "OK: target-page ratchet (bounded selection; sparse ranges stay sparse)."