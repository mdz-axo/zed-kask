//! Nostr sub-page — the client's identity and relays (`kask.nostr.npub`,
//! `kask.nostr.seed_relays`), the autopublish switch
//! (`kask.nostr.autopublish`), and the local relay server's policy
//! (`kask.nostr.relay`).
//!
//! The key block is the one place the secret key is entered (operator
//! rulings 2026-11-12 and 2026-11-13: the nsec and a password are saved in
//! the Nostr settings). Neither goes to `settings.json`: the editor encrypts
//! the nsec under the password (NIP-49) and stores the `ncryptsec` and the
//! password in two keychain slots named in `kask_bridge`, then writes the
//! derived public `npub` to `kask.nostr.npub`. The relay verifies signatures
//! and never signs, and the client server receives no credential.
//!
//! The rows write what the operator types. They do not judge whether an
//! `npub`, an author key or a relay address is usable: each server does that
//! when it starts and reports what it refused (`nostr_account`,
//! `nostr_relay_status`), so there is one place that decides.
//!
//! Autopublish is off by default (operator ruling 2026-11-13). The toggle
//! writes the setting; the switch is read where the signature is made, in
//! the editor, never by a server.

use super::*;
use editor::Editor;
use gpui::{Entity, Global};

/// What the key block is doing, kept across frames. The nsec and the
/// password are never in here: they live in the two masked editors until
/// Save clears them, and in the save task until it drops them.
#[derive(Default)]
struct NostrKeyState {
    /// Whether each slot was found in the keychain, once the presence read
    /// has answered. `None` until it has.
    presence: Option<(bool, bool)>,
    presence_read_started: bool,
    saving: bool,
    error: Option<String>,
}
impl Global for NostrKeyState {}

/// Why a key was not saved. No variant repeats any part of what was typed.
#[derive(Debug, PartialEq, Eq)]
enum KeySaveRefusal {
    EmptyNsec,
    EmptyPassword,
    NotAnNsec,
    /// `kask.nostr.npub` is set and is not this key's. The identity is
    /// cleared on the page first, then the key saved; a silent overwrite
    /// would change which account the Curator publishes as.
    DifferentIdentity,
    Encryption,
}

impl KeySaveRefusal {
    fn message(&self) -> &'static str {
        match self {
            Self::EmptyNsec => "Enter the nsec.",
            Self::EmptyPassword => "Enter a password to encrypt the key with.",
            Self::NotAnNsec => "That is not an nsec. Nothing was saved.",
            Self::DifferentIdentity => {
                "This key belongs to a different npub than the one set above. Clear \
                 the Identity row first if you mean to change accounts. Nothing was saved."
            }
            Self::Encryption => "The key could not be encrypted. Nothing was saved.",
        }
    }
}

/// The two things a save writes, built before anything is written: the
/// encrypted key for the keychain and the public identity for settings.
struct PreparedKey {
    ncryptsec: String,
    npub: String,
}

/// Parse, check and encrypt. Pure, so it is tested without a window or a
/// keychain. `configured_npub` is the Identity row as set; empty means
/// none. Runs scrypt at NIP-49's 256 MiB cost, so callers run it off the
/// main thread.
fn prepare_key(
    nsec: &str,
    password: &str,
    configured_npub: &str,
) -> Result<PreparedKey, KeySaveRefusal> {
    let nsec = nsec.trim();
    if nsec.is_empty() {
        return Err(KeySaveRefusal::EmptyNsec);
    }
    if password.is_empty() {
        return Err(KeySaveRefusal::EmptyPassword);
    }
    let key =
        hkask_nostr_signer::SecretKey::from_nsec(nsec).map_err(|_| KeySaveRefusal::NotAnNsec)?;
    let npub = hkask_nostr_core::encode_npub(&key.x_only_public_key());
    drop(key);
    let configured = configured_npub.trim();
    if !configured.is_empty() && configured != npub {
        return Err(KeySaveRefusal::DifferentIdentity);
    }
    let ncryptsec =
        hkask_nostr_signer::encrypt_nsec(nsec, password).map_err(|_| KeySaveRefusal::Encryption)?;
    Ok(PreparedKey { ncryptsec, npub })
}

fn split_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect()
}

/// Parse a list row. Unlike the private-thread server list, an empty confirm
/// IS a write here: clearing the allowlist is how the operator stops the
/// relay admitting anything, and it must take effect.
fn parse_list_row(text: &str) -> Option<Vec<String>> {
    Some(split_list(text))
}

/// Parse the port row. Empty means "pick a free port" and is written as 0.
/// Anything that is not a port number writes nothing.
fn parse_port_row(text: &str) -> Option<u16> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    text.parse::<u16>().ok()
}

fn parse_limit_row(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return Some(0);
    }
    text.parse::<u64>().ok()
}

/// Parse the Following-cache retention row. Empty restores the default of
/// 30 days; 0 disables age eviction.
fn parse_cache_days_row(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return Some(hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS);
    }
    text.parse::<u32>().ok()
}

/// Parse the npub row. The text is written trimmed and as typed; the client
/// server decides whether it is an `npub` and reports a value it cannot
/// read, without repeating it. Empty clears the identity.
fn parse_npub_row(text: &str) -> Option<String> {
    Some(text.trim().to_string())
}

