#!/usr/bin/env bash
# Self-test for reanchor-doc-citations.sh (and the resolve-citation-anchor.sh
# --extent mode it depends on).
#
# Institutionalizes the .rules trap "A CI gate must be shown to fail before
# its status: enforced is trusted" for the repair tool: a re-anchorer that
# cannot be shown to repair (and to refuse where it must refuse) is not a
# tool. Pins the classes observed across the four live push batches
# (2026-12-10/11) plus the tool's own safety contract:
#
#   1.  CITE_RE equality with the drift gate (the tool's token stream must
#       be the gate's, or its rewrites target a different language).
#   2.  A green gate → 0 findings, exit 0, nothing touched.
#   3.  Plain full-path drift → rewritten to the symbol's current start,
#       gate green after, exit 0; a clean sibling doc untouched.
#   4.  Continuation inheritance across consecutive lines (the gate's
#       adjacency rule) → the continuation re-anchored.
#   5.  Range citation → re-anchored to the definition's MEASURED extent
#       (never a width-preserving shift); a width change is reported.
#   6.  Ambiguous symbol (two `dup` definitions) → skipped with a report,
#       doc unchanged, exit 1 — a rename is a human judgment.
#   7.  Missing symbol → skipped, doc unchanged, exit 1.
#   8.  Collision guard: one line holds an identical `:1@beta` continuation
#       under TWO different inherited paths; only one is this finding's —
#       the line is skipped and reported, never blanket-replaced.
#   9.  --dry-run: plans printed, doc byte-identical, exit 1.
#  10.  --refresh-baseline: after a verified-green repair the fixture-local
#       drift baseline is pinned to the fixture HEAD.
#  11.  resolve-citation-anchor.sh --extent (START<TAB>END, END inclusive):
#       plain, impl-qualified, and impl-block names; --find unchanged.
#  12.  In-flight cited file (uncommitted shift): the note is printed and
#       the re-anchor targets the tree state, then verifies green.
#  13.  Same-line combined anchor `file:L@A,L@B`: the prefixless second
#       anchor (`L@B`) IS re-anchored, not missed by a file:line-only
#       substitution — the class this tool was built to repair mechanically.
#
# Exit codes: 0 = every case behaved as expected, 1 = a case misbehaved.
set -uo pipefail

