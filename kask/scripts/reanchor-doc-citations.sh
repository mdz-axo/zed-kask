#!/usr/bin/env bash
# reanchor-doc-citations.sh — mechanical repair of the citation-drift
# gate's @sym findings, run before the commit instead of discovered at
# the push.
#
# Why (the live evidence): four consecutive push batches (2026-12-10/11)
# were reddened by the same class — code commits shift lines under
# `file:LINE@sym` citations, and the drift gate discovers it only at
# push time, where the pushed commit is sealed and cannot be repaired.
# Each hand fix was the same mechanical sequence: parse the gate's
# findings, resolve each cited symbol's current location, rewrite the
# citation. This tool is that sequence.
#
# What it does:
#   1. Runs check-docs-citation-drift.sh in-tree and parses its
#      `::error::citation-drift: DOC cites FILE:LINE@SYM — ...` findings.
#      The gate is the semantic authority: this tool never re-implements
#      citation VERDICTS — it reuses the gate's CITE_RE token stream
#      (pinned equal by the selftest) and mirrors the gate's continuation
#      state machine (full-path forms set the inherited path; `:LINE@sym`
#      / `,LINE@sym` continuations inherit it; a token-free line between
#      cited lines ends inheritance — so a same-line combined anchor
#      `FILE:L@A,L@B` is one full-path token plus one `,L@sym`
#      continuation, both re-anchored; selftest case 13 pins it).
#   2. For each unique finding, resolves the symbol's current location
#      with resolve-citation-anchor.sh --extent (START<TAB>END).
#   3. Rewrites the citation in the citing doc:
#        plain  :LINE@SYM       -> :NEW_START@SYM
#        range  :LINE-END@SYM   -> :NEW_START-NEW_END@SYM
#      Range ends are RE-MEASURED to the definition's full current
#      extent, never blind-shifted: a definition that grew gets its true
#      extent (live 2026-12-11 specimen: `keychain.rs:882-899@
#      provision_db_passphrase_string` had become 926-975 — a
#      width-preserving shift would have written 926-943). A width
#      change is reported per rewrite: a range that cited a SUB-range
#      is a judgment call the report surfaces, not one the tool makes.
#   4. Re-runs the gate to verify: green exits 0; remaining findings —
#      symbols the resolver cannot name (ambiguous or missing; a rename
#      is a human judgment) — are reported and exit 1.
#
# WHEN to run it: when the tree is the state about to be committed. A
# finding whose cited file carries UNCOMMITTED changes prints a note —
# the re-anchor targets the tree state, so the docs must be committed
# together with that code, or they will redden the push against the
# still-committed lines (the live 2026-12-11 specimen: a concurrent
# thread.rs refactor in flight made a tool run re-anchor 7 citations
# backward against it; the docs were reverted and re-anchored after
# that session's code landed instead).
#
# Safety contract:
#   - Only docs named in the gate's findings are touched, and only
#     citation tokens are rewritten (line-addressed sed, byte-preserving
#     elsewhere).
#   - A token is rewritten only when its inherited path basename matches
#     the finding's file — an identical `:5@beta` continuation under a
#     different file's path is that file's citation, not this finding's.
#   - When a line holds more textual occurrences of a token than the
#     state machine matched, the line is SKIPPED and reported — never a
#     blanket replacement.
#   - The drift baseline is never refreshed by default (pinning the audit
#     point is operator-earned, per the gate header's discipline);
#     --refresh-baseline runs the gate's --refresh after a verified-green
#     repair, and the refreshed baseline is committed with that change.
#
# Usage:
#   reanchor-doc-citations.sh [--dry-run] [--refresh-baseline]
#     REPO_ROOT honored (fixture/selftest use); DOCS_ROOT passes through
#     to the gate unchanged. --dry-run prints the planned rewrites and
#     edits nothing.
#
# Exit codes: 0 = green (nothing to fix, or everything fixed + verified);
#             1 = findings remain after the pass (judgment needed), or
#                 drift exists in --dry-run;
#             2 = usage/tooling error.
#
# Self-test: kask/scripts/check-reanchor-doc-citations-selftest.sh

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
DRIFT_GATE="$SCRIPT_DIR/check-docs-citation-drift.sh"
RESOLVER="$SCRIPT_DIR/resolve-citation-anchor.sh"
[ -f "$DRIFT_GATE" ] || { echo "FAIL: drift gate not found at $DRIFT_GATE" >&2; exit 2; }
[ -f "$RESOLVER" ] || { echo "FAIL: resolver not found at $RESOLVER" >&2; exit 2; }

