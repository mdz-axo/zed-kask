//! Listening Posts sub-page — the operator-owned registry of sources the
//! `listening` skill rotates through. Public policy only: credential
//! references are `kask://credentials/...` pointers, never secrets.

use super::*;
use crate::components::EnumVariantDropdown;
use settings::{
    KaskListeningAuthMode, KaskListeningCadence, KaskListeningPostContent, KaskListeningPostKind,
    KaskListeningTrustLevel,
};
use ui::Switch;

const KIND_LABELS: &[&str] = &[
    "Nostr follow set",
    "Nostr author",
    "Nostr WoT",
    "Substack RSS",
    "Newsletter email",
    "RSS",
    "Web",
    "Offline chat",
    "GitHub follows",
    "HuggingFace follows",
];
const KIND_VALUES: [KaskListeningPostKind; 10] = [
    KaskListeningPostKind::NostrFollowSet,
    KaskListeningPostKind::NostrAuthor,
    KaskListeningPostKind::NostrWot,
    KaskListeningPostKind::SubstackRss,
    KaskListeningPostKind::NewsletterEmail,
    KaskListeningPostKind::Rss,
    KaskListeningPostKind::Web,
    KaskListeningPostKind::OfflineChat,
    KaskListeningPostKind::GithubFollows,
    KaskListeningPostKind::HuggingfaceFollows,
];
const TRUST_LABELS: &[&str] = &["Discovery", "Evidence", "Authoritative"];
const TRUST_VALUES: [KaskListeningTrustLevel; 3] = [
    KaskListeningTrustLevel::Discovery,
    KaskListeningTrustLevel::Evidence,
    KaskListeningTrustLevel::Authoritative,
];
const CADENCE_LABELS: &[&str] = &["Manual", "Hourly", "Daily", "Weekly"];
const CADENCE_VALUES: [KaskListeningCadence; 4] = [
    KaskListeningCadence::Manual,
    KaskListeningCadence::Hourly,
    KaskListeningCadence::Daily,
    KaskListeningCadence::Weekly,
];
const AUTH_LABELS: &[&str] = &["None", "Keychain", "Mailbox OAuth", "Nostr signer"];
const AUTH_VALUES: [KaskListeningAuthMode; 4] = [
    KaskListeningAuthMode::None,
    KaskListeningAuthMode::Keychain,
    KaskListeningAuthMode::MailboxOauth,
    KaskListeningAuthMode::NostrSigner,
];

fn update_posts(cx: &mut App, f: impl FnOnce(&mut Vec<KaskListeningPostContent>) + Send + 'static) {
    let fs = <dyn fs::Fs>::global(cx);
    SettingsStore::global(cx).update_settings_file(fs, move |settings, _| {
        let posts = &mut settings
            .kask
            .get_or_insert_default()
            .listening_posts
            .get_or_insert_default()
            .posts;
        f(posts);
    });
}

fn update_post(
    cx: &mut App,
    id: String,
    f: impl FnOnce(&mut KaskListeningPostContent) + Send + 'static,
) {
    update_posts(cx, move |posts| {
        if let Some(post) = posts.iter_mut().find(|post| post.id == id) {
            f(post);
            // Registry invariant: a `none` auth mode carries no credential
            // reference, and an empty reference is not a reference. The
            // listening registry contract rejects both.
            if post.auth.mode == KaskListeningAuthMode::None
                || post
                    .auth
                    .credential_ref
                    .as_deref()
                    .is_some_and(|reference| reference.trim().is_empty())
            {
                post.auth.credential_ref = None;
            }
        }
    });
}

fn add_post(cx: &mut App) {
    update_posts(cx, |posts| {
        let mut n = posts.len() + 1;
        let id = loop {
            let candidate = format!("post-{n}");
            if !posts.iter().any(|post| post.id == candidate) {
                break candidate;
            }
            n += 1;
        };
        posts.push(KaskListeningPostContent {
            id,
            label: "New listening post".into(),
            kind: KaskListeningPostKind::NostrFollowSet,
            domain: String::new(),
            trust_scope: Default::default(),
            enabled: false,
            rotation: settings::KaskListeningRotationContent {
                cadence: KaskListeningCadence::Manual,
                weight: 0.1,
            },
            auth: Default::default(),
            config: Default::default(),
        });
    });
}

fn remove_post(cx: &mut App, id: String) {
    update_posts(cx, move |posts| posts.retain(|post| post.id != id));
}

