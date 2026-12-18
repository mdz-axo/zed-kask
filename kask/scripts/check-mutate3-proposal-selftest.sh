#!/usr/bin/env bash
# Durable selftest for mcp-tool-review/instruments/mutate3.sh (accepted
# artifact-hygiene patch): run/log confinement, settings/env/XDG precedence,
# source restoration, and setup-failure aborts. The mutation target and the
# instrument copy are disposable temp files; the operator's tree is untouched.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MUTATE="$ROOT/.agents/skills/mcp-tool-review/instruments/mutate3.sh"
TMP="$(mktemp -d "${TMPDIR:-/tmp}/mutate3-selftest.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/bin" "$TMP/src" "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test"
cp "$MUTATE" "$TMP/bin/mutate3.sh"
cat > "$TMP/bin/run-tests.sh" <<'EOF'
#!/usr/bin/env bash
log="$1"
printf 'test fake_filter ... FAILED\n' > "$log"
exit 1
EOF
chmod +x "$TMP/bin/run-tests.sh"
printf 'fn main() {}\n' > "$TMP/src/target.rs"
printf 'target.rs\tfn main() {}\tfn main() { println!("mutated"); }\tfake_filter\n' > "$TMP/table.tsv"
original="$(sha256sum "$TMP/src/target.rs" | awk '{print $1}')"

ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/run.out" 2>&1

restored="$(sha256sum "$TMP/src/target.rs" | awk '{print $1}')"
[ "$original" = "$restored" ] || { echo 'source was not restored' >&2; exit 1; }
grep -Fq $'RED\tfake_filter\ttarget.rs\trc=1\trestored' "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test"/*.out
find -P "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test" -maxdepth 1 -type f -name 'mutation.*.log' | grep -q .
if find -P "$TMP/bin" -maxdepth 1 -type f -name '*.out' | grep -q .; then
    echo 'output leaked into the instrument directory' >&2
    exit 1
fi

printf 'target.rs\tfn main() {}\tfn main() { println!("evil"); }\t../../evil\n' > "$TMP/evil.tsv"
ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/evil.tsv" > "$TMP/evil.out" 2>&1
if find -P "$TMP/artifacts" -type f -name 'mutation.*' \
    ! -path "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test/*" | grep -q .; then
    echo 'mutation log escaped the run directory' >&2
    exit 1
fi
find -P "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name 'mutation.*evil*.log' | grep -q .

for bad in \
    "$TMP/artifacts/skills/mcp-tool-review" \
    "$TMP/artifacts/skills/mcp-tool-review/../outside" \
    "$TMP/src/2026-01-01-test"
do
    if ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
        MUTATION_RUN_DIR="$bad" bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" \
        > "$TMP/bad.out" 2>&1; then
        echo "invalid run dir was accepted: $bad" >&2
        exit 1
    fi
done

if env -u MUTATION_RUN_DIR ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/missing-run.out" 2>&1; then
    echo 'missing MUTATION_RUN_DIR was accepted' >&2
    exit 1
fi

mkdir -p "$TMP/settings-artifacts/skills/mcp-tool-review/2026-01-01-test" \
    "$TMP/env-artifacts/skills/mcp-tool-review/2026-01-01-test" \
    "$TMP/xdg/zk-data/skills/mcp-tool-review/2026-01-01-test"
printf '{"kask":{"artifacts_dir":"%s"}}\n' "$TMP/settings-artifacts" > "$TMP/settings.json"
env -u ZK_DATA_DIR KASK_SETTINGS_FILE="$TMP/settings.json" \
    HKASK_ARTIFACTS_DIR="$TMP/env-artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/settings-artifacts/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/settings-run.out" 2>&1
find -P "$TMP/settings-artifacts/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name '*.out' | grep -q .
if find -P "$TMP/env-artifacts/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name '*.out' | grep -q .; then
    echo 'settings did not take precedence over the environment' >&2
    exit 1
fi

env -u ZK_DATA_DIR KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR= XDG_DOCUMENTS_DIR="$TMP/xdg" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/xdg/zk-data/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/xdg-run.out" 2>&1
find -P "$TMP/xdg/zk-data/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name '*.out' | grep -q .

mkdir -p "$TMP/relative/zk-data/skills/mcp-tool-review/2026-01-01-test" \
    "$TMP/abs-env/skills/mcp-tool-review/2026-01-01-test"
(cd "$TMP" && env -u ZK_DATA_DIR KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR="relative/zk-data" XDG_DOCUMENTS_DIR="$TMP/xdg" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="relative/zk-data/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/relative-env.out" 2>&1)
find -P "$TMP/relative/zk-data/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name '*.out' | grep -q .

env -u ZK_DATA_DIR KASK_SETTINGS_FILE="$TMP/missing-settings.json" \
    HKASK_ARTIFACTS_DIR="$TMP/abs-env" XDG_DOCUMENTS_DIR="$TMP/xdg" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/abs-env/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/abs-env.out" 2>&1
find -P "$TMP/abs-env/skills/mcp-tool-review/2026-01-01-test" \
    -maxdepth 1 -type f -name '*.out' | grep -q .

mkdir -p "$TMP/outside"
ln -s "$TMP/outside" "$TMP/artifacts/skills/mcp-tool-review/2026-01-01-link"
if ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/artifacts/skills/mcp-tool-review/2026-01-01-link" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/link.out" 2>&1; then
    echo 'symlinked run dir escape was accepted' >&2
    exit 1
fi

if (cd "$TMP" && ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="artifacts/skills/mcp-tool-review/../outside" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/relative-escape.out" 2>&1); then
    echo 'relative run dir escape was accepted' >&2
    exit 1
fi

printf 'blocked\n' > "$TMP/artifacts/skills/mcp-tool-review/blocked"
if ZK_DATA_DIR="$TMP/artifacts" MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/artifacts/skills/mcp-tool-review/blocked" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/blocked.out" 2>&1; then
    echo 'uncreatable run dir was accepted' >&2
    exit 1
fi

printf '{bad json\n' > "$TMP/bad-settings.json"
if env -u ZK_DATA_DIR KASK_SETTINGS_FILE="$TMP/bad-settings.json" \
    MUTATION_SOURCE_DIR="$TMP/src" \
    MUTATION_RUN_DIR="$TMP/artifacts/skills/mcp-tool-review/2026-01-01-test" \
    bash "$TMP/bin/mutate3.sh" "$TMP/table.tsv" > "$TMP/settings.out" 2>&1; then
    echo 'malformed settings were accepted' >&2
    exit 1
fi

printf 'check-mutate3-proposal-selftest: OK\n'