#!/usr/bin/env bash
# verify-published-bundle.sh — assert the published corpus release matches the
# committed bundle manifest, and that no stale part lingers.
#
# The installer downloads assets by NAME from the release tag the manifest
# pins (`release_tag`, `corpus-<source_id>-<run_id>`) and verifies each against
# the sha256 pinned in kask/registry/zk-ref-open/bundle.json. Per-run tags
# make a published corpus immutable: an editor release's pinned manifest keeps
# resolving to its own assets after later corpus runs publish, so old tags are
# retained deliberately and are NOT stale. A stale part left on THIS run's
# release is invisible to the installer's loop (it iterates the manifest, not
# the release) but is still served to anyone who asks for it by name — so it
# is checked here explicitly.
#
# A manifest written before per-run tags has no release_tag; it falls back to
# the legacy rolling `corpus-<source_id>` tag, frozen at the last
# pre-versioning run for exactly those old installers.
set -euo pipefail

repo=${1:-mdz-axo/zed-kask}
manifest=${3:-kask/registry/zk-ref-open/bundle.json}

if [[ ! -f "$manifest" ]]; then
    echo "manifest not found: $manifest" >&2
    exit 66
fi

tag=${2:-}
if [[ -z "$tag" ]]; then
    if [[ "$(jq -c '.release_tag' "$manifest")" == "null" ]]; then
        # Pre-versioning manifest (absent or null): the legacy rolling tag.
        source_id="$(jq -r '.source_id // empty' "$manifest")"
        tag="corpus-${source_id:-zk-ref-open}"
    else
        # Present: use it verbatim. A present-but-empty or malformed tag
        # fails at `gh release view` below rather than silently checking a
        # different release.
        tag="$(jq -r '.release_tag' "$manifest")"
    fi
fi

published=$(mktemp)
trap 'rm -f "$published"' EXIT
gh release view "$tag" --repo "$repo" --json assets \
    -q '.assets[] | "\(.name)\t\(.size)\t\(.digest)"' > "$published"

ok=0
bad=0
while IFS=$'\t' read -r name want; do
    line=$(grep -P "^$(printf '%s' "$name" | sed 's/[.[\*^$]/\\&/g')\t" "$published" || true)
    if [[ -z "$line" ]]; then
        echo "  MISSING  $name (not published)" >&2
        bad=$(( bad + 1 ))
        continue
    fi
    have=$(printf '%s' "$line" | cut -f3 | sed 's/^sha256://')
    if [[ "$want" == "$have" ]]; then
        echo "  OK       $name"
        ok=$(( ok + 1 ))
    else
        echo "  MISMATCH $name (manifest=$want published=$have)" >&2
        bad=$(( bad + 1 ))
    fi
done < <(jq -r '.assets[] | "\(.name)\t\(.sha256)"' "$manifest")

# Stale assets: published names the manifest does not pin. `bundle.json` is
# exempt by construction — a manifest cannot pin its own hash, so the release
# carries it as a convenience copy for humans reading the release page; the
# git-committed copy is the trust root.
stale=0
while IFS=$'\t' read -r name size digest; do
    [[ -z "$name" ]] && continue
    [[ "$name" == "bundle.json" ]] && continue
    if ! jq -e --arg n "$name" '.assets[] | select(.name == $n)' "$manifest" >/dev/null; then
        echo "  STALE    $name ($size bytes, digest=${digest:-none}) — published but not in the manifest" >&2
        stale=$(( stale + 1 ))
    fi
done < "$published"

echo "verify-published-bundle: matched=$ok mismatched=$bad stale=$stale"
if (( bad > 0 || stale > 0 )); then
    echo "verify-published-bundle: FAIL" >&2
    exit 1
fi
echo "verify-published-bundle: PASS — the release serves exactly the committed manifest"
