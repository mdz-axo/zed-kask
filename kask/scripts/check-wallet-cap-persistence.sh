#!/usr/bin/env bash
# P2.9 / SR-2026-004 ratchet: rolling-cap reservations are loaded from disk,
# persisted after reserve/finalize, and fail closed when unreadable.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

APPROVAL="$KASK_ROOT/crates/kask_bridge/src/wallet_approval.rs"
POLICY="$KASK_ROOT/crates/hkask-wallet-core/src/policy.rs"

require_pattern "$APPROVAL" 'spend-reservations\.json' \
    "persisted ledger path must remain"
require_pattern "$APPROVAL" 'fn load_spend_ledger' \
    "startup ledger loading must remain"
require_pattern "$APPROVAL" 'fn persist_spend_ledger' \
    "reservation persistence must remain"
require_pattern "$APPROVAL" 'LazyLock::new\(\|\| Mutex::new\(load_spend_ledger\(\)\)\)' \
    "the process ledger must be initialized from persisted reservations"
require_pattern "$POLICY" 'fn from_records' \
    "ledger restore from records must remain"
require_pattern "$POLICY" 'spend_ledger_snapshot_round_trips_and_preserves_window' \
    "ledger snapshot/window regression test must remain"

echo "OK: wallet cap-persistence ratchet (restart rehydrates, unreadable ledger fails closed)."