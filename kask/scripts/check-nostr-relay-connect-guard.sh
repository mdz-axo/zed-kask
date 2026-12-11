#!/usr/bin/env bash
# CI gate: Nostr relay connections must use the guarded WebSocket transport.
#
# The 2026-12-11 Nostr security audit found that literal/hostname validation
# was followed by an independent SDK dial, leaving a DNS-rebinding window.
# The guarded transport resolves once, validates every address, and connects
# only to those addresses while preserving TLS SNI. This gate rejects direct
# constructors and unguarded builders in production Nostr client/relay code.
#
# Exit codes:
#   0 — all production Nostr relay connections use the guarded transport
#   1 — a direct or unguarded-builder connection form is present, or the transport is missing
#
# Usage:
#   bash kask/scripts/check-nostr-relay-connect-guard.sh
#   bash kask/scripts/check-nostr-relay-connect-guard.sh --selftest
#
# Test override:
#   NOSTR_RELAY_CONNECT_GUARD_ROOT=/path/to/repo-root

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
default_root="$(cd "$script_dir/../.." && pwd)"

CLIENT_READ="kask/mcp-servers/hkask-mcp-nostr-client/src/read.rs"
CLIENT_RELAYS="kask/mcp-servers/hkask-mcp-nostr-client/src/relays.rs"
RELAY_SYNC="kask/mcp-servers/hkask-mcp-nostr-relay/src/sync.rs"

check_builder_guard() {
  local file="$1" kind="$2"
  awk -v kind="$kind" '
    $0 ~ kind "::builder\\(" { inside = 1; guarded = 0 }
    inside && /websocket_transport/ { guarded = 1 }
    inside && /\.build\(\)/ {
      if (!guarded) {
        printf "FAIL: unguarded %s::builder in %s\n", kind, FILENAME > "/dev/stderr"
        bad = 1
      }
      inside = 0
    }
    END {
      if (inside) {
        printf "FAIL: unterminated %s::builder in %s\n", kind, FILENAME > "/dev/stderr"
        bad = 1
      }
      exit bad ? 1 : 0
    }
  ' "$file"
}

check_tree() {
  local root="$1"
  local failed=0
  local file

  for file in "$CLIENT_READ" "$CLIENT_RELAYS" "$RELAY_SYNC"; do
    if [ ! -f "$root/$file" ]; then
      printf 'FAIL: missing %s\n' "$file" >&2
      failed=1
    fi
  done
  [ "$failed" -eq 0 ] || return 1

  for file in "$CLIENT_READ" "$CLIENT_RELAYS" "$RELAY_SYNC"; do
    if grep -nE '\bRelay::new\(' "$root/$file"; then
      printf 'FAIL: direct Relay::new bypasses the guarded transport\n' >&2
      failed=1
    fi
    if grep -nE '\bClient::(default|new)\(\)' "$root/$file"; then
      printf 'FAIL: direct Client::default/new bypasses the guarded transport\n' >&2
      failed=1
    fi
    if ! check_builder_guard "$root/$file" Relay; then
      failed=1
    fi
    if ! check_builder_guard "$root/$file" Client; then
      failed=1
    fi
  done
  if ! grep -q 'websocket_transport' "$root/$CLIENT_READ"; then
    printf 'FAIL: Nostr client session does not install a guarded transport\n' >&2
    failed=1
  fi
  if ! grep -q 'websocket_transport' "$root/$RELAY_SYNC"; then
    printf 'FAIL: relay sync does not install a guarded transport\n' >&2
    failed=1
  fi

  if [ "$failed" -ne 0 ]; then
    return 1
  fi
  printf 'OK: Nostr client and relay sync use the guarded WebSocket transport\n'
}

selftest() {
  local tmp bad bad_builder good
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN
  bad="$tmp/bad"
  bad_builder="$tmp/bad_builder"
  good="$tmp/good"
  mkdir -p "$bad/$(dirname "$CLIENT_READ")" "$bad/$(dirname "$CLIENT_RELAYS")" \
    "$bad/$(dirname "$RELAY_SYNC")" "$bad_builder/$(dirname "$CLIENT_READ")" \
    "$bad_builder/$(dirname "$CLIENT_RELAYS")" "$bad_builder/$(dirname "$RELAY_SYNC")" \
    "$good/$(dirname "$CLIENT_READ")" "$good/$(dirname "$CLIENT_RELAYS")" \
    "$good/$(dirname "$RELAY_SYNC")"

  for root in "$bad" "$bad_builder" "$good"; do
    if [ "$root" = "$bad" ]; then
      printf 'let relay = Relay::new(url.clone());\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::new(url.clone());\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::default();\n' > "$root/$RELAY_SYNC"
    elif [ "$root" = "$bad_builder" ]; then
      printf 'let relay = Relay::builder(url.clone()).build();\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::builder(url.clone()).build();\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::builder().build();\n' > "$root/$RELAY_SYNC"
    else
      printf 'let relay = Relay::builder(url.clone()).websocket_transport(t.clone()).build();\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::builder(url.clone()).websocket_transport(t.clone()).build();\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::builder().websocket_transport(t.clone()).build();\n' > "$root/$RELAY_SYNC"
    fi
  done

  set +e
  NOSTR_RELAY_CONNECT_GUARD_ROOT="$bad" bash "${BASH_SOURCE[0]}" >/dev/null 2>&1
  local bad_rc=$?
  NOSTR_RELAY_CONNECT_GUARD_ROOT="$bad_builder" bash "${BASH_SOURCE[0]}" >/dev/null 2>&1
  local bad_builder_rc=$?
  set -e
  if [ "$bad_rc" -eq 0 ]; then
    echo "FAIL: direct connection forms were not rejected" >&2
    return 1
  fi
  if [ "$bad_builder_rc" -eq 0 ]; then
    echo "FAIL: unguarded builders were not rejected" >&2
    return 1
  fi

  NOSTR_RELAY_CONNECT_GUARD_ROOT="$good" bash "${BASH_SOURCE[0]}" >/dev/null
  echo "OK: guarded transport passes; direct constructors and unguarded builders fail"
}

case "${1:-}" in
  --selftest) selftest ;;
  "") check_tree "${NOSTR_RELAY_CONNECT_GUARD_ROOT:-$default_root}" ;;
  *) printf 'unknown argument: %s\n' "$1" >&2; exit 1 ;;
esac