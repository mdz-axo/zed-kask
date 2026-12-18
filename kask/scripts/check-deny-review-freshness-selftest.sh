#!/usr/bin/env bash
# Selftest: check-deny-review-freshness.sh fails on an overdue or missing
# re-review date and passes a current one.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
gate="$here/check-deny-review-freshness.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

run_gate() {
    DENY_TOML="$tmp/deny.toml" TODAY="2026-12-17" bash "$gate" >/dev/null 2>&1
}

expect_fail() {
    if run_gate; then
        echo "FAIL: gate PASSED $1 — the gate is broken." >&2
        exit 1
    fi
}

expect_pass() {
    if ! run_gate; then
        echo "FAIL: gate FAILED $1 — the gate is broken." >&2
        exit 1
    fi
}

printf 'ignore = [\n  { id = "X", reason = "reviewed — re-review 2026-11-04." },\n]\n' > "$tmp/deny.toml"
expect_fail "an overdue re-review date"

printf 'ignore = [\n  { id = "X", reason = "reviewed — re-review 2027-03-17." },\n]\n' > "$tmp/deny.toml"
expect_pass "a future re-review date"

printf 'ignore = [\n  { id = "X", reason = "no schedule here" },\n]\n' > "$tmp/deny.toml"
expect_fail "a missing re-review date"

# A date on another entry or in a block comment is not this entry's date.
printf '# block schedule — re-review 2099-01-01\nignore = [\n  { id = "X", reason = "no schedule here" },\n  { id = "Y", reason = "re-review 2027-03-17." },\n]\n' > "$tmp/deny.toml"
expect_fail "a date borrowed from a comment or another entry"

printf 'ignore = [\n  { id = "X", reason = "re-review 2027-03-17." },\n  { id = "Y", reason = "re-review 2026-11-04." },\n]\n' > "$tmp/deny.toml"
expect_fail "one overdue entry beside a current entry"

printf 'ignore = [\n  { id = "X", reason = "re-review 2027-02-30." },\n]\n' > "$tmp/deny.toml"
expect_fail "an impossible calendar date"

printf 'ignore = [\n  { id = "X", reason = "re-review 2027-03-17." },\n  { id = "Y", reason = "re-review 2027-04-01." },\n]\n' > "$tmp/deny.toml"
expect_pass "two entries each carrying a current date"

if ! bash "$gate" >/dev/null 2>&1; then
    echo "FAIL: gate FAILED the real deny.toml — output follows." >&2
    bash "$gate" || true
    exit 1
fi

echo "OK: check-deny-review-freshness.sh fails overdue/missing dates and passes current ones."