fn text_row(
    id: String,
    label: &'static str,
    value: String,
    placeholder: &'static str,
    on_confirm: impl Fn(String, &mut App) + 'static,
) -> AnyElement {
    h_flex()
        .gap_2()
        .child(Label::new(label).size(LabelSize::Small).color(Color::Muted))
        .child(
            SettingsInputField::new(id)
                .with_initial_text(value)
                .with_placeholder(placeholder)
                .on_confirm(move |value, _, cx| {
                    if let Some(value) = value {
                        on_confirm(value, cx);
                    }
                }),
        )
        .into_any_element()
}

// Each row's `move` closure needs its own `id`; the clone is the per-row
// copy, not a redundant clone of a value that is about to drop.
#[allow(clippy::redundant_clone)]
fn config_rows(post: &KaskListeningPostContent) -> Vec<AnyElement> {
    let id = post.id.clone();
    let mut rows = Vec::new();
    match post.kind {
        KaskListeningPostKind::NostrFollowSet | KaskListeningPostKind::NostrAuthor => {
            rows.push(text_row(
                format!("listening-post-{id}-relays"),
                "Relays",
                post.config.relays.join(", "),
                "wss://relay.example.com",
                {
                    let id = id.clone();
                    move |value, cx| {
                        let relays = value
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        update_post(cx, id.clone(), move |post| post.config.relays = relays);
                    }
                },
            ));
            rows.push(text_row(
                format!("listening-post-{id}-window"),
                "Window (hours)",
                post.config
                    .window_hours
                    .map(|h| h.to_string())
                    .unwrap_or_default(),
                "24",
                {
                    let id = id.clone();
                    move |value, cx| {
                        let hours = value.trim().parse::<u32>().ok();
                        update_post(cx, id.clone(), move |post| post.config.window_hours = hours);
                    }
                },
            ));
        }
        KaskListeningPostKind::NostrWot => {
            for (suffix, label, value, placeholder, set) in [
                (
                    "api-base",
                    "API base",
                    post.config.api_base.clone().unwrap_or_default(),
                    "https://api.brainstorm.world",
                    (|post: &mut KaskListeningPostContent, v: String| {
                        post.config.api_base = Some(v)
                    }) as fn(&mut KaskListeningPostContent, String),
                ),
                (
                    "scores-relay",
                    "Scores relay",
                    post.config.scores_relay.clone().unwrap_or_default(),
                    "wss://scores.brainstorm.world",
                    |post, v| post.config.scores_relay = Some(v),
                ),
                (
                    "observer",
                    "Observer",
                    post.config.observer.clone().unwrap_or_default(),
                    "house or npub",
                    |post, v| post.config.observer = Some(v),
                ),
                (
                    "perspective",
                    "Perspective",
                    post.config.perspective.clone().unwrap_or_default(),
                    "NosFabrica",
                    |post, v| post.config.perspective = Some(v),
                ),
            ] {
                let id = id.clone();
                rows.push(text_row(
                    format!("listening-post-{id}-{suffix}"),
                    label,
                    value,
                    placeholder,
                    move |value, cx| {
                        let id = id.clone();
                        update_post(cx, id, move |post| set(post, value));
                    },
                ));
            }
        }
        KaskListeningPostKind::SubstackRss | KaskListeningPostKind::Rss => {
            rows.push(text_row(
                format!("listening-post-{id}-feed"),
                "Feed URL",
                post.config.feed_url.clone().unwrap_or_default(),
                "https://example.com/feed",
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| {
                            post.config.feed_url = Some(value)
                        });
                    }
                },
            ));
            if post.kind == KaskListeningPostKind::SubstackRss {
                rows.push(text_row(
                    format!("listening-post-{id}-publication"),
                    "Publication URL",
                    post.config.publication_url.clone().unwrap_or_default(),
                    "https://example.substack.com",
                    {
                        let id = id.clone();
                        move |value, cx| {
                            update_post(cx, id.clone(), move |post| {
                                post.config.publication_url = Some(value)
                            });
                        }
                    },
                ));
            }
        }
        KaskListeningPostKind::NewsletterEmail => {
            rows.push(text_row(
                format!("listening-post-{id}-provider"),
                "Provider",
                post.config.provider.clone().unwrap_or_default(),
                "gmail",
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| {
                            post.config.provider = Some(value)
                        });
                    }
                },
            ));
            rows.push(text_row(
                format!("listening-post-{id}-mailbox-label"),
                "Mailbox label",
                post.config.label.clone().unwrap_or_default(),
                "Newsletters",
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| post.config.label = Some(value));
                    }
                },
            ));
            rows.push(text_row(
                format!("listening-post-{id}-senders"),
                "Senders",
                post.config.senders.join(", "),
                "author@example.com",
                {
                    let id = id.clone();
                    move |value, cx| {
                        let senders = value
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        update_post(cx, id.clone(), move |post| post.config.senders = senders);
                    }
                },
            ));
        }
        KaskListeningPostKind::Web => {
            rows.push(text_row(
                format!("listening-post-{id}-url"),
                "URL",
                post.config.url.clone().unwrap_or_default(),
                "https://example.com",
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| post.config.url = Some(value));
                    }
                },
            ));
        }
        KaskListeningPostKind::OfflineChat => {
            rows.push(text_row(
                format!("listening-post-{id}-profile"),
                "Profile",
                post.config.profile.clone().unwrap_or_default(),
                "whatsapp-desktop",
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| {
                            post.config.profile = Some(value)
                        });
                    }
                },
            ));
        }
        KaskListeningPostKind::GithubFollows | KaskListeningPostKind::HuggingfaceFollows => {
            let placeholder = if post.kind == KaskListeningPostKind::GithubFollows {
                "github-handle (or blank for gh auth)"
            } else {
                "huggingface-handle (or blank for whoami)"
            };
            rows.push(text_row(
                format!("listening-post-{id}-population"),
                "Account handle",
                post.config.population.clone().unwrap_or_default(),
                placeholder,
                {
                    let id = id.clone();
                    move |value, cx| {
                        update_post(cx, id.clone(), move |post| {
                            let trimmed = value.trim();
                            post.config.population =
                                (!trimmed.is_empty()).then(|| trimmed.to_string());
                        });
                    }
                },
            ));
        }
    }
    rows
}

