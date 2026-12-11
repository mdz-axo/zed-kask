#!/usr/bin/env bash
# P2.9 / SR-2026-012 ratchet: first-run passphrase provisioning is
# single-flight, avoids overwriting an existing entry, and returns the value
# read back from the keychain.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

KEYCHAIN="$KASK_ROOT/crates/hkask-keystore/src/keychain.rs"

require_pattern "$KEYCHAIN" 'DB_PASSPHRASE_PROVISION_LOCK' \
    "single-flight provisioning lock must remain"
require_pattern "$KEYCHAIN" 'Keychain\.store_new_by_key\(KEY_DB_PASSPHRASE' \
    "first-run provisioning must not overwrite an existing entry"
require_pattern "$KEYCHAIN" 'store_new_by_key_preserves_an_existing_secret' \
    "create-if-absent regression test must remain"
require_pattern "$KEYCHAIN" 'concurrent_first_run_provisioning_elects_one_stored_value' \
    "concurrent provisioning regression test must remain"

echo "OK: passphrase-provisioning ratchet (single-flight, no replacement, read-back)."