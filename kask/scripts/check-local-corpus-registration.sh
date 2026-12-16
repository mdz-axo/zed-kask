#!/bin/bash
# Regression test: local corpus registration (register-local-corpus.sh).
#
# Pins the contract that replaces hand-editing federated-sources.json:
#   - a valid sealed run registers with the exact spec shape the curator
#     admits (id, display_name, paths, index_name, no provenance);
#   - registration preserves every other source and replaces its own id;
#   - a release-materialized source is protected unless --force;
#   - dry-run writes nothing;
#   - digest, seal, index, WAL, and malformed-manifest failures are loud and
#     leave the manifest untouched.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
register="$script_dir/build/register-local-corpus.sh"

errors=0
fail() { echo "FAIL: $1" >&2; errors=$((errors + 1)); }

sandbox="$(mktemp -d)"
trap 'rm -rf "$sandbox"' EXIT
export HOME="$sandbox/home"
export XDG_DATA_HOME="$sandbox/home/.local/share"
export HKASK_DATA_DIR="$sandbox/custom-data"
unset HKASK_EMBEDDING_MODEL
mkdir -p "$HOME" "$XDG_DATA_HOME" "$HKASK_DATA_DIR"

manifest="$HKASK_DATA_DIR/agents/curator/federated-sources.json"
run="$sandbox/run"

make_run() { # <dir> [index] — a minimal sealed run the script accepts
    local dir="$1" index="${2:-fine}"
    rm -rf "$dir"
    mkdir -p "$dir/representations"
    printf 'fake-corpus-database' > "$dir/$index.db"
    printf '{"schema_version":2,"entries":[]}\n' > "$dir/representations/manifest.json"
    local db_digest rep_digest
    db_digest="$(sha256sum "$dir/$index.db" | cut -d' ' -f1)"
    rep_digest="$(sha256sum "$dir/representations/manifest.json" | cut -d' ' -f1)"
    jq -n --arg idx "$index" --arg db "$db_digest" --arg rep "$rep_digest" \
        '{schema_version: 3,
          preseal_run_id: ("1" * 64),
          accepted_sources_sha256: ("2" * 64),
          run_spec_sha256: ("3" * 64),
          queries_sha256: ("4" * 64),
          requested_embedding_model: "test/model",
          actual_embedding_model: "test/model",
          policies_sha256: ("5" * 64),
          retriever_sha256: ("6" * 64),
          evaluator_sha256: ("7" * 64),
          representations_manifest_sha256: $rep,
          representations: {fine: $rep},
          indexes: {($idx): $db}}' > "$dir/run-identity.json"
    local run_id
    run_id="$(jq -cS . "$dir/run-identity.json" | sha256sum | cut -d' ' -f1)"
    jq --arg rid "$run_id" '. + {run_id: $rid}' "$dir/run-identity.json" \
        > "$dir/run-identity.json.tmp"
    mv "$dir/run-identity.json.tmp" "$dir/run-identity.json"
}

run_register() {
    set +e
    out="$(bash "$register" "$@" 2>&1)"
    rc=$?
    set -e
}

make_run "$run"

# --- 1. Valid registration writes the curator's source spec ---------------
run_register --source-id local-one --display-name "Local One" --run-dir "$run"
if [ "$rc" -ne 0 ]; then
    fail "valid registration: rc=$rc"
    printf '%s\n' "$out" | tail -8 >&2
fi
if [ ! -f "$manifest" ]; then
    fail "registration manifest was not created at $manifest"
else
    id="$(jq -r '.sources[0].id' "$manifest")"
    index="$(jq -r '.sources[0].index_name' "$manifest")"
    db="$(jq -r '.sources[0].database_path' "$manifest")"
    provenance="$(jq -r '.sources[0].materialized_provenance // "none"' "$manifest")"
    [ "$id" = "local-one" ] || fail "registered id mismatch ($id)"
    [ "$index" = "fine" ] || fail "registered index_name mismatch ($index)"
    [ "$db" = "$run/fine.db" ] || fail "registered database path mismatch ($db)"
    [ "$provenance" = "none" ] || fail "local registration must not carry provenance"
fi

# --- 1b. Query-model prerequisite is visible and enforced ------------------
run_register --source-id model-ok --display-name "Model OK" --run-dir "$run" \
    --expect-query-model openrouter/test/model
if [ "$rc" -ne 0 ]; then
    fail "a provider-qualified compatible query model was rejected: $out"
fi
before="$(sha256sum "$manifest" | cut -d' ' -f1)"
run_register --source-id model-bad --display-name "Model Bad" --run-dir "$run" \
    --expect-query-model other/model
after="$(sha256sum "$manifest" | cut -d' ' -f1)"
if [ "$rc" -eq 0 ]; then
    fail "an incompatible --expect-query-model was accepted"
fi
if ! grep -q "incompatible with this source" <<<"$out"; then
    fail "incompatible query model did not produce its named error"
fi
if [ "$before" != "$after" ]; then
    fail "an incompatible query model modified the manifest"
fi
export HKASK_EMBEDDING_MODEL="other/model"
run_register --source-id model-warn --display-name "Model Warn" --run-dir "$run"
unset HKASK_EMBEDDING_MODEL
if [ "$rc" -ne 0 ]; then
    fail "an environment model mismatch must warn, not refuse: $out"
fi
if ! grep -q "will report this source as incompatible" <<<"$out"; then
    fail "environment model mismatch did not surface the incompatibility warning"
fi

# --- 2. A different source is preserved -----------------------------------
jq -n '{schema_version: 1, sources: [{id: "other", display_name: "Other"}]}' \
    > "$manifest"
