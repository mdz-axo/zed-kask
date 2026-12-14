#!/usr/bin/env bash
set -u

ROOT="$(realpath "$(dirname "${BASH_SOURCE[0]}")/..")"
FIXTURES="$ROOT/stage-a"
MANIFEST="$FIXTURES/manifest.json"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

failures=0
total=0

while IFS= read -r case_json; do
  total=$((total + 1))
  printf '%s' "$case_json" > "$TMP/case.json"

  fixture_id="$(jq -r '.fixture_id' "$TMP/case.json")"
  base="$(jq -r '.base' "$TMP/case.json")"
  contract="$(jq -r '.contract' "$TMP/case.json")"
  comparison="$(jq -r '.comparison' "$TMP/case.json")"
  expected_schema="$(jq -r '.expected.schema' "$TMP/case.json")"
  expected_semantic="$(jq -r '.expected.semantic' "$TMP/case.json")"
  expected_verdict="$(jq -r '.expected.verdict' "$TMP/case.json")"
  expected_reasons="$(jq -c '.expected.reason_codes | sort' "$TMP/case.json")"

  jq '.patch' "$TMP/case.json" > "$TMP/patch.json"
  if ! jsonpatch --indent 2 "$FIXTURES/base/$base" "$TMP/patch.json" > "$TMP/instance.json"; then
    printf 'FAIL %s: JSON Patch application failed\n' "$fixture_id"
    failures=$((failures + 1))
    continue
  fi

  if [[ "$base" == contract.* ]]; then
    schema="$ROOT/delegation-contract.schema.json"
    document_kind="contract"
  else
    schema="$ROOT/delegation-receipt.schema.json"
    document_kind="receipt"
  fi
  base_uri="file://$schema"

  if jsonschema -V Draft202012Validator --base-uri "$base_uri" -i "$TMP/instance.json" "$schema" > "$TMP/validation.log" 2>&1; then
    schema_rc=0
  else
    schema_rc=$?
  fi

  if [[ "$expected_schema" == "fail" ]]; then
    if [[ $schema_rc -ne 0 ]]; then
      printf 'PASS %s: schema rejected as expected\n' "$fixture_id"
    else
      printf 'FAIL %s: schema accepted an expected rejection\n' "$fixture_id"
      failures=$((failures + 1))
    fi
    continue
  fi

  if [[ $schema_rc -ne 0 ]]; then
    printf 'FAIL %s: schema rejected an expected valid document\n' "$fixture_id"
    cat "$TMP/validation.log"
    failures=$((failures + 1))
    continue
  fi

  if [[ "$document_kind" == "contract" ]]; then
    jq -f "$FIXTURES/contract-semantic.jq" \
      --slurpfile base "$FIXTURES/base/$base" \
      --arg comparison "$comparison" \
      "$TMP/instance.json" > "$TMP/semantic.json"
  else
    jq -f "$FIXTURES/receipt-semantic.jq" \
      --slurpfile contract "$FIXTURES/base/$contract" \
      "$TMP/instance.json" > "$TMP/semantic.json"
  fi

  actual_reasons="$(jq -c '.reason_codes | sort' "$TMP/semantic.json")"
  actual_verdict="$(jq -r '.computed_verdict' "$TMP/semantic.json")"

  if [[ "$expected_semantic" == "accept" ]]; then
    if [[ "$actual_reasons" == "[]" && "$actual_verdict" == "$expected_verdict" ]]; then
      printf 'PASS %s: accepted with verdict %s\n' "$fixture_id" "$actual_verdict"
    else
      printf 'FAIL %s: expected accept/%s, got reasons=%s verdict=%s\n' \
        "$fixture_id" "$expected_verdict" "$actual_reasons" "$actual_verdict"
      failures=$((failures + 1))
    fi
  elif [[ "$expected_semantic" == "reject" ]]; then
    if [[ "$actual_reasons" == "$expected_reasons" ]]; then
      printf 'PASS %s: semantic rejection %s\n' "$fixture_id" "$actual_reasons"
    else
      printf 'FAIL %s: expected reasons=%s, got reasons=%s verdict=%s\n' \
        "$fixture_id" "$expected_reasons" "$actual_reasons" "$actual_verdict"
      failures=$((failures + 1))
    fi
  else
    printf 'FAIL %s: semantic expectation %s is inconsistent with schema pass\n' \
      "$fixture_id" "$expected_semantic"
    failures=$((failures + 1))
  fi
done < <(jq -c '.cases[]' "$MANIFEST")

printf 'Stage A: %d cases, %d failures\n' "$total" "$failures"
if [[ $failures -eq 0 ]]; then
  exit 0
else
  exit 1
fi
