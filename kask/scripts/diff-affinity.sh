#!/usr/bin/env bash
# Deterministic static-affinity diff analyzer for code-review sharding (Priority 3).
# Reads a unified git diff from stdin (or runs `git diff` when --base / --working-tree is given),
# separates generated/lock/binary/vendored files into `excluded` (feeding CR-6), numbers
# reviewable files 0..N-1, and emits top static affinity edges (stem/test pairing, module/path
# references, and shared changed identifiers) as compact JSON.
#
# Zero Python: bash + awk + jq only.

set -euo pipefail

usage() {
  cat <<'EOF' >&2
Usage:
  git diff <base>...HEAD | bash kask/scripts/diff-affinity.sh
  bash kask/scripts/diff-affinity.sh --base <git-ref>
  bash kask/scripts/diff-affinity.sh --working-tree
EOF
  exit 2
}

mode="stdin"
base_ref=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --base)
      [ "$#" -ge 2 ] || usage
      mode="base"
      base_ref="$2"
      shift 2
      ;;
    --working-tree)
      mode="working-tree"
      shift
      ;;
    -h|--help)
      usage
      ;;
    *)
      usage
      ;;
  esac
done

run_awk() {
  awk '
  function exclusion_reason(p,    lp) {
    lp = tolower(p)
    if (lp ~ /(^|\/)(cargo\.lock|package-lock\.json|yarn\.lock|pnpm-lock\.yaml|poetry\.lock|go\.sum)$/) return "generated lockfile"
    if (lp ~ /(^|\/)vendor\//) return "vendored dependency"
    if (lp ~ /\.min\.(js|css)$/) return "minified asset"
    if (lp ~ /\.(png|jpe?g|gif|webp|ico|svg|pdf|wasm|zip|tar|gz|woff2?|ttf|otf|mp3|mp4|wav|db|sqlite)$/) return "binary or media asset"
    if (lp ~ /\.generated\./) return "generated source file"
    return ""
  }

  function norm_stem(p,    base, dot, stem) {
    base = p
    sub(/^.*\//, "", base)
    dot = index(base, ".")
    # Strip final extension
    if (match(base, /\.[^.]+$/)) {
      stem = substr(base, 1, RSTART - 1)
    } else {
      stem = base
    }
    sub(/^test[_-]/, "", stem)
    sub(/([._-](test|spec|tests)|Test|Tests)$/, "", stem)
    return tolower(stem)
  }

  function is_stopword(w,    lw) {
    lw = tolower(w)
    if (lw ~ /^(func|function|class|interface|struct|enum|trait|impl|return|switch|case|else|catch|while|match|type|const|import|export|public|private|static|self|this|super|null|none|true|false|string|object|list|array|option|result|error|context|value|name|data|args|init|main|test|tests|default|clone|debug|from|into|unwrap|expect|assert|assert_eq|assert_ne|println|format|serde|derive|async|await|where|crate|pub)$/) return 1
    return 0
  }

  function json_escape(s,    r) {
    r = s
    gsub(/\\/, "\\\\", r)
    gsub(/"/, "\\\"", r)
    gsub(/\t/, "\\t", r)
    gsub(/\r/, "\\r", r)
    return r
  }

  function add_edge(a, b, score, reason,    lo, hi, key) {
    if (a == b) return
    lo = (a < b) ? a : b
    hi = (a < b) ? b : a
    key = lo ":" hi
    edge_score[key] += score
    if (edge_reason[key] == "") {
      edge_reason[key] = reason
    } else if (index(edge_reason[key], reason) == 0) {
      edge_reason[key] = edge_reason[key] "; " reason
    }
  }

  /^diff --git / {
    # Extract b/<path> (handles standard git diff headers)
    line = $0
    sub(/^diff --git /, "", line)
    # Match "a/... b/..."
    if (match(line, / b\/.+$/)) {
      cur_path = substr(line, RSTART + 3)
    } else {
      cur_path = ""
    }
    gsub(/^"|"$/, "", cur_path)
    cur_excluded = 0
    if (cur_path != "" && !(cur_path in seen_path)) {
      seen_path[cur_path] = 1
      ereason = exclusion_reason(cur_path)
      if (ereason != "") {
        ex_count++
        ex_path[ex_count] = cur_path
        ex_reason[ex_count] = ereason
        cur_excluded = 1
      } else {
        f_count++
        f_path[f_count] = cur_path
        f_added[f_count] = 0
        f_deleted[f_count] = 0
        f_stem[f_count] = norm_stem(cur_path)
        path_to_idx[cur_path] = f_count
        cur_idx = f_count
      }
    } else if (cur_path in path_to_idx) {
      cur_idx = path_to_idx[cur_path]
    } else {
      cur_excluded = 1
    }
    next
  }

  /^Binary files / {
    if (!cur_excluded && cur_idx > 0) {
      # Move to excluded
      p = f_path[cur_idx]
      f_binary[cur_idx] = 1
      ex_count++
      ex_path[ex_count] = p
      ex_reason[ex_count] = "binary file"
      cur_excluded = 1
    }
    next
  }

  /^\+\+\+ / || /^--- / { next }

  /^[+-]/ {
    if (cur_excluded || cur_idx <= 0) next
    if (substr($0, 1, 1) == "+") f_added[cur_idx]++
    else f_deleted[cur_idx]++

    code = substr($0, 2)
    if (length(code) > 4096) next
    # Strip simple comments
    sub(/\/\/.*$/, "", code)
    # Extract identifier tokens
    rest = code
    while (match(rest, /[A-Za-z_][A-Za-z0-9_]{3,63}/)) {
      tok = substr(rest, RSTART, RLENGTH)
      after = substr(rest, RSTART + RLENGTH)
      rest = after
      if (is_stopword(tok)) continue
      # Keep identifiers with underscore, uppercase, or call paren
      if (tok ~ /[_A-Z]/ || after ~ /^[ \t]*\(/) {
        sk = cur_idx SUBSEP tok
        if (!(sk in file_sym)) {
          file_sym[sk] = 1
          sym_count[tok]++
          sym_files[tok, sym_count[tok]] = cur_idx
        }
      }
    }
    next
  }

  END {
    # Compact non-binary reviewable files into 0-based indices
    out_n = 0
    for (i = 1; i <= f_count; i++) {
      if (f_binary[i]) continue
      idx_map[i] = out_n
      out_path[out_n] = f_path[i]
      out_added[out_n] = f_added[i]
      out_deleted[out_n] = f_deleted[i]
      out_stem[out_n] = f_stem[i]
      out_n++
    }

    # 1. Stem/test/header pairing (+80)
    for (a = 0; a < out_n; a++) {
      if (out_stem[a] == "" || out_stem[a] == "mod" || out_stem[a] == "lib" || out_stem[a] == "index" || out_stem[a] == "main") continue
      for (b = a + 1; b < out_n; b++) {
        if (out_stem[a] == out_stem[b]) {
          add_edge(a, b, 80, "shared stem (" out_stem[a] ")")
        }
      }
    }

    # 2. Shared changed identifiers across 2..6 files (+45 each, capped per pair at +90)
    for (tok in sym_count) {
      c = sym_count[tok]
      if (c < 2 || c > 6) continue
      for (i = 1; i <= c; i++) {
        fi = sym_files[tok, i]
        if (f_binary[fi]) continue
        for (j = i + 1; j <= c; j++) {
          fj = sym_files[tok, j]
          if (f_binary[fj]) continue
          a = idx_map[fi]
          b = idx_map[fj]
          lo = (a < b) ? a : b
          hi = (a < b) ? b : a
          pk = lo ":" hi
          if (sym_pair_hits[pk] < 2) {
            sym_pair_hits[pk]++
            add_edge(lo, hi, 45, "shared symbol " tok)
          }
        }
      }
    }

    # Emit JSON
    printf "{\"files\":["
    for (i = 0; i < out_n; i++) {
      if (i > 0) printf ","
      printf "{\"index\":%d,\"path\":\"%s\",\"added\":%d,\"deleted\":%d}", i, json_escape(out_path[i]), out_added[i], out_deleted[i]
    }
    printf "],\"excluded\":["
    for (i = 1; i <= ex_count; i++) {
      if (i > 1) printf ","
      printf "{\"file\":\"%s\",\"reason\":\"%s\"}", json_escape(ex_path[i]), json_escape(ex_reason[i])
    }
    printf "],\"affinity_edges\":["
    first = 1
    for (k in edge_score) {
      split(k, parts, ":")
      if (!first) printf ","
      first = 0
      printf "{\"left\":%d,\"right\":%d,\"score\":%d,\"reason\":\"%s\"}", parts[1] + 0, parts[2] + 0, edge_score[k], json_escape(edge_reason[k])
    }
    printf "]}\n"
  }
  ' | jq -c '{
    files: .files,
    excluded: .excluded,
    affinity_edges: (.affinity_edges | sort_by(-.score, .left, .right) | .[:30])
  }'
}

case "$mode" in
  stdin)
    run_awk
    ;;
  base)
    git --no-pager diff --no-ext-diff "${base_ref}...HEAD" | run_awk
    ;;
  working-tree)
    { git --no-pager diff --no-ext-diff; git --no-pager diff --no-ext-diff --cached; } | run_awk
    ;;
esac
