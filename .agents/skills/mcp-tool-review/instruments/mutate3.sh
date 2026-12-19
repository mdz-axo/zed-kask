#!/usr/bin/env bash
# mutate3.sh <table.tsv>: one mutation per row, the pin must FAIL. Differences from mutate2.sh (PE-13, PE-14):
#  - the table is read on fd 3 so no child process can consume it;
#  - a 5th optional column is a 1-based line number: the substitution is made only on that line
#    (for lines that occur more than once); otherwise the line must occur exactly once;
#  - git log -1 and the staged index are recorded before and after every row, and the row aborts the run
#    if either changed while the file was mutated (someone else may have captured the broken tree).
# Columns: file | exact line (trimmed) | replacement | test filter | [line number]. Run from the repo root.
# Required: MUTATION_RUN_DIR (a zk-data/skills/mcp-tool-review/{date}-{run} directory).
# Optional: MUTATION_SOURCE_DIR (default the media server src), MUTATION_PACKAGE (default hkask-mcp-media).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
S="${MUTATION_SOURCE_DIR:-kask/mcp-servers/hkask-mcp-media/src}"
package="${MUTATION_PACKAGE:-hkask-mcp-media}"

resolve_artifacts_root() {
  local settings configured=""
  if [ -n "${ZK_DATA_DIR:-}" ]; then printf '%s\n' "$ZK_DATA_DIR"; return 0; fi
  settings="${KASK_SETTINGS_FILE:-$HOME/.config/zed-kask/settings.json}"
  if [ -f "$settings" ]; then
    if ! command -v jq >/dev/null 2>&1; then
      echo "jq required to read Kask settings: $settings" >&2
      return 2
    fi
    if ! configured="$(jq -r '.kask.artifacts_dir // empty' "$settings")"; then
      echo "cannot parse Kask settings: $settings" >&2
      return 2
    fi
  fi
  if [ -n "$configured" ]; then
    printf '%s\n' "$configured"
    return 0
  fi
  # KaskSettings::resolved_artifacts_dir() uses the environment value as-is
  # (settings first, then HKASK_ARTIFACTS_DIR, then the platform default).
  # Canonicalize only after selection; a relative value resolves against the
  # caller's cwd, exactly as the effective editor/agent root does.
  if [ -n "${HKASK_ARTIFACTS_DIR:-}" ]; then
    printf '%s\n' "$HKASK_ARTIFACTS_DIR"
    return 0
  fi
  if [ -n "${XDG_DOCUMENTS_DIR:-}" ]; then
    printf '%s\n' "$XDG_DOCUMENTS_DIR/zk-data"
  elif [ -n "${HOME:-}" ]; then
    printf '%s\n' "$HOME/Documents/zk-data"
  else
    printf '%s\n' "$(pwd)/zk-data"
    echo "warn: HOME and XDG_DOCUMENTS_DIR unset; using $(pwd)/zk-data" >&2
  fi
}

artifacts_root="$(resolve_artifacts_root)" || exit 2
: "${MUTATION_RUN_DIR:?set MUTATION_RUN_DIR to an effective-artifacts-root skills/mcp-tool-review/{date}-{run} directory}"
command -v realpath >/dev/null 2>&1 || { echo "realpath is required" >&2; exit 2; }
artifacts_root="$(realpath -m -- "$artifacts_root")"
run_dir="$(realpath -m -- "$MUTATION_RUN_DIR")"
case "$run_dir" in
  "$artifacts_root"/skills/mcp-tool-review/?*) ;;
  *) echo "MUTATION_RUN_DIR must resolve under $artifacts_root/skills/mcp-tool-review/{date}-{run}" >&2; exit 2 ;;
