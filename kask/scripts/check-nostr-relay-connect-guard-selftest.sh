#!/usr/bin/env bash
# CI wrapper: the R-01 guarded-transport gate fails on direct constructors and
# unguarded Relay/Client builders, and passes the guarded forms.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec bash "$KASK_ROOT/scripts/check-nostr-relay-connect-guard.sh" --selftest