#!/usr/bin/env bash
# Offline contract for the pinned Git Nostr Tools dependency.
# --build additionally compiles the real pinned revision into target/.
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../../.." && pwd)"
# shellcheck source=install-common.sh
source "$script_dir/install-common.sh"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

[[ "$GIT_NOSTR_REVISION" =~ ^v[0-9]+\.[0-9]+\.[0-9]+-[0-9]{14}-[0-9a-f]{12,}$ ]] \
    || fail "GIT_NOSTR_REVISION is not an immutable Go pseudo-version: $GIT_NOSTR_REVISION"
[[ "$GIT_NOSTR_REVISION" != *latest* ]] || fail "floating Git Nostr Tools revision"

for required in \
    'build_git_nostr_tools' \
    'publish_git_nostr_tools' \
    'verify_git_nostr_tools'; do
    grep -Fq "$required" "$repo_root/kask/scripts/build/install.sh" \
        || fail "install.sh lost $required"
done
for required in \
    'build_git_nostr_tools' \
    'GIT_NOSTR_TOOLS' \
    'git-nostr-tools.sh'; do
    grep -Fq "$required" "$repo_root/kask/scripts/build/package-release.sh" \
        || fail "package-release.sh lost $required"
done
grep -Fq 'git-nostr-tools.sh' "$repo_root/script/install.sh" \
    || fail "bootstrap installer does not fetch the shared Git Nostr Tools library"
grep -Fq 'git-nostr-tools.sh' "$repo_root/kask/scripts/build/install-common.sh" \
    || fail "install-common.sh does not source the shared Git Nostr Tools library"
grep -Fq 'GIT_NOSTR_TOOLS' "$repo_root/kask/scripts/build/install-common.sh" \
    || fail "uninstall does not include Git Nostr Tools"
grep -Fq 'check-git-nostr-tools.sh --build' "$repo_root/.github/workflows/kask-invariants.yml" \
    || fail "CI does not build the pinned Git Nostr Tools"
grep -Fq 'actions/setup-go@' "$repo_root/.github/workflows/kask-invariants.yml" \
    || fail "CI does not provision the pinned Go toolchain"

scratch="$(mktemp -d)"
cleanup() {
    chmod -R u+w "$scratch" 2>/dev/null || true
    rm -rf "$scratch"
}
trap cleanup EXIT
fake_bin="$scratch/fake-bin"
mkdir -p "$fake_bin" "$scratch/home"
original_home="$HOME"
export HOME="$scratch/home"

cat > "$fake_bin/go" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" = version ]; then
    printf '%s\n' 'go version go1.27.4 linux/amd64'
    exit 0
fi
[ "${1:-}" = install ] || exit 1
printf '%s\n' "$*" >> "$FAKE_GO_LOG"
for arg in "$@"; do
    case "$arg" in
        */cmd/git-nostr@*) tool=git-nostr ;;
        */cmd/git-remote-nostr@*) tool=git-remote-nostr ;;
        *) continue ;;
    esac
    if [ "$tool" = git-nostr ]; then
        cat > "$GOBIN/$tool" <<'TOOL'
#!/usr/bin/env bash
if [ "${1:-}" = "-h" ]; then exit 0; fi
exit 0
TOOL
    else
        cat > "$GOBIN/$tool" <<'TOOL'
#!/usr/bin/env bash
printf '%s\n' 'usage: git-remote-nostr <remote-name> nostr://<repository-or-nevent>'
exit 1
TOOL
    fi
    chmod +x "$GOBIN/$tool"
done
EOF
chmod +x "$fake_bin/go"

FAKE_GO_LOG="$scratch/go.log" PATH="$fake_bin:$PATH" \
    build_git_nostr_tools "$scratch/built"
grep -Fq "git-nostr.dev/cmd/git-nostr@$GIT_NOSTR_REVISION" "$scratch/go.log" \
    || fail "the pinned revision did not reach the git-nostr build"
grep -Fq "git-nostr.dev/cmd/git-remote-nostr@$GIT_NOSTR_REVISION" "$scratch/go.log" \
    || fail "the pinned revision did not reach the git-remote-nostr build"

BIN_DIR="$scratch/installed"
publish_git_nostr_tools "$scratch/built"
verify_git_nostr_tools "$BIN_DIR"

# --system must expose the helpers, not only the editor launcher.
printf 'editor\n' > "$BIN_DIR/zed-kask"
chmod +x "$BIN_DIR/zed-kask"
SYSTEM_BIN="$scratch/system-bin"
mkdir -p "$SYSTEM_BIN"
HKASK_SYSTEM_INSTALL=true add_to_path
for tool in "${GIT_NOSTR_TOOLS[@]}"; do
    [ -L "$SYSTEM_BIN/$tool" ] || fail "system PATH did not expose $tool"
done

# A missing replacement must leave the working installation untouched.
printf 'old-git-nostr\n' > "$BIN_DIR/git-nostr"
printf 'old-git-remote-nostr\n' > "$BIN_DIR/git-remote-nostr"
chmod +x "$BIN_DIR/git-nostr" "$BIN_DIR/git-remote-nostr"
rm "$scratch/built/git-remote-nostr"
if publish_git_nostr_tools "$scratch/built" >/dev/null 2>&1; then
    fail "publication succeeded with a missing helper"
fi
[ "$(cat "$BIN_DIR/git-nostr")" = old-git-nostr ] \
    || fail "failed publication replaced git-nostr"
[ "$(cat "$BIN_DIR/git-remote-nostr")" = old-git-remote-nostr ] \
    || fail "failed publication replaced git-remote-nostr"
[ ! -e "$BIN_DIR/git-nostr.new" ] && [ ! -e "$BIN_DIR/git-remote-nostr.new" ] \
    || fail "failed publication left staged helpers"

printf '%s\n' 'PASS: pinned revision, source build calls, atomic publication, and offline CLI probes'

if [ "${1:-}" = '--build' ]; then
    export HOME="$original_home"
    build_git_nostr_tools "$repo_root/target/git-nostr-tools"
    printf '%s\n' "PASS: real Git Nostr Tools build at $GIT_NOSTR_REVISION"
elif [ $# -gt 0 ]; then
    fail "unknown option: $1"
fi
