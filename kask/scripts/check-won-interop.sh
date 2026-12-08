#!/usr/bin/env bash
# WoN interoperability gate: build/test both clients, generate and verify a
# scenario, run the real relay interop test and the wallet ApprovalPort suite,
# and verify the micro-NIP appendices. Fails on any skipped or failed step.
#
# Usage: bash kask/scripts/check-won-interop.sh <micro-nip.md> <output-dir>
set -euo pipefail

MICRO=${1:?usage: check-won-interop.sh <micro-nip.md> <output-dir>}
OUT=${2:?usage: check-won-interop.sh <micro-nip.md> <output-dir>}
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$ROOT"
mkdir -p "$OUT"

cargo test -p won-interop-a -p won-interop-b --offline
cargo run -p won-interop-a --offline --quiet -- generate "$OUT/scenario"
cargo run -p won-interop-a --offline --quiet -- verify "$OUT/scenario"
cargo run -p won-interop-b --offline --quiet -- verify "$OUT/scenario"

WON_INTEROP_DIR="$OUT/scenario" cargo test -p hkask-mcp-nostr-relay \
    --test won_interop --offline -- --nocapture | tee "$OUT/relay-test.log"
if grep -q 'skipping WoN relay interop' "$OUT/relay-test.log"; then
    echo "relay interop test was skipped" >&2
    exit 1
fi

cargo test -p hkask-mcp-wallet --test tool_behavior --test won_settlement --test won_settlement_tool --offline
cargo run -p won-interop-a --offline --quiet -- verify-micro-nip "$MICRO"

# Document checks: every fenced JSON block parses and prose stays <= 3000 words.
blocks=$(mktemp -d)
trap 'rm -rf "$blocks"' EXIT
awk '/^```json/{n++; f=1; next} /^```/{if(f){f=0}} f{print > ("'"$blocks"'/" n ".json")}' "$MICRO"
count=0
for block in "$blocks"/*.json; do
    [ -e "$block" ] || continue
    count=$((count + 1))
    jq empty "$block"
done
words=$(awk '/^```/{f=!f; next} !f{print}' "$MICRO" | wc -w)
[ "$words" -le 3000 ] || { echo "prose word count $words exceeds 3000" >&2; exit 1; }
if grep -q -i -E 'NIP-33|parameterized.replaceable|outcome-independent' "$MICRO"; then
    echo "stale terminology remains in $MICRO" >&2
    exit 1
fi
echo "WoN interop gate: $count JSON blocks, $words prose words, all checks passed"