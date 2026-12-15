#!/usr/bin/env bash
# Read-only preflight helper for zed-kask upstream merges (`upstream-rebase` skill).
#
# Computes:
#   1. Commit/file delta counts between <merge-base> and <upstream-ref> vs HEAD.
#   2. Non-deleted both-changed crate names (for `./script/clippy -p ...`).
#   3. Step 0 DIVERGENCE.md TOUCHED vs UNTOUCHED live D-row classification.
#   4. With `--ur1`: JSON payload of {file, fork, upstream, markers, sites} for
#      currently unmerged (`UU`) Rust files, ready for `lisp_eval` UR-1.
#   5. With `--divergence-counts`: deterministic Step 7 active/retired counts,
#      compared with the "Status at a glance" claims; exit 1 on disagreement.
#
# Usage:
#   bash kask/scripts/upstream-rebase-preflight.sh [<merge-base> <upstream-ref>]
#   bash kask/scripts/upstream-rebase-preflight.sh --ur1 [<upstream-ref>]
#   bash kask/scripts/upstream-rebase-preflight.sh --divergence-counts [DIVERGENCE.md]
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

if [[ "${1:-}" == "--divergence-counts" ]]; then
    divergence_file="${2:-DIVERGENCE.md}"
    awk '
      function trim(s) { gsub(/^ +| +$/, "", s); return s }
      function id_count(list,    parts, n, i, token, bounds, m, lo, hi, count) {
          count = 0
          n = split(list, parts, /, */)
          for (i = 1; i <= n; i++) {
              token = trim(parts[i])
              if (token == "") continue
              if (token ~ /^D[0-9]+$/) {
                  count++
              } else if (token ~ /^D[0-9]+[^0-9]+D?[0-9]+$/) {
                  gsub(/^D/, "", token)
                  m = split(token, bounds, /[^0-9]+/)
                  lo = bounds[1] + 0
                  hi = bounds[m] + 0
                  if (hi < lo) { bad = 1; continue }
                  count += hi - lo + 1
              } else {
                  bad = 1
              }
          }
          return count
      }
      /^- \*\*Divergence surface:/ {
          headline = $0
          if (match($0, /[0-9]+ active seams/)) {
              claimed_active = substr($0, RSTART, RLENGTH)
              gsub(/[^0-9]/, "", claimed_active)
              claimed_active += 0
          }
          if (match($0, /plus [0-9]+ removal records/)) {
              claimed_removals = substr($0, RSTART, RLENGTH)
              gsub(/[^0-9]/, "", claimed_removals)
              claimed_removals += 0
              removal_list = substr($0, RSTART + RLENGTH)
              sub(/\).*$/, "", removal_list)
              removals = id_count(removal_list)
          }
          if (match($0, /[0-9]+ retired/)) {
              claimed_retired = substr($0, RSTART, RLENGTH)
              gsub(/[^0-9]/, "", claimed_retired)
              claimed_retired += 0
          }
      }
      /^\| D[0-9]+ \|/ { rows++ }
      /^### Retired seams/ { in_retired = 1; next }
      in_retired && /^### / { in_retired = 0 }
      in_retired {
          line = $0
          while (match(line, /\*\*[^*]+\*\*/)) {
              group = substr(line, RSTART + 2, RLENGTH - 4)
              if (group ~ /^D[0-9]/) {
                  retired += id_count(group)
              }
              line = substr(line, RSTART + RLENGTH)
          }
      }
      END {
          if (headline == "") {
              print "no DIVERGENCE status headline found" > "/dev/stderr"
              exit 2
          }
          active = rows - removals
          printf "table_rows=%d removal_records=%d active=%d retired=%d\n", rows, removals, active, retired
          printf "headline_active=%d headline_removal_records=%d headline_retired=%d\n", claimed_active, claimed_removals, claimed_retired
          if (bad) {
              print "malformed removal-record list" > "/dev/stderr"
              exit 1
          }
          if (active != claimed_active || removals != claimed_removals || retired != claimed_retired) {
              print "DIVERGENCE counts disagree with Status at a glance" > "/dev/stderr"
              exit 1
          }
      }
    ' "$divergence_file"
    exit $?
fi

if [[ "${1:-}" == "--ur1" ]]; then
    upstream_ref="${2:-upstream/main}"
    printf '{"files":['
    first=1
    while IFS= read -r line; do
        st="${line%% *}"
        path="${line#* }"
        [[ "$st" != "UU" ]] && continue
        [[ "$path" != *.rs ]] && continue
        fork=$(git show "HEAD:$path" | wc -l)
        upstream=$(git show "$upstream_ref:$path" | wc -l)
        sites=$(git show "HEAD:$path" | grep -c "kask_bridge::\|hkask_\|hkask-" || true)
        markers=$(git show "HEAD:$path" | grep -c "// zed-kask:" || true)
        if [[ "$first" -eq 0 ]]; then
            printf ','
        fi
        first=0
        printf '{"file":"%s","fork":%d,"upstream":%d,"markers":%d,"sites":%d}' \
            "$path" "$fork" "$upstream" "$markers" "$sites"
    done < <(git --no-optional-locks status --short | grep -E '^UU ')
    printf ']}\n'
    exit 0
fi

upstream_ref="${2:-upstream/main}"
base="${1:-$(git merge-base HEAD "$upstream_ref")}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

git diff --name-only "$base" "$upstream_ref" | LC_ALL=C sort > "$tmp/upstream_changed.txt"
git diff --name-only "$base" HEAD | LC_ALL=C sort > "$tmp/fork_changed.txt"
LC_ALL=C comm -12 "$tmp/upstream_changed.txt" "$tmp/fork_changed.txt" > "$tmp/both_changed.txt"
LC_ALL=C comm -23 "$tmp/upstream_changed.txt" "$tmp/fork_changed.txt" > "$tmp/upstream_only.txt"

