#!/usr/bin/env bash
# Sourced by the installer: keep engine resources and their host library together.
set -euo pipefail
publish_ardia_runtime() {
    local engine=$1 host_library=$2 prefix=$3 strip_library=$4
    local root="$prefix/lib/zed-kask/ardia" staging digest generation
    assert_safe_recursive_delete "$root" "Ardia runtime publication" || return 1
    if [[ ! -x $engine/chrome || ! -s $engine/manifest.json || ! -s $host_library ]]; then
        log_error "Ardia runtime requires executable chrome, its manifest, and $host_library"
        return 1
    fi
    if ! grep -Fq "$ARDIA_ENGINE_KEY" "$engine/manifest.json"; then
        log_error "Ardia engine manifest does not match the pinned engine key"
        return 1
    fi
    mkdir -p "$root" || return 1
    staging=$(mktemp -d "$root/.staging.XXXXXX") || return 1
    if ! mkdir "$staging/runtime" || ! cp -a "$engine/." "$staging/runtime/" ||
       ! rm -f "$staging/runtime/libardia_app.so" ||
       ! cp "$host_library" "$staging/runtime/libardia_app.so"; then
        rm -rf "$staging"
        return 1
    fi
    if [[ $strip_library == true ]] && ! strip "$staging/runtime/libardia_app.so"; then
        rm -rf "$staging"
        return 1
    fi
    digest=$(sha256sum "$staging/runtime/libardia_app.so") || { rm -rf "$staging"; return 1; }
    digest=${digest%% *}
    generation="$ARDIA_ENGINE_KEY-$digest"
    if [[ -e $root/$generation ]]; then
        local existing
        existing=$(sha256sum "$root/$generation/libardia_app.so") || { rm -rf "$staging"; return 1; }
        if [[ ${existing%% *} != "$digest" || ! -x $root/$generation/chrome ]]; then
            log_error "Existing Ardia runtime generation is incomplete or changed: $root/$generation"
            rm -rf "$staging"
            return 1
        fi
    elif ! mv "$staging/runtime" "$root/$generation"; then
        rm -rf "$staging"
        return 1
    fi
    if ! ln -s "$generation" "$staging/current" || ! mv -Tf "$staging/current" "$root/current"; then
        rm -rf "$staging"
        return 1
    fi
    rm -rf "$staging" || return 1
    log_success "Published Ardia engine and matching Zed host at $root/current"
}
