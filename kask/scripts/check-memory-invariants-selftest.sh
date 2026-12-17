#!/usr/bin/env bash
# CI wrapper: the memory-invariants gate passes a clean fixture and fails on
# each injected violation (raw SQL bypass, store-API bypass, valid_to, a store
# entry without canonical-key validation, a recall surface without the
# decay-clock reset, a widened confidence range, a broken tagging floor, a
# returning memory_links table, an untagged insert path, a missing is_tagged,
# and a retired ranking path).
set -euo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec bash "$KASK_ROOT/scripts/check-memory-invariants.sh" --selftest
