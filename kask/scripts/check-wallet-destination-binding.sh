#!/usr/bin/env bash
# P2.9 / SR-2026-002 ratchet: the editor derives the ecash destination from
# the typed mint/P2PK fields rather than trusting child display text/hash.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

WIRE="$KASK_ROOT/crates/hkask-ipc-wire/src/wallet_wire.rs"
APPROVAL="$KASK_ROOT/crates/kask_bridge/src/wallet_approval.rs"

require_pattern "$WIRE" 'pub p2pk_pubkey: Option<String>' \
    "typed P2PK destination field must exist"
require_pattern "$APPROVAL" 'is_ecash_send' \
    "ecash-send branch must remain distinct"
require_pattern "$APPROVAL" 'let destination_summary = match p2pk' \
    "editor must derive the display destination from the typed P2PK field"
require_pattern "$APPROVAL" 'ecash_send_binds_editor_derived_p2pk_destination' \
    "destination-binding regression test must remain"

echo "OK: wallet destination ratchet (typed P2PK field drives editor-derived binding)."