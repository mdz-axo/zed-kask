---
title: Use a Gateway - Zed
description: Configure OpenRouter and explicitly configured compatible model gateways in Zed.
---

# Use a Gateway

Use a gateway when you route model requests through a platform such as OpenRouter or another explicitly configured compatible service. Zed never auto-selects a model: you choose the model explicitly.

| Gateway                   | Zed AI features | Terminal Threads | Notes                               |
| ------------------------- | --------------- | ---------------- | ----------------------------------- |
| OpenRouter                | Yes             | Separate config  | Uses OpenRouter API access          |
| OpenAI-compatible gateway | Yes             | Separate config  | Configure base URL, model, and key  |

## OpenRouter {#openrouter}

Use OpenRouter when you want to route Zed AI features through OpenRouter.

1. Visit [OpenRouter](https://openrouter.ai) and create an account.
2. Generate an API key from your [OpenRouter keys page](https://openrouter.ai/keys).
3. Open **Settings → AI → LLM Providers** with {#action agent::OpenSettings} and find the OpenRouter row.
4. Enter your OpenRouter API key.

Zed also reads `OPENROUTER_API_KEY` from the local Zed process environment.

When using OpenRouter as your assistant provider, explicitly select a model in your settings:

```json [settings]
{
  "agent": {
    "default_model": {
      "provider": "openrouter",
      "model": "vendor/model-id"
    }
  }
}
```

Replace `vendor/model-id` with the exact model ID you choose from OpenRouter's catalog. Zed does not route through `openrouter/auto` or any other provider-selected model.

### OpenRouter Custom Models {#openrouter-custom-models}

You can add custom models to the OpenRouter provider in settings:

```json [settings]
{
  "language_models": {
    "open_router": {
      "api_url": "https://openrouter.ai/api/v1",
      "available_models": [
        {
          "name": "vendor/model-id",
          "display_name": "My OpenRouter Model",
          "max_tokens": 200000,
          "max_output_tokens": 8192,
          "supports_tools": true,
          "supports_images": true,
          "mode": {
            "type": "thinking",
            "budget_tokens": 8000
          }
        }
      ]
    }
  }
}
```

Custom model entries support fields such as `name`, `display_name`, `max_tokens`, `max_output_tokens`, `max_completion_tokens`, `supports_tools`, `supports_images`, and `mode`.

### OpenRouter Provider Routing {#openrouter-provider-routing}

You can control how OpenRouter routes a custom model request among upstream providers with the `provider` object on each model entry.

Supported fields include `order`, `allow_fallbacks`, `require_parameters`, `data_collection`, `only`, `ignore`, `quantizations`, and `sort`.

Set `data_collection` to `"deny"` to exclude providers that collect user data, or `"allow"` (the default) to allow them. The legacy value `"disallow"` is accepted as an alias for `"deny"`.

```json [settings]
{
  "language_models": {
    "open_router": {
      "available_models": [
        {
          "name": "vendor/model-id",
          "display_name": "My Routed Model",
          "max_tokens": 2000000,
          "supports_tools": true,
          "provider": {
            "order": ["upstream-a", "upstream-b"],
            "allow_fallbacks": true,
            "require_parameters": true,
            "data_collection": "allow"
          }
        }
      ]
    }
  }
}
```

## OpenAI-Compatible Gateways {#openai-compatible}

If your gateway exposes an OpenAI-compatible API, configure it with [Use API Access](./use-api-access.md#openai-compatible).