echo "=== Baseline ==="
echo "merge_base=$base"
echo "upstream_ref=$upstream_ref ($(git rev-parse "$upstream_ref"))"
echo "head=$(git rev-parse HEAD)"
echo "commits=$(git rev-list --count "$base..$upstream_ref")"
echo "upstream_changed=$(wc -l < "$tmp/upstream_changed.txt")"
echo "fork_changed=$(wc -l < "$tmp/fork_changed.txt")"
echo "both_changed=$(wc -l < "$tmp/both_changed.txt")"
echo "upstream_only=$(wc -l < "$tmp/upstream_only.txt")"

echo "=== Both-changed crates (existing in HEAD, for ./script/clippy) ==="
while IFS= read -r f; do
    [[ "$f" == crates/*/* ]] || continue
    crate_dir="${f#crates/}"
    crate_dir="crates/${crate_dir%%/*}"
    if [[ -f "$crate_dir/Cargo.toml" ]]; then
        awk -F'"' '/^name[[:space:]]*=[[:space:]]*"/ { print $2; exit }' "$crate_dir/Cargo.toml"
    fi
done < "$tmp/both_changed.txt" | LC_ALL=C sort -u | tee "$tmp/both_crates.txt"

echo "=== Step 0 live D-rows (DIVERGENCE.md) ==="
awk -F'|' '/^\| D[0-9]+ \|/ {
    gsub(/^ +| +$/, "", $2)
    gsub(/^ +| +$/, "", $3)
    gsub(/^ +| +$/, "", $4)
    print $2 "\t" $3 "\t" $4
}' DIVERGENCE.md > "$tmp/d_rows.tsv"

touched=0
untouched=0
while IFS=$'\t' read -r dnum _title files; do
    matched=""
    tokens=$(printf '%s\n' "$files" | awk '{
        s=$0
        while (match(s, /`[^`]+`/)) {
            print substr(s, RSTART+1, RLENGTH-2)
            s = substr(s, RSTART+RLENGTH)
        }
    }')
    for tok in $tokens; do
        if [[ "$tok" == *"{"*"}"* && "$tok" =~ ^[a-zA-Z0-9_./\{\},*-]+$ ]]; then
            expanded=$(eval printf '%s\\n' "$tok" 2>/dev/null || printf '%s\n' "$tok")
        else
            expanded="$tok"
        fi
        while IFS= read -r p; do
            [[ -z "$p" ]] && continue
            if [[ "$p" == */ ]]; then
                hits=$(grep -F "$p" "$tmp/upstream_changed.txt" || true)
            else
                hits=$(grep -Fx "$p" "$tmp/upstream_changed.txt" || true)
            fi
            if [[ -n "$hits" ]]; then
                matched+="$hits"$'\n'
            fi
        done <<< "$expanded"
    done
    if [[ -n "$matched" ]]; then
        touched=$((touched + 1))
        uniq=$(printf '%s' "$matched" | LC_ALL=C sort -u | tr '\n' ',' | sed 's/,$//')
        printf 'TOUCHED\t%s\t%s\n' "$dnum" "$uniq"
    else
        untouched=$((untouched + 1))
        printf 'UNTOUCHED\t%s\t-\n' "$dnum"
    fi
done < "$tmp/d_rows.tsv"

echo "=== Step 0 counts ==="
echo "total_live=$((touched + untouched)) touched=$touched untouched=$untouched"

echo "=== Incoming .github/ changes (hold out during merge — Ned pattern, D124) ==="
gh_changes=$(grep -E '^\.github/' "$tmp/upstream_changed.txt" || true)
if [[ -n "$gh_changes" ]]; then
    printf '%s\n' "$gh_changes"
    echo "HOLD OUT: restore fork .github/ after merge (git restore --source=HEAD --staged --worktree -- .github) unless explicitly adopting."
else
    echo "(none)"
fi

echo "=== Upstream changes touching banned crates (re-delete on merge — D124) ==="
banned_pattern='^crates/(collab|call|collab_ui|livekit_api|livekit_client|channel|repl|journal|ai_onboarding|feedback|copilot|copilot_chat|copilot_ui|codestral|bedrock|aws_http_client|x_ai|x_ai_subscribed|openai_subscribed|crashes|web_search_providers|onboarding|language_onboarding)/'
banned_hits=$(grep -E "$banned_pattern" "$tmp/upstream_changed.txt" || true)
if [[ -n "$banned_hits" ]]; then
    printf '%s\n' "$banned_hits" | awk -F'/' '{print $1 "/" $2}' | LC_ALL=C sort -u
else
    echo "(none)"
fi

echo "=== Upstream changes touching deleted upstream root surfaces (re-delete on merge) ==="
deleted_root_pattern='^(\.wezel/|\.cline/|\.cloudflare/|\.factory/|nix/|legal/|ci/|flake\.(nix|lock)$|(default|shell)\.nix$|corgi\.toml$|GEMINI\.md$|Dockerfile-(collab|distros|cross)|compose\.yml$|Procfile(\.web)?$|\.config/(livekit\.yaml|lychee\.toml)$)'
deleted_root_hits=$(grep -E "$deleted_root_pattern" "$tmp/upstream_changed.txt" || true)
if [[ -n "$deleted_root_hits" ]]; then
    printf '%s\n' "$deleted_root_hits"
    echo "RE-DELETE: these upstream root surfaces were deliberately removed from zed-kask."
else
    echo "(none)"
fi
