#!/usr/bin/env bash
#
# ADVISORY AGENT TOOL — deterministic Mermaid diagram git-churn staleness gate
# for `doc-update` Phase 4 / Phase 6 (card 5b1a6f25, incident a84203ed).
#
# For every inline `<!-- DIAGRAM_ALIGNMENT ... -->` block under $DOCS_ROOT
# (excluding the §4.2 format placeholder `DIAG-<AREA>-<NNN>`):
#   1. Parses `id`, `verified_date` (YYYY-MM-DD), and semicolon-separated
#      `verified_against` paths (stripping `:line`, `@symbol`, and ` (notes)`).
#   2. Fails if `verified_date` is missing/malformed or if any cited path does
#      not exist under $REPO_ROOT.
#   3. Counts commits in $REPO_ROOT touching the diagram's cited paths strictly
#      after `${verified_date} 23:59:59 +0000`. Any diagram with >= 1 commit
#      of churn after its `verified_date` is reported as STALE.
#
# Usage:
#   bash kask/scripts/check-diagram-git-churn.sh [--count-only]
#
# Exit codes:
#   0 — all diagrams have 0 churn commits after their verified_date and all
#       cited paths exist
#   1 — one or more diagrams are stale or have invalid/missing evidence paths
set -euo pipefail

count_only=0
if [ "${1:-}" = "--count-only" ]; then
    count_only=1
fi

REPO_ROOT="${REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
DOCS_ROOT="${DOCS_ROOT:-$REPO_ROOT/kask/docs}"

fail() {
    echo "FAIL: $1" >&2
    exit 1
}

[ -d "$DOCS_ROOT" ] || fail "docs root not found at $DOCS_ROOT"
git -C "$REPO_ROOT" rev-parse --git-dir >/dev/null 2>&1 || fail "not a git repository: $REPO_ROOT"

mapfile -t md_files < <(find "$DOCS_ROOT" -name '*.md' | sort)
if [ "${#md_files[@]}" -eq 0 ]; then
    fail "zero markdown files found under $DOCS_ROOT — refusing to pass vacuously"
fi

# Extract one tab-separated record per inline DIAGRAM_ALIGNMENT block:
#   id <TAB> file <TAB> verified_date <TAB> verified_against
mapfile -t records < <(
    awk '
      /<!-- DIAGRAM_ALIGNMENT/ { in_blk = 1; id = ""; dt = ""; va = ""; next }
      in_blk && /^id:[[:space:]]*/ {
        id = $0; sub(/^id:[[:space:]]*/, "", id); gsub(/[[:space:]]+$/, "", id); next
      }
      in_blk && /^verified_date:[[:space:]]*/ {
        dt = $0; sub(/^verified_date:[[:space:]]*/, "", dt); gsub(/[[:space:]]+$/, "", dt); next
      }
      in_blk && /^verified_against:[[:space:]]*/ {
        va = $0; sub(/^verified_against:[[:space:]]*/, "", va); gsub(/[[:space:]]+$/, "", va); next
      }
      in_blk && /-->/ {
        in_blk = 0
        if (id != "" && id !~ /^DIAG-</) {
          printf "%s\t%s\t%s\t%s\n", id, FILENAME, dt, va
        }
      }
    ' "${md_files[@]}"
)

checked=0
stale=0
missing_paths=0

for rec in "${records[@]}"; do
    IFS=$'\t' read -r diag_id diag_file verified_date verified_against <<< "$rec"
    checked=$((checked + 1))
    rel_file="${diag_file#"$REPO_ROOT"/}"

    if [[ ! "$verified_date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then
        stale=$((stale + 1))
        if [ "$count_only" -eq 0 ]; then
            printf 'STALE %s (%s): invalid or missing verified_date=%q\n' "$diag_id" "$rel_file" "$verified_date"
        fi
        continue
    fi

    # Strip parenthetical notes "(...)" before splitting on ';' so semicolons
    # inside notes do not fragment paths. Only path-shaped tokens (containing
    # '/' or root repo files like Cargo.toml / DIVERGENCE.md) are checked as
    # repo paths; prose clauses without a path are ignored, while any missing
    # path-shaped token or zero resolvable paths fails closed.
    cleaned_va=$(printf '%s' "$verified_against" | sed -E 's/\([^)]*\)//g')
    declare -A seen_paths=()
    valid_paths=()
    diag_missing=()
    IFS=';' read -r -a raw_items <<< "$cleaned_va"
    for item in "${raw_items[@]}"; do
        # Trim whitespace
        p="${item#"${item%%[![:space:]]*}"}"
        p="${p%"${p##*[![:space:]]}"}"
        [ -z "$p" ] && continue
        # Strip line/symbol anchors ":..." or "@...", trailing spaces, and backticks.
        p="${p%%:*}"
        p="${p%%@*}"
        p="${p%% *}"
        p="${p#\`}"
        p="${p%\`}"
        p="${p%,}"
        [ -z "$p" ] && continue
        if [[ "$p" != */* ]] && [[ ! "$p" =~ ^(Cargo\.toml|DIVERGENCE\.md|AGENTS\.md|\.rules)$ ]]; then
            continue
        fi
        [ -n "${seen_paths[$p]+x}" ] && continue
        seen_paths["$p"]=1
        if [ -e "$REPO_ROOT/$p" ]; then
            valid_paths+=("$p")
        else
            diag_missing+=("$p")
        fi
    done
    unset seen_paths

    if [ "${#diag_missing[@]}" -gt 0 ]; then
        missing_paths=$((missing_paths + ${#diag_missing[@]}))
        stale=$((stale + 1))
        if [ "$count_only" -eq 0 ]; then
            printf 'STALE %s (%s): verified_date=%s missing_paths=%s\n' \
                "$diag_id" "$rel_file" "$verified_date" "$(IFS=,; echo "${diag_missing[*]}")"
        fi
        continue
    fi

    if [ "${#valid_paths[@]}" -eq 0 ]; then
        stale=$((stale + 1))
        if [ "$count_only" -eq 0 ]; then
            printf 'STALE %s (%s): verified_date=%s no resolvable verified_against paths\n' \
                "$diag_id" "$rel_file" "$verified_date"
        fi
        continue
    fi

    churn_count=$(
        git -C "$REPO_ROOT" log --format=%cs -- "${valid_paths[@]}" \
            | awk -v d="$verified_date" '$1 > d { c++ } END { print c+0 }'
    )
    if [ "$churn_count" -gt 0 ]; then
        latest_date=$(
            git -C "$REPO_ROOT" log -1 --format=%cs -- "${valid_paths[@]}"
        )
        stale=$((stale + 1))
        if [ "$count_only" -eq 0 ]; then
            printf 'STALE %s (%s): verified_date=%s churn_commits=%s latest_code_date=%s\n' \
                "$diag_id" "$rel_file" "$verified_date" "$churn_count" "$latest_date"
        fi
    fi
done

if [ "$count_only" -eq 1 ]; then
    printf '%s\n' "$stale"
    [ "$stale" -eq 0 ]
    exit $?
fi

printf 'diagram git-churn gate: %s diagrams checked, %s stale (%s missing paths)\n' \
    "$checked" "$stale" "$missing_paths"
[ "$stale" -eq 0 ]
