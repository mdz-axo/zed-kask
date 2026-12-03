#!/usr/bin/env bash
# CI gate (security remediation R2): the retired source-shipped DB
# passphrase must not reappear in kask Rust source.
#
# R2 removed `pub const DEFAULT_PASSPHRASE: &str = "allostery"` and replaced
# first-run provisioning with a random per-install passphrase from the OS
# CSPRNG. The old constant was a known credential for every install; this
# scan keeps both the literal and the identifier from being reintroduced.
#
# Scope: `DEFAULT_PASSPHRASE` is matched as a whole word across every *.rs
# file under kask/. The literal `allostery` is matched only outside the
# bridge-ontology tree, where it is a legitimate scientific alias for
# allosteric regulation (Monod/Wyman/Changeux) — the passphrase surface is
# hkask-keystore, kask_bridge and the MCP servers, not the ontology corpus.
# `DEFAULT_PASSPHRASE_ENV_VARS` is a distinct live identifier (the
# startup-provisioning env-var set), not the removed constant, and is
# intentionally not a hit.
#
# Exit codes: 0 = clean, 1 = a forbidden token appears (or the scan errored
# — a scan failure is never a silent pass).
# Usage: bash kask/scripts/check-no-default-passphrase.sh
# Selftest: bash kask/scripts/check-no-default-passphrase-selftest.sh
# Selftest override: KASK_ROOT.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
KASK_ROOT="${KASK_ROOT:-$(cd "$HERE/.." && pwd)}"

fail() { echo "[FAIL] $*" >&2; exit 1; }

[ -d "$KASK_ROOT" ] || fail "KASK_ROOT directory not found: $KASK_ROOT"

scanned=$(find "$KASK_ROOT" -path '*/target' -prune -o -name '*.rs' -type f -print | wc -l)
[ "$scanned" -gt 0 ] || fail "zero .rs files found under $KASK_ROOT — refusing to pass vacuously"

# grep exit codes: 0 = hits, 1 = clean, 2 = error — only 2 is a failure of
# the scan itself; the distinction is the fail-closed capture.
set +e
hits_literal=$(grep -rnw 'allostery' "$KASK_ROOT" --include='*.rs' --exclude-dir=target --exclude-dir=hkask-bridge-ontology 2>/dev/null)
literal_rc=$?
hits_identifier=$(grep -rnw 'DEFAULT_PASSPHRASE' "$KASK_ROOT" --include='*.rs' --exclude-dir=target 2>/dev/null)
identifier_rc=$?
set -e
if [ "$literal_rc" -eq 2 ] || [ "$identifier_rc" -eq 2 ]; then
    echo "FAIL: the forbidden-token scan errored (grep rc=2) — a scan failure is never a silent pass." >&2
    exit 1
fi
hits="$(printf '%s\n%s\n' "$hits_literal" "$hits_identifier" | sed '/^$/d')"
if [ -n "$hits" ]; then
    printf '%s\n' "$hits" | sed 's/^/FAIL: /' >&2
    echo "FAIL: the retired source-shipped DB passphrase (or its identifier) appears in kask Rust source — first-run provisioning must generate a random per-install passphrase (security remediation R2)." >&2
    exit 1
fi
echo "OK: no source-shipped default passphrase in kask Rust source ($scanned files scanned)."