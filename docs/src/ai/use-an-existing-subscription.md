---
title: Use an Existing Subscription - Zed
description: Use Zed-hosted models or a third-party agent harness without direct closed-provider integrations.
---

# Use an Existing Subscription

Use this page to understand how a subscription relates to Zed's model-access
paths.

| Subscription                  | Zed AI features                                      | Terminal Thread | Notes                                                            |
| ----------------------------- | ---------------------------------------------------- | --------------- | ---------------------------------------------------------------- |
| Zed Pro, Business, or Student | [Zed-hosted models](../account/zed-hosted-models.md) | No              | Billed through Zed                                               |
| OpenCode Zen / Go             | OpenCode provider                                    | `opencode` CLI  | Requires an OpenCode API key; subscription affects available models |

Zed does not provide direct subscription integrations for closed model or
agent ecosystems, and it does not auto-select a provider or model.

## OpenCode Zen / Go {#opencode}

OpenCode is a model provider in Zed. If you think of Zen or Go as your OpenCode
subscription, the Zed setup path is [Use API Access](./use-api-access.md#opencode):
enter an OpenCode API key, then choose which OpenCode models to show. Zed does
not sign in to OpenCode with OAuth or detect your subscription directly.

## Agent Harnesses and Terminal CLIs

A third-party CLI can run in a Terminal Thread when you choose to launch it.
Zed hosts the terminal; the harness owns its authentication, model selection,
and behavior. See [Terminal Threads](./terminal-threads.md).

For model access inside Zed itself, configure an explicitly selected model from
Zed Cloud, OpenRouter, a local provider, or a compatible endpoint in
[LLM Providers](./llm-providers.md).