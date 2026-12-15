#!/usr/bin/env bash
# CI gate: test expectation contracts stay fresh.
#
# A contract block beside a test names its expectation, falsifier, independent
# oracle, live disturbance channel, retirement trigger, authority, and the
# SHA-256 of the primary production source it was reviewed against. A source
# change makes the contract stale until a reviewer re-reads the expectation and
# deliberately refreshes the hash. The hash is a review trigger, not proof of
# test quality.
#
# The gate refuses to pass vacuously: at least one contract must exist. It also
# rejects duplicate ids, missing fields, unsafe/missing source paths, and
# self-referential source hashes.
#
# Usage: bash kask/scripts/check-test-contract-freshness.sh
# Selftest overrides: CONTRACT_ROOT=<tree> CONTRACT_FILES=<newline-list>
set -euo pipefail

ROOT="${CONTRACT_ROOT:-$(git rev-parse --show-toplevel 2>/dev/null || true)}"
if [ -z "$ROOT" ] || [ ! -d "$ROOT" ]; then
  echo "FAIL: could not resolve the repository root." >&2
  exit 1
fi
cd "$ROOT"

if [ -n "${CONTRACT_FILES:-}" ]; then
  mapfile -t candidate_files < <(printf '%s\n' "$CONTRACT_FILES" | sed '/^$/d')
else
  mapfile -t candidate_files < <(git ls-files -co --exclude-standard '*.rs')
fi

contract_files=()
for file in "${candidate_files[@]}"; do
  [ -f "$file" ] || continue
  if grep -q '^// expectation-contract:' "$file"; then
    contract_files+=("$file")
  fi
done

if [ "${#contract_files[@]}" -eq 0 ]; then
  echo "FAIL: no test expectation contracts found — refusing to pass vacuously." >&2
  exit 1
fi

field() {
  local file="$1" key="$2"
  sed -n "s|^// ${key}:[[:space:]]*||p" "$file" | head -n1
}

violations=0
ids_file="$(mktemp)"
trap 'rm -f "$ids_file"' EXIT

for file in "${contract_files[@]}"; do
  count="$(grep -c '^// expectation-contract:' "$file" || true)"
  if [ "$count" -ne 1 ]; then
    echo "FAIL: $file carries $count contract blocks; exactly one file-level contract is allowed." >&2
    violations=$((violations + 1))
    continue
  fi

  id="$(field "$file" expectation-contract)"
  source="$(field "$file" contract-source)"
  expected_hash="$(field "$file" contract-sha256)"
  label="${id:-<missing id>}"

  for key in expectation-contract contract-source contract-sha256 expectation falsifier oracle live-disturbance retirement-trigger authority; do
    if [ -z "$(field "$file" "$key")" ]; then
      echo "FAIL: $file contract '$label' is missing '// $key:'." >&2
      violations=$((violations + 1))
    fi
  done

  if [ -n "$id" ]; then
    printf '%s\n' "$id" >> "$ids_file"
  fi

  case "$source" in
    ''|/*|*..*)
      echo "FAIL: $file contract '$label' has unsafe contract-source '$source'." >&2
      violations=$((violations + 1))
      continue
      ;;
  esac
  if [ "$source" = "$file" ]; then
    echo "FAIL: $file contract '$label' is self-referential; name a production source." >&2
    violations=$((violations + 1))
    continue
  fi
  if [ ! -f "$source" ]; then
    echo "FAIL: $file contract '$label' names missing source '$source'." >&2
    violations=$((violations + 1))
    continue
  fi
  if ! [[ "$expected_hash" =~ ^[0-9a-f]{64}$ ]]; then
    echo "FAIL: $file contract '$label' has invalid contract-sha256 '$expected_hash'." >&2
    violations=$((violations + 1))
    continue
  fi

  actual_hash="$(sha256sum -- "$source" | awk '{print $1}')"
  if [ "$actual_hash" != "$expected_hash" ]; then
    echo "STALE: $file contract '$label' source '$source' changed." >&2
    echo "  expected $expected_hash" >&2
    echo "  actual   $actual_hash" >&2
    echo "  Review the expectation, then refresh contract-sha256 deliberately." >&2
    violations=$((violations + 1))
  fi
done

duplicates="$(sort "$ids_file" | uniq -d)"
if [ -n "$duplicates" ]; then
  echo "FAIL: duplicate expectation-contract ids:" >&2
  printf '  %s\n' "$duplicates" >&2
  violations=$((violations + 1))
fi

if [ "$violations" -gt 0 ]; then
  echo "FAIL: $violations test-contract freshness violation(s)." >&2
  exit 1
fi

echo "OK: ${#contract_files[@]} test expectation contract(s) fresh."
