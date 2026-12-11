#!/usr/bin/env bash
# CI wrapper: the R-02 dependency gate fails on the superseded pins and stale
# comment, and passes the supported security-fix pair.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec bash "$KASK_ROOT/scripts/check-nostr-dependency-support.sh" --selftest