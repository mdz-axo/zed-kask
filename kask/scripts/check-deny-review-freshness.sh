#!/usr/bin/env bash
# CI gate: every cargo-deny advisory ignore carries its own valid re-review
# date that is not past.
#
# The deny.toml ignore list records operator-accepted supply-chain risk with
# a scheduled re-review. An overdue date means the accepted risk has not
# been re-examined against the resolved graph (security-audit R-01, 2026-12-17:
# the 2026-11-04 review date passed while the zip 2.4.2 -> 2.6.1 version
# reference in the ignores went stale). Dates are bound per ignore entry:
# a current date in a block comment or on a different entry is not evidence
# for an entry that lacks its own date. Impossible calendar dates fail too.
#
# Exit codes: 0 = every re-review date is today or later; 1 = an overdue or
# missing date. Usage: bash kask/scripts/check-deny-review-freshness.sh
# Overrides: DENY_TOML, TODAY (YYYY-MM-DD, UTC).
# Selftest: bash kask/scripts/check-deny-review-freshness-selftest.sh

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DENY_TOML="${DENY_TOML:-$HERE/../deny.toml}"
TODAY="${TODAY:-$(date -u +%F)}"

[ -f "$DENY_TOML" ] || { echo "FAIL: deny.toml not found: $DENY_TOML" >&2; exit 1; }

# Entry lines are inline TOML tables. Comments are deliberately excluded:
# a block-level schedule cannot stand in for an entry's own date.
mapfile -t entries < <(
    sed -n '/^[[:space:]]*ignore[[:space:]]*=[[:space:]]*\[[[:space:]]*$/,/^[[:space:]]*\][[:space:]]*$/p' "$DENY_TOML" \
        | grep -E '^[[:space:]]*\{[^}]*\bid[[:space:]]*=' || true
)

if [ "${#entries[@]}" -eq 0 ]; then
    echo "FAIL: no cargo-deny advisory ignore entries found in $DENY_TOML" >&2
    exit 1
fi

today_normalized="$(date -u -d "$TODAY" '+%F' 2>/dev/null || true)"
if [ "$today_normalized" != "$TODAY" ]; then
    echo "FAIL: invalid TODAY date: $TODAY (expected a real YYYY-MM-DD date)" >&2
    exit 1
fi

fail=0
earliest=""
for entry in "${entries[@]}"; do
    advisory_id="$(printf '%s\n' "$entry" \
        | sed -nE 's/.*\bid[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p')"
    if [ -z "$advisory_id" ]; then
        echo "FAIL: cargo-deny ignore entry has no parseable advisory id: $entry" >&2
        fail=1
        continue
    fi

    mapfile -t dates < <(printf '%s\n' "$entry" \
        | grep -oiE 're-review[[:space:]]+[0-9]{4}-[0-9]{2}-[0-9]{2}' \
        | grep -oE '[0-9]{4}-[0-9]{2}-[0-9]{2}' || true)
    if [ "${#dates[@]}" -ne 1 ]; then
        echo "FAIL: $advisory_id must carry exactly one re-review YYYY-MM-DD date in its reason (found ${#dates[@]})" >&2
        fail=1
        continue
    fi

    date="${dates[0]}"
    normalized="$(date -u -d "$date" '+%F' 2>/dev/null || true)"
    if [ "$normalized" != "$date" ]; then
        echo "FAIL: $advisory_id has an impossible re-review date: $date" >&2
        fail=1
        continue
    fi
    if [[ "$date" < "$TODAY" ]]; then
        echo "FAIL: $advisory_id re-review is overdue: $date (today $TODAY)" >&2
        fail=1
        continue
    fi
    if [ -z "$earliest" ] || [[ "$date" < "$earliest" ]]; then
        earliest="$date"
    fi
done

[ "$fail" -eq 0 ] || exit 1
echo "[OK] ${#entries[@]} cargo-deny ignores each carry a current re-review date (earliest $earliest, today $TODAY)"
