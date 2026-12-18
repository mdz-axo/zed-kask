use std::sync::Arc;

use ::settings::{Settings, SettingsStore};
use client::{Client, UserStore};
use collections::{HashMap, HashSet};
use credentials_provider::CredentialsProvider;
use gpui::{App, Context, Entity};
use language_model::{LanguageModelProviderId, LanguageModelRegistry};

pub mod extension;
pub mod provider;
mod settings;

pub use crate::extension::init_proxy as init_extension_proxy;

use crate::provider::anthropic_compatible::AnthropicCompatibleLanguageModelProvider;
use crate::provider::cloud::CloudLanguageModelProvider;
use crate::provider::deepseek::DeepSeekLanguageModelProvider;
use crate::provider::llama_cpp::LlamaCppLanguageModelProvider;
use crate::provider::lmstudio::LmStudioLanguageModelProvider;
use crate::provider::mistral::MistralLanguageModelProvider;
use crate::provider::ollama::OllamaLanguageModelProvider;
use crate::provider::open_ai_compatible::OpenAiCompatibleLanguageModelProvider;
use crate::provider::open_router::OpenRouterLanguageModelProvider;
use crate::provider::opencode::OpenCodeLanguageModelProvider;
use crate::provider::runpod::RunpodLanguageModelProvider;
pub use crate::settings::*;

pub fn init(user_store: Entity<UserStore>, client: Arc<Client>, cx: &mut App) {
    language_model::set_credentials_read_gate::<SettingsStore>(ai_disabled, cx);
    let credentials_provider = client.credentials_provider();
    let registry = LanguageModelRegistry::global(cx);
    registry.update(cx, |registry, cx| {
        if cfg!(feature = "memory-audit") {
            // The audit registers only its scripted model. Built-in providers
            // would fetch public model catalogs and pollute the measurement.
        } else {
            register_language_model_providers(
                registry,
                user_store,
                client.clone(),
                credentials_provider.clone(),
                cx,
            );
        }
    });

    // Subscribe to extension store events to track LLM extension installations
    if let Some(extension_store) = extension_host::ExtensionStore::try_global(cx) {
        cx.subscribe(&extension_store, {
            let registry = registry.downgrade();
            move |extension_store, event, cx| {
                let Some(registry) = registry.upgrade() else {
                    return;
                };
                match event {
                    extension_host::Event::ExtensionInstalled(extension_id) => {
                        if let Some(manifest) = extension_store
                            .read(cx)
                            .extension_manifest_for_id(extension_id)
                        {
                            if !manifest.language_model_providers.is_empty() {
                                registry.update(cx, |registry, cx| {
                                    registry.extension_installed(extension_id.clone(), cx);
                                });
                            }
                        }
                    }
                    extension_host::Event::ExtensionUninstalled(extension_id) => {
                        registry.update(cx, |registry, cx| {
                            registry.extension_uninstalled(extension_id, cx);
                        });
                    }
                    extension_host::Event::ExtensionsUpdated => {
                        let mut new_ids = HashSet::default();
                        for (extension_id, entry) in extension_store.read(cx).installed_extensions()
                        {
                            if !entry.manifest.language_model_providers.is_empty() {
                                new_ids.insert(extension_id.clone());
                            }
                        }
                        registry.update(cx, |registry, cx| {
                            registry.sync_installed_llm_extensions(new_ids, cx);
                        });
                    }
                    _ => {}
                }
            }
        })
        .detach();

        // Initialize with currently installed extensions
        registry.update(cx, |registry, cx| {
            let mut initial_ids = HashSet::default();
            for (extension_id, entry) in extension_store.read(cx).installed_extensions() {
                if !entry.manifest.language_model_providers.is_empty() {
                    initial_ids.insert(extension_id.clone());
                }
            }
            registry.sync_installed_llm_extensions(initial_ids, cx);
        });
    }

    let mut compatible_providers = CompatibleProviders::from_settings(cx);

    registry.update(cx, |registry, cx| {
        register_compatible_providers(
            registry,
            &CompatibleProviders::default(),
            &compatible_providers,
            &client,
            &credentials_provider,
            cx,
        );
    });

    let registry = registry.downgrade();
    cx.observe_global::<SettingsStore>(move |cx| {
        let Some(registry) = registry.upgrade() else {
            return;
        };
        let compatible_providers_new = CompatibleProviders::from_settings(cx);
        if compatible_providers_new != compatible_providers {
            registry.update(cx, |registry, cx| {
                register_compatible_providers(
                    registry,
                    &compatible_providers,
                    &compatible_providers_new,
                    &client,
                    &credentials_provider,
                    cx,
                );
            });
            compatible_providers = compatible_providers_new;
        }
    })
    .detach();
}

