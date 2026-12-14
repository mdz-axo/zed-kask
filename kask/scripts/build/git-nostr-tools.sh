#!/usr/bin/env bash
# Canonical Git Nostr Tools dependency for zed-kask.
#
# The Nostr relay does not own these processes. They are Git transport tools
# used by the editor's NIP-34 integration. Source builds compile the pinned
# upstream revision; release archives carry the resulting binaries so binary
# installs need no Go toolchain. Update GIT_NOSTR_REVISION deliberately, then
# run check-git-nostr-tools.sh --build and rebuild the release artifacts.
set -euo pipefail

GIT_NOSTR_MODULE='git-nostr.dev'
GIT_NOSTR_REVISION='v0.0.0-20261210143758-30c761c46e60'
GIT_NOSTR_GO_VERSION='1.27.4'
GIT_NOSTR_TOOLS=(git-nostr git-remote-nostr)

verify_git_nostr_tool_files() {
    local bin_dir="$1" tool
    for tool in "${GIT_NOSTR_TOOLS[@]}"; do
        if [ ! -x "$bin_dir/$tool" ]; then
            log_error "Git Nostr Tools binary missing or not executable: $bin_dir/$tool"
            return 1
        fi
    done
}

verify_git_nostr_tools() {
    local bin_dir="$1"
    verify_git_nostr_tool_files "$bin_dir" || return 1

    if ! "$bin_dir/git-nostr" -h >/dev/null 2>&1; then
        log_error "git-nostr -h failed for $bin_dir/git-nostr"
        return 1
    fi

    # The upstream remote helper prints usage and exits 1 for --help. That is
    # a successful offline CLI probe, not a transport operation.
    local usage rc
    if usage="$("$bin_dir/git-remote-nostr" --help 2>&1)"; then
        rc=0
    else
        rc=$?
    fi
    if { [ "$rc" -ne 0 ] && [ "$rc" -ne 1 ]; } \
        || ! grep -Fq 'usage: git-remote-nostr' <<<"$usage"; then
        log_error "git-remote-nostr --help did not return its usage text (exit $rc)"
        return 1
    fi
}

build_git_nostr_tools() {
    local destination="$1" execute="${2:-true}"
    case "$destination" in
        /*) ;;
        *) log_error "Git Nostr Tools build destination must be absolute: $destination"; return 1 ;;
    esac
    case "$execute" in
        true|false) ;;
        *) log_error "build_git_nostr_tools execute flag must be true or false: $execute"; return 1 ;;
    esac

    if ! command -v go >/dev/null 2>&1; then
        log_error "Go ${GIT_NOSTR_GO_VERSION}+ is required to build Git Nostr Tools; use a binary release or install Go first"
        return 1
    fi
    local go_version
    if ! go_version="$(go version 2>/dev/null)"; then
        log_error "Go is present but 'go version' failed; cannot build Git Nostr Tools"
        return 1
    fi
    go_version="${go_version#go version }"
    go_version="${go_version%% *}"
    if [[ ! "$go_version" =~ ^go([0-9]+)\.([0-9]+)(\.([0-9]+))? ]]; then
        log_error "Cannot parse Go version '$go_version'; need Go ${GIT_NOSTR_GO_VERSION}+"
        return 1
    fi
    local major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[4]:-0}"
    if (( major < 1 || (major == 1 && (minor < 27 || (minor == 27 && patch < 4))) )); then
        log_error "Go ${GIT_NOSTR_GO_VERSION}+ is required to build Git Nostr Tools (found $go_version)"
        return 1
    fi

    mkdir -p "$destination"
    local tool
    for tool in "${GIT_NOSTR_TOOLS[@]}"; do
        log "Building $tool from ${GIT_NOSTR_MODULE}/cmd/${tool}@${GIT_NOSTR_REVISION}"
        if ! GOBIN="$destination" go install "${GIT_NOSTR_MODULE}/cmd/${tool}@${GIT_NOSTR_REVISION}"; then
            log_error "Failed to build $tool at $GIT_NOSTR_REVISION"
            return 1
        fi
    done

    if [ "$execute" = true ]; then
        verify_git_nostr_tools "$destination"
    else
        verify_git_nostr_tool_files "$destination"
    fi
}

# Publish the two helpers with the same per-file atomic replacement discipline
# as publish_binaries. Requires install-common.sh for the destination guards.
publish_git_nostr_tools() {
    local source_dir="$1"
    if [ -z "${BIN_DIR:-}" ]; then
        log_error "publish_git_nostr_tools: BIN_DIR is not set"
        return 1
    fi
    assert_not_zed_owned_path "$BIN_DIR" "Git Nostr Tools publication" || return 1
    verify_git_nostr_tools "$source_dir" || return 1

    local name
    for name in "${GIT_NOSTR_TOOLS[@]}"; do
        assert_kask_binary_destination "$BIN_DIR/$name" || return 1
    done
    mkdir -p "$BIN_DIR"
    for name in "${GIT_NOSTR_TOOLS[@]}"; do
        if ! cp "$source_dir/$name" "$BIN_DIR/$name.new"; then
            log_error "Failed to stage $name into $BIN_DIR"
            publish_cleanup "${GIT_NOSTR_TOOLS[@]}"
            return 1
        fi
        chmod +x "$BIN_DIR/$name.new"
    done

    local published=0
    for name in "${GIT_NOSTR_TOOLS[@]}"; do
        if mv "$BIN_DIR/$name.new" "$BIN_DIR/$name"; then
            published=$((published + 1))
        else
            log_error "Failed to publish $name (rename failed in $BIN_DIR)"
        fi
    done
    if [ "$published" -ne "${#GIT_NOSTR_TOOLS[@]}" ]; then
        publish_cleanup "${GIT_NOSTR_TOOLS[@]}"
        log_error "Git Nostr Tools publication incomplete: $published/${#GIT_NOSTR_TOOLS[@]} published"
        return 1
    fi

    verify_git_nostr_tools "$BIN_DIR" || return 1
    log_success "Published Git Nostr Tools (${GIT_NOSTR_REVISION}) to $BIN_DIR"
}