/// Read whether each key slot is present, once, off the main thread. Its
/// own read rather than `ensure_keychain_prefetch`, which walks the
/// data-service registry the Nostr slots are deliberately not in.
fn ensure_key_presence_read(cx: &mut App) {
    if !cx.has_global::<NostrKeyState>() {
        cx.set_global(NostrKeyState::default());
    }
    if cx.global::<NostrKeyState>().presence_read_started {
        return;
    }
    cx.global_mut::<NostrKeyState>().presence_read_started = true;
    cx.spawn(async move |cx| {
        async fn present(url: &str) -> bool {
            hkask_keystore::Keychain
                .retrieve_by_url_async(url)
                .await
                .is_ok_and(|secret| !secret.is_empty())
        }
        let ncryptsec = present(kask_bridge::NOSTR_NCRYPTSEC_CREDENTIAL_URL).await;
        let password = present(kask_bridge::NOSTR_PASSWORD_CREDENTIAL_URL).await;
        cx.update(|cx| {
            cx.global_mut::<NostrKeyState>().presence = Some((ncryptsec, password));
            cx.refresh_windows();
        });
    })
    .detach();
}

fn masked_input(
    id: &'static str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    window.use_keyed_state((ElementId::from(id), "editor"), cx, |window, cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_placeholder_text(placeholder, window, cx);
        editor.set_masked(true, cx);
        editor
    })
}

/// Save: prepare off the main thread, then write the two slots, then the
/// derived npub, then clear the fields. A refusal writes nothing and names
/// itself without repeating what was typed.
fn save_key(
    nsec_editor: Entity<Editor>,
    password_editor: Entity<Editor>,
    configured_npub: String,
    window: &mut Window,
    cx: &mut App,
) {
    let nsec = zeroize::Zeroizing::new(nsec_editor.read(cx).text(cx));
    let password = zeroize::Zeroizing::new(password_editor.read(cx).text(cx));
    // Snapshot the exact password passed to `prepare_key` so editing the
    // input during background scrypt cannot save a mismatched password.
    let password_for_save = password.clone();
    {
        let state = cx.global_mut::<NostrKeyState>();
        state.saving = true;
        state.error = None;
    }
    let provider = zed_credentials::global(cx);
    let prepared =
        cx.background_spawn(async move { prepare_key(&nsec, &password, &configured_npub) });
    window
        .spawn(cx, async move |cx| {
            let outcome = prepared.await;
            let prepared = match outcome {
                Ok(prepared) => prepared,
                Err(refusal) => {
                    cx.update(|_, cx| {
                        let state = cx.global_mut::<NostrKeyState>();
                        state.saving = false;
                        state.error = Some(refusal.message().to_string());
                    })
                    .ok();
                    return;
                }
            };
            let writes = cx.update(|_, cx| {
                (
                    write_credential(
                        &provider,
                        kask_bridge::NOSTR_NCRYPTSEC_CREDENTIAL_URL,
                        &prepared.ncryptsec,
                        cx,
                    ),
                    write_credential(
                        &provider,
                        kask_bridge::NOSTR_PASSWORD_CREDENTIAL_URL,
                        &password_for_save,
                        cx,
                    ),
                )
            });
            let Ok((write_key, write_password)) = writes else {
                return;
            };
            let key_ok = write_key.await;
            let password_ok = write_password.await;
            if !(key_ok && password_ok) {
                cx.update(|_, cx| {
                    let state = cx.global_mut::<NostrKeyState>();
                    state.saving = false;
                    state.error = Some(
                        "Failed to save Nostr credentials to the OS keychain. Your key was not cleared."
                            .to_string(),
                    );
                    cx.refresh_windows();
                })
                .ok();
                return;
            }
            let npub = prepared.npub;
            cx.update(|window, cx| {
                SettingsStore::global(cx).update_settings_file(
                    <dyn fs::Fs>::global(cx),
                    move |settings, _| {
                        nostr_content(settings).npub = Some(npub);
                        set_sign_grant(settings, true);
                    },
                );
                nsec_editor.update(cx, |editor, cx| editor.set_text("", window, cx));
                password_editor.update(cx, |editor, cx| editor.set_text("", window, cx));
                let state = cx.global_mut::<NostrKeyState>();
                state.saving = false;
                state.presence = Some((true, true));
                cx.refresh_windows();
            })
            .ok();
        })
        .detach();
}

/// Reset: remove both slots and clear the identity the key derived.
fn reset_key(cx: &mut App) {
    let provider = zed_credentials::global(cx);
    let delete_key = delete_credential(&provider, kask_bridge::NOSTR_NCRYPTSEC_CREDENTIAL_URL, cx);
    let delete_password =
        delete_credential(&provider, kask_bridge::NOSTR_PASSWORD_CREDENTIAL_URL, cx);
    cx.spawn(async move |cx| {
        delete_key.await;
        delete_password.await;
        cx.update(|cx| {
            SettingsStore::global(cx).update_settings_file(
                <dyn fs::Fs>::global(cx),
                |settings, _| {
                    nostr_content(settings).npub = Some(String::new());
                    set_sign_grant(settings, false);
                },
            );
            let state = cx.global_mut::<NostrKeyState>();
            state.presence = Some((false, false));
            state.error = None;
            cx.refresh_windows();
        });
    })
    .detach();
}