run_register --source-id local-one --display-name "Local One" --run-dir "$run"
if [ "$rc" -ne 0 ]; then
    fail "preserve-other registration: rc=$rc"
fi
if [ "$(jq -r '.sources | length' "$manifest")" != "2" ] \
    || [ "$(jq -r '[.sources[].id] | sort | join(",")' "$manifest")" != "local-one,other" ]; then
    fail "registration did not preserve the other source"
fi

# --- 3. Same id replaces in place ------------------------------------------
run_register --source-id local-one --display-name "Local One Renamed" --run-dir "$run"
if [ "$rc" -ne 0 ]; then
    fail "same-id replacement: rc=$rc"
fi
if [ "$(jq -r '.sources | length' "$manifest")" != "2" ] \
    || [ "$(jq -r '.sources[] | select(.id == "local-one") | .display_name' "$manifest")" != "Local One Renamed" ]; then
    fail "same-id replacement did not update exactly one entry"
fi

# --- 4. Dry-run writes nothing ---------------------------------------------
before="$(sha256sum "$manifest" | cut -d' ' -f1)"
run_register --source-id dry-run-corpus --display-name "Dry Run" --run-dir "$run" --dry-run
after="$(sha256sum "$manifest" | cut -d' ' -f1)"
if [ "$rc" -ne 0 ]; then
    fail "dry-run: rc=$rc"
fi
if [ "$before" != "$after" ]; then
    fail "dry-run modified the manifest"
fi
if ! grep -q '"id": "dry-run-corpus"' <<<"$out"; then
    fail "dry-run did not print the candidate spec"
fi

# --- 5. Release-materialized source is protected ---------------------------
jq -n '{schema_version: 1, sources: [{id: "shipped", display_name: "Shipped",
    materialized_provenance: {bundle_manifest_path: "/b", receipt_path: "/r"}}]}' \
    > "$manifest"
run_register --source-id shipped --display-name "Takeover" --run-dir "$run"
if [ "$rc" -eq 0 ]; then
    fail "a release-materialized source was replaced without --force"
fi
if ! grep -q "use --force" <<<"$out"; then
    fail "materialized-source refusal did not name --force"
fi
if [ "$(jq -r '.sources[0].display_name' "$manifest")" != "Shipped" ]; then
    fail "refused registration still modified the manifest"
fi
run_register --source-id shipped --display-name "Takeover" --run-dir "$run" --force
if [ "$rc" -ne 0 ]; then
    fail "--force replacement of a materialized source: rc=$rc"
fi
if [ "$(jq -r '.sources[0].display_name' "$manifest")" != "Takeover" ]; then
    fail "--force did not replace the materialized source"
fi

# --- 6. Database digest mismatch is loud and non-destructive ---------------
make_run "$run"
printf 'tampered' >> "$run/fine.db"
before="$(sha256sum "$manifest" | cut -d' ' -f1)"
run_register --source-id tampered --display-name "Tampered" --run-dir "$run"
after="$(sha256sum "$manifest" | cut -d' ' -f1)"
if [ "$rc" -eq 0 ]; then
    fail "a tampered database was registered"
fi
if ! grep -q "database digest mismatch" <<<"$out"; then
    fail "digest mismatch did not produce its named error"
fi
if ! grep -q "cannot be refreshed in place" <<<"$out"; then
    fail "digest mismatch did not name the refresh remedy"
fi
if [ "$before" != "$after" ]; then
    fail "failed registration modified the manifest"
fi

# --- 7. Unsealed run identity is loud --------------------------------------
make_run "$run"
jq '.preseal_run_id = ("9" * 64)' "$run/run-identity.json" > "$run/rid.tmp"
mv "$run/rid.tmp" "$run/run-identity.json"
run_register --source-id unsealed --display-name "Unsealed" --run-dir "$run"
if [ "$rc" -eq 0 ]; then
    fail "an unsealed run identity was registered"
fi
if ! grep -q "run_id does not match the sealed identity" <<<"$out"; then
    fail "unsealed identity did not produce its named error"
fi

# --- 8. Missing index names the available ones -----------------------------
make_run "$run"
printf 'unsealed-coarse' > "$run/coarse.db"
run_register --source-id coarse-corpus --display-name "Coarse" --run-dir "$run" --index-name coarse
if [ "$rc" -eq 0 ]; then
    fail "a missing index was registered"
fi
if ! grep -q "has no index 'coarse'" <<<"$out"; then
    fail "missing index did not produce its named error"
fi

# --- 9. Non-empty WAL refuses ----------------------------------------------
printf 'wal' > "$run/fine.db-wal"
run_register --source-id wal-corpus --display-name "WAL" --run-dir "$run"
if [ "$rc" -eq 0 ]; then
    fail "a database with a non-empty WAL was registered"
fi
if ! grep -q "non-empty WAL" <<<"$out"; then
    fail "non-empty WAL did not produce its named error"
fi
rm -f "$run/fine.db-wal"

# --- 10. Malformed existing manifest fails closed --------------------------
printf '{not json' > "$manifest"
run_register --source-id local-two --display-name "Local Two" --run-dir "$run"
if [ "$rc" -eq 0 ]; then
    fail "a malformed existing manifest was overwritten"
fi
if ! grep -q "not valid JSON" <<<"$out"; then
    fail "malformed manifest did not produce its named error"
fi

# --- 11. Usage errors are distinct -----------------------------------------
run_register --source-id only-id
if [ "$rc" -ne 64 ]; then
    fail "missing required arguments did not exit 64 (rc=$rc)"
fi

if [ "$errors" -gt 0 ]; then
    echo "REGRESSION: $errors local-corpus registration violation(s) detected." >&2
    exit 1
fi

echo "PASS: local corpus registration validates, merges, and protects sources."