fn ai_disabled(cx: &App) -> bool {
    cx.try_global::<SettingsStore>().is_some_and(|store| {
        store
            .merged_settings()
            .project
            .disable_ai
            .is_some_and(|disabled| disabled.0)
    })
}

#[derive(Default, PartialEq, Eq)]
struct CompatibleProviders(HashMap<Arc<str>, CompatibleProviderKind>);

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CompatibleProviderKind {
    OpenAi,
    Anthropic,
}

/// zed-kask: D100 — a compatible-provider entry may not take the id of a
/// provider that serves privacy-marked threads. The registry has a single
/// provider ID namespace and a later registration replaces an earlier one,
/// so an entry named `ollama` or `llama.cpp` would replace the built-in
/// local provider with an endpoint of the user's choosing — and a private
/// thread admits models by provider id. Such an entry is ignored, with a
/// warning naming it.
fn shadows_private_thread_provider(id: &str, section: &str) -> bool {
    let shadows = ::settings::PRIVATE_THREAD_LOCAL_PROVIDERS.contains(&id);
    if shadows {
        log::warn!(
            "ignoring `{section}` provider `{id}`: the name is reserved for the \
             built-in local provider that serves private threads"
        );
    }
    shadows
}

impl CompatibleProviders {
    fn from_settings(cx: &App) -> Self {
        let settings = AllLanguageModelSettings::get_global(cx);
        let mut providers: HashMap<Arc<str>, CompatibleProviderKind> = settings
            .openai_compatible
            .keys()
            .filter(|id| !shadows_private_thread_provider(id, "openai_compatible"))
            .map(|id| (id.clone(), CompatibleProviderKind::OpenAi))
            .collect();
        for id in settings.anthropic_compatible.keys() {
            if shadows_private_thread_provider(id, "anthropic_compatible") {
                continue;
            }
            // The registry has a single provider ID namespace, so a name can
            // only refer to one provider. OpenAI-compatible entries win
            // collisions because they predate Anthropic-compatible ones, so
            // existing configurations keep working.
            if providers.contains_key(id) {
                log::warn!(
                    "ignoring `anthropic_compatible` provider `{id}`: \
                     an `openai_compatible` provider with the same name exists"
                );
            } else {
                providers.insert(id.clone(), CompatibleProviderKind::Anthropic);
            }
        }
        Self(providers)
    }
}

fn register_compatible_providers(
    registry: &mut LanguageModelRegistry,
    old: &CompatibleProviders,
    new: &CompatibleProviders,
    client: &Arc<Client>,
    credentials_provider: &Arc<dyn CredentialsProvider>,
    cx: &mut Context<LanguageModelRegistry>,
) {
    for (provider_id, old_kind) in &old.0 {
        if new.0.get(provider_id) != Some(old_kind) {
            registry.unregister_provider(LanguageModelProviderId::from(provider_id.clone()), cx);
        }
    }

    for (provider_id, kind) in &new.0 {
        if old.0.get(provider_id) != Some(kind) {
            match kind {
                CompatibleProviderKind::OpenAi => registry.register_provider(
                    Arc::new(OpenAiCompatibleLanguageModelProvider::new(
                        provider_id.clone(),
                        client.http_client(),
                        credentials_provider.clone(),
                        cx,
                    )),
                    cx,
                ),
                CompatibleProviderKind::Anthropic => registry.register_provider(
                    Arc::new(AnthropicCompatibleLanguageModelProvider::new(
                        provider_id.clone(),
                        client.http_client(),
                        credentials_provider.clone(),
                        cx,
                    )),
                    cx,
                ),
            }
        }
    }
}

