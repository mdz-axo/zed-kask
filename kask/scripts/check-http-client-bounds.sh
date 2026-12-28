#!/usr/bin/env bash
# CI ratchet: every production reqwest HTTP client in kask/ must set explicit
# .connect_timeout(...) and .timeout(...), and production code must not use
# unbounded HTTP response body reads (.text()/.json()/.bytes()/
# .text_with_charset().await or body_mut().read_to_string/read_to_end()).
#
# Origin: 2026-12-28 production-readiness audit (Cycle 1, Slice 1A: PR-H2,
# PR-H5, PR-H6). Locks the failure class so new outbound HTTP callers cannot
# silently regress to unbounded connects or unbounded response allocations.
#
# Scope: non-test Rust source under kask/crates/ and kask/mcp-servers/
# (excludes */tests/*, */benches/*, */interop/*, */tests.rs, *_tests.rs, and
# brace-tracked inline #[cfg(test)] mod ... { ... } blocks).
#
# Exit codes:
#   0 — every scanned production HTTP client and response read is bounded
#   1 — one or more unbounded builders or response reads were found
#
# Usage:
#   bash kask/scripts/check-http-client-bounds.sh
#   bash kask/scripts/check-http-client-bounds.sh --selftest
#
# Test override:
#   HTTP_CLIENT_BOUNDS_ROOT=/path/to/repo-root

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
default_root="$(cd "$script_dir/../.." && pwd)"

