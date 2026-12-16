#!/bin/bash
# register-local-corpus.sh — register a locally sealed corpus run for
# federated curator recall, without publishing a release.
#
# This is the local-corpus sibling of install_corpus_bundle: it writes the
# same federated-sources.json source spec the installer writes, but for a
# sealed run that stays on this machine (no bundle.json, no release tag, no
# rekey). The curator admits it through the sealed-source branch: the
# run-identity self-hash, representations manifest digest, and per-index
# database digest must all match, and the database must have no non-empty WAL.
#
# Usage:
#   register-local-corpus.sh --source-id ID --display-name NAME --run-dir DIR
#                            [--index-name NAME] [--manifest PATH]
#                            [--expect-query-model MODEL]
#                            [--force] [--dry-run]
#
# Defaults: --index-name fine; --manifest
# $HKASK_DATA_DIR/agents/curator/federated-sources.json (resolved exactly as
# the runtime resolves the data directory).
#
# Exit codes: 0 registered (or dry-run ok), 1 validation failure, 64 usage.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=install-common.sh
source "$script_dir/install-common.sh"

usage() {
    cat <<'EOF'
Usage: register-local-corpus.sh --source-id ID --display-name NAME --run-dir DIR
                                [--index-name NAME] [--manifest PATH]
                                [--force] [--dry-run]

Register a locally sealed corpus run for federated curator recall.

  --source-id ID       unique registration id (letters, digits, . _ -)
  --display-name NAME  human-readable name shown in the Settings picker
  --run-dir DIR        sealed calibration run directory containing
                       run-identity.json, representations/manifest.json,
                       and <index-name>.db
  --index-name NAME    sealed index to register (default: fine)
  --manifest PATH      registration manifest (default: the runtime path
                       under HKASK_DATA_DIR/XDG_DATA_HOME)
  --expect-query-model MODEL
                       fail unless the curator's query model is compatible
                       with the sealed source's embedding model. Provider
                       routing prefixes (openrouter/, deepinfra/, runpod/,
                       ollama/) are ignored and case is folded, matching the
                       curator's compatibility check.
  --force              replace an entry that has release materialization
                       provenance (a shipped corpus)
  --dry-run            validate and print the source spec; write nothing
EOF
}

source_id=""
display_name=""
run_dir=""
index_name="fine"
manifest=""
expect_query_model=""
force=0
dry_run=0

while [ $# -gt 0 ]; do
    case "$1" in
        --source-id)
            source_id="${2:-}"
            shift 2
            ;;
        --display-name)
            display_name="${2:-}"
            shift 2
            ;;
        --run-dir)
            run_dir="${2:-}"
            shift 2
            ;;
        --index-name)
            index_name="${2:-}"
            shift 2
            ;;
        --manifest)
            manifest="${2:-}"
            shift 2
            ;;
        --expect-query-model)
            expect_query_model="${2:-}"
            shift 2
            ;;
        --force)
            force=1
            shift
            ;;
        --dry-run)
            dry_run=1
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            log_error "unknown argument: $1"
            usage >&2
            exit 64
            ;;
    esac
done

if [ -z "$source_id" ] || [ -z "$display_name" ] || [ -z "$run_dir" ]; then
    log_error "--source-id, --display-name and --run-dir are required"
    usage >&2
    exit 64
fi
if [ -z "$index_name" ] || [ "${#index_name}" -gt 128 ] \
    || ! printf '%s' "$index_name" | grep -qE '^[A-Za-z0-9_.:]+$' \
    || [ "${index_name#.}" != "$index_name" ]; then
    log_error "--index-name must be a non-empty safe index name of at most 128 characters"
    exit 64
fi
if [ -z "$source_id" ] || [ "${#source_id}" -gt 128 ] \
    || ! printf '%s' "$source_id" | grep -qE '^[A-Za-z0-9_.-]+$'; then
    log_error "--source-id must be a non-empty safe id of at most 128 characters"
    exit 64
fi
command -v jq >/dev/null 2>&1 || {
    log_error "registration requires jq (not found on PATH)"
    exit 1
}
if [ ! -d "$run_dir" ]; then
    log_error "run directory does not exist: $run_dir"
    exit 66
fi
run_dir="$(cd "$run_dir" && pwd)"
run_identity="$run_dir/run-identity.json"
representations="$run_dir/representations/manifest.json"
database="$run_dir/$index_name.db"

for required in "$run_identity" "$representations" "$database"; do
    if [ ! -f "$required" ]; then
        log_error "sealed run is missing $required"
        exit 66
    fi
done
if ! jq -e . "$run_identity" >/dev/null 2>&1; then
    log_error "run-identity.json is not valid JSON: $run_identity"
    exit 1
fi
if ! jq -e . "$representations" >/dev/null 2>&1; then
    log_error "representations manifest is not valid JSON: $representations"
    exit 1
fi

# canonical_model — the curator's compatibility normalization
# (federated_recall.rs): strip a recognized provider routing prefix and
# fold case. Compatibility is not interchangeability: the sealed dimension
# and row-level model gates still apply.
canonical_model() {
    local model
    model="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
    case "$model" in
        openrouter/* | deepinfra/* | runpod/* | ollama/*) model="${model#*/}" ;;
    esac
    printf '%s\n' "$model"
}
requested_model="$(jq -r '.requested_embedding_model // empty' "$run_identity")"
actual_model="$(jq -r '.actual_embedding_model // empty' "$run_identity")"
if [ -n "$expect_query_model" ]; then
    expected="$(canonical_model "$expect_query_model")"
    if [ "$expected" != "$(canonical_model "$requested_model")" ] \
        && [ "$expected" != "$(canonical_model "$actual_model")" ]; then
        log_error "query model '$expect_query_model' is incompatible with this source (requested '$requested_model', actual '$actual_model')"
        exit 1
    fi
