---
title: AI Agents in Zed
description: Compare Zed Agent, Curator, and Terminal Threads.
---

# Agents

Zed supports two native agents and Terminal Threads. Choose the path based on how you want agentic work to run.

| Agent path                                | Runs in                                             | Uses                                                                                       | Best when                                                       |
| ----------------------------------------- | --------------------------------------------------- | ------------------------------------------------------------------------------------------ | --------------------------------------------------------------- |
| [Zed Agent](./zed-agent.md)               | [Agent Panel](./agent-panel.md) and Threads Sidebar | Zed-configured LLM providers, native tools, skills, [instructions](./instructions.md), MCP | You want the general coding agent                               |
| Curator                                   | Agent Panel and Threads Sidebar                     | The same native engine, with regulatory, metacognition, and memory surfaces                | You want the cybernetic regulator and co-research partner       |
| [Terminal Threads](./terminal-threads.md) | Threads Sidebar and terminal                        | Native CLI/TUI auth/config                                                                 | You want the tool's command-line experience organized in Zed    |

An agent path is sometimes called a harness. It is the way agentic work is started, displayed, configured, and controlled in Zed.

## Agent Path vs. LLM Provider {#agent-path-vs-llm-provider}

| Question                                  | Start here                          |
| ----------------------------------------- | ----------------------------------- |
| Which agent or CLI should run the work?   | This page                           |
| Which model should power Zed AI features? | [LLM Providers](./llm-providers.md) |

The [Zed Agent](./zed-agent.md) and Curator use models configured in Zed. [Terminal Threads](./terminal-threads.md) may use their own model setup.

## Thread Types {#thread-types}

Threads are the units shown in the [Threads Sidebar](./parallel-agents.md#threads-sidebar). Thread types include:

- [Zed Agent](./zed-agent.md) threads
- Curator threads
- [Terminal Threads](./terminal-threads.md)

Use [Parallel Agents](./parallel-agents.md) to run and manage multiple threads at once.
