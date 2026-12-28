#!/usr/bin/env bash
# Production dependency / workspace denylist gate (D124 — Ned-inspired).
#
# Fails if any operator-deleted upstream Zed crate (D90, D114, D116, D117,
# D118, D119, D120, D121, D123, D129) is silently resurrected as a directory
# under `crates/` or in root `Cargo.toml`.
#
# Usage:
#   bash kask/scripts/check-banned-crates.sh
#   REPO_ROOT=/tmp/fixture bash kask/scripts/check-banned-crates.sh
set -euo pipefail

root="${REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
manifest="$root/Cargo.toml"

if [[ ! -f "$manifest" ]]; then
    echo "FAIL: Cargo.toml not found at $manifest" >&2
    exit 1
fi

BANNED_CRATES=(
    # D90: collab/call/LiveKit stack
    collab
    call
    collab_ui
    livekit_api
    livekit_client
    channel
    # D114: Jupyter/notebook + journal
    repl
    journal
    # D116: Zed-Pro onboarding + feedback
    ai_onboarding
    feedback
    # D117: Copilot + Codestral
    copilot
    copilot_chat
    copilot_ui
    codestral
    # D118: AWS Bedrock stack
    bedrock
    aws_http_client
    # D119/D133: unused proprietary/subscription LLM providers. Open-model
    # frameworks (mistral, deepseek, opencode) are restored and must remain.
    x_ai
    x_ai_subscribed
    openai_subscribed
    # D120: Sentry/minidump crash reporting
    crashes
    # D121: Zed Cloud web search provider
    web_search_providers
    # D123: Zed onboarding + language onboarding
    onboarding
    language_onboarding
    # D129: third-party/external agent debug surface
    acp_tools
    # D90 (Phases 1-4): remote-editing stack removed
    remote
    remote_connection
    remote_server
    remote_server_download
    dev_container
    # D147: unused upstream tools, benchmarks, Windows-only crates, audio, google_ai
    docs_preprocessor
    theme_importer
    edit_prediction_cli
    schema_generator
    extension_cli
    benchmarks
    agent_ui_benchmarks
    editor_benchmarks
    fs_benchmarks
    project_benchmarks
    worktree_benchmarks
    explorer_command_injector
    etw_tracing
    windows_resources
    audio
    google_ai
    # D147 follow-up: eval_cli + upstream dev-only UI crates
    eval_cli
    component_preview
    miniprofiler_ui
    input_latency_ui
    inspector_ui
)

failed=0
for crate in "${BANNED_CRATES[@]}"; do
    if [[ -d "$root/crates/$crate" ]]; then
        echo "FAIL: banned crate directory resurrected: crates/$crate" >&2
        failed=1
    fi
    if grep -Eq "^[[:space:]]*\"crates/${crate}\"" "$manifest"; then
        echo "FAIL: banned crate listed in Cargo.toml workspace members: crates/$crate" >&2
        failed=1
    fi
    if grep -Eq "^[[:space:]]*${crate}[[:space:]]*=[[:space:]]*\{[[:space:]]*path[[:space:]]*=[[:space:]]*\"crates/${crate}\"" "$manifest"; then
        echo "FAIL: banned crate listed in Cargo.toml workspace dependencies: $crate" >&2
        failed=1
    fi
done

if [[ "$failed" -ne 0 ]]; then
    echo "FAIL: banned-crate denylist violated (re-delete resurrected crates per DIVERGENCE.md)" >&2
    exit 1
fi

echo "OK: all ${#BANNED_CRATES[@]} banned upstream crates remain absent."
