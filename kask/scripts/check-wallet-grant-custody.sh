#!/usr/bin/env bash
# P2.9 / SR-2026-001 ratchet: the wallet child is a thin proxy and never
# receives the spend-capable seed or SQLCipher passphrase. The editor-hosted
# runtime owns custody and verifies approval receipts.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-lib.sh
source "$HERE/security-ratchet-lib.sh"
security_ratchet_roots

RUNTIME="$KASK_ROOT/crates/kask_bridge/src/wallet_runtime.rs"
CHILD="$KASK_ROOT/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs"
ENGINE="$KASK_ROOT/mcp-servers/hkask-mcp-wallet/src/engine.rs"
PROXY_TEST="$KASK_ROOT/mcp-servers/hkask-mcp-wallet/tests/proxy.rs"

require_pattern "$RUNTIME" 'wallet_tool_call_requires_the_parent_grant' \
    "parent-grant regression test must remain"
require_pattern "$ENGINE" 'verify_approval_receipt' \
    "editor-hosted engine must verify approval receipts"
require_pattern "$ENGINE" 'keyed_approval_requires_mac_expiry_and_single_use' \
    "MAC/expiry/single-use regression test must remain"
require_pattern "$PROXY_TEST" 'wallet_status_is_proxied_without_key_material' \
    "proxy key-material regression test must remain"
forbid_pattern \
    "$CHILD" \
    'WalletDbUnlock|WalletDbKey|request_db_unlock|admit_db_unlock|derive_nut13|HKASK_DB_PASSPHRASE' \
    "wallet child must not contain key/seed unlock surfaces"

echo "OK: wallet custody ratchet (editor-hosted runtime; child remains a proxy)."