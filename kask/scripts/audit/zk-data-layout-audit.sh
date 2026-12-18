#!/usr/bin/env bash
# Read-only advisory audit of the visible artifact tree's layout.
#
# Reports top-level entries outside the canonical classes, files directly in a
# skill family or the skills root, run directories without manifest.json,
# runtime residue under skills/, symlinks, and empty directories. It never
# moves or deletes anything; policy and remediation live in
# kask/docs/architecture/standardized-artifact-storage.md.
#
# Effective root: ZK_DATA_DIR (test override), then kask.artifacts_dir from
# KASK_SETTINGS_FILE, then HKASK_ARTIFACTS_DIR, then XDG_DOCUMENTS_DIR/HOME.
# Usage: bash kask/scripts/audit/zk-data-layout-audit.sh
# Root override: ZK_DATA_DIR=<dir> bash kask/scripts/audit/zk-data-layout-audit.sh

set -euo pipefail

SETTINGS_FILE="${KASK_SETTINGS_FILE:-$HOME/.config/zed-kask/settings.json}"
TMP_SCAN="$(mktemp)"
TMP_SORTED="$(mktemp)"
trap 'rm -f "$TMP_SCAN" "$TMP_SORTED"' EXIT

scan_sorted() {
    if ! find -P "$@" > "$TMP_SCAN"; then
        echo "FAIL: scan failed: find $*" >&2
        exit 2
    fi
    : > "$TMP_SORTED"
    if ! sort "$TMP_SCAN" -o "$TMP_SORTED"; then
        echo "FAIL: could not sort scan output" >&2
        exit 2
    fi
}

configured=""
if [ -z "${ZK_DATA_DIR:-}" ] && [ -f "$SETTINGS_FILE" ]; then
    if ! command -v jq >/dev/null 2>&1; then
        echo "FAIL: Kask settings exist but jq is unavailable: $SETTINGS_FILE" >&2
        exit 2
    fi
    if ! configured="$(jq -r '.kask.artifacts_dir // empty' "$SETTINGS_FILE")"; then
        echo "FAIL: cannot parse Kask settings: $SETTINGS_FILE" >&2
        exit 2
    fi
fi

ARTIFACTS_ROOT=""
if [ -n "${ZK_DATA_DIR:-}" ]; then
    ARTIFACTS_ROOT="$ZK_DATA_DIR"
elif [ -n "$configured" ]; then
    ARTIFACTS_ROOT="$configured"
elif [ -n "${HKASK_ARTIFACTS_DIR:-}" ]; then
    case "$HKASK_ARTIFACTS_DIR" in
        /*|./*|../*|.) ARTIFACTS_ROOT="$HKASK_ARTIFACTS_DIR" ;;
        *)
            echo "warn: ignoring HKASK_ARTIFACTS_DIR (not absolute or .-prefixed): $HKASK_ARTIFACTS_DIR" >&2
            ;;
    esac
fi

if [ -z "$ARTIFACTS_ROOT" ]; then
    if [ -n "${XDG_DOCUMENTS_DIR:-}" ]; then
        ARTIFACTS_ROOT="$XDG_DOCUMENTS_DIR/zk-data"
    elif [ -n "${HOME:-}" ]; then
        ARTIFACTS_ROOT="$HOME/Documents/zk-data"
    else
        ARTIFACTS_ROOT="$(pwd)/zk-data"
        echo "warn: HOME and XDG_DOCUMENTS_DIR unset; using $ARTIFACTS_ROOT" >&2
    fi
fi

[ -d "$ARTIFACTS_ROOT" ] || { echo "FAIL: artifacts root missing: $ARTIFACTS_ROOT" >&2; exit 2; }
ARTIFACTS_ROOT="$(cd "$ARTIFACTS_ROOT" && pwd -P)" || {
    echo "FAIL: cannot enter artifacts root: $ARTIFACTS_ROOT" >&2
    exit 2
}

echo "Artifact layout audit: $ARTIFACTS_ROOT"
echo "Policy: kask/docs/architecture/standardized-artifact-storage.md"

top_level=0
echo ""
echo "== Top-level entries outside canonical classes (legacy/review) =="
scan_sorted "$ARTIFACTS_ROOT" -mindepth 1 -maxdepth 1 -print
while IFS= read -r entry; do
    name="${entry##*/}"
    case "$name" in
        skills|curator|*-mcp|INDEX.md|INDEX-moves-*.log) continue ;;
    esac
    printf '%s\n' "$name"
    top_level=$((top_level + 1))
done < "$TMP_SORTED"

skills_root_files=0
echo ""
echo "== Files directly under skills/ (misplaced run output) =="
if [ -d "$ARTIFACTS_ROOT/skills" ]; then
    scan_sorted "$ARTIFACTS_ROOT/skills" -mindepth 1 -maxdepth 1 -type f -print
    while IFS= read -r file; do
        printf '%s\n' "${file#"$ARTIFACTS_ROOT"/skills/}"
        skills_root_files=$((skills_root_files + 1))
    done < "$TMP_SORTED"
fi

direct_files=0
echo ""
echo "== Files directly inside a skill family (review: durable reference or run output) =="
if [ -d "$ARTIFACTS_ROOT/skills" ]; then
    scan_sorted "$ARTIFACTS_ROOT/skills" -mindepth 2 -maxdepth 2 -type f -print
    while IFS= read -r file; do
        printf '%s\n' "${file#"$ARTIFACTS_ROOT"/skills/}"
        direct_files=$((direct_files + 1))
    done < "$TMP_SORTED"
fi

run_dirs=0
missing_manifests=0
echo ""
echo "== Skill run directories without manifest.json =="
if [ -d "$ARTIFACTS_ROOT/skills" ]; then
    scan_sorted "$ARTIFACTS_ROOT/skills" -mindepth 2 -maxdepth 2 -type d -print
    while IFS= read -r dir; do
        run_dirs=$((run_dirs + 1))
        [ -f "$dir/manifest.json" ] && continue
        printf '%s\n' "${dir#"$ARTIFACTS_ROOT"/skills/}"
        missing_manifests=$((missing_manifests + 1))
    done < "$TMP_SORTED"
fi

runtime_dirs=0
echo ""
echo "== Runtime directories under skills/ =="
if [ -d "$ARTIFACTS_ROOT/skills" ]; then
    scan_sorted "$ARTIFACTS_ROOT/skills" -type d \( -name target -o -name node_modules -o -name __pycache__ -o -name .venv -o -name .cache \) -print
    while IFS= read -r dir; do
        printf '%s\n' "${dir#"$ARTIFACTS_ROOT"/skills/}"
        runtime_dirs=$((runtime_dirs + 1))
    done < "$TMP_SORTED"
fi

runtime_files=0
echo ""
echo "== Runtime files under skills/ =="
if [ -d "$ARTIFACTS_ROOT/skills" ]; then
    scan_sorted "$ARTIFACTS_ROOT/skills" -type f \( -name '*.tmp' -o -name '*.partial' -o -name '*.pid' -o -name '*.orig' -o -name '*.rej' -o -name '*.swp' -o -name '*~' \) -print
    while IFS= read -r file; do
        printf '%s\n' "${file#"$ARTIFACTS_ROOT"/skills/}"
        runtime_files=$((runtime_files + 1))
    done < "$TMP_SORTED"
fi

symlinked_entries=0
echo ""
echo "== Symlinked entries (reported, not followed) =="
scan_sorted "$ARTIFACTS_ROOT" -type l -print
while IFS= read -r entry; do
    printf '%s\n' "${entry#"$ARTIFACTS_ROOT"/}"
    symlinked_entries=$((symlinked_entries + 1))
done < "$TMP_SORTED"

empty_dirs=0
scan_sorted "$ARTIFACTS_ROOT" -type d -empty -print
while IFS= read -r _; do
    empty_dirs=$((empty_dirs + 1))
done < "$TMP_SORTED"

echo ""
printf 'SUMMARY: top_level_outside=%d skills_root_files=%d direct_family_files=%d run_dirs=%d missing_manifests=%d runtime_dirs=%d runtime_files=%d symlinked_entries=%d empty_dirs=%d\n' \
    "$top_level" "$skills_root_files" "$direct_files" "$run_dirs" "$missing_manifests" "$runtime_dirs" "$runtime_files" "$symlinked_entries" "$empty_dirs"
echo "Read-only audit complete; no files were changed."
