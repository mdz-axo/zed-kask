#!/usr/bin/env bash
# CI gate: the workspace must not pin Nostr crates known to be yanked or
# behind the supported security-fix releases.
#
# The 2026-12-11 Nostr security audit found `nostr = 0.45.7` and
# `nostr-sdk = 0.45.6` pinned after both were yanked. The fixed supported
# releases are 0.45.8 and 0.45.7 respectively (Rust NDK NIP-05 and NIP-42
# hardening). The gate also rejects the stale comment that claimed 0.45.6 was
# the only un-yanked release.
#
# Exit codes:
#   0 — supported pins, no stale comment
#   1 — unsupported pin, stale comment, or missing manifest
#
# Usage:
#   bash kask/scripts/check-nostr-dependency-support.sh
#   bash kask/scripts/check-nostr-dependency-support.sh --selftest
#
# Test override:
#   NOSTR_DEPENDENCY_SUPPORT_CARGO_TOML=/path/to/Cargo.toml

set -euo pipefail

MIN_NOSTR="0.45.8"
MIN_NOSTR_SDK="0.45.7"
STALE_COMMENT="0.45.6 is the only"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../.." && pwd)"

version_for() {
  local name="$1"
  local file="$2"
  sed -n -E "s/^${name}[[:space:]]*=[[:space:]]*\{[[:space:]]*version[[:space:]]*=[[:space:]]*\"=([0-9]+\.[0-9]+\.[0-9]+)\".*/\1/p" "$file" | head -n1
}

version_ge() {
  [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | head -n1)" = "$2" ]
}

check_manifest() {
  local file="$1"
  local failed=0
  local nostr_version nostr_sdk_version

  if [ ! -f "$file" ]; then
    printf 'FAIL: manifest not found: %s\n' "$file" >&2
    return 1
  fi

  nostr_version="$(version_for nostr "$file")"
  nostr_sdk_version="$(version_for nostr-sdk "$file")"

  if [ -z "$nostr_version" ]; then
    printf 'FAIL: no exact nostr version pin found in %s\n' "$file" >&2
    failed=1
  elif ! version_ge "$nostr_version" "$MIN_NOSTR"; then
    printf 'FAIL: nostr %s is below supported %s\n' "$nostr_version" "$MIN_NOSTR" >&2
    failed=1
  fi

  if [ -z "$nostr_sdk_version" ]; then
    printf 'FAIL: no exact nostr-sdk version pin found in %s\n' "$file" >&2
    failed=1
  elif ! version_ge "$nostr_sdk_version" "$MIN_NOSTR_SDK"; then
    printf 'FAIL: nostr-sdk %s is below supported %s\n' "$nostr_sdk_version" "$MIN_NOSTR_SDK" >&2
    failed=1
  fi

  local normalized
  normalized="$(awk '{ printf "%s ", $0 }' "$file")"
  if [[ "$normalized" == *"$STALE_COMMENT"* ]]; then
    printf 'FAIL: stale Nostr pin comment remains in %s\n' "$file" >&2
    failed=1
  fi

  if [ "$failed" -ne 0 ]; then
    return 1
  fi
  printf 'OK: nostr %s >= %s; nostr-sdk %s >= %s; no stale pin comment\n' \
    "$nostr_version" "$MIN_NOSTR" "$nostr_sdk_version" "$MIN_NOSTR_SDK"
}

selftest() {
  local tmp old new stale rc
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN
  old="$tmp/old.toml"
  new="$tmp/new.toml"
  stale="$tmp/stale.toml"

  cat > "$old" <<'EOF'
nostr = { version = "=0.45.7", default-features = false }
nostr-sdk = { version = "=0.45.6", default-features = false }
# 0.45.6 is the only un-yanked 0.45 release.
EOF
  cat > "$new" <<'EOF'
nostr = { version = "=0.45.8", default-features = false }
nostr-sdk = { version = "=0.45.7", default-features = false }
EOF
  cat > "$stale" <<'EOF'
nostr = { version = "=0.45.8", default-features = false }
nostr-sdk = { version = "=0.45.7", default-features = false }
# 0.45.6 is the only un-yanked 0.45 release.
EOF

  set +e
  NOSTR_DEPENDENCY_SUPPORT_CARGO_TOML="$old" bash "${BASH_SOURCE[0]}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "FAIL: old pins were not rejected" >&2
    return 1
  fi

  NOSTR_DEPENDENCY_SUPPORT_CARGO_TOML="$new" bash "${BASH_SOURCE[0]}" >/dev/null
  set +e
  NOSTR_DEPENDENCY_SUPPORT_CARGO_TOML="$stale" bash "${BASH_SOURCE[0]}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "FAIL: stale comment was not rejected" >&2
    return 1
  fi

  echo "OK: supported pins pass; old pins and stale comment fail"
}

case "${1:-}" in
  --selftest) selftest ;;
  "") check_manifest "${NOSTR_DEPENDENCY_SUPPORT_CARGO_TOML:-$repo_root/Cargo.toml}" ;;
  *) printf 'unknown argument: %s\n' "$1" >&2; exit 1 ;;
esac