#!/usr/bin/env bash
# Selftest for check-rust-skill-examples.sh: the real harness passes, a drifted
# anchor fails, a non-compiling example fails, and a malformed harness is a
# usage error.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CHECK="$SCRIPT_DIR/check-rust-skill-examples.sh"
HARNESS="$SCRIPT_DIR/rust-skill-examples.json"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/rust-skill-examples-selftest.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

failures=0

expect() {
    local name="$1" want_rc="$2" want_text="$3"
    shift 3
    local out rc
    set +e
    out="$("$@" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ne "$want_rc" ]; then
        echo "FAIL: $name exited $rc, expected $want_rc" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    if [ -n "$want_text" ] && ! printf '%s' "$out" | grep -Fq -- "$want_text"; then
        echo "FAIL: $name output lacks: $want_text" >&2
        printf '%s\n' "$out" >&2
        failures=$((failures + 1))
        return
    fi
    echo "ok: $name"
}

expect "real harness" 0 "OK:" bash "$CHECK"

jq '.examples[0].anchor = "THIS ANCHOR DOES NOT EXIST ANYWHERE"' \
    "$HARNESS" > "$TMP/drift.json"
expect "drifted anchor" 1 "DRIFT:" \
    env RUST_SKILL_EXAMPLES="$TMP/drift.json" bash "$CHECK"

jq '.examples[0].code = "this is not rust !!!"' \
    "$HARNESS" > "$TMP/bad-code.json"
expect "non-compiling example" 1 "does not compile" \
    env RUST_SKILL_EXAMPLES="$TMP/bad-code.json" bash "$CHECK"

printf '{"examples": "not an array"}\n' > "$TMP/malformed.json"
expect "malformed harness" 2 "examples must be an array" \
    env RUST_SKILL_EXAMPLES="$TMP/malformed.json" bash "$CHECK"

if [ "$failures" -ne 0 ]; then
    echo "check-rust-skill-examples-selftest: $failures failure(s)" >&2
    exit 1
fi

echo "check-rust-skill-examples-selftest: OK"