fn render_post(post: &KaskListeningPostContent, cx: &mut Context<SettingsWindow>) -> AnyElement {
    let id = post.id.clone();
    let kind_index = KIND_VALUES
        .iter()
        .position(|kind| *kind == post.kind)
        .unwrap_or(0);
    let trust_index = TRUST_VALUES
        .iter()
        .position(|level| *level == post.trust_scope.level)
        .unwrap_or(1);
    let cadence_index = CADENCE_VALUES
        .iter()
        .position(|cadence| *cadence == post.rotation.cadence)
        .unwrap_or(0);
    let auth_index = AUTH_VALUES
        .iter()
        .position(|mode| *mode == post.auth.mode)
        .unwrap_or(0);

    let mut card = v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().colors().border_variant)
        .child(
            h_flex()
                .justify_between()
                .child(
                    Label::new(if post.label.is_empty() {
                        post.id.clone()
                    } else {
                        post.label.clone()
                    })
                    .weight(gpui::FontWeight::SEMIBOLD),
                )
                .child(
                    Button::new(format!("listening-post-{id}-remove"), "Remove").on_click({
                        let id = id.clone();
                        move |_, _, cx| remove_post(cx, id.clone())
                    }),
                ),
        )
        .child(text_row(
            format!("listening-post-{id}-label"),
            "Label",
            post.label.clone(),
            "Listening post name",
            {
                let id = id.clone();
                move |value, cx| update_post(cx, id.clone(), move |post| post.label = value)
            },
        ))
        .child(text_row(
            format!("listening-post-{id}-domain"),
            "Domain",
            post.domain.clone(),
            "Subject area",
            {
                let id = id.clone();
                move |value, cx| update_post(cx, id.clone(), move |post| post.domain = value)
            },
        ))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Label::new("Kind")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(EnumVariantDropdown::new_indexed(
                    format!("listening-post-{id}-kind"),
                    kind_index,
                    KIND_LABELS,
                    {
                        let id = id.clone();
                        move |index, _, cx| {
                            let kind = KIND_VALUES[index];
                            update_post(cx, id.clone(), move |post| post.kind = kind);
                        }
                    },
                )),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Label::new("Trust")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(EnumVariantDropdown::new_indexed(
                    format!("listening-post-{id}-trust"),
                    trust_index,
                    TRUST_LABELS,
                    {
                        let id = id.clone();
                        move |index, _, cx| {
                            let level = TRUST_VALUES[index];
                            update_post(cx, id.clone(), move |post| post.trust_scope.level = level);
                        }
                    },
                )),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Label::new("Cadence")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(EnumVariantDropdown::new_indexed(
                    format!("listening-post-{id}-cadence"),
                    cadence_index,
                    CADENCE_LABELS,
                    {
                        let id = id.clone();
                        move |index, _, cx| {
                            let cadence = CADENCE_VALUES[index];
                            update_post(cx, id.clone(), move |post| {
                                post.rotation.cadence = cadence
                            });
                        }
                    },
                )),
        )
        .child(text_row(
            format!("listening-post-{id}-weight"),
            "Weight",
            format!("{:.2}", post.rotation.weight),
            "0.0 - 1.0",
            {
                let id = id.clone();
                move |value, cx| {
                    if let Ok(weight) = value.trim().parse::<f64>() {
                        let weight = weight.clamp(0.0, 1.0);
                        update_post(cx, id.clone(), move |post| post.rotation.weight = weight);
                    }
                }
            },
        ))
        .child(
            h_flex()
                .gap_2()
                .child(
                    Label::new("Auth")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(EnumVariantDropdown::new_indexed(
                    format!("listening-post-{id}-auth"),
                    auth_index,
                    AUTH_LABELS,
                    {
                        let id = id.clone();
                        move |index, _, cx| {
                            let mode = AUTH_VALUES[index];
                            update_post(cx, id.clone(), move |post| {
                                post.auth.mode = mode;
                                // A `none` post must not retain a credential
                                // reference: the listening registry contract
                                // rejects that combination.
                                if mode == KaskListeningAuthMode::None {
                                    post.auth.credential_ref = None;
                                }
                            });
                        }
                    },
                )),
        );

    if post.auth.mode != KaskListeningAuthMode::None {
        card = card.child(text_row(
            format!("listening-post-{id}-credential"),
            "Credential ref",
            post.auth.credential_ref.clone().unwrap_or_default(),
            "kask://credentials/...",
            {
                let id = id.clone();
                move |value, cx| {
                    let trimmed = value.trim();
                    let credential_ref = (!trimmed.is_empty()).then(|| trimmed.to_string());
                    update_post(cx, id.clone(), move |post| {
                        post.auth.credential_ref = credential_ref
                    });
                }
            },
        ));
    }

    for row in config_rows(post) {
        card = card.child(row);
    }

    card = card.child(
        h_flex()
            .gap_2()
            .child(
                Label::new("Enabled")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                Switch::new(
                    SharedString::from(format!("listening-post-{id}-enabled")),
                    if post.enabled {
                        ToggleState::Selected
                    } else {
                        ToggleState::Unselected
                    },
                )
                .on_click({
                    move |state, _, cx| {
                        let enabled = *state == ToggleState::Selected;
                        update_post(cx, id.clone(), move |post| post.enabled = enabled);
                    }
                }),
            ),
    );

    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::Fs;

    /// expect: [P1/P2] The Listening Posts page's real add/edit/remove path
    /// round-trips `kask.listening_posts` through the settings writer and
    /// reload, and persists no secret material.
    ///
    /// This exercises the same `add_post` / `update_post` / `remove_post`
    /// functions the rendered controls call, against the real settings file
    /// writer on a FakeFs. It is not a visual observation of the GPUI window.
    #[gpui::test]
    async fn listening_posts_workflow_round_trips_without_secrets(cx: &mut gpui::TestAppContext) {
        let fs = fs::FakeFs::new(cx.executor());
        fs.create_dir(paths::settings_file().parent().expect("settings directory"))
            .await
            .expect("create fake settings directory");
        fs.insert_file(paths::settings_file(), b"{}".to_vec()).await;
        cx.update(settings::init);
        cx.update(|cx| <dyn Fs>::set_global(fs.clone(), cx));

        // Add: the page's Add Listening Post button calls `add_post`.
        cx.update(|cx| add_post(cx));
        cx.run_until_parked();
        let posts = cx
            .update(|cx| raw_kask_settings(cx))
            .and_then(|kask| kask.listening_posts)
            .map(|registry| registry.posts)
            .unwrap_or_default();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, "post-1");
        assert!(!posts[0].enabled, "new posts start disabled");

        // Edit: label, domain, kind, trust, cadence, auth, config, enabled.
        cx.update(|cx| {
            update_post(cx, "post-1".to_string(), |post| {
                post.label = "Nostr core follows".into();
                post.domain = "Nostr protocol engineering".into();
                post.kind = KaskListeningPostKind::NostrFollowSet;
                post.trust_scope.level = KaskListeningTrustLevel::Evidence;
                post.trust_scope.topics = vec!["nostr".into(), "nip-34".into()];
                post.rotation.cadence = KaskListeningCadence::Daily;
                post.rotation.weight = 0.4;
                post.auth.mode = KaskListeningAuthMode::Keychain;
                post.auth.credential_ref = Some("kask://credentials/listening_test".into());
                post.config.population = Some("operator_follows".into());
                post.config.relays = vec!["wss://relay.primal.net".into()];
                post.config.window_hours = Some(24);
                post.enabled = true;
            });
        });
        cx.run_until_parked();

        let saved = fs
            .load(paths::settings_file())
            .await
            .expect("read saved settings");
        let saved_json: serde_json::Value =
            serde_json::from_str(&saved).expect("settings are JSON");
        let post = &saved_json["kask"]["listening_posts"]["posts"][0];
        assert_eq!(post["id"], "post-1");
        assert_eq!(post["label"], "Nostr core follows");
        assert_eq!(post["domain"], "Nostr protocol engineering");
        assert_eq!(post["kind"], "nostr_follow_set");
        assert_eq!(post["trust_scope"]["level"], "evidence");
        assert_eq!(post["rotation"]["cadence"], "daily");
        assert_eq!(post["auth"]["mode"], "keychain");
        assert_eq!(
            post["auth"]["credential_ref"],
            "kask://credentials/listening_test"
        );
        assert_eq!(post["config"]["population"], "operator_follows");
        assert_eq!(post["config"]["window_hours"], 24);
        assert_eq!(post["enabled"], true);

        // No secret-bearing key may appear in the persisted registry.
        let registry_text = post.to_string().to_lowercase();
        for forbidden in ["password", "secret", "token", "nsec", "api_key"] {
            assert!(
                !registry_text.contains(forbidden),
                "persisted post must not carry {forbidden}: {registry_text}"
            );
        }

        // Reload through the real SettingsStore path and resolve to the
        // runtime registry type.
        cx.update(|cx| {
            let mut reloaded = SettingsStore::new(cx, &settings::default_settings());
            reloaded
                .set_user_settings(&saved, cx)
                .expect("reload listening posts");
            cx.set_global(reloaded);
            let content = raw_kask_settings(cx).expect("persisted kask settings");
            let resolved: kask_bridge::KaskSettings = content.into();
            assert_eq!(resolved.listening_posts.version, 1);
            assert_eq!(resolved.listening_posts.posts.len(), 1);
            let post = &resolved.listening_posts.posts[0];
            assert_eq!(post.id, "post-1");
            assert_eq!(post.kind, KaskListeningPostKind::NostrFollowSet);
            assert_eq!(post.trust_scope.level, KaskListeningTrustLevel::Evidence);
            assert_eq!(post.rotation.cadence, KaskListeningCadence::Daily);
            assert_eq!(post.auth.mode, KaskListeningAuthMode::Keychain);
            assert_eq!(
                post.auth.credential_ref.as_deref(),
                Some("kask://credentials/listening_test")
            );
            assert_eq!(post.config.population.as_deref(), Some("operator_follows"));
            assert!(post.enabled);
        });

        // Auth `none` must clear a previously stored credential reference:
        // the listening registry contract rejects that combination.
        cx.update(|cx| {
            update_post(cx, "post-1".to_string(), |post| {
                post.auth.mode = KaskListeningAuthMode::None;
            });
        });
        cx.run_until_parked();
        let post = cx
            .update(|cx| raw_kask_settings(cx))
            .and_then(|kask| kask.listening_posts)
            .map(|registry| registry.posts)
            .unwrap_or_default()
            .into_iter()
            .next()
            .expect("post still present");
        assert_eq!(post.auth.mode, KaskListeningAuthMode::None);
        assert_eq!(post.auth.credential_ref, None);

        // Remove: the card's Remove button calls `remove_post`.
        cx.update(|cx| remove_post(cx, "post-1".to_string()));
        cx.run_until_parked();
        let posts = cx
            .update(|cx| raw_kask_settings(cx))
            .and_then(|kask| kask.listening_posts)
            .map(|registry| registry.posts)
            .unwrap_or_default();
        assert!(posts.is_empty(), "remove must persist an empty registry");
    }
}

pub(crate) fn render_listening_posts_page(
    _settings_window: &SettingsWindow,
    scroll_handle: &ScrollHandle,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let posts = raw_kask_settings(cx)
        .and_then(|kask| kask.listening_posts)
        .map(|listening_posts| listening_posts.posts)
        .unwrap_or_default();

    let mut rows: Vec<AnyElement> = Vec::new();
    for post in &posts {
        rows.push(render_post(post, cx));
    }

    v_flex()
        .id("kask-listening-posts-page")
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
                .child(SettingsSectionHeader::new("Listening Posts"))
                .child(
                    Label::new(
                        "Operator-authorized sources for listening sessions. \
                         Secrets stay in the keychain; only credential references \
                         are stored here.",
                    )
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
        )
        .child(
            Button::new("kask-listening-post-add", "Add Listening Post")
                .on_click(|_, _, cx| add_post(cx)),
        )
        .child(Divider::horizontal())
        .child(v_flex().gap_4().children(rows))
        .into_any_element()
}
