#!/usr/bin/env bash
# Memory-system invariants gate.
#
# Pins the write-side and schema invariants that
# kask/docs/architecture/memory-system-specification.md states as design
# decisions. Each one held when this gate was added (2026-12-17) but was
# enforced only by convention; the gate makes it a deterministic check so a
# future writer cannot bypass it silently.
#
#   MI-1  Raw SQL: production Rust writes `hmems` only through HMemStore
#         (kask/crates/hkask-storage/src/hmem.rs). No production
#         `INSERT INTO hmems` / `UPDATE hmems SET` anywhere else.
#   MI-2  Canonical keys: HMemStore's insert / insert_on enforce the
#         lowercase charset floor on every write, whoever the caller is.
#         MemoryStore adds the curator-specific retired `skill:` prefix rule.
#   MI-3  Schema: `provenance`, `inference_provenance`, `recalled_at`,
#         `confidence` and `visibility` are NOT NULL; `valid_to` stays absent
#         (the hard-delete ruling: forgotten means the row is deleted).
#   MI-4  Canonical-key validation runs at every store entry: `store`,
#         `store_batch_replacing_key_atomic`, `publish_corpus_batch`.
#   MI-5  Every recall surface resets the decay clock: the bridge
#         (kask_bridge/src/memory.rs) and the curator MCP server
#         (hkask_mcp_curator.rs + tools_read.rs) each call `touch_recall` in production code.
#   MI-6  Confidence is range-checked at the type (hkask-types visibility.rs).
#   MI-7  Tagging floor: the schema's ontology column is NOT NULL with the
#         is_tagged CHECK mirror, and no memory_links table remains.
#   MI-8  Every HMemStore insert path refuses untagged rows: `insert` and
#         `insert_on` call `tagged_ontology(h_mem)?`, and `is_tagged` exists.
#   MI-9  Recall orders by relevance only: both recall surfaces call
#         `rank_by_relevance`, and no production code uses the retired
#         co-occurrence ranking or the memory_links table.
#
# Exit codes: 0 = clean, 1 = drifted (or a scan error — fail closed).
# Usage: bash kask/scripts/check-memory-invariants.sh
# Selftest: bash kask/scripts/check-memory-invariants-selftest.sh
# Selftest override: KASK_ROOT (the kask/ directory).
#
# COVERAGE (known, accepted gaps — an advertised invariant must state what it
# does not check):
# - "Production" means: not under a tests/ or benches/ directory, not a
#   *tests.rs or test_support file, and not after the first `#[cfg(test)]`
#   marker in its own file.
# - MI-2 now lives at the storage boundary, so a new crate cannot bypass the
#   charset floor by binding an HMemStore under another receiver name. The
#   curator-specific `skill:` prefix rule remains a MemoryStore check; raw
#   SQL is caught by MI-1 whatever the binding.
# - MI-5, MI-6, MI-8 and MI-9 are presence tripwires, not behavior tests; MI-7
#   reads schema shape only. The behavior pins are the crates' own suites
#   (see the spec's Testing section). MI-9's banned-pattern scan is limited
#   to the named co-occurrence surfaces, not a general dead-code sweep.
# - Read paths, retention bounds and private-store separation are not checked
#   here; D100's pins own the privacy boundary.

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KASK_ROOT="${KASK_ROOT:-$(cd "$HERE/.." && pwd)}"
REPO_ROOT="$(cd "$KASK_ROOT/.." && pwd)"

fail() { echo "[FAIL] $*" >&2; exit 1; }
pass() { echo "[PASS] $*"; }

[ -d "$KASK_ROOT/crates" ] || fail "missing kask tree under $KASK_ROOT"

# Line where a file's test module starts (0 when none): the first
# `#[cfg(test)]` that introduces a `mod`. A bare `#[cfg(test)]` on a single item
# does not start a test module, so production code after it is still scanned.
test_module_line() {
    awk '/^#\[cfg\(test\)\]/ { pending = NR; next }
         pending && /^#\[/ { next }
         pending && /^(pub[a-z(): ]+ )?mod / { print pending; exit }
         { pending = 0 }' "$1"
}

production_slice() {
    local first_test
    first_test="$(test_module_line "$1")"
    if [ -n "$first_test" ] && [ "$first_test" -gt 0 ]; then
        head -n "$first_test" "$1"
    else
        cat "$1"
    fi
}

