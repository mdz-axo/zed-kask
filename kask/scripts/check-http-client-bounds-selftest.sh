#!/usr/bin/env bash
# CI wrapper: the HTTP client bounds ratchet fails on unbounded reqwest builders
# and unbounded .text()/.json().await reads, and passes bounded forms.
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec bash "$KASK_ROOT/scripts/check-http-client-bounds.sh" --selftest
