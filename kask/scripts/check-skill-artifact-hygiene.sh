#!/usr/bin/env bash
# CI/advisory gate: project skill source contains only live resources.
#
# A skill directory is source, not a run-output folder. Its non-SKILL.md
# companions must be referenced by another file (SKILL.md, code, tests, docs,
# or a receipt fence), and runtime residue (logs, build/cache directories,
# editor backups, PID/temp files, misplaced registry templates) is a failure.
# Run artifacts belong under the effective artifacts root at
# skills/<skill>/<YYYY-MM-DD>-<run>/ per
# kask/docs/architecture/standardized-artifact-storage.md.
#
# Exit: 0 clean, 1 violation, 2 scan setup/search failure.
# Usage: bash kask/scripts/check-skill-artifact-hygiene.sh
# Selftest overrides: SKILLS_DIR=<dir> REFERENCE_ROOT=<dir> bash "$0"

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
SKILLS_DIR="${SKILLS_DIR:-$ROOT/.agents/skills}"
REFERENCE_ROOT="${REFERENCE_ROOT:-$ROOT}"

[ -d "$SKILLS_DIR" ] || { echo "FAIL: skills directory missing: $SKILLS_DIR" >&2; exit 2; }
[ -d "$REFERENCE_ROOT" ] || { echo "FAIL: reference root missing: $REFERENCE_ROOT" >&2; exit 2; }
SKILLS_DIR="$(cd "$SKILLS_DIR" && pwd -P)"
REFERENCE_ROOT="$(cd "$REFERENCE_ROOT" && pwd -P)"

TMP_SCAN="$(mktemp)"
TMP_LINKS="$(mktemp)"
TMP_COUNTS="$(mktemp)"
TMP_SKILL_COUNTS="$(mktemp)"
trap 'rm -f "$TMP_SCAN" "$TMP_LINKS" "$TMP_COUNTS" "$TMP_SKILL_COUNTS"' EXIT

if ! find -P "$SKILLS_DIR" -type f -print0 > "$TMP_SCAN"; then
    echo "FAIL: could not scan skill source: $SKILLS_DIR" >&2
    exit 2
fi
if ! find -P "$SKILLS_DIR" -type l -print > "$TMP_LINKS"; then
    echo "FAIL: could not scan skill symlinks: $SKILLS_DIR" >&2
    exit 2
fi

FAIL=0
files=0
companions=0
symlinks=0

# Count basenames without associative arrays so the gate also runs on Bash 3.2.
{
    while IFS= read -r -d '' count_file; do
        base="${count_file##*/}"
        case "$base" in
            SKILL.md|*.j2|*.tmp|*.partial|*.log|*.bak|*.pid|*.out|*.orig|*.rej|*.swp|*~) continue ;;
        esac
        printf '%s\n' "$base"
    done < "$TMP_SCAN"
} | awk '{count[$0]++} END {for (b in count) printf "%d\t%s\n", count[b], b}' > "$TMP_COUNTS"

{
    while IFS= read -r -d '' count_file; do
        base="${count_file##*/}"
        case "$base" in
            SKILL.md|*.j2|*.tmp|*.partial|*.log|*.bak|*.pid|*.out|*.orig|*.rej|*.swp|*~) continue ;;
        esac
        rel="${count_file#"$SKILLS_DIR"/}"
        printf '%s/%s\n' "${rel%%/*}" "$base"
    done < "$TMP_SCAN"
} | awk '{count[$0]++} END {for (k in count) printf "%d\t%s\n", count[k], k}' > "$TMP_SKILL_COUNTS"

lookup_count() {
    awk -F '\t' -v key="$2" '$2 == key {print $1; found=1; exit} END {if (!found) print 0}' "$1"
}

if git -C "$REFERENCE_ROOT" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    USE_GIT=1
else
    USE_GIT=0
fi

# ERE pattern with path-segment boundaries around a literal path.
path_pattern() {
    local escaped
    escaped="$(printf '%s' "$1" | sed 's/[][\.^$*+?(){}|\/]/\\&/g')"
    printf '(^|[^[:alnum:]_./-])%s([^[:alnum:]_./-]|$)' "$escaped"
}

