#!/usr/bin/env bash
#
# ADVISORY AGENT TOOL — unwired from push/CI enforcement by operator
# mandate 2026-10-31 (the rules-that-don't-improve-code-quality cut).
# Run it voluntarily; nothing blocks a push or fails CI on it. Re-wiring
# it into kask/githooks/pre-push or .github/workflows/kask-invariants.yml
# requires an explicit operator decision.
# Diagram-registry parity gate (DOCUMENTATION_STANDARDS.md §4): every
# current-state Mermaid block under kask/docs carries exactly one
# DIAGRAM_ALIGNMENT record, and the DIAGRAMS_INDEX registry row count
# agrees — implementation fences == records == index rows. The 2026-10-05
# deep-alignment run found the compaction spec's diagram unregistered and the
# index prose miscounting (107 records vs 108 blocks); this gate makes that
# drift fail CI. The standards' §4.2 format example (`id: DIAG-<AREA>-<NNN>`)
# is the one sanctioned placeholder and is excluded from the record count.
#
# §4.2 also permits an operator-retained `status: "Proposed"` plan under
# kask/docs/plans/ to carry conceptual future-state Mermaid without
# implementation alignment until implementation begins. Such a fence is
# excluded from the implementation count only when the document states
# both "This is a plan only" and "Implementation is not yet authorized"
# before its first Mermaid block. The block's conceptual content is a
# review judgment; the gate enforces the document-level conditions.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
DOCS_ROOT=${DOCS_ROOT:-"$root/kask/docs"}
INDEX=${INDEX:-"$DOCS_ROOT/DIAGRAMS_INDEX.md"}

fail() {
    echo "FAIL: $1" >&2
    exit 1
}

[ -d "$DOCS_ROOT" ] || fail "docs root not found at $DOCS_ROOT"
[ -f "$INDEX" ] || fail "diagram index not found at $INDEX"

# `grep -c` exits 1 when nothing matches; the `|| true` guards keep that
# (an empty count is a valid reading, not an error) from aborting under
# `set -euo pipefail` — the awk END block still prints the sum.
total_fences=$(grep -rc '```mermaid' "$DOCS_ROOT" --include='*.md' | awk -F: '{s+=$2} END {print s+0}' || true)
id_lines=$(grep -rc '^id: DIAG-' "$DOCS_ROOT" --include='*.md' | awk -F: '{s+=$2} END {print s+0}' || true)
placeholders=$(grep -rc '^id: DIAG-<' "$DOCS_ROOT" --include='*.md' | awk -F: '{s+=$2} END {print s+0}' || true)
records=$((id_lines - placeholders))
rows=$(grep -c '^| `DIAG-' "$INDEX" || true)

conceptual=0
for plan in "$DOCS_ROOT"/plans/*.md; do
    [ -f "$plan" ] || continue
    grep -q '^status: "Proposed"' "$plan" || continue
    first_fence=$(grep -n '```mermaid' "$plan" | head -1 | cut -d: -f1 || true)
    [ -n "$first_fence" ] || continue
    plan_line=$(grep -ni 'This is a plan only' "$plan" | head -1 | cut -d: -f1 || true)
    auth_line=$(grep -ni 'Implementation is not yet authorized' "$plan" | head -1 | cut -d: -f1 || true)
    if [ -n "$plan_line" ] && [ -n "$auth_line" ] \
        && [ "$plan_line" -lt "$first_fence" ] \
        && [ "$auth_line" -lt "$first_fence" ]; then
        conceptual=$((conceptual + $(grep -c '```mermaid' "$plan")))
    fi
done
fences=$((total_fences - conceptual))

[ "$fences" = "$records" ] || fail "implementation mermaid fences ($fences) != DIAGRAM_ALIGNMENT records ($records; $id_lines id lines minus $placeholders format placeholders)"
[ "$fences" = "$rows" ] || fail "implementation mermaid fences ($fences) != DIAGRAMS_INDEX rows ($rows)"

# Verify per-ID presence and verified_date parity between inline DIAGRAM_ALIGNMENT
# blocks and DIAGRAMS_INDEX.md rows.
date_mismatches=$(awk '
  FNR==NR {
    if (/^\| `DIAG-/) {
      n = split($0, cols, "|")
      id = cols[2]; gsub(/^[[:space:]`]+|[[:space:]`]+$/, "", id)
      dt = ""
      for (i = 3; i <= n; i++) {
        c = cols[i]; gsub(/^[[:space:]]+|[[:space:]]+$/, "", c)
        if (c ~ /^[0-9]{4}-[0-9]{2}-[0-9]{2}$/) { dt = c; break }
      }
      idx[id] = dt
    }
    next
  }
  /<!-- DIAGRAM_ALIGNMENT/ { in_blk = 1; id = ""; dt = ""; next }
  in_blk && /^id:[[:space:]]*DIAG-/ { id = $2; next }
  in_blk && /^verified_date:/ { dt = $2; next }
  in_blk && /-->/ {
    in_blk = 0
    if (id != "" && id !~ /^DIAG-</) {
      if (!(id in idx)) {
        printf "missing in index: %s (%s)\n", id, FILENAME
      } else if (idx[id] != dt) {
        printf "verified_date mismatch for %s: index=%s inline=%s (%s)\n", id, idx[id], dt, FILENAME
      }
    }
  }
' "$INDEX" $(find "$DOCS_ROOT" -name '*.md' ! -path "$INDEX" | sort))

if [ -n "$date_mismatches" ]; then
    printf '%s\n' "$date_mismatches" >&2
    fail "DIAGRAM_ALIGNMENT vs DIAGRAMS_INDEX.md ID/date parity failed"
fi

printf 'diagram parity gate: %s implementation fences (%s total - %s conceptual) = %s records = %s index rows (IDs & dates aligned)\n' "$fences" "$total_fences" "$conceptual" "$records" "$rows"