fi
if [ -n "${HKASK_EMBEDDING_MODEL:-}" ]; then
    configured="$(canonical_model "$HKASK_EMBEDDING_MODEL")"
    if [ "$configured" != "$(canonical_model "$requested_model")" ] \
        && [ "$configured" != "$(canonical_model "$actual_model")" ]; then
        log_warning "curator query model '$HKASK_EMBEDDING_MODEL' is incompatible with this source (requested '$requested_model', actual '$actual_model')"
        log_warning "  curator_federated_search will report this source as incompatible until the models match"
    fi
fi

schema_version="$(jq -r '.schema_version // empty' "$run_identity")"
if [ "$schema_version" != "3" ]; then
    log_error "run identity schema_version is '$schema_version', expected 3"
    exit 1
fi
run_id="$(jq -r '.run_id // empty' "$run_identity")"
if [ -z "$run_id" ]; then
    log_error "run identity has no run_id"
    exit 1
fi
sealed_run_id="$(jq -cS 'del(.run_id)' "$run_identity" | sha256sum | cut -d' ' -f1)"
if [ "$sealed_run_id" != "$run_id" ]; then
    log_error "run_id does not match the sealed identity (computed $sealed_run_id)"
    exit 1
fi
expected_index_digest="$(jq -r --arg idx "$index_name" '.indexes[$idx] // empty' "$run_identity")"
if [ -z "$expected_index_digest" ]; then
    available="$(jq -r '.indexes | keys | join(", ")' "$run_identity")"
    log_error "run identity has no index '$index_name' (available: ${available:-none})"
    exit 1
fi
actual_index_digest="$(sha256sum "$database" | cut -d' ' -f1)"
if [ "$actual_index_digest" != "$expected_index_digest" ]; then
    log_error "database digest mismatch for '$index_name': run identity pins $expected_index_digest, found $actual_index_digest"
    log_error "a local sealed source cannot be refreshed in place: re-run the pipeline to a new sealed run and re-register the same --source-id, or export a bundle to share it"
    exit 1
fi
if [ -f "$database-wal" ] && [ -s "$database-wal" ]; then
    log_error "database has a non-empty WAL sidecar; checkpoint it before registering"
    exit 1
fi
expected_representations_digest="$(jq -r '.representations_manifest_sha256 // empty' "$run_identity")"
actual_representations_digest="$(sha256sum "$representations" | cut -d' ' -f1)"
if [ -z "$expected_representations_digest" ] \
    || [ "$actual_representations_digest" != "$expected_representations_digest" ]; then
    log_error "representations manifest digest mismatch: run identity pins ${expected_representations_digest:-<missing>}, found $actual_representations_digest"
    exit 1
fi

spec="$(jq -n \
    --arg id "$source_id" \
    --arg name "$display_name" \
    --arg database "$database" \
    --arg identity "$run_identity" \
    --arg representations "$representations" \
    --arg index_name "$index_name" \
    '{id: $id,
      display_name: $name,
      database_path: $database,
      run_identity_path: $identity,
      representations_manifest_path: $representations,
      index_name: $index_name}')"

if [ "$dry_run" -eq 1 ]; then
    printf '%s\n' "$spec" | jq .
    log "dry run: no manifest written"
    exit 0
fi

manifest="${manifest:-$(kask_data_dir)/agents/curator/federated-sources.json}"
manifest_dir="$(dirname "$manifest")"
mkdir -p "$manifest_dir"

if [ -f "$manifest" ] && ! jq -e . "$manifest" >/dev/null 2>&1; then
    log_error "existing registration manifest is not valid JSON: $manifest"
    exit 1
fi
if [ -f "$manifest" ] && [ "$force" -ne 1 ]; then
    materialized="$(jq -r --arg id "$source_id" \
        '[.sources[]? | select(.id == $id) | .materialized_provenance // empty] | first // empty' \
        "$manifest")"
    if [ -n "$materialized" ]; then
        log_error "'$source_id' is a release-materialized source; use --force to replace it"
        exit 1
    fi
fi
replaced="$(jq -r --arg id "$source_id" \
    '[.sources[]? | select(.id == $id)] | length' "$manifest" 2>/dev/null || echo 0)"

tmp="$manifest.tmp.$$"
trap 'rm -f "$tmp"' EXIT
if [ -f "$manifest" ]; then
    jq --argjson new "$spec" \
        '.schema_version = (.schema_version // 1) | .sources = ((.sources // []) | map(select(.id != $new.id)) + [$new])' \
        "$manifest" > "$tmp"
else
    jq -n --argjson new "$spec" '{schema_version: 1, sources: [$new]}' > "$tmp"
fi
mv "$tmp" "$manifest"
trap - EXIT

jq -e --arg id "$source_id" \
    '(.sources | map(select(.id == $id)) | length) == 1' \
    "$manifest" >/dev/null \
    || { log_error "registration merge failed verification"; exit 1; }

if [ "${replaced:-0}" -gt 0 ]; then
    log_success "updated local corpus '$source_id' ($index_name, run ${run_id:0:12}…)"
else
    log_success "registered local corpus '$source_id' ($index_name, run ${run_id:0:12}…)"
fi
log "  database: $database"
log "  embedding model: requested '$requested_model', actual '$actual_model'"
log "  manifest: $manifest"
log "  next: restart the curator server if it is running, then query"
log "        curator_federated_search; the Settings picker controls chat"
log "        auto-injection only."
exit 0