check_file() {
  local file="$1"
  awk '
    function count_char(str, ch,    tmp) {
      tmp = str
      return gsub(ch, "", tmp)
    }
    BEGIN {
      in_cfg_test = 0
      test_depth = 0
      pending_cfg_test = 0
      in_builder = 0
      has_connect = 0
      has_timeout = 0
      builder_line = 0
      prev_code = ""
      bad = 0
    }
    {
      line = $0
      sub(/\/\/.*$/, "", line)
    }

    in_cfg_test {
      test_depth += count_char(line, "\\{") - count_char(line, "\\}")
      if (test_depth <= 0) {
        in_cfg_test = 0
        test_depth = 0
      }
      next
    }

    line ~ /^[[:space:]]*$/ { next }

    line ~ /^[[:space:]]*#\[cfg\(test\)\]/ {
      pending_cfg_test = 1
      next
    }

    pending_cfg_test && line ~ /^[[:space:]]*(pub[[:space:]]+)?mod[[:space:]]+[A-Za-z0-9_]+[[:space:]]*\{/ {
      in_cfg_test = 1
      test_depth = count_char(line, "\\{") - count_char(line, "\\}")
      pending_cfg_test = 0
      if (test_depth <= 0) {
        in_cfg_test = 0
        test_depth = 0
      }
      next
    }

    pending_cfg_test { pending_cfg_test = 0 }

    line ~ /reqwest::Client::(new|default)\(/ || line ~ /reqwest::get\(/ {
      printf "FAIL: bare reqwest client/get without explicit timeouts in %s:%d\n", FILENAME, NR > "/dev/stderr"
      bad = 1
    }

    line ~ /(reqwest::Client::builder|reqwest::ClientBuilder::new)\(/ {
      if (in_builder) {
        printf "FAIL: unterminated reqwest::Client::builder in %s:%d\n", FILENAME, builder_line > "/dev/stderr"
        bad = 1
      }
      in_builder = 1
      has_connect = 0
      has_timeout = 0
      builder_line = NR
    }

    in_builder && line ~ /\.connect_timeout\(/ { has_connect = 1 }
    in_builder && line ~ /\.timeout\(/ { has_timeout = 1 }

    in_builder && line ~ /\.build\(\)/ {
      if (!has_connect) {
        printf "FAIL: reqwest::Client::builder missing .connect_timeout(...) in %s:%d\n", FILENAME, builder_line > "/dev/stderr"
        bad = 1
      }
      if (!has_timeout) {
        printf "FAIL: reqwest::Client::builder missing .timeout(...) in %s:%d\n", FILENAME, builder_line > "/dev/stderr"
        bad = 1
      }
      in_builder = 0
    }

    {
      if (line ~ /\.(text|json|bytes|text_with_charset)(::<[^>]+>)?\([^)]*\)[[:space:]]*\.await/) {
        printf "FAIL: unbounded HTTP response .text()/.json()/.bytes().await in %s:%d\n", FILENAME, NR > "/dev/stderr"
        bad = 1
      } else if (prev_code ~ /\.(text|json|bytes|text_with_charset)(::<[^>]+>)?\([^)]*\)[[:space:]]*$/ && line ~ /^[[:space:]]*\.await/) {
        printf "FAIL: unbounded HTTP response .text()/.json()/.bytes().await in %s:%d\n", FILENAME, NR > "/dev/stderr"
        bad = 1
      }
      if (line ~ /\.body_mut\(\)[[:space:]]*\.read_to_(string|end)\(/ || (prev_code ~ /\.body_mut\(\)[[:space:]]*$/ && line ~ /^[[:space:]]*\.read_to_(string|end)\(/)) {
        printf "FAIL: unbounded http_client body_mut().read_to_string/end without .take(...) in %s:%d\n", FILENAME, NR > "/dev/stderr"
        bad = 1
      }
      prev_code = line
    }

    END {
      if (in_builder) {
        printf "FAIL: unterminated reqwest::Client::builder in %s:%d\n", FILENAME, builder_line > "/dev/stderr"
        bad = 1
      }
      exit bad ? 1 : 0
    }
  ' "$file"
}

check_tree() {
  local root="$1"
  local failed=0
  local count=0
  local file

  while IFS= read -r file; do
    [ -n "$file" ] || continue
    case "$file" in
      */tests/*|*/benches/*|*/interop/*|*_tests.rs|*/tests.rs) continue ;;
    esac
    count=$((count + 1))
    if ! check_file "$file"; then
      failed=1
    fi
  done < <(
    find "$root/kask/crates" "$root/kask/mcp-servers" -type f -name '*.rs' 2>/dev/null | sort
  )

  if [ "$count" -eq 0 ]; then
    printf 'FAIL: no Rust files found under %s/kask/{crates,mcp-servers}\n' "$root" >&2
    return 1
  fi

  if [ "$failed" -ne 0 ]; then
    return 1
  fi
  printf 'OK: HTTP client bounds gate passed (%d production .rs files checked)\n' "$count"
}

run_selftest() {
  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  mkdir -p "$tmp/kask/crates/demo/src" "$tmp/kask/mcp-servers"

  # Positive control: bounded builder + cfg(test) module ignored + production code after test module checked
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
#[cfg(test)]
mod inline_tests {
    async fn ok_in_test(resp: reqwest::Response) {
        let _ = reqwest::Client::new();
        let _ = resp.text().await;
    }
}

pub fn good_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .build()
}
EOF
  check_tree "$tmp" >/dev/null

  # Negative control 1: missing connect_timeout
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
pub fn bad_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: missing connect_timeout was not rejected" >&2
    return 1
  fi

  # Negative control 2: bare reqwest::get()
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
pub async fn bad_get() -> Result<reqwest::Response, reqwest::Error> {
    reqwest::get("https://example.com").await
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: bare reqwest::get() was not rejected" >&2
    return 1
  fi

  # Negative control 3: unbounded .bytes().await
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
pub async fn bad_bytes(response: reqwest::Response) -> Result<bytes::Bytes, reqwest::Error> {
    response.bytes().await
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: unbounded .bytes().await was not rejected" >&2
    return 1
  fi

  # Negative control 4: multi-line unbounded .json::<Value>().await
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
pub async fn bad_json(response: reqwest::Response) -> Result<serde_json::Value, reqwest::Error> {
    response
        .json::<serde_json::Value>()
        .await
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: multi-line unbounded .json::<T>().await was not rejected" >&2
    return 1
  fi

  # Negative control 5: violation AFTER an inline #[cfg(test)] mod block
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
#[cfg(test)]
mod inline_tests {
    fn ok() {}
}

pub fn bad_after_test_mod() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::ClientBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .build()
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: violation after inline #[cfg(test)] mod was not rejected" >&2
    return 1
  fi

  # Negative control 6: unbounded http_client body_mut().read_to_string()
  cat > "$tmp/kask/crates/demo/src/lib.rs" <<'EOF'
pub async fn bad_http_body(mut response: http_client::Response<http_client::AsyncBody>) {
    let mut s = String::new();
    let _ = response
        .body_mut()
        .read_to_string(&mut s)
        .await;
}
EOF
  if check_tree "$tmp" >/dev/null 2>&1; then
    echo "SELFTEST FAIL: unbounded body_mut().read_to_string() was not rejected" >&2
    return 1
  fi

  echo "OK: check-http-client-bounds selftest passed (1 positive, 6 negative controls)"
}

if [ "${1:-}" = "--selftest" ]; then
  run_selftest
else
  check_tree "${HTTP_CLIENT_BOUNDS_ROOT:-$default_root}"
fi
