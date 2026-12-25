# Upstream provenance and modification notice

## Primary source

- Work: `code-simplifier` plugin v1.0.0, an agent prompt (not a `SKILL.md`).
- Author: Anthropic (`support@anthropic.com`), from `plugin.json`.
- Repository: `anthropics/claude-plugins-official`.
- Path: `plugins/code-simplifier/agents/code-simplifier.md`.
- Commit: `ceb9b72b4c4c20ad39efce780edd0aabe80ebce3` (2026-01-09,
  "Add code-simplifier plugin").
- Raw URL: https://raw.githubusercontent.com/anthropics/claude-plugins-official/main/plugins/code-simplifier/agents/code-simplifier.md
- License: Apache License 2.0, preserved in `LICENSE.apache-2.0.txt`.
- Retrieved: 2026-12-24.

The upstream artifact's `plugin.json` names version 1.0.0. The `agents/`
layout is why it is not Skill-tool invocable in Claude Code; issue
`anthropics/claude-code#19889` documents that distinction. This translation
does not claim to be an official Anthropic zed-kask artifact.

## Secondary process source

- Work: `code-simplification` from `addyosmani/agent-skills`.
- Path: `skills/code-simplification/SKILL.md`.
- Raw URL: https://raw.githubusercontent.com/addyosmani/agent-skills/main/skills/code-simplification/SKILL.md
- License: MIT, Copyright (c) 2025 Addy Osmani, preserved in
  `LICENSE.addyosmani-mit.txt`.
- Retrieved: 2026-12-24.

The secondary source explicitly says it is inspired by the Anthropic agent.
It contributes process ideas (Chesterton's Fence, incremental verification,
the clarity-versus-cleverness balance), not a claim of independent authority.

## Changes made in this derivative

- Converted an autonomous, proactive edit agent into a **read-only** triage
  process. No upstream permission to edit is inherited or implied.
- Replaced the single instruction surface with a SKILL.md process, five
  Jinja2 prompt leaves (scope, triage, proposal, caller-owned handoff, and
  technique refresh), deterministic `lisp_eval` scope/evidence/routing/
  registry gates, and receipt-checked regression cases.
- Replaced `CLAUDE.md`-only convention discovery with `.rules`, `AGENTS.md`,
  and observed local conventions.
- Retained the "recently modified" default only as a scope choice.
- Added explicit evidence and authority separation: compiler and lexical
  tools generate candidates; semantic references and dynamic-surface
  analysis constrain promotion; neither source nor model assertion grants
  deletion or edit authority.
- Added explicit unresolved markers for runtime model selection, autonomous
  proactive edit authority, and ES-module/React-specific examples.
- Added dead/malformed-code candidate taxonomy and safe routing to existing
  zed-kask workflows. No upstream claim of dead-code detection or behavioral
  proof is made.

## Additional design evidence (not upstream authority)

- Yuan et al., *RepoClean: Evaluating Coding Agents on Repository-Level
  Obsolete Code Cleanup*, arXiv:2611.30350, 2026. Used as a caution about
  autonomous cleanup and test-oracle limits.
- Pensero, *Dead Code: How to Find and Remove It (2026 Guide)*,
  https://pensero.ai/blog/dead-code (retrieved 2026-12-24). Used for the
  dead-vs-unreachable distinction and multi-signal detection taxonomy; its
  numerical claims are not independently verified.
- Fowler, *Refactoring*, 2nd ed. (2018), and Ousterhout, *A Philosophy of
  Software Design* (2018), for the behavior-preservation and deletion-test
  anchors already published in the zed-kask registry.

The complete upstream prompt is not copied into this skill. The process
steps and principles are translated and adapted as described above; the
license notices are retained to satisfy the source licenses.