fn render_key_block(
    configured_npub: String,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    ensure_key_presence_read(cx);
    let (presence, saving, error) = {
        let state = cx.global::<NostrKeyState>();
        (state.presence, state.saving, state.error.clone())
    };

    let body: AnyElement = match presence {
        None => Label::new("Checking the keychain…")
            .size(LabelSize::Small)
            .color(Color::Muted)
            .into_any_element(),
        Some((true, true)) => {
            let for_whom = if configured_npub.is_empty() {
                "Key Saved".to_string()
            } else {
                format!("Key Saved for {configured_npub}")
            };
            ConfiguredApiCard::new("kask-nostr-key-reset", for_whom)
                .button_label("Reset Key")
                .button_tab_index(0)
                .on_click(|_, _, cx| reset_key(cx))
                .into_any_element()
        }
        Some(partial) => {
            let nsec_editor = masked_input("kask-nostr-nsec", "nsec1…", window, cx);
            let password_editor =
                masked_input("kask-nostr-password", "encryption password", window, cx);
            let mut block = v_flex().gap_2();
            if partial != (false, false) {
                block = block.child(
                    Label::new(
                        "One of the two keychain entries is missing. Saving writes both; \
                         Reset Key removes what is there.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Warning),
                );
            }
            block
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(Label::new("Secret key (nsec)").size(LabelSize::Small))
                        .child(nsec_editor.clone()),
                )
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(Label::new("Encryption password").size(LabelSize::Small))
                        .child(password_editor.clone()),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(
                                "kask-nostr-key-save",
                                if saving { "Encrypting…" } else { "Save Key" },
                            )
                            .disabled(saving)
                            .on_click({
                                move |_, window, cx| {
                                    save_key(
                                        nsec_editor.clone(),
                                        password_editor.clone(),
                                        configured_npub.clone(),
                                        window,
                                        cx,
                                    )
                                }
                            }),
                        )
                        .when(partial != (false, false), |this| {
                            this.child(
                                Button::new("kask-nostr-key-reset-partial", "Reset Key")
                                    .on_click(|_, _, cx| reset_key(cx)),
                            )
                        }),
                )
                .when_some(error, |this, error| {
                    this.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
                })
                .into_any_element()
        }
    };

    v_flex()
        .gap_1()
        .child(Label::new("Key"))
        .child(
            Label::new(
                "The secret key the Curator publishes with, and a password of your \
                 choosing. The key is encrypted under the password (NIP-49) and both \
                 are stored in the system keychain; the settings file gets only the \
                 public npub derived from the key, which fills the Identity row, and \
                 the Curator's permission to ask the editor for a signature. Saving \
                 the key is what allows the Curator to publish; Reset Key withdraws \
                 it. No MCP server receives the key. A Nostr key cannot be rotated: \
                 whoever holds it is this account.",
            )
            .size(LabelSize::Small)
            .color(Color::Muted),
        )
        .child(body)
        .into_any_element()
}

/// Saving the key is the authorization: the Curator's Nostr server may ask
/// the editor to sign from then on. The grant is the same parent-owned
/// `kask.mcp.delegated_tools` entry every host effect uses, written here so
/// the operator never edits the settings file by hand (the page is the
/// product's surface); the running server is restarted with its new token
/// by the env-diff sync. Reset removes it.
fn set_sign_grant(settings: &mut settings::SettingsContent, granted: bool) {
    let delegated = settings
        .kask
        .get_or_insert_default()
        .mcp
        .get_or_insert_default()
        .delegated_tools
        .get_or_insert_default();
    let server = hkask_ipc_wire::nostr_wire::NOSTR_CLIENT_SERVER;
    let effect = hkask_ipc_wire::inference_ipc::NOSTR_SIGN_GRANT;
    if granted {
        let tools = delegated.entry(server.to_string()).or_default();
        if !tools.iter().any(|tool| tool == effect) {
            tools.push(effect.to_string());
        }
    } else if let Some(tools) = delegated.get_mut(server) {
        tools.retain(|tool| tool != effect);
        if tools.is_empty() {
            delegated.remove(server);
        }
    }
}

fn nostr_content(
    settings: &mut settings::SettingsContent,
) -> &mut settings::KaskNostrSettingsContent {
    settings
        .kask
        .get_or_insert_default()
        .nostr
        .get_or_insert_default()
}

fn relay_content(
    settings: &mut settings::SettingsContent,
) -> &mut settings::KaskNostrRelaySettingsContent {
    nostr_content(settings).relay.get_or_insert_default()
}

fn blossom_content(
    settings: &mut settings::SettingsContent,
) -> &mut settings::KaskNostrBlossomSettingsContent {
    nostr_content(settings).blossom.get_or_insert_default()
}

fn git_content(
    settings: &mut settings::SettingsContent,
) -> &mut settings::KaskNostrGitSettingsContent {
    nostr_content(settings).git.get_or_insert_default()
}

fn parse_backing_host_row(text: &str) -> Option<settings::NostrGitBackingHostContent> {
    match text.trim().to_ascii_lowercase().as_str() {
        "" | "github" => Some(settings::NostrGitBackingHostContent::Github),
        "gitlab" => Some(settings::NostrGitBackingHostContent::Gitlab),
        "custom" => Some(settings::NostrGitBackingHostContent::Custom),
        _ => None,
    }
}

fn format_backing_host(host: kask_bridge::NostrGitBackingHost) -> String {
    match host {
        kask_bridge::NostrGitBackingHost::Github => "github",
        kask_bridge::NostrGitBackingHost::Gitlab => "gitlab",
        kask_bridge::NostrGitBackingHost::Custom => "custom",
    }
    .to_string()
}

fn parse_max_bytes_row(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(kask_bridge::DEFAULT_NOSTR_BLOSSOM_MAX_BYTES);
    }
    trimmed.parse::<u64>().ok()
}

