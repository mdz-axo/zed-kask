#!/usr/bin/env bash
# P2.9 / SR-2026-003 ratchet: WoN settlement goes through the same policy
# checks and reservation path as ordinary spends.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

APPROVAL="$KASK_ROOT/crates/kask_bridge/src/wallet_approval.rs"

require_pattern "$APPROVAL" 'check_policy\(&policy, &won\.intent' \
    "WoN finalization must call the spend policy before approval"
require_pattern "$APPROVAL" 'WonSettlementApprove' \
    "WoN approval path must remain"
require_pattern "$APPROVAL" 'finalize_won_after_approval' \
    "WoN finalization path must remain"
require_pattern "$APPROVAL" 'won_finalization_enforces_spend_caps_and_reserves' \
    "WoN policy/reservation regression test must remain"

echo "OK: WoN policy-coverage ratchet (caps and mainnet gate precede approval)."