is_test_path() {
    case "$1" in
        */tests/*|*tests.rs|*/benches/*|*test_support*) return 0 ;;
        *) return 1 ;;
    esac
}

# Print `path:line` for every production hit of $1 (a grep -E pattern) in
# Rust under the repository. $2 is a space-separated list of repo-relative
# paths whose production lines are allowed.
production_hits() {
    local pattern="$1" allowed="$2" file line rest rel first_test
    local roots=("$KASK_ROOT")
    [ -d "$REPO_ROOT/crates" ] && roots+=("$REPO_ROOT/crates")
    grep -rn -E "$pattern" --include='*.rs' "${roots[@]}" 2>/dev/null |
    while IFS=: read -r file line rest; do
        is_test_path "$file" && continue
        first_test="$(test_module_line "$file")"
        first_test="${first_test:-0}"
        if [ "$first_test" -gt 0 ] && [ "$line" -gt "$first_test" ]; then continue; fi
        rel="${file#"$REPO_ROOT"/}"
        case " $allowed " in *" $rel "*) continue ;; esac
        echo "$rel:$line"
    done
}

check_all() {
    local hits schema store entry file first_test

    # MI-1 — raw SQL writes only inside HMemStore.
    hits="$(production_hits 'INSERT[[:space:]]+INTO[[:space:]]+hmems|UPDATE[[:space:]]+hmems[[:space:]]+SET' \
        'kask/crates/hkask-storage/src/hmem.rs')"
    [ -z "$hits" ] || fail "MI-1 raw hmems write outside HMemStore: $hits"
    pass "MI-1 raw hmems writes stay inside HMemStore"

    # MI-2 — every HMemStore insert enforces the canonical charset floor;
    # MemoryStore adds the curator-specific retired `skill:` prefix rule.
    store="$KASK_ROOT/crates/hkask-storage/src/hmem.rs"
    grep -q 'pub fn is_canonical_entity_key' \
        "$KASK_ROOT/crates/hkask-storage/src/entity_ref.rs" \
        || fail "MI-2 canonical charset predicate missing from hkask-storage"
    for entry in 'pub fn insert(&self' 'pub(crate) fn insert_on('; do
        awk -v fn="$entry" '
            index($0, fn) { inside = 1 }
            inside && index($0, "canonical_entity_key(h_mem)?") { print "ok"; exit }
            inside && /^    (pub[^ ]* )?fn / && !index($0, fn) { exit }
        ' "$store" | grep -q ok \
            || fail "MI-2 HMemStore::$entry does not call canonical_entity_key(h_mem)?"
    done
    grep -q 'strip_prefix("skill:")' "$KASK_ROOT/crates/hkask-memory/src/memory_store.rs" \
        || fail "MI-2 MemoryStore no longer enforces the retired skill: prefix rule"
    pass "MI-2 HMemStore enforces canonical keys; MemoryStore adds the skill: rule"

    # MI-3 — schema columns the design decisions fix.
    schema="$KASK_ROOT/crates/hkask-storage/src/core/sql/schema.sql"
    [ -f "$schema" ] || fail "MI-3 missing schema: $schema"
    for required in \
        "provenance TEXT NOT NULL DEFAULT 'model_inference'" \
        "inference_provenance TEXT NOT NULL DEFAULT 'public_provider'" \
        "recalled_at TEXT NOT NULL" \
        "confidence REAL NOT NULL DEFAULT 0.5" \
        "visibility TEXT NOT NULL DEFAULT 'private'"; do
        grep -qF "$required" "$schema" || fail "MI-3 schema lacks: $required"
    done
    grep -q 'valid_to' "$schema" && fail "MI-3 schema reintroduces valid_to (forgotten means deleted)"
    pass "MI-3 schema keeps provenance, decay clock and confidence NOT NULL; no valid_to"

    # MI-4 — canonical-key validation at every store entry.
    store="$KASK_ROOT/crates/hkask-memory/src/memory_store.rs"
    grep -q 'pub fn is_canonical_entity_key' \
        "$KASK_ROOT/crates/hkask-storage/src/entity_ref.rs" \
        || fail "MI-4 canonical charset predicate missing from hkask-storage"
    grep -q 'pub use hkask_storage::is_canonical_entity_key' "$store" \
        || fail "MI-4 MemoryStore does not re-export the canonical charset predicate"
    for entry in store store_batch_replacing_key_atomic publish_corpus_batch; do
        awk -v fn="$entry" '
            index($0, "pub fn " fn "(") { inside = 1 }
            inside && index($0, "validate_entity_key(") { print "ok"; exit }
            inside && /^    (pub )?fn / && !index($0, "pub fn " fn "(") { exit }
        ' "$store" | grep -q ok || fail "MI-4 MemoryStore::$entry does not call validate_entity_key"
    done
    pass "MI-4 canonical-key validation at every MemoryStore entry"

    # MI-5 — every recall surface resets the decay clock in production code.
    for file in kask/crates/kask_bridge/src/memory.rs \
        kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs \
        kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs; do
        [ -f "$REPO_ROOT/$file" ] || fail "MI-5 missing recall surface: $file"
        production_slice "$REPO_ROOT/$file" | grep -q '\.touch_recall(' \
            || fail "MI-5 $file never resets the decay clock before its test module"
    done
    pass "MI-5 every recall surface resets the decay clock"

    # MI-6 — confidence is range-checked at the type.
    grep -q '(0.0..=1.0).contains(&value)' "$KASK_ROOT/crates/hkask-types/src/visibility.rs" \
        || fail "MI-6 Confidence no longer range-checks [0.0, 1.0]"
    pass "MI-6 Confidence range-checked at the type"

    # MI-7 — the schema mirrors the tagging floor; the co-occurrence table is gone.
    schema="$KASK_ROOT/crates/hkask-storage/src/core/sql/schema.sql"
    [ -f "$schema" ] || fail "MI-7 missing schema: $schema"
    for required in \
        "ontology TEXT NOT NULL CHECK (json_valid(ontology)" \
        "COALESCE(length(json_extract(ontology, '\$.dc_type')), 0) > 0" \
        "COALESCE(length(json_extract(ontology, '\$.dc_source')), 0) > 0"; do
        grep -qF "$required" "$schema" || fail "MI-7 schema lacks the tagging floor: $required"
    done
    grep -q 'memory_links' "$schema" && fail "MI-7 schema still carries memory_links"
    pass "MI-7 schema enforces the tagging floor and memory_links is gone"

    # MI-8 — both HMemStore insert paths refuse untagged rows.
    store="$KASK_ROOT/crates/hkask-storage/src/hmem.rs"
    grep -q 'pub fn is_tagged(&self) -> bool' \
        "$KASK_ROOT/crates/hkask-types/src/hmem_ontology.rs" \
        || fail "MI-8 HMemOntology::is_tagged missing"
    for entry in 'pub fn insert(&self' 'pub(crate) fn insert_on('; do
        awk -v fn="$entry" '
            index($0, fn) { inside = 1 }
            inside && index($0, "tagged_ontology(h_mem)?") { print "ok"; exit }
            inside && /^    (pub[^ ]* )?fn / && !index($0, fn) { exit }
        ' "$store" | grep -q ok \
            || fail "MI-8 HMemStore::$entry does not call tagged_ontology(h_mem)?"
    done
    pass "MI-8 both HMemStore insert paths refuse untagged rows"

    # MI-9 — both recall surfaces order by relevance only; the co-occurrence
    # ranking and its table are gone from production code.
    for file in kask/crates/kask_bridge/src/memory.rs \
        kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs; do
        [ -f "$REPO_ROOT/$file" ] || fail "MI-9 missing recall surface: $file"
        production_slice "$REPO_ROOT/$file" | grep -q 'rank_by_relevance(' \
            || fail "MI-9 $file does not order by rank_by_relevance before its test module"
    done
    hits="$(production_hits 'record_co_occurrence|\.connectedness\(|\b(FROM|INTO)[[:space:]]+memory_links\b' '')"
    [ -z "$hits" ] || fail "MI-9 retired co-occurrence ranking in production: $hits"
    pass "MI-9 recall ranks by relevance only; co-occurrence is gone"
}

selftest() {
    local rel out rc
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    for rel in kask/crates/hkask-storage/src/core/sql/schema.sql \
        kask/crates/hkask-storage/src/hmem.rs \
        kask/crates/hkask-storage/src/entity_ref.rs \
        kask/crates/hkask-memory/src/memory_store.rs \
        kask/crates/hkask-types/src/visibility.rs \
        kask/crates/hkask-types/src/hmem_ontology.rs \
        kask/crates/kask_bridge/src/memory.rs \
        kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs \
        kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs; do
        mkdir -p "$tmp/$(dirname "$rel")"
        cp "$REPO_ROOT/$rel" "$tmp/$rel"
    done
    run_gate() { KASK_ROOT="$tmp/kask" bash "$HERE/check-memory-invariants.sh"; }
    restore() { cp "$REPO_ROOT/$1" "$tmp/$1"; }
    # $1 = invariant id, $2 = description. The gate must fail and name the id.
    expect_fail() {
        out="$(run_gate 2>&1)"; rc=$?
        if [ "$rc" -eq 0 ] || ! grep -q "\[FAIL\] $1" <<<"$out"; then
            fail "selftest: '$2' must fail the gate naming $1"
        fi
    }

    # Positive control: the unmodified files pass.
    run_gate >/dev/null || fail "selftest: the clean fixture must pass"

    local violator="$tmp/kask/crates/hkask-memory/src/violator.rs"
    printf 'fn bypass() {\n    sql("INSERT INTO hmems (id) VALUES (1)");\n}\n' > "$violator"
    expect_fail MI-1 "raw INSERT INTO hmems outside HMemStore"
    rm "$violator"

    sed -i 's/canonical_entity_key(h_mem)?/canonical_entity_key_removed(h_mem)?/g' \
        "$tmp/kask/crates/hkask-storage/src/hmem.rs"
    expect_fail MI-2 "HMemStore insert path skips the canonical charset floor"
    restore kask/crates/hkask-storage/src/hmem.rs

    sed -i 's/strip_prefix("skill:")/strip_prefix_removed("skill:")/' \
        "$tmp/kask/crates/hkask-memory/src/memory_store.rs"
    expect_fail MI-2 "MemoryStore loses the retired skill: prefix rule"
    restore kask/crates/hkask-memory/src/memory_store.rs

    sed -i "s/recalled_at TEXT NOT NULL/recalled_at TEXT NOT NULL, valid_to TEXT/" \
        "$tmp/kask/crates/hkask-storage/src/core/sql/schema.sql"
    expect_fail MI-3 "valid_to back in the schema"
    restore kask/crates/hkask-storage/src/core/sql/schema.sql

    sed -i '/validate_entity_key(entry.entity_ref.as_str())?;/d' "$tmp/kask/crates/hkask-memory/src/memory_store.rs"
    expect_fail MI-4 "publish_corpus_batch without canonical-key validation"
    restore kask/crates/hkask-memory/src/memory_store.rs

    sed -i 's/\.touch_recall(/.touch_recall_removed(/g' "$tmp/kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs"
    expect_fail MI-5 "curator recall without a decay-clock reset"
    restore kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs

    sed -i 's/\.touch_recall(/.touch_recall_removed(/g' "$tmp/kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs"
    expect_fail MI-5 "curator tools_read recall without a decay-clock reset"
    restore kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs

    sed -i 's/(0.0..=1.0).contains(&value)/(0.0..=2.0).contains(\&value)/' "$tmp/kask/crates/hkask-types/src/visibility.rs"
    expect_fail MI-6 "confidence range widened"
    restore kask/crates/hkask-types/src/visibility.rs

    sed -i 's/ontology TEXT NOT NULL CHECK/ontology TEXT CHECK/' \
        "$tmp/kask/crates/hkask-storage/src/core/sql/schema.sql"
    expect_fail MI-7 "ontology loses its NOT NULL tagging floor"
    restore kask/crates/hkask-storage/src/core/sql/schema.sql

    printf '\nCREATE TABLE memory_links (entity_a TEXT, entity_b TEXT);\n' >> \
        "$tmp/kask/crates/hkask-storage/src/core/sql/schema.sql"
    expect_fail MI-7 "memory_links returns to the schema"
    restore kask/crates/hkask-storage/src/core/sql/schema.sql

    sed -i '0,/tagged_ontology(h_mem)?/s//tagged_ontology_removed(h_mem)?/' \
        "$tmp/kask/crates/hkask-storage/src/hmem.rs"
    expect_fail MI-8 "HMemStore::insert skips the tagging floor"
    restore kask/crates/hkask-storage/src/hmem.rs

    sed -i 's/pub fn is_tagged/pub fn is_tagged_removed/' \
        "$tmp/kask/crates/hkask-types/src/hmem_ontology.rs"
    expect_fail MI-8 "is_tagged predicate removed"
    restore kask/crates/hkask-types/src/hmem_ontology.rs

    sed -i 's/hkask_memory::rank_by_relevance(/hkask_memory::rank_by_relevance_removed(/' \
        "$tmp/kask/crates/kask_bridge/src/memory.rs"
    expect_fail MI-9 "bridge recall without relevance-only ranking"
    restore kask/crates/kask_bridge/src/memory.rs

    sed -i 's/hkask_memory::rank_by_relevance(/hkask_memory::rank_by_relevance_removed(/' \
        "$tmp/kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs"
    expect_fail MI-9 "curator recall without relevance-only ranking"
    restore kask/mcp-servers/hkask-mcp-curator/src/tools_read.rs

    printf 'fn retired() {\n    record_co_occurrence();\n}\n' > "$violator"
    expect_fail MI-9 "record_co_occurrence returns"
    rm "$violator"

    printf 'fn retired(x: &T) {\n    let _ = x.connectedness(y);\n}\n' > "$violator"
    expect_fail MI-9 ".connectedness( returns"
    rm "$violator"

    printf 'fn retired() {\n    let _ = sql("SELECT * FROM memory_links");\n}\n' > "$violator"
    expect_fail MI-9 "memory_links query returns"
    rm "$violator"

    echo "selftest: clean fixture passes; all injected violations fail"
}

case "${1:-}" in
    --selftest) selftest ;;
    '') check_all ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 1 ;;
esac