fn parse_optional_url_row(text: &str) -> Option<String> {
    Some(text.trim().to_string())
}

pub(crate) fn render_nostr_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let raw = raw_kask_settings(cx);
    // Resolve via `From` so the page shows what the servers receive.
    let nostr: kask_bridge::KaskNostrSettings = raw
        .and_then(|c| c.nostr)
        .map(Into::into)
        .unwrap_or_default();
    let relay = nostr.relay.clone();

    let npub_input = kask_input_field(
        "kask-nostr-npub",
        0,
        nostr.npub.clone(),
        "npub1…",
        "Identity",
        parse_npub_row,
        |parsed, settings| {
            nostr_content(settings).npub = Some(parsed);
        },
    );

    let seed_relays_input = kask_input_field(
        "kask-nostr-seed-relays",
        0,
        nostr.seed_relays.join(", "),
        "wss://relay.example, wss://…",
        "Seed Relays",
        parse_list_row,
        |parsed, settings| {
            nostr_content(settings).seed_relays = Some(parsed);
        },
    );

    let blossom_servers_input = kask_input_field(
        "kask-nostr-blossom-servers",
        0,
        nostr.blossom_servers.join(", "),
        "https://blossom.primal.net, https://…",
        "Blossom Servers",
        parse_list_row,
        |parsed, settings| {
            nostr_content(settings).blossom_servers = Some(parsed);
        },
    );

    let autopublish_toggle = kask_toggle(
        "kask-nostr-autopublish",
        Some("Autopublish"),
        Some(
            "Off: when the Curator uploads media or publishes a note, the editor \
             shows the payload, the signing identity and the targets, and signs \
             only when you approve. On: that step is removed and the Curator \
             publishes directly. This switch is read where the signature is made."
                .into(),
        ),
        nostr.autopublish,
        0,
        |enabled, settings| {
            nostr_content(settings).autopublish = Some(enabled);
        },
    );

    let key_block = render_key_block(nostr.npub, window, cx);

    let authors_input = kask_input_field(
        "kask-nostr-relay-allowed-authors",
        0,
        relay.allowed_authors.join(", "),
        "npub1…, npub1…",
        "Archived Authors",
        parse_list_row,
        |parsed, settings| {
            relay_content(settings).allowed_authors = Some(parsed);
        },
    );

    let sync_relays_input = kask_input_field(
        "kask-nostr-relay-sync-relays",
        0,
        relay.sync_relays.join(", "),
        "wss://relay.example, wss://…",
        "Sync Relays",
        parse_list_row,
        |parsed, settings| {
            relay_content(settings).sync_relays = Some(parsed);
        },
    );

    let cache_days_input = kask_input_field(
        "kask-nostr-relay-cache-days",
        0,
        relay.cache_days.to_string(),
        "30",
        "Following Cache Retention (days)",
        parse_cache_days_row,
        |parsed, settings| {
            relay_content(settings).cache_days = Some(parsed);
        },
    );

    let port_input = kask_input_field(
        "kask-nostr-relay-port",
        0,
        if relay.port > 0 {
            relay.port.to_string()
        } else {
            String::new()
        },
        "free port at each start",
        "Relay Port",
        parse_port_row,
        |parsed, settings| {
            relay_content(settings).port = Some(parsed);
        },
    );

    let won_funding_toggle = kask_toggle(
        "kask-nostr-relay-won-funding-proof",
        Some("Require WoN Funding Proof"),
        Some(
            "Off: WoN Commits are admitted under the generic rules. On: a Commit \\
             must carry the structural 2-of-3-presigned-v1 funding descriptor. \\
             This does not verify the funding transaction on-chain."
                .into(),
        ),
        relay.won_require_funding_proof,
        0,
        |enabled, settings| {
            relay_content(settings).won_require_funding_proof = Some(enabled);
        },
    );

    let won_escalation_input = kask_input_field(
        "kask-nostr-relay-won-escalation-limit",
        0,
        if relay.won_escalation_limit_per_author > 0 {
            relay.won_escalation_limit_per_author.to_string()
        } else {
            String::new()
        },
        "0 = unlimited",
        "WoN Escalation Limit per Author",
        parse_limit_row,
        |parsed, settings| {
            relay_content(settings).won_escalation_limit_per_author = Some(parsed);
        },
    );

    let blossom = &nostr.blossom;
    let blossom_port_input = kask_input_field(
        "kask-nostr-blossom-port",
        0,
        if blossom.port > 0 {
            blossom.port.to_string()
        } else {
            String::new()
        },
        "free port at each start",
        "Blossom Port",
        parse_port_row,
        |parsed, settings| {
            blossom_content(settings).port = Some(parsed);
        },
    );
    let blossom_max_bytes_input = kask_input_field(
        "kask-nostr-blossom-max-bytes",
        0,
        blossom.max_bytes.to_string(),
        "10737418240 (10 GiB; 0 = unlimited)",
        "Blossom Quota (bytes)",
        parse_max_bytes_row,
        |parsed, settings| {
            blossom_content(settings).max_bytes = Some(parsed);
        },
    );
    let blossom_public_url_input = kask_input_field(
        "kask-nostr-blossom-public-url",
        0,
        blossom.public_base_url.clone(),
        "https://media.example.com (optional)",
        "Blossom Public Base URL",
        parse_optional_url_row,
        |parsed, settings| {
            blossom_content(settings).public_base_url = Some(parsed);
        },
    );

    let git = &nostr.git;
    let git_public_default_toggle = kask_toggle(
        "kask-nostr-git-default-public",
        Some("Default to Public Git-on-Nostr Connections"),
        Some(
            "Off (default): new Git-on-Nostr connections are Private — NIP-34 events stay on \
             your local and private relays and never broadcast to public seed relays. On: new \
             connections default to Public."
                .into(),
        ),
        git.default_visibility == kask_bridge::NostrGitVisibility::Public,
        0,
        |is_public, settings| {
            git_content(settings).default_visibility = Some(if is_public {
                settings::NostrGitVisibilityContent::Public
            } else {
                settings::NostrGitVisibilityContent::Private
            });
        },
    );
    let git_backing_host_input = kask_input_field(
        "kask-nostr-git-backing-host",
        0,
        format_backing_host(git.default_backing_host),
        "github | gitlab | custom",
        "Default Backing Git Host",
        parse_backing_host_row,
        |parsed, settings| {
            git_content(settings).default_backing_host = Some(parsed);
        },
    );
    let git_gitlab_url_input = kask_input_field(
        "kask-nostr-git-gitlab-url",
        0,
        git.gitlab_url.clone(),
        "https://gitlab.com",
        "GitLab URL",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).gitlab_url = Some(parsed);
        },
    );
    let git_namespace_input = kask_input_field(
        "kask-nostr-git-hosting-namespace",
        0,
        git.hosting_namespace.clone(),
        "optional GitHub org or GitLab group",
        "Hosting Namespace",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).hosting_namespace = Some(parsed);
        },
    );
    let git_custom_clone_input = kask_input_field(
        "kask-nostr-git-custom-clone-base",
        0,
        git.custom_clone_base_url.clone(),
        "https://git.example.com/repos or ssh://git@host/srv/git",
        "Custom Clone Base URL",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).custom_clone_base_url = Some(parsed);
        },
    );
    let git_custom_push_input = kask_input_field(
        "kask-nostr-git-custom-push-base",
        0,
        git.custom_push_base_url.clone(),
        "optional distinct push URL base",
        "Custom Push Base URL",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).custom_push_base_url = Some(parsed);
        },
    );
    let git_custom_ssh_target_input = kask_input_field(
        "kask-nostr-git-custom-ssh-target",
        0,
        git.custom_ssh_target.clone(),
        "git@git.example.com",
        "Custom SSH Target",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).custom_ssh_target = Some(parsed);
        },
    );
    let git_custom_repo_root_input = kask_input_field(
        "kask-nostr-git-custom-repo-root",
        0,
        git.custom_repo_root.clone(),
        "/srv/git/repos",
        "Custom Repository Root",
        parse_optional_url_row,
        |parsed, settings| {
            git_content(settings).custom_repo_root = Some(parsed);
        },
    );
    let git_public_relays_input = kask_input_field(
        "kask-nostr-git-public-relays",
        0,
        git.public_relays.join(", "),
        "wss://relay.ngit.dev, wss://…",
        "Public Git Relays",
        parse_list_row,
        |parsed, settings| {
            git_content(settings).public_relays = Some(parsed);
        },
    );
    let git_private_relays_input = kask_input_field(
        "kask-nostr-git-private-relays",
        0,
        git.private_relays.join(", "),
        "wss://private-relay.tailnet.ts.net (local relay is always included)",
        "Private Git Relays",
        parse_list_row,
        |parsed, settings| {
            git_content(settings).private_relays = Some(parsed);
        },
    );
    let git_announce_state_toggle = kask_toggle(
        "kask-nostr-git-announce-state-on-push",
        Some("Announce Ref State on Push (kind: 30618)"),
        Some(
            "Off (default): pushing updates your Git host without publishing a NIP-34 ref-state \
             event automatically. On: pushes from Zed offer/publish a signed kind: 30618 state \
             update according to the connection's Private/Public visibility."
                .into(),
        ),
        git.announce_state_on_push,
        0,
        |enabled, settings| {
            git_content(settings).announce_state_on_push = Some(enabled);
        },
    );

    v_flex()
        .id("kask-nostr-page")
        .size_full()
        .pt_2p5()
        .px_8()
        .pb_16()
        .gap_4()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("Nostr Account"))
                .child(
                    Label::new(
                        "The identity the Nostr client server reads for, and the public \
                         relays it reads from. Public data only: the secret key is never \
                         entered here. The client server reports in nostr_account whether \
                         the identity is usable and which relays answer. Only you set \
                         these; no agent tool can change them.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Identity"))
                .child(
                    Label::new(
                        "Your public key as an npub. Never an nsec: a secret key typed \
                         here is reported as invalid and is not used. Empty: no identity, \
                         and nostr_notifications has nothing to read for.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(npub_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Seed Relays"))
                .child(
                    Label::new(
                        "Public relays the client reads from, separated by commas; the \
                         first eight are used. Each must start with wss:// and be a \
                         public host. Once set, every nostr_account call opens one \
                         connection to each. The local relay is always read as well.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(seed_relays_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Blossom Servers"))
                .child(
                    Label::new(
                        "Public Blossom media servers (BUD-02) the client uploads local \
                         media files to when publishing notes with media_paths, separated \
                         by commas. Each must start with https:// and be a public host. \
                         The first usable server supplies the primary URL and any others \
                         are recorded as NIP-92 fallback mirrors.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(blossom_servers_input),
        )
        .child(Divider::horizontal())
        .child(key_block)
        .child(Divider::horizontal())
        .child(autopublish_toggle)
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("Local Nostr Relay"))
                .child(
                    Label::new(
                        "The relay server keeps a durable local archive of public Nostr events by \
                         the authors listed here, plus a separate disposable cache of the \
                         accounts you follow in the Nostr panel. It runs while the editor runs, \
                         holds no key, and signs nothing. Only you set this policy: no agent tool \
                         can change it. A change here restarts the relay server.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(
                    Label::new(
                        "The archive is not private. Any program on this computer can \
                         read it, and it is not encrypted on disk, so the relay refuses \
                         direct messages and stores public events only.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Archived Authors"))
                .child(
                    Label::new(
                        "Whose events the relay stores, as npubs or 64-character hex \
                         public keys, separated by commas. Empty: the relay stores \
                         nothing. An entry the relay cannot read as a key is left out \
                         and named in nostr_relay_status.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(authors_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Sync Relays"))
                .child(
                    Label::new(
                        "Public relays the relay copies those authors' events from when \
                         asked to sync, separated by commas. Each must start with wss:// \
                         and be a public host. An address the relay will not use is left \
                         out and named in nostr_relay_status.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(sync_relays_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Following Cache Retention"))
                .child(
                    Label::new(
                        "Days of history the relay keeps for accounts you follow, and the \
                         look-back window the Following feed reads. 30 by default; 0 keeps \
                         cached events until cleared. This cache is separate from the durable \
                         archive: pruning it never removes archived events, your own posts, or \
                         direct messages.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(cache_days_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Relay Port"))
                .child(
                    Label::new(
                        "The port on this computer (127.0.0.1) that other Nostr apps \
                         connect to. Empty: a free port is picked each time the relay \
                         starts, so its address changes. Set a port to keep it stable.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(port_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("Advanced WoN Relay Policy"))
                .child(
                    Label::new(
                        "Optional WoN-specific admission policy. Off by default: the \\
                         relay stays generic. These settings affect only WoN Commits \\
                         and Escalations; they do not verify funding on-chain.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(won_funding_toggle)
                .child(won_escalation_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("Local Blossom Sidecar"))
                .child(
                    Label::new(
                        "A dedicated loopback Blossom media server (127.0.0.1) alongside the \
                         local relay, storing blobs content-addressed on disk. Reuses the \
                         relay's Allowed Authors allowlist. Local 127.0.0.1 URLs are never \
                         published to public seed relays unless fronted by a Public Base URL \
                         or paired with public Blossom servers.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Blossom Port"))
                .child(
                    Label::new(
                        "Loopback port for the local Blossom sidecar (empty or 0 picks a free \
                         port at each start).",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(blossom_port_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Blossom Quota (bytes)"))
                .child(
                    Label::new(
                        "Maximum total bytes stored locally by the Blossom sidecar (default 10 GiB; \
                         0 disables the quota).",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(blossom_max_bytes_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Blossom Public Base URL"))
                .child(
                    Label::new(
                        "Optional public https:// URL when fronting the local Blossom sidecar \
                         with a reverse proxy or Tailscale Funnel.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(blossom_public_url_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(SettingsSectionHeader::new("Git on Nostr (NIP-34)"))
                .child(
                    Label::new(
                        "Decentralized repository identity, ref state, and patches/PRs over \
                         NIP-34 while Git objects live on your chosen backing host (GitHub, \
                         GitLab, or a custom Git remote). All NIP-34 signing \
                         runs in the editor — no secret key is ever passed to git subprocesses.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(Divider::horizontal())
        .child(git_public_default_toggle)
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Default Backing Git Host"))
                .child(
                    Label::new(
                        "One of: github (default), gitlab, or custom.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(git_backing_host_input)
                .child(git_gitlab_url_input)
                .child(git_namespace_input)
                .child(git_custom_clone_input)
                .child(git_custom_push_input)
                .child(git_custom_ssh_target_input)
                .child(git_custom_repo_root_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Public Git Relays"))
                .child(
                    Label::new(
                        "Public wss:// relays used when publishing Public NIP-34 repository \
                         announcements, ref states, patches, and pull requests.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(git_public_relays_input),
        )
        .child(Divider::horizontal())
        .child(
            v_flex()
                .gap_1()
                .child(Label::new("Private Git Relays"))
                .child(
                    Label::new(
                        "Additional private relays for Private NIP-34 connections (your local \
                         loopback relay is always included; public seed relays are never used).",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                )
                .child(git_private_relays_input),
        )
        .child(Divider::horizontal())
        .child(git_announce_state_toggle)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_row_splits_on_commas_and_whitespace() {
        assert_eq!(
            parse_list_row("npub1a, npub1b\n npub1c"),
            Some(vec![
                "npub1a".to_string(),
                "npub1b".to_string(),
                "npub1c".to_string()
            ])
        );
    }

    /// Clearing the row writes an empty list. That is the operator's way to
    /// stop the relay admitting anything; a no-op here would leave the old
    /// allowlist in force.
    #[test]
    fn an_empty_list_row_is_written_as_an_empty_list() {
        assert_eq!(parse_list_row(""), Some(Vec::new()));
        assert_eq!(parse_list_row("  ,  "), Some(Vec::new()));
    }

    #[test]
    fn the_port_row_accepts_a_port_or_empty_and_nothing_else() {
        assert_eq!(parse_port_row("7447"), Some(7447));
        assert_eq!(parse_port_row(" 7447 "), Some(7447));
        assert_eq!(parse_port_row(""), Some(0));
        assert_eq!(parse_port_row("70000"), None);
        assert_eq!(parse_port_row("abc"), None);
        assert_eq!(parse_port_row("-1"), None);
    }

    /// expect: the identity row writes the text trimmed and as typed, and an
    /// empty confirm clears it (how the operator removes the identity).
    #[test]
    fn the_npub_row_trims_and_an_empty_row_clears() {
        assert_eq!(
            parse_npub_row("  npub-as-typed  "),
            Some("npub-as-typed".to_string())
        );
        assert_eq!(parse_npub_row(""), Some(String::new()));
    }

    /// expect: the account rows and the toggle write under `kask.nostr`,
    /// beside and not inside the relay section, and leave it untouched.
    #[test]
    fn account_edits_land_in_kask_nostr_beside_the_relay_section() {
        let mut settings = settings::SettingsContent::default();
        relay_content(&mut settings).port = Some(7447);
        nostr_content(&mut settings).npub = Some("npub-as-typed".to_string());
        nostr_content(&mut settings).seed_relays = Some(vec!["wss://a".to_string()]);
        nostr_content(&mut settings).blossom_servers =
            Some(vec!["https://blossom.example".to_string()]);
        nostr_content(&mut settings).autopublish = Some(true);
        let nostr = settings
            .kask
            .and_then(|kask| kask.nostr)
            .expect("kask.nostr written");
        assert_eq!(nostr.npub.as_deref(), Some("npub-as-typed"));
        assert_eq!(nostr.seed_relays, Some(vec!["wss://a".to_string()]));
        assert_eq!(
            nostr.blossom_servers,
            Some(vec!["https://blossom.example".to_string()])
        );
        assert_eq!(nostr.autopublish, Some(true));
        assert_eq!(nostr.relay.and_then(|relay| relay.port), Some(7447));
    }

    /// expect: saving the key grants the Curator's Nostr server the sign
    /// effect, and only that server and only that effect; resetting
    /// withdraws it and leaves other servers' grants alone. Saving twice
    /// does not duplicate the entry.
    #[test]
    fn saving_the_key_grants_signing_to_the_nostr_server_and_reset_withdraws_it() {
        let server = hkask_ipc_wire::nostr_wire::NOSTR_CLIENT_SERVER;
        let effect = hkask_ipc_wire::inference_ipc::NOSTR_SIGN_GRANT;
        let grants = |settings: &settings::SettingsContent| {
            settings
                .kask
                .clone()
                .and_then(|kask| kask.mcp)
                .and_then(|mcp| mcp.delegated_tools)
                .unwrap_or_default()
        };

        let mut settings = settings::SettingsContent::default();
        set_sign_grant(&mut settings, true);
        set_sign_grant(&mut settings, true);
        let after_save = grants(&settings);
        assert_eq!(after_save.len(), 1);
        assert_eq!(after_save[server], vec![effect.to_string()]);

        set_sign_grant(&mut settings, false);
        assert!(grants(&settings).is_empty(), "reset leaves no empty entry");

        // Another server's grant and another tool on this server survive.
        let mut settings = settings::SettingsContent::default();
        let delegated = settings
            .kask
            .get_or_insert_default()
            .mcp
            .get_or_insert_default()
            .delegated_tools
            .get_or_insert_default();
        delegated.insert(
            "kata-kanban".into(),
            vec!["host/create_worktree_thread".into()],
        );
        delegated.insert(server.into(), vec!["research/web_search".into()]);
        set_sign_grant(&mut settings, true);
        set_sign_grant(&mut settings, false);
        let after = grants(&settings);
        assert_eq!(
            after["kata-kanban"],
            vec!["host/create_worktree_thread".to_string()]
        );
        assert_eq!(after[server], vec!["research/web_search".to_string()]);
    }

    /// expect: a settings file that never mentions autopublish shows the
    /// toggle off. The resolved value the page renders is the bridge's, and
    /// its default is `false` (operator ruling 2026-11-13).
    #[test]
    fn autopublish_renders_off_when_the_file_does_not_mention_it() {
        let nostr: kask_bridge::KaskNostrSettings =
            settings::KaskNostrSettingsContent::default().into();
        assert!(!nostr.autopublish);
    }

    /// NIP-19's published example secret key and the npub it lists for it.
    /// Test data from the specification, the same the signer's tests use;
    /// not anyone's key.
    const NIP19_EXAMPLE_NSEC: &str =
        "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
    const NIP19_EXAMPLE_NPUB: &str =
        "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";

    /// expect: a save is refused, writing nothing, when a field is empty,
    /// when the text is not an nsec, or when the key is not the configured
    /// identity's. No refusal message carries what was typed.
    #[test]
    fn a_key_save_is_refused_for_each_named_reason() {
        assert_eq!(
            prepare_key("", "pw", "").err(),
            Some(KeySaveRefusal::EmptyNsec)
        );
        assert_eq!(
            prepare_key(NIP19_EXAMPLE_NSEC, "", "").err(),
            Some(KeySaveRefusal::EmptyPassword)
        );
        assert_eq!(
            prepare_key("npub1notasecretkey", "pw", "").err(),
            Some(KeySaveRefusal::NotAnNsec)
        );
        assert_eq!(
            prepare_key(NIP19_EXAMPLE_NSEC, "pw", "npub1someoneelse").err(),
            Some(KeySaveRefusal::DifferentIdentity)
        );
        for refusal in [
            KeySaveRefusal::EmptyNsec,
            KeySaveRefusal::EmptyPassword,
            KeySaveRefusal::NotAnNsec,
            KeySaveRefusal::DifferentIdentity,
            KeySaveRefusal::Encryption,
        ] {
            assert!(!refusal.message().contains("nsec1"));
            assert!(!refusal.message().contains("pw"));
        }
    }

    /// expect: a usable key with no identity configured, or with its own
    /// identity configured, prepares an `ncryptsec` that opens under the
    /// password to the key that was typed, and the npub NIP-19 publishes.
    /// Runs scrypt at 256 MiB twice; the workspace builds scrypt at
    /// opt-level 3 so this stays short.
    #[test]
    fn a_usable_key_prepares_its_encrypted_form_and_its_npub() {
        for configured in ["", NIP19_EXAMPLE_NPUB, &format!("  {NIP19_EXAMPLE_NPUB} ")] {
            let prepared = prepare_key(NIP19_EXAMPLE_NSEC, "correct horse", configured)
                .expect("the published example prepares");
            assert_eq!(prepared.npub, NIP19_EXAMPLE_NPUB);
            assert!(prepared.ncryptsec.starts_with("ncryptsec1"));
            let opened =
                hkask_nostr_signer::decrypt_ncryptsec(&prepared.ncryptsec, "correct horse")
                    .expect("opens under the password");
            assert_eq!(
                hkask_nostr_core::encode_npub(&opened.x_only_public_key()),
                NIP19_EXAMPLE_NPUB
            );
            assert!(hkask_nostr_signer::decrypt_ncryptsec(&prepared.ncryptsec, "wrong").is_err());
        }
    }

    #[test]
    fn a_row_edit_lands_in_kask_nostr_relay() {
        let mut settings = settings::SettingsContent::default();
        relay_content(&mut settings).allowed_authors = Some(vec!["npub1a".to_string()]);
        relay_content(&mut settings).port = Some(7447);
        let relay = settings
            .kask
            .and_then(|kask| kask.nostr)
            .and_then(|nostr| nostr.relay)
            .expect("kask.nostr.relay written");
        assert_eq!(relay.allowed_authors, Some(vec!["npub1a".to_string()]));
        assert_eq!(relay.port, Some(7447));
        assert_eq!(relay.sync_relays, None);
    }

    #[test]
    fn won_policy_rows_land_in_kask_nostr_relay() {
        assert_eq!(parse_limit_row(""), Some(0));
        assert_eq!(parse_limit_row("3"), Some(3));
        assert_eq!(parse_limit_row("-1"), None);

        let mut settings = settings::SettingsContent::default();
        relay_content(&mut settings).won_require_funding_proof = Some(true);
        relay_content(&mut settings).won_escalation_limit_per_author = Some(3);
        let relay = settings
            .kask
            .and_then(|kask| kask.nostr)
            .and_then(|nostr| nostr.relay)
            .expect("kask.nostr.relay written");
        assert_eq!(relay.won_require_funding_proof, Some(true));
        assert_eq!(relay.won_escalation_limit_per_author, Some(3));

        let resolved: kask_bridge::KaskNostrRelaySettings = relay.into();
        assert!(resolved.won_require_funding_proof);
        assert_eq!(resolved.won_escalation_limit_per_author, 3);
    }

    #[test]
    fn cache_days_row_lands_in_kask_nostr_relay() {
        assert_eq!(
            parse_cache_days_row(""),
            Some(hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS)
        );
        assert_eq!(parse_cache_days_row("7"), Some(7));
        assert_eq!(parse_cache_days_row("0"), Some(0));
        assert_eq!(parse_cache_days_row("-1"), None);

        let mut settings = settings::SettingsContent::default();
        relay_content(&mut settings).cache_days = Some(7);
        let relay = settings
            .kask
            .and_then(|kask| kask.nostr)
            .and_then(|nostr| nostr.relay)
            .expect("kask.nostr.relay written");
        assert_eq!(relay.cache_days, Some(7));

        let resolved: kask_bridge::KaskNostrRelaySettings = relay.into();
        assert_eq!(resolved.cache_days, 7);
    }

    #[test]
    fn git_backing_host_row_parser_and_settings_writer_round_trip() {
        assert_eq!(
            parse_backing_host_row(""),
            Some(settings::NostrGitBackingHostContent::Github)
        );
        assert_eq!(
            parse_backing_host_row("GitHub"),
            Some(settings::NostrGitBackingHostContent::Github)
        );
        assert_eq!(
            parse_backing_host_row("gitlab"),
            Some(settings::NostrGitBackingHostContent::Gitlab)
        );
        assert_eq!(
            parse_backing_host_row("custom"),
            Some(settings::NostrGitBackingHostContent::Custom)
        );
        assert_eq!(parse_backing_host_row("unknown_host"), None);

        let mut settings = settings::SettingsContent::default();
        git_content(&mut settings).default_visibility =
            Some(settings::NostrGitVisibilityContent::Private);
        git_content(&mut settings).default_backing_host =
            Some(settings::NostrGitBackingHostContent::Github);
        git_content(&mut settings).announce_state_on_push = Some(true);
        let git = settings
            .kask
            .and_then(|kask| kask.nostr)
            .and_then(|nostr| nostr.git)
            .expect("kask.nostr.git written");
        assert_eq!(
            git.default_visibility,
            Some(settings::NostrGitVisibilityContent::Private)
        );
        assert_eq!(
            git.default_backing_host,
            Some(settings::NostrGitBackingHostContent::Github)
        );
        assert_eq!(git.announce_state_on_push, Some(true));
    }
}