# Print files referencing PATTERN, optionally restricted to DIR_ABS. The third
# argument is "regex" for path-boundary matching, otherwise fixed text. Exit 2
# on a search error; empty output is a valid no-reference result.
search_refs() {
    local pattern="$1" dir_abs="${2:-}" match_mode="${3:-fixed}"
    local out="" rc=0 self_rel="" dir_rel=""
    local -a spec=()
    local -a match_opts=(-F)

    [ "$match_mode" = regex ] && match_opts=(-E)

    case "$file" in
        "$REFERENCE_ROOT"/*) self_rel="${file#"$REFERENCE_ROOT"/}" ;;
    esac

    if [ "$USE_GIT" -eq 1 ] && { [ -z "$dir_abs" ] || [[ "$dir_abs" == "$REFERENCE_ROOT"/* ]]; }; then
        if [ -n "$dir_abs" ]; then
            dir_rel="${dir_abs#"$REFERENCE_ROOT"/}"
            spec+=(":(literal)$dir_rel")
        else
            spec+=(".")
        fi
        if [ -n "$self_rel" ]; then
            spec+=(":(literal,exclude)$self_rel")
        fi
        set +e
        out="$(git -C "$REFERENCE_ROOT" grep -l "${match_opts[@]}" --untracked --exclude-standard "$pattern" -- "${spec[@]}" 2>/dev/null)"
        rc=$?
        set -e
    else
        set +e
        if [ -n "$dir_abs" ]; then
            out="$(grep -r -l "${match_opts[@]}" --exclude-dir=.git --exclude-dir=target -- "$pattern" "$dir_abs" 2>/dev/null)"
        else
            out="$(grep -r -l "${match_opts[@]}" --exclude-dir=.git --exclude-dir=target -- "$pattern" "$REFERENCE_ROOT" 2>/dev/null)"
        fi
        rc=$?
        set -e
        if [ "$rc" -le 1 ]; then
            out="$(printf '%s\n' "$out" | grep -v -F -- "$file" || true)"
        fi
    fi

    if [ "$rc" -gt 1 ]; then
        echo "FAIL: reference search error (rc=$rc) for $pattern" >&2
        return 2
    fi
    printf '%s' "$out"
}

while IFS= read -r -d '' file; do
    files=$((files + 1))
    rel="${file#"$SKILLS_DIR"/}"
    base="${rel##*/}"
    skill="${rel%%/*}"
    skill_rel="${rel#"$skill"/}"
    skill_dir_abs="$SKILLS_DIR/$skill"

    case "$rel" in
        */*) ;;
        *)
            echo "FAIL: file directly under skills root: $rel"
            FAIL=1
            continue
            ;;
    esac

    case "/$rel/" in
        */target/*|*/node_modules/*|*/__pycache__/*|*/.venv/*|*/.cache/*)
            echo "FAIL: runtime directory artifact: $rel"
            FAIL=1
            continue
            ;;
    esac

    case "$base" in
        SKILL.md)
            continue
            ;;
        *.j2)
            echo "FAIL: registry template under skill source: $rel"
            FAIL=1
            continue
            ;;
        *.tmp|*.partial|*.log|*.bak|*.pid|*.out|*.orig|*.rej|*.swp|*~)
            echo "FAIL: runtime file artifact: $rel"
            FAIL=1
            continue
            ;;
    esac

    companions=$((companions + 1))
    refs=""
    if [ "$(lookup_count "$TMP_COUNTS" "$base")" -le 1 ]; then
        refs="$(search_refs "$base")" || exit 2
    else
        key="$skill/$base"
        if [ "$(lookup_count "$TMP_SKILL_COUNTS" "$key")" -gt 1 ]; then
            refs="$(search_refs "$(path_pattern "$skill_rel")" "$skill_dir_abs/SKILL.md" regex)" || exit 2
        else
            refs="$(search_refs "$(path_pattern "$base")" "$skill_dir_abs/SKILL.md" regex)" || exit 2
        fi
        if [ -z "$refs" ]; then
            refs="$(search_refs "$(path_pattern "$rel")" "" regex)" || exit 2
        fi
    fi

    if [ -z "$refs" ]; then
        echo "FAIL: unreferenced companion: $rel"
        FAIL=1
    fi
done < "$TMP_SCAN"

while IFS= read -r link; do
    [ -z "$link" ] && continue
    echo "FAIL: symlink in skill source: ${link#"$SKILLS_DIR"/}"
    FAIL=1
    symlinks=$((symlinks + 1))
done < "$TMP_LINKS"

if [ "$FAIL" -ne 0 ]; then
    echo "FAIL: skill artifact hygiene violations (see above)." >&2
    exit 1
fi

echo "OK: skill source clean — $files files ($companions companions), no runtime residue, symlinks, or unreferenced resources."
