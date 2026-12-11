#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=security-ratchet-fixtures.sh
source "$HERE/security-ratchet-fixtures.sh"
run_security_ratchet_selftest check-wallet-destination-binding.sh destination_child_asserted