esac
case "$run_dir" in
  "$here"|"$here"/*|*/.agents/skills/*)
    echo "MUTATION_RUN_DIR must not resolve into skill source" >&2
    exit 2
    ;;
esac
mkdir -p "$run_dir" || { echo "cannot create MUTATION_RUN_DIR: $run_dir" >&2; exit 2; }
table="${1:?usage: mutate3.sh <table.tsv>}"
[ -r "$table" ] || { echo "cannot read mutation table: $table" >&2; exit 2; }
table_id="$(printf '%s' "$table" | sha256sum | cut -c1-12)"
out="$run_dir/$(basename "${table%.tsv}").$table_id.out"
: > "$out" || { echo "cannot write mutation output: $out" >&2; exit 2; }
state() { printf '%s|%s' "$(git --no-pager log -1 --format=%h)" "$(git --no-optional-locks diff --cached --name-only | sha256sum | cut -c1-12)"; }
while IFS=$'\t' read -r file line repl filter lineno <&3; do
  [ -z "$file" ] && continue
  f="$S/$file"
  filter_id="$(printf '%s' "$filter" | tr -c 'A-Za-z0-9' '_' | cut -c1-40)"
  row_id="$(printf '%s\t%s' "$filter" "$line" | sha256sum | cut -c1-12)"
  log="$run_dir/mutation.$table_id.$filter_id.$row_id.log"
  : >> "$log" || { echo "cannot write mutation log: $log" >&2; exit 2; }
  [ -r "$f" ] || { echo "cannot read mutation target: $f" >&2; exit 2; }
  sha="$(sha256sum "$f" | cut -d' ' -f1)"; bak="$(mktemp)"; cp "$f" "$bak" || { echo "cannot back up mutation target: $f" >&2; rm -f "$bak"; exit 2; }
  before="$(state)"
  if [ -n "${lineno:-}" ]; then
    actual="$(sed -n "${lineno}p" "$f" | sed 's/^[ \t]*//')"
    if [ "$actual" != "$line" ]; then printf 'SKIP\t%s\t%s\tline %s is not the target\n' "$filter" "$file" "$lineno" | tee -a "$out"; rm -f "$bak"; continue; fi
    awk -v n="$lineno" -v r="$repl" 'NR==n {print r; next} {print}' "$bak" > "$f" || { echo "mutation write failed: $f" >&2; cp "$bak" "$f"; rm -f "$bak"; exit 3; }
  else
    n="$(awk -v t="$line" '{s=$0; sub(/^[ \t]+/,"",s); if (s==t) c++} END{print c+0}' "$f")"
    if [ "$n" != 1 ]; then printf 'SKIP\t%s\t%s\tline occurs %s times\n' "$filter" "$file" "$n" | tee -a "$out"; rm -f "$bak"; continue; fi
    awk -v t="$line" -v r="$repl" '{s=$0; sub(/^[ \t]+/,"",s); if (s==t) print r; else print}' "$bak" > "$f" || { echo "mutation write failed: $f" >&2; cp "$bak" "$f"; rm -f "$bak"; exit 3; }
  fi
  cmp -s "$bak" "$f" && { printf 'SKIP\t%s\t%s\tmutation is a no-op\n' "$filter" "$file" | tee -a "$out"; rm -f "$bak"; continue; }
  bash "$here/run-tests.sh" "$log" -p "$package" --lib -- "$filter" >/dev/null 2>&1 </dev/null; rc=$?
  verdict="PIN-DID-NOT-FAIL"
  if grep -q "^test .*$filter.* FAILED" "$log"; then verdict="RED"; elif grep -q '^error' "$log"; then verdict="COMPILE-ERROR"; fi
  cp "$bak" "$f" || { echo "failed to restore $f" >&2; rm -f "$bak"; exit 3; }
  rm -f "$bak"
  [ "$(sha256sum "$f" | cut -d' ' -f1)" = "$sha" ] && restored=restored || restored=NOT-RESTORED
  after="$(state)"
  printf '%s\t%s\t%s\trc=%s\t%s\ttree %s -> %s\n' "$verdict" "$filter" "$file" "$rc" "$restored" "$before" "$after" | tee -a "$out"
  if [ "$before" != "$after" ]; then echo "TREE CHANGED UNDER THE MUTATION: stopping" | tee -a "$out"; exit 3; fi
done 3< "$table"