REPO_ROOT="${REPO_ROOT:-$(git rev-parse --show-toplevel 2>/dev/null || true)}"
[ -n "$REPO_ROOT" ] && [ -d "$REPO_ROOT" ] || {
  echo "FAIL: no REPO_ROOT set and not inside a git repository." >&2
  exit 2
}
export REPO_ROOT
cd "$REPO_ROOT" || exit 2

DRY_RUN=0
REFRESH=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1 ;;
    --refresh-baseline) REFRESH=1 ;;
    *)
      echo "FAIL: unknown argument: $1" >&2
      echo "usage: $0 [--dry-run] [--refresh-baseline]" >&2
      exit 2
      ;;
  esac
  shift
done

# MUST match check-docs-citation-drift.sh's CITE_RE — the selftest pins
# the two equal, because this tool's token stream must be the gate's.
CITE_RE='[A-Za-z0-9_./-]+\.rs:[0-9]+(-[0-9]+)?(@[A-Za-z_][A-Za-z0-9_:]*)?|[:,][0-9]+(-[0-9]+)?@[A-Za-z_][A-Za-z0-9_:]*'

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

run_gate() { bash "$DRIFT_GATE" "$@"; }

# ── Pass 1: the gate's findings ────────────────────────────────────────────
run_gate > "$TMP/gate-first.log" 2>&1
FIRST_RC=$?
case $FIRST_RC in
  0)
    echo "reanchor: drift gate green — 0 findings, nothing to do."
    exit 0
    ;;
  2)
    echo "FAIL: drift gate tooling error (exit 2):" >&2
    cat "$TMP/gate-first.log" >&2
    exit 2
    ;;
esac

# One record per unique (doc, file, line, sym). Field split on the
# finding line: ::error::citation-drift: DOC cites FILE:LINE@SYM — ...
awk '
  $1 == "::error::citation-drift:" {
    doc = $2; cite = $4
    colon = index(cite, ":"); at = index(cite, "@")
    if (colon == 0 || at == 0) next
    file = substr(cite, 1, colon - 1)
    line = substr(cite, colon + 1, at - colon - 1)
    sym = substr(cite, at + 1)
    print doc "\t" file "\t" line "\t" sym
  }' "$TMP/gate-first.log" | sort -u > "$TMP/findings.tsv"

if [ ! -s "$TMP/findings.tsv" ]; then
  echo "FAIL: drift gate exit $FIRST_RC but no parseable @sym findings — refusing to run vacuously." >&2
  exit 2
fi
N_FINDINGS=$(wc -l < "$TMP/findings.tsv")
echo "reanchor: $N_FINDINGS unique @sym finding(s) from the drift gate."

# A finding whose cited file has uncommitted changes anchors docs to a
# tree state that is not yet committed — surface it, never decide it.
cut -f2 "$TMP/findings.tsv" | sort -u | while IFS= read -r f; do
  if [ -n "$(git diff --name-only HEAD -- "$f" 2>/dev/null)" ]; then
    echo "note: $f has uncommitted changes — re-anchors target the tree state; commit the code with the docs, or re-run after that session commits." >&2
  fi
done

