#!/usr/bin/env bash
# Compile the Rust patterns taught by .agents/skills/idiomatic-rust and its
# templates, and fail when an example's anchor text has drifted out of its
# source file.
#
# The skill's examples are inline fragments, not fenced ```rust blocks, so a
# fence extractor would be vacuous. kask/scripts/rust-skill-examples.json is
# the curated harness: each entry names the source file and an anchor substring
# that must still be present, plus the code to compile. This mirrors the
# drift-checked examples.json pattern without requiring Python.
#
# Exit codes: 0 = all examples compile and anchors match; 1 = drift or compile
# error; 2 = cargo/jq missing or harness malformed.
#
# Usage: bash kask/scripts/check-rust-skill-examples.sh
# Harness override: RUST_SKILL_EXAMPLES=/path/to/harness.json

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
HARNESS="${RUST_SKILL_EXAMPLES:-$SCRIPT_DIR/rust-skill-examples.json}"

for tool in cargo jq; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "check-rust-skill-examples: $tool not found on PATH" >&2
        exit 2
    fi
done

if [ ! -f "$HARNESS" ]; then
    echo "check-rust-skill-examples: harness not found: $HARNESS" >&2
    exit 2
fi

count="$(jq -er '.examples | if type == "array" then length else error("examples must be an array") end' "$HARNESS")" || exit 2
if [ "$count" -eq 0 ]; then
    echo "check-rust-skill-examples: harness has no examples" >&2
    exit 2
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/rust-skill-examples.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/src"

cat > "$TMP/Cargo.toml" <<'EOF'
[package]
name = "rust-skill-examples"
version = "0.0.0"
edition = "2021"
publish = false

[lib]
path = "src/lib.rs"

[workspace]
EOF

printf '#![allow(dead_code, unused)]\n' > "$TMP/src/lib.rs"
: > "$TMP/index.tsv"

drift=0
for ((i = 0; i < count; i++)); do
    id="$(jq -er ".examples[$i].id | if type == \"string\" and length > 0 then . else error(\"missing id\") end" "$HARNESS")" || exit 2
    source="$(jq -er ".examples[$i].source | if type == \"string\" and length > 0 then . else error(\"missing source\") end" "$HARNESS")" || exit 2
    anchor="$(jq -er ".examples[$i].anchor | if type == \"string\" and length > 0 then . else error(\"missing anchor\") end" "$HARNESS")" || exit 2
    code="$(jq -er ".examples[$i].code | if type == \"string\" and length > 0 then . else error(\"missing code\") end" "$HARNESS")" || exit 2

    if [ ! -f "$ROOT/$source" ]; then
        echo "MISSING SOURCE: $id names $source" >&2
        drift=1
        continue
    fi
    if ! grep -Fq -- "$anchor" "$ROOT/$source"; then
        echo "DRIFT: $id anchor not found in $source: $anchor" >&2
        drift=1
    fi

    printf '%s\n' "$code" > "$TMP/src/ex_$i.rs"
    printf 'mod ex_%s;\n' "$i" >> "$TMP/src/lib.rs"
    printf 'ex_%s.rs\t%s\n' "$i" "$id" >> "$TMP/index.tsv"
done

if [ "$drift" -ne 0 ]; then
    echo "check-rust-skill-examples: harness is out of date; update $HARNESS" >&2
    exit 1
fi

set +e
cargo check --offline --quiet --manifest-path "$TMP/Cargo.toml" \
    --target-dir "$TMP/target" --message-format=json > "$TMP/cargo.jsonl" 2> "$TMP/cargo.err"
status=$?
set -e

errors="$(jq -r '
    select(.reason == "compiler-message")
    | .message
    | select(.level == "error")
    | . as $m
    | ($m.spans[]? | select(.is_primary)
       | "\(.file_name):$m.line_start: \($m.message)")
' "$TMP/cargo.jsonl")"

if [ -n "$errors" ]; then
    printf '%s\n' "$errors" | while IFS= read -r line; do
        file="${line%%:*}"
        rest="${line#*:}"
        id="$(awk -F'\t' -v f="$(basename "$file")" '$1 == f { print $2 }' "$TMP/index.tsv")"
        printf '%s (%s):%s\n' "${id:-unknown}" "$file" "$rest"
    done
    echo "check-rust-skill-examples: FAIL — an example does not compile" >&2
    exit 1
fi

if [ "$status" -ne 0 ]; then
    echo "check-rust-skill-examples: cargo check exited $status without a compiler diagnostic" >&2
    cat "$TMP/cargo.err" >&2
    exit 1
fi

echo "OK: $count examples compiled; anchors match their sources"