KASK_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TOOL_REAL="$KASK_ROOT/scripts/reanchor-doc-citations.sh"
GATE_REAL="$KASK_ROOT/scripts/check-docs-citation-drift.sh"
RESOLVER_REAL="$KASK_ROOT/scripts/resolve-citation-anchor.sh"
[ -f "$TOOL_REAL" ] || { echo "FAIL: tool not found at $TOOL_REAL"; exit 1; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
git init -q "$WORK"
git -C "$WORK" config user.email selftest@local
git -C "$WORK" config user.name selftest

# Fixture-local copies: $0's SCRIPT_DIR decides where the tool finds the
# gate, the resolver, and the baseline — a --refresh case writing into the
# REAL kask/scripts/citation-drift-audit-hash.txt would pollute the
# ratchet it pins (same isolation rule as the drift gate's selftest).
mkdir -p "$WORK/kask/scripts" "$WORK/kask/ast-grep/rules" "$WORK/src" "$WORK/docs"
cp "$TOOL_REAL" "$GATE_REAL" "$RESOLVER_REAL" "$KASK_ROOT/scripts/ast-grep.sh" "$WORK/kask/scripts/"
cp "$KASK_ROOT/ast-grep/rules/rust-definitions.yml" "$WORK/kask/ast-grep/rules/"
cp "$KASK_ROOT/ast-grep/rules/rust-impls.yml" "$WORK/kask/ast-grep/rules/"
TOOL="$WORK/kask/scripts/reanchor-doc-citations.sh"
GATE="$WORK/kask/scripts/check-docs-citation-drift.sh"
RESOLVER="$WORK/kask/scripts/resolve-citation-anchor.sh"

# Fixture sources. alpha 1-3, beta 5-7, dup 9-11 AND dup 13-15 (ambiguous),
# Widg 17-19, impl Widg 21-25, Widg::m 22-24; other.rs beta 1-3, zeta 5-7.
cat > "$WORK/src/widget.rs" <<'RS'
pub fn alpha() -> u32 {
    1
}

pub fn beta() -> u32 {
    2
}

pub fn dup() -> u32 {
    4
}

pub fn dup() -> u32 {
    5
}

pub struct Widg {
    pub v: u32,
}

impl Widg {
    fn m(&self) -> u32 {
        7
    }
}
RS
cat > "$WORK/src/other.rs" <<'RS'
pub fn beta() -> u32 {
    9
}

pub fn zeta() -> u32 {
    3
}
RS

echo "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef" > "$WORK/kask/scripts/citation-drift-audit-hash.txt"
git -C "$WORK" add -A
git -C "$WORK" commit -qm fixture

FAILURES=0
DOC="docs/case.md"    # relative to $WORK; DOCS_ROOT is absolute below

# run_tool <label> <expected-exit> [-- dry-run|--refresh-baseline]
run_tool() {
  local label=$1 expected=$2; shift 2
  ( cd "$WORK" && REPO_ROOT="$WORK" DOCS_ROOT="$WORK/docs" bash "$TOOL" "$@" ) > "$WORK/tool.log" 2>&1
  local rc=$?
  if [ "$rc" -eq "$expected" ]; then
    echo "ok: $label (exit $rc)"
  else
    echo "FAIL: $label — expected exit $expected, got $rc" >&2
    sed 's/^/    /' "$WORK/tool.log" >&2
    FAILURES=$((FAILURES + 1))
  fi
}

expect_in_log() { # expect_in_log <label> <pattern>
  if grep -q "$2" "$WORK/tool.log"; then
    echo "ok: $1"
  else
    echo "FAIL: $1 — pattern '$2' not in tool.log:" >&2
    sed 's/^/    /' "$WORK/tool.log" >&2
    FAILURES=$((FAILURES + 1))
  fi
}

expect_in_doc() { # expect_in_doc <label> <pattern>
  if grep -q "$2" "$WORK/$DOC"; then
    echo "ok: $1"
  else
    echo "FAIL: $1 — pattern '$2' not in $WORK/$DOC" >&2
    FAILURES=$((FAILURES + 1))
  fi
}

expect_not_in_doc() { # expect_not_in_doc <label> <pattern>
  if grep -q "$2" "$WORK/$DOC"; then
    echo "FAIL: $1 — pattern '$2' still in $WORK/$DOC" >&2
    FAILURES=$((FAILURES + 1))
  else
    echo "ok: $1"
  fi
}

reset_docs() { rm -f "$WORK/docs"/*.md; : > "$WORK/$DOC"; }

# ── 1. CITE_RE equality with the gate ─────────────────────────────────────
gate_re=$(grep -m1 "^CITE_RE=" "$GATE" | sed "s/^CITE_RE='//; s/'$//")
tool_re=$(grep -m1 "^CITE_RE=" "$TOOL" | sed "s/^CITE_RE='//; s/'$//")
if [ -n "$gate_re" ] && [ "$gate_re" = "$tool_re" ]; then
  echo "ok: CITE_RE matches the drift gate's"
else
  echo "FAIL: CITE_RE drift between gate and tool:
  gate: $gate_re
  tool: $tool_re" >&2
  FAILURES=$((FAILURES + 1))
fi

# ── 2. Green gate → 0 findings, exit 0 ────────────────────────────────────
reset_docs
echo 'Correct: `src/widget.rs:1@alpha` cites the top function.' > "$WORK/$DOC"
run_tool "green gate is a clean no-op" 0
expect_in_log "green reports zero findings" "0 findings"

# ── 3. Plain full-path drift → rewritten, gate green ──────────────────────
reset_docs
echo 'Drifted: `src/widget.rs:1@beta` and a clean sibling doc stays untouched.' > "$WORK/$DOC"
echo 'Clean: `src/widget.rs:1@alpha`.' > "$WORK/docs/sibling.md"
sha256sum "$WORK/docs/sibling.md" > "$WORK/sibling.sha"
run_tool "plain drift repairs and verifies green" 0
expect_in_doc "citation re-anchored to line 5" 'src/widget.rs:5@beta'
expect_not_in_doc "stale citation gone" 'src/widget.rs:1@beta'
if sha256sum -s -c "$WORK/sibling.sha" 2>/dev/null || sha256sum -c "$WORK/sibling.sha" >/dev/null 2>&1; then
  echo "ok: clean sibling doc untouched"
else
  echo "FAIL: clean sibling doc was modified" >&2
  FAILURES=$((FAILURES + 1))
fi

# ── 4. Continuation inheritance across consecutive lines ──────────────────
reset_docs
printf 'Correct: `src/widget.rs:1@alpha` sets the path,\nand `:1@beta` inherits it one line later.\n' > "$WORK/$DOC"
run_tool "consecutive-line continuation re-anchored" 0
expect_in_doc "continuation re-anchored" ':5@beta'
expect_not_in_doc "stale continuation gone" ':1@beta'

# ── 5. Range citation → measured extent, width change reported ────────────
reset_docs
echo 'Sub-range: `src/widget.rs:2-3@beta` cited two of beta lines once.' > "$WORK/$DOC"
run_tool "range re-anchored to the measured extent" 0
expect_in_doc "range re-anchored to full extent" 'src/widget.rs:5-7@beta'
expect_not_in_doc "stale range gone" 'src/widget.rs:2-3@beta'
expect_in_log "width change reported" 'width 2 -> 3'

# ── 6. Ambiguous symbol → skipped, doc unchanged, exit 1 ─────────────────
reset_docs
echo 'Ambiguous: `src/widget.rs:1@dup` could be either dup.' > "$WORK/$DOC"
run_tool "ambiguous symbol refused" 1
expect_in_log "ambiguity reported" 'skip (ambiguous)'
expect_in_doc "ambiguous citation untouched" 'src/widget.rs:1@dup'

# ── 7. Missing symbol → skipped, doc unchanged, exit 1 ────────────────────
reset_docs
echo 'Missing: `src/widget.rs:1@nosuch` no longer exists.' > "$WORK/$DOC"
run_tool "missing symbol refused" 1
expect_in_log "missing reported" 'skip (missing)'
expect_in_doc "missing citation untouched" 'src/widget.rs:1@nosuch'

# ── 8. Collision guard: identical continuation under two paths ───────────
reset_docs
echo 'Both `src/widget.rs:1@alpha,1@beta` and `src/other.rs:5@zeta,1@beta` on one line.' > "$WORK/$DOC"
run_tool "collision refused, not blanket-replaced" 1
expect_in_log "ambiguous-target report" 'skip (ambiguous-target)'
expect_in_doc "colliding line untouched" 'src/widget.rs:1@alpha,1@beta'
expect_in_doc "correct other.rs citation untouched" 'src/other.rs:5@zeta,1@beta'

# ── 9. --dry-run: plan printed, doc byte-identical ────────────────────────
reset_docs
echo 'Drifted: `src/widget.rs:1@beta` for the dry run.' > "$WORK/$DOC"
sha256sum "$WORK/$DOC" > "$WORK/doc.sha"
run_tool "dry run exits 1 on drift" 1 --dry-run
expect_in_log "plan printed" "plan: .*:1@beta -> :5@beta"
expect_in_log "dry run edits nothing" "no files edited"
if sha256sum -s -c "$WORK/doc.sha" 2>/dev/null || sha256sum -c "$WORK/doc.sha" >/dev/null 2>&1; then
  echo "ok: dry run left the doc byte-identical"
else
  echo "FAIL: dry run modified the doc" >&2
  FAILURES=$((FAILURES + 1))
fi

# ── 10. --refresh-baseline pins the fixture HEAD after a green repair ────
reset_docs
echo 'Drifted: `src/widget.rs:1@beta` before the refresh.' > "$WORK/$DOC"
run_tool "repair with baseline refresh" 0 --refresh-baseline
head_now=$(cat "$WORK/kask/scripts/citation-drift-audit-hash.txt")
head_git=$(git -C "$WORK" rev-parse HEAD)
if [ "$head_now" = "$head_git" ]; then
  echo "ok: baseline pinned to the fixture HEAD"
else
  echo "FAIL: baseline '$head_now' != fixture HEAD '$head_git'" >&2
  FAILURES=$((FAILURES + 1))
fi
expect_in_doc "refresh case still repaired" 'src/widget.rs:5@beta'

# ── 11. Resolver --extent (the oracle the tool depends on) ────────────────
check_pair() { # check_pair <label> <expected-start> <expected-end> <file> <name>
  local out rc
  out=$( ( cd "$WORK" && bash "$RESOLVER" --extent "$4" "$5" 2>/dev/null) ) || true
  if [ "$out" = "$(printf '%s\t%s' "$2" "$3")" ]; then
    echo "ok: $1"
  else
    echo "FAIL: $1 — expected '$2<TAB>$3', got '$out'" >&2
    FAILURES=$((FAILURES + 1))
  fi
}
check_pair "extent of a plain fn" 5 7 "src/widget.rs" beta
check_pair "extent of an impl-qualified method" 22 24 "src/widget.rs" "Widg::m"
check_pair "extent of an impl block" 21 25 "src/widget.rs" "impl Widg"
find_out=$( ( cd "$WORK" && bash "$RESOLVER" --find "src/widget.rs" beta 2>/dev/null) ) || true
if [ "$find_out" = "5" ]; then
  echo "ok: --find still prints the start line alone"
else
  echo "FAIL: --find output changed — got '$find_out'" >&2
  FAILURES=$((FAILURES + 1))
fi

# ── 12. In-flight cited file → the note, never a silent tree anchor ──────
reset_docs
# Uncommitted shift: two lines prepended, so beta moves 5 -> 7 in the
# tree while the fixture HEAD still has it at 5 (the concurrent-session
# shape the live 2026-12-11 specimen hit).
sed -i '1i // in-flight edit\n// in-flight edit' "$WORK/src/widget.rs"
echo 'Drifted against in-flight code: `src/widget.rs:1@beta`.' > "$WORK/$DOC"
run_tool "in-flight repair verifies green against the tree" 0
expect_in_log "in-flight note printed" 'note: src/widget.rs has uncommitted changes'
expect_in_doc "re-anchored to the tree state (beta now 7)" 'src/widget.rs:7@beta'

# ── 13. Same-line combined anchor `file:L@A,L@B`: the prefixless second
#      anchor IS re-anchored — a naive file:line substitution would miss it. ─
git -C "$WORK" checkout -q -- src/widget.rs   # undo case 12's in-flight edit
reset_docs
echo 'Combined: `src/widget.rs:1@alpha,1@beta` cites two anchors on one line.' > "$WORK/$DOC"
run_tool "same-line combined anchor repaired" 0
expect_in_doc "combined second anchor re-anchored to 5" 'src/widget.rs:1@alpha,5@beta'
expect_not_in_doc "stale prefixless anchor gone" ',1@beta'

echo ""
if [ "$FAILURES" -eq 0 ]; then
  echo "SELFTEST OK: reanchor-doc-citations.sh repairs, refuses, and reports as pinned."
  exit 0
fi
echo "SELFTEST FAIL: $FAILURES case(s) did not behave as expected." >&2
exit 1
