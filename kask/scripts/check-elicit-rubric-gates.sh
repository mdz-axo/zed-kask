#!/usr/bin/env bash
#
# Execute every elicit-rubric gate form and its lisp-receipts.
#
# check-skill-lisp-forms.sh scans .agents/skills/*/SKILL.md and the template
# corpus; elicit-rubric keeps its gate forms and receipts in a companion
# gates.md. This wrapper splits that companion into one temporary SKILL.md
# per gate (each under the loader's 100 KB cap) and runs the production
# receipt walker over them. The temporary corpus is removed on exit.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
SOURCE="$ROOT/.agents/skills/elicit-rubric/gates.md"

if [ ! -f "$SOURCE" ]; then
    echo "check-elicit-rubric-gates: missing $SOURCE" >&2
    exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/templates"

gate_count="$(awk -v tmp="$tmp" '
    /^### Gate `[^`]+`/ {
        n++
        dir = sprintf("%s/gate-%02d", tmp, n)
        system("mkdir -p \"" dir "\"")
        file = dir "/SKILL.md"
    }
    file != "" { print > file }
    END { print n + 0 }
' "$SOURCE")"

if [ "$gate_count" -eq 0 ]; then
    echo "check-elicit-rubric-gates: no gate sections found in $SOURCE" >&2
    exit 1
fi

echo "check-elicit-rubric-gates: checking $gate_count gate sections"
SKILL_CORPUS_DIR="$tmp" TEMPLATE_CORPUS_DIR="$tmp/templates" \
    bash "$ROOT/kask/scripts/check-skill-lisp-forms.sh"