# ── Pass 2: resolve each finding's current location ──────────────────────
: > "$TMP/planned.tsv"   # doc, file, line, sym, new_start, new_end
SKIPS=0
while IFS=$'\t' read -r doc file line sym; do
  pair=$(bash "$RESOLVER" --extent "$file" "$sym" 2> "$TMP/resolver.err")
  rc=$?
  case $rc in
    0) ;;
    1)
      echo "skip (missing): $doc cites $file:$line@$sym — symbol not found (renamed or removed?)" >&2
      SKIPS=$((SKIPS + 1))
      continue
      ;;
    2)
      echo "skip (ambiguous): $doc cites $file:$line@$sym — multiple definitions match:" >&2
      sed 's/^/    /' "$TMP/resolver.err" >&2
      SKIPS=$((SKIPS + 1))
      continue
      ;;
    *)
      echo "FAIL: resolver exit $rc for $file @$sym:" >&2
      cat "$TMP/resolver.err" >&2
      exit 2
      ;;
  esac
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$doc" "$file" "$line" "$sym" "${pair%%$'\t'*}" "${pair##*$'\t'}" >> "$TMP/planned.tsv"
done < "$TMP/findings.tsv"

# ── Pass 3: rewrite the citing docs ───────────────────────────────────────
reanchor_doc() { # reanchor_doc <doc> — plans and applies that doc's rewrites
  local doc=$1
  local -A target=()
  local tf tl ts tns tne
  while IFS=$'\t' read -r tf tl ts tns tne; do
    target["${tf##*/}|$tl|$ts"]="$tns"$'\t'"$tne"
  done < <(awk -F'\t' -v d="$doc" '$1 == d { print $2 "\t" $3 "\t" $4 "\t" $5 "\t" $6 }' "$TMP/planned.tsv")

  # The gate's own token stream, in textual order, with the gate's
  # continuation state machine mirrored exactly (see the header).
  local prev_line=0 last_path="" lineno t p rest linespec sym start
  local base val new_start new_end old_end new_spec new_token key
  local -a hitrecs=()
  while IFS= read -r rec; do
    lineno=${rec%%:*}; t=${rec#*:}
    [ "$lineno" -gt $((prev_line + 1)) ] && last_path=""
    prev_line=$lineno
    case "$t" in
      *\.rs:*)
        p=${t%%:*}
        last_path=$p
        rest=${t#*:}
        ;;
      :*|,*)
        [ -n "$last_path" ] || continue   # orphaned continuation: the gate logs it; never a rewrite target
        rest=${t:1}
        ;;
      *) continue ;;
    esac
    case "$rest" in
      *@*) sym=${rest#*@} ;;
      *) continue ;;                       # plain citation, no @sym: warn tier, not this tool's business
    esac
    linespec=${rest%%@*}
    start=${linespec%%-*}
    base=${last_path##*/}
    val=${target["$base|$start|$sym"]-}
    [ -n "$val" ] || continue
    new_start=${val%%$'\t'*}
    new_end=${val##*$'\t'}
    case "$linespec" in
      *-*)
        old_end=${linespec##*-}
        new_spec="$new_start-$new_end"
        ;;
      *)
        old_end=""
        new_spec="$new_start"
        ;;
    esac
    case "$t" in
      *\.rs:*) new_token="$p:$new_spec@$sym" ;;
      :*)      new_token=":$new_spec@$sym" ;;
      ,*)      new_token=",$new_spec@$sym" ;;
    esac
    hitrecs+=("$lineno"$'\t'"$t"$'\t'"$new_token"$'\t'"$linespec"$'\t'"$new_spec"$'\t'"$sym")
  done < <(grep -anoE "$CITE_RE" "$doc" || true)

  [ "${#hitrecs[@]}" -gt 0 ] || return 0

  # One apply per unique (lineno, old token); the count guard rejects a
  # line whose textual occurrences outnumber the state-machine matches.
  local -A hitcount=()
  local rec
  for rec in "${hitrecs[@]}"; do
    IFS=$'\t' read -r lnno old _ < <(printf '%s\n' "$rec")
    hitcount["$lnno|$old"]=$(( ${hitcount["$lnno|$old"]:-0} + 1 ))
  done
  local -a sedexpr=()
  local n_text n_target line old_esc w_old w_new is_range
  while IFS=$'\t' read -r lnno old new oldspec newspec sym; do
    n_target=${hitcount["$lnno|$old"]}
    line=$(sed -n "${lnno}p" "$doc")
    n_text=$(grep -o -F -- "$old" <<< "$line" | grep -c . || true)
    if [ "$n_text" -ne "$n_target" ]; then
      echo "skip (ambiguous-target): $doc:$lnno — $n_text textual occurrence(s) of '$old' but $n_target matched citation(s); rewrite by hand" >&2
      continue
    fi
    is_range=0; w_old=""; w_new=""
    case "$oldspec" in
      *-*)
        is_range=1
        w_old=$(( ${oldspec##*-} - ${oldspec%%-*} + 1 ))
        w_new=$(( ${newspec##*-} - ${newspec%%-*} + 1 ))
        ;;
    esac
    if [ "$DRY_RUN" -eq 1 ]; then
      echo "plan: $doc:$lnno :$oldspec@$sym -> :$newspec@$sym"
      [ "$is_range" -eq 1 ] && [ "$w_old" != "$w_new" ] && \
        echo "       (extent re-measured: width $w_old -> $w_new — the definition changed size; check sub-range intent)"
      continue
    fi
    echo "reanchor: $doc:$lnno :$oldspec@$sym -> :$newspec@$sym"
    [ "$is_range" -eq 1 ] && [ "$w_old" != "$w_new" ] && \
      echo "           (extent re-measured: width $w_old -> $w_new — the definition changed size; check sub-range intent)"
    old_esc=${old//./\\.}
    sedexpr+=(-e "${lnno}s|$old_esc|$new|g")
  done < <(printf '%s\n' "${hitrecs[@]}" | sort -u)

  if [ "$DRY_RUN" -eq 0 ] && [ "${#sedexpr[@]}" -gt 0 ]; then
    sed -i "${sedexpr[@]}" "$doc"
  fi
}

N_DOCS=$(cut -f1 "$TMP/planned.tsv" | sort -u | wc -l)
for doc in $(cut -f1 "$TMP/planned.tsv" | sort -u); do
  reanchor_doc "$doc"
done

if [ "$DRY_RUN" -eq 1 ]; then
  echo "reanchor: dry run — no files edited."
  exit 1
fi

# ── Pass 4: verify ─────────────────────────────────────────────────────────
run_gate > "$TMP/gate-verify.log" 2>&1
VERIFY_RC=$?
if [ "$VERIFY_RC" -eq 0 ]; then
  echo "reanchor: verified — drift gate green over re-anchored docs ($N_FINDINGS finding(s) across $N_DOCS doc(s))."
  if [ "$REFRESH" -eq 1 ]; then
    if run_gate --refresh > "$TMP/gate-refresh.log" 2>&1; then
      echo "reanchor: drift baseline refreshed to $(cat "$SCRIPT_DIR/citation-drift-audit-hash.txt" 2>/dev/null || echo '?') — commit it with this change."
    else
      echo "reanchor: --refresh-baseline FAILED (gate exit $?):" >&2
      cat "$TMP/gate-refresh.log" >&2
      exit 1
    fi
  else
    echo "reanchor: when this completes a re-anchoring pass, pin the audit point: $0 --refresh-baseline (or the gate's --refresh), committed with the change that earned it."
  fi
  exit 0
fi

echo "reanchor: $SKIPS finding(s) skipped as judgment items; the drift gate still reports:" >&2
grep '^::error::citation-drift:' "$TMP/gate-verify.log" >&2 || cat "$TMP/gate-verify.log" >&2
exit 1
