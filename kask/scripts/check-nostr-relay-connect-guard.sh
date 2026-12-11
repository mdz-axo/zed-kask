#!/usr/bin/env bash
# CI gate: Nostr relay connections must use the guarded WebSocket transport.
#
# The 2026-12-11 Nostr security audit found that literal/hostname validation
# was followed by an independent SDK dial, leaving a DNS-rebinding window.
# The guarded transport resolves once, validates every address, and connects
# only to those addresses while preserving TLS SNI. This gate rejects direct
# constructors and unguarded builders in MCP relay and editor DM code.
# Bunker signing is a separately scoped migration, not covered by this gate.
#
# Exit codes:
#   0 — scoped MCP and editor DM construction follows the guarded policy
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
EDITOR_DM="kask/crates/kask_bridge/src/nostr_dm.rs"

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

check_editor_dm_guard() {
  awk '
    /^[[:space:]]*$/ { next }
    /^[[:space:]]*\/\// { next }
    /^#\[cfg\(test\)\]$/ { test_cfg = 1; next }
    /^mod tests[[:space:]]*\{/ {
      if (!test_cfg) {
        print "FAIL: editor DM test boundary lacks cfg(test)" > "/dev/stderr"
        bad = 1
      }
      exit
    }
    { test_cfg = 0 }
    /Client::(new|default)\(/ {
      print "FAIL: editor DM default client bypasses the guarded factory" > "/dev/stderr"
      bad = 1
    }
    /GuardedWebsocketTransport::system\(false\)/ { binding = 1 }
    /GuardedWebsocketTransport::system\(true\)/ {
      print "FAIL: editor DM enables a loopback fixture policy" > "/dev/stderr"
      bad = 1
    }
    /Client::builder\(/ { inside = 1; guarded = 0; builders++ }
    inside && /websocket_transport/ { guarded = 1 }
    inside && /\.build\(\)/ {
      if (!guarded) {
        print "FAIL: editor DM has an unguarded builder" > "/dev/stderr"
        bad = 1
      }
      inside = 0
    }
    END {
      if (inside || !builders || !binding) {
        print "FAIL: editor DM guarded production binding is missing" > "/dev/stderr"
        bad = 1
      }
      exit bad ? 1 : 0
    }
  ' "$1"
}

check_tree() {
  local root="$1"
  local failed=0
  local file

  for file in "$CLIENT_READ" "$CLIENT_RELAYS" "$RELAY_SYNC" "$EDITOR_DM"; do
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

  if ! check_editor_dm_guard "$root/$EDITOR_DM"; then
    failed=1
  fi
  if [ "$failed" -ne 0 ]; then
    return 1
  fi
  printf 'OK: MCP relay paths and editor DM use guarded production transport\n'
}

selftest() {
  local tmp root name file output rc expected
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  for name in bad bad_builder bad_dm bad_dm_builder bad_dm_scope bad_dm_binding bad_dm_test_scope good; do
    root="$tmp/$name"
    for file in "$CLIENT_READ" "$CLIENT_RELAYS" "$RELAY_SYNC" "$EDITOR_DM"; do
      mkdir -p "$root/$(dirname "$file")"
    done
    if [ "$name" = bad ]; then
      printf 'let relay = Relay::new(url.clone());\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::new(url.clone());\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::default();\n' > "$root/$RELAY_SYNC"
    elif [ "$name" = bad_builder ]; then
      printf 'let relay = Relay::builder(url.clone()).build();\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::builder(url.clone()).build();\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::builder().build();\n' > "$root/$RELAY_SYNC"
    else
      printf 'let relay = Relay::builder(url.clone()).websocket_transport(t.clone()).build();\n' > "$root/$CLIENT_READ"
      printf 'let relay = Relay::builder(url.clone()).websocket_transport(t.clone()).build();\n' > "$root/$CLIENT_RELAYS"
      printf 'let client = Client::builder().websocket_transport(t.clone()).build();\n' > "$root/$RELAY_SYNC"
    fi
    cat > "$root/$EDITOR_DM" <<'RUST'
fn client() {
    let transport = GuardedWebsocketTransport::system(false);
    Client::builder().websocket_transport(transport).build()
}
RUST
    case "$name" in
      bad_dm) printf 'let bypass = Client::new();\n' >> "$root/$EDITOR_DM" ;;
      bad_dm_builder) printf 'let bypass = Client::builder().build();\n' >> "$root/$EDITOR_DM" ;;
      bad_dm_scope) printf 'let bypass = GuardedWebsocketTransport::system(true);\n' >> "$root/$EDITOR_DM" ;;
      bad_dm_binding)
        printf 'Client::builder().websocket_transport(other).build();\n' > "$root/$EDITOR_DM" ;;
    esac
    # Test-only constructors and fixture policies must not over-broaden the gate.
    cat >> "$root/$EDITOR_DM" <<'RUST'
#[cfg(test)]
mod tests {
    let fixture = Client::new();
    let local = GuardedWebsocketTransport::system(true);
}
RUST
    if [ "$name" = bad_dm_test_scope ]; then
      sed -i '/^#\[cfg(test)\]$/d' "$root/$EDITOR_DM"
    fi
  done

  for name in bad bad_builder bad_dm bad_dm_builder bad_dm_scope bad_dm_binding bad_dm_test_scope; do
    case "$name" in
      bad) expected='direct Relay::new' ;;
      bad_builder) expected='unguarded Relay::builder' ;;
      bad_dm) expected='editor DM default client' ;;
      bad_dm_builder) expected='editor DM has an unguarded builder' ;;
      bad_dm_scope) expected='editor DM enables a loopback fixture policy' ;;
      bad_dm_binding) expected='editor DM guarded production binding is missing' ;;
      bad_dm_test_scope) expected='editor DM test boundary lacks cfg(test)' ;;
    esac
    set +e
    output="$(NOSTR_RELAY_CONNECT_GUARD_ROOT="$tmp/$name" bash "${BASH_SOURCE[0]}" 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -eq 0 ] || [[ "$output" != *"$expected"* ]]; then
      printf 'FAIL: %s did not produce its expected refusal (%s):\n%s\n' "$name" "$expected" "$output" >&2
      return 1
    fi
  done
  NOSTR_RELAY_CONNECT_GUARD_ROOT="$tmp/good" bash "${BASH_SOURCE[0]}" >/dev/null
  echo 'OK: seven planted bypasses refused; guarded production and isolated test forms pass'
}

case "${1:-}" in
  --selftest) selftest ;;
  "") check_tree "${NOSTR_RELAY_CONNECT_GUARD_ROOT:-$default_root}" ;;
  *) printf 'unknown argument: %s\n' "$1" >&2; exit 1 ;;
esac