fn register_language_model_providers(
    registry: &mut LanguageModelRegistry,
    user_store: Entity<UserStore>,
    client: Arc<Client>,
    credentials_provider: Arc<dyn CredentialsProvider>,
    cx: &mut Context<LanguageModelRegistry>,
) {
    registry.register_provider(
        Arc::new(CloudLanguageModelProvider::new(
            user_store,
            client.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(OllamaLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(LmStudioLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(LlamaCppLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(RunpodLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(DeepSeekLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        MistralLanguageModelProvider::global(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        ),
        cx,
    );
    registry.register_provider(
        Arc::new(OpenCodeLanguageModelProvider::new(
            client.http_client(),
            credentials_provider.clone(),
            cx,
        )),
        cx,
    );
    registry.register_provider(
        Arc::new(OpenRouterLanguageModelProvider::new(
            client.http_client(),
            credentials_provider,
            cx,
        )),
        cx,
    );
    // zed-kask: D117/D118/D119/D131 — direct proprietary/subscription and
    // closed-model gateways are not registered. Open-model frameworks
    // (DeepSeek, Mistral, OpenCode) and explicit user-configured compatible
    // endpoints are registered separately.
}

#[cfg(test)]
mod tests {
    use super::*;
    use clock::FakeSystemClock;
    use feature_flags::FeatureFlagAppExt as _;
    use gpui::{AppContext as _, BorrowAppContext as _};
    use http_client::FakeHttpClient;
    use language_model::IconOrSvg;
    use release_channel::AppVersion;
    use ui::IconName;

    #[test]
    fn provider_tool_serializers_preserve_json_text_parameters() {
        fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(
            fixture: &serde_json::Value,
        ) -> serde_json::Value {
            let definition: T =
                serde_json::from_value(fixture.clone()).expect("provider tool input");
            serde_json::to_value(definition).expect("provider tool wire JSON")
        }

        let parameters = serde_json::json!({
            "type": "object",
            "properties": {
                "payload": {"type": "string", "description": "Complete JSON text"},
                "name": {"type": "string"}
            },
            "required": ["payload", "name"]
        });
        let function = serde_json::json!({
            "type": "function",
            "function": {"name": "probe", "description": "JSON text tool", "parameters": parameters}
        });
        for wire in [
            round_trip::<open_ai::ToolDefinition>(&function),
            round_trip::<open_router::ToolDefinition>(&function),
            round_trip::<llama_cpp::ToolDefinition>(&function),
            round_trip::<lmstudio::ToolDefinition>(&function),
            round_trip::<ollama::OllamaTool>(&function),
        ] {
            assert_eq!(wire["function"]["parameters"], parameters);
        }
        let anthropic = round_trip::<anthropic::Tool>(&serde_json::json!({
            "name": "probe", "description": "JSON text tool", "input_schema": parameters
        }));
        assert_eq!(anthropic["input_schema"], parameters);
    }

    // zed-kask: D93 — the local `FakeCredentialsProvider` struct was removed at
    // the 2026-11-08 upstream merge: the shared fake lives with its trait in
    // `credentials_provider::test_support`, installed via
    // `zed_credentials_provider::set_fake_credentials_provider`.

    // zed-kask: D93 — delegates to the shared installer (the fake lives with
    // its trait in `credentials_provider::test_support`; the installer lives
    // with the global in `zed_credentials_provider`).
    pub(crate) fn set_fake_credentials_provider(
        cx: &mut App,
    ) -> Arc<credentials_provider::test_support::FakeCredentialsProvider> {
        zed_credentials_provider::set_fake_credentials_provider(cx)
    }

    fn init_test(cx: &mut App) -> (Arc<Client>, Arc<dyn CredentialsProvider>) {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        set_fake_credentials_provider(cx);
        // OpenCode's dynamic model catalog reads the global filesystem.
        <dyn fs::Fs>::set_global(fs::FakeFs::new(cx.background_executor().clone()), cx);
        cx.set_global(db::AppDatabase::test_new());
        let app_version = AppVersion::global(cx);
        release_channel::init_test(app_version, release_channel::ReleaseChannel::Dev, cx);
        gpui_tokio::init(cx);
        cx.update_flags(false, Vec::new());

        let client = Client::new(
            Arc::new(FakeSystemClock::new()),
            FakeHttpClient::with_404_response(),
            cx,
        );
        (
            client,
            zed_credentials_provider::set_fake_credentials_provider(cx),
        )
    }

    fn update_compatible_provider_settings(
        openai: &[&str],
        anthropic: &[&str],
        cx: &mut App,
    ) -> CompatibleProviders {
        fn section(ids: &[&str]) -> serde_json::Value {
            ids.iter()
                .map(|id| {
                    (
                        id.to_string(),
                        serde_json::json!({
                            "api_url": "https://example.com",
                            "available_models": [],
                        }),
                    )
                })
                .collect::<serde_json::Map<String, serde_json::Value>>()
                .into()
        }

        let content = serde_json::json!({
            "language_models": {
                "openai_compatible": section(openai),
                "anthropic_compatible": section(anthropic),
            }
        })
        .to_string();
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(&content, cx)
                .expect("failed to parse test settings");
        });
        CompatibleProviders::from_settings(cx)
    }

    fn provider_icons(registry: &LanguageModelRegistry, id: &str) -> Vec<IconOrSvg> {
        registry
            .providers()
            .into_iter()
            .filter(|provider| provider.id().0.as_ref() == id)
            .map(|provider| provider.icon())
            .collect()
    }

    /// zed-kask: D100 — a compatible entry cannot take a private-thread
    /// provider's id. Entries named `ollama` or `llama.cpp` in either
    /// section are dropped before registration, so they never replace the
    /// built-in local providers; other entries are unaffected.
    #[gpui::test]
    fn test_compatible_entries_cannot_shadow_private_thread_providers(cx: &mut App) {
        let (_client, _credentials_provider) = init_test(cx);
        let providers =
            update_compatible_provider_settings(&["ollama", "acme"], &["llama.cpp", "zeta"], cx);
        for reserved in ["ollama", "llama.cpp"] {
            assert!(
                !providers.0.contains_key(reserved),
                "a compatible entry named `{reserved}` is dropped"
            );
        }
        assert_eq!(
            providers.0.get("acme"),
            Some(&CompatibleProviderKind::OpenAi),
            "an ordinary openai_compatible entry still registers"
        );
        assert_eq!(
            providers.0.get("zeta"),
            Some(&CompatibleProviderKind::Anthropic),
            "an ordinary anthropic_compatible entry still registers"
        );
    }

    #[gpui::test]
    fn test_compatible_provider_id_collision_resolves_when_one_entry_is_removed(cx: &mut App) {
        let (client, credentials_provider) = init_test(cx);
        let registry = cx.new(|_| LanguageModelRegistry::default());

        // The same provider name is configured in both `openai_compatible`
        // and `anthropic_compatible` settings sections; the OpenAI-compatible
        // entry wins the collision.
        let both = update_compatible_provider_settings(&["acme"], &["acme"], cx);
        registry.update(cx, |registry, cx| {
            register_compatible_providers(
                registry,
                &CompatibleProviders::default(),
                &both,
                &client,
                &credentials_provider,
                cx,
            );
        });
        assert_eq!(
            registry.read_with(cx, |registry, _| provider_icons(registry, "acme")),
            vec![IconOrSvg::Icon(IconName::AiOpenAiCompat)],
            "the OpenAI-compatible provider should win the name collision"
        );

        // The user removes the `anthropic_compatible` entry; the remaining
        // `openai_compatible` entry must stay registered.
        let openai_only = update_compatible_provider_settings(&["acme"], &[], cx);
        registry.update(cx, |registry, cx| {
            register_compatible_providers(
                registry,
                &both,
                &openai_only,
                &client,
                &credentials_provider,
                cx,
            );
        });
        assert_eq!(
            registry.read_with(cx, |registry, _| provider_icons(registry, "acme")),
            vec![IconOrSvg::Icon(IconName::AiOpenAiCompat)],
            "the provider registered for `acme` should be the OpenAI-compatible one"
        );
    }

    #[gpui::test]
    fn test_compatible_provider_changes_kind_and_unregisters(cx: &mut App) {
        let (client, credentials_provider) = init_test(cx);
        let registry = cx.new(|_| LanguageModelRegistry::default());

        let both = update_compatible_provider_settings(&["acme"], &["acme"], cx);
        registry.update(cx, |registry, cx| {
            register_compatible_providers(
                registry,
                &CompatibleProviders::default(),
                &both,
                &client,
                &credentials_provider,
                cx,
            );
        });

        // Removing the `openai_compatible` entry hands the name over to the
        // remaining `anthropic_compatible` entry.
        let anthropic_only = update_compatible_provider_settings(&[], &["acme"], cx);
        registry.update(cx, |registry, cx| {
            register_compatible_providers(
                registry,
                &both,
                &anthropic_only,
                &client,
                &credentials_provider,
                cx,
            );
        });
        assert_eq!(
            registry.read_with(cx, |registry, _| provider_icons(registry, "acme")),
            vec![IconOrSvg::Icon(IconName::AiAnthropicCompat)],
            "after removing the openai_compatible entry, the anthropic_compatible provider should be registered"
        );

        // Removing the last entry unregisters the provider entirely.
        let none = update_compatible_provider_settings(&[], &[], cx);
        registry.update(cx, |registry, cx| {
            register_compatible_providers(
                registry,
                &anthropic_only,
                &none,
                &client,
                &credentials_provider,
                cx,
            );
        });
        assert_eq!(
            registry.read_with(cx, |registry, _| provider_icons(registry, "acme")),
            Vec::new(),
            "removing all entries should unregister the provider"
        );
    }

    /// Pin (D29): RunPod is registered as a dedicated `LanguageModelProvider`
    /// (like DeepSeek), not via `openai_compatible`. The dedicated
    /// registration is what makes `RunPod/kask-ocr` resolvable through the
    /// IPC bridge with an empty settings file — an `openai_compatible`
    /// provider only exists after a settings entry creates it, and its id
    /// would not carry the endpoint-name model resolution the OCR pipeline
    /// depends on. The kask_bridge mirror test pins the credential side; this
    /// pins the provider-registration side.
    #[gpui::test]
    fn runpod_is_a_dedicated_provider_not_openai_compatible(cx: &mut App) {
        let (client, credentials_provider) = init_test(cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        client::RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
        let registry = cx.new(|_| LanguageModelRegistry::default());
        registry.update(cx, |registry, cx| {
            register_language_model_providers(
                registry,
                user_store,
                client,
                credentials_provider,
                cx,
            );
        });

        // The dedicated registration surfaces with an empty settings file —
        // no `openai_compatible` entry can do that (they only register via
        // `register_compatible_providers` after a settings entry exists).
        // The registration id is lowercase `runpod` (the display name
        // "RunPod" is separate) — the same case split that forced D29's
        // `resolve_ocr_model` case-insensitivity fix.
        let runpod = registry
            .read(cx)
            .provider(&LanguageModelProviderId::from("runpod".to_string()))
            .expect("RunPod must be registered as a dedicated provider");
        assert_eq!(runpod.id().0.as_ref(), "runpod");

        // Control: OpenRouter is a dedicated provider registered without settings.
        assert!(
            registry
                .read(cx)
                .provider(&LanguageModelProviderId::from("openrouter".to_string()))
                .is_some(),
            "OpenRouter (a dedicated-provider control) must also be registered"
        );
    }

    #[gpui::test]
    fn direct_closed_company_gateways_are_not_registered(cx: &mut App) {
        let (client, credentials_provider) = init_test(cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        client::RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
        let registry = cx.new(|_| LanguageModelRegistry::default());
        registry.update(cx, |registry, cx| {
            register_language_model_providers(
                registry,
                user_store,
                client,
                credentials_provider,
                cx,
            );
        });
        registry.read_with(cx, |registry, _| {
            for id in ["anthropic", "openai", "google", "vercel_ai_gateway", "x_ai"] {
                assert!(
                    registry
                        .provider(&LanguageModelProviderId::from(id.to_string()))
                        .is_none(),
                    "{id} is a direct closed-company gateway and must not be registered"
                );
            }
        });
    }

    #[gpui::test]
    fn providers_do_not_nominate_implicit_defaults(cx: &mut App) {
        let (client, credentials_provider) = init_test(cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        client::RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
        let registry = cx.new(|_| LanguageModelRegistry::default());
        registry.update(cx, |registry, cx| {
            register_language_model_providers(
                registry,
                user_store,
                client,
                credentials_provider,
                cx,
            );
        });
        registry.read_with(cx, |registry, _| {
            for provider in registry.providers() {
                let id = provider.id().0;
                assert!(
                    provider.default_model(cx).is_none(),
                    "{id} nominated a default model"
                );
                assert!(
                    provider.default_fast_model(cx).is_none(),
                    "{id} nominated a default fast model"
                );
                assert!(
                    provider.recommended_models(cx).is_empty(),
                    "{id} nominated recommended models"
                );
            }
        });
    }
}
