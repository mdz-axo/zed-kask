//! Signing a Nostr note in the editor process, for the Nostr client MCP
//! server (D106).
//!
//! The server never holds the key. It asks over the inference IPC wire
//! (`InferenceMethod::SignNostrNote`); the request is admitted only when the
//! child's grant names `host/sign_nostr_note`; and this module, on the GPUI
//! side, applies the operator's autopublish setting, asks the operator when
//! it is off, and only then reads the two keychain slots, decrypts the key,
//! signs one untagged kind 1 note, wipes, and returns the event.
//!
//! The order is the point: the approval comes before any keychain read, so a
//! declined publish never decrypts the key, and the setting is read where the
//! signature is made, so neither the server nor a tool description can skip
//! the approval.

use std::sync::Arc;

use credentials_provider::CredentialsProvider;
use gpui::{AppContext as _, AsyncApp, PromptLevel};
use hkask_ipc_wire::inference_ipc::InferenceErrorPayload;
#[cfg(test)]
use hkask_ipc_wire::nostr_wire::MAX_CONTENT_CHARS;
use hkask_ipc_wire::nostr_wire::{
    BlossomBlobSummary, NostrArticleWire, NostrDeletionWire, NostrFollowsWire, NostrGitNip34Wire,
    NostrHighlightWire, NostrKanbanNip100Wire, NostrListWire, NostrMediaAttachment,
    NostrNutzapWire, NostrProfileWire, NostrQuoteWire, NostrReactionWire, NostrReplyWire,
    NostrRepostWire, NostrWonWire, NostrZapRequestWire,
};
use settings::Settings as _;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::settings::KaskSettings;

/// Execution path taken to authorize a Nostr signing operation.
///
/// Keying outward-looking NIP-32 delegation disclosure on the actual execution
/// path (not merely `kask.nostr.autopublish`) ensures an IFC-forced interactive
/// approval is never mislabeled as `autopublish`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApprovalPath {
    OperatorApproved,
    AutopublishBypassed,
}

impl ApprovalPath {
    fn disclosure(self) -> Option<hkask_nostr_signer::DelegationDisclosure> {
        match self {
            Self::OperatorApproved => None,
            Self::AutopublishBypassed => {
                Some(hkask_nostr_signer::DelegationDisclosure::Autopublish)
            }
        }
    }
}

/// What the admitted Nostr sign request asks the editor to sign.
#[derive(Debug)]
pub(crate) enum NostrSignOperation {
    /// Sign one kind 1 note (untagged, or carrying validated NIP-92 `imeta`
    /// tags and/or an optional NIP-10 quote target).
    Note {
        content: String,
        created_at: u64,
        relays: Vec<String>,
        imeta: Vec<NostrMediaAttachment>,
        quote: Option<NostrQuoteWire>,
        pow_bits: Option<u8>,
        hashtags: Vec<String>,
    },
    /// Sign a short-lived BUD-11 `kind: 24242` Blossom upload authorization token.
    BlossomUpload {
        created_at: u64,
        expiration: u64,
        server_domains: Vec<String>,
        server_urls: Vec<String>,
        blobs: Vec<BlossomBlobSummary>,
    },
    /// Sign a NIP-57 `kind: 9734` zap request (D110 Phase 4 — gated by
    /// `NOSTR_ZAP_SIGN`, NEVER bypassed by `autopublish`).
    ZapRequest(NostrZapRequestWire),
    /// Sign a NIP-61 `kind: 9321` nutzap event (D110 Phase 4 — gated by
    /// `NOSTR_ZAP_SIGN`, NEVER bypassed by `autopublish`).
    Nutzap(NostrNutzapWire),
    /// Sign a NIP-25 `kind: 7` reaction (<https://nostr-nips.com/nip-25>).
    Reaction(NostrReactionWire),
    /// Sign a NIP-10 (`kind: 1`) or NIP-22 (`kind: 1111`) reply/comment.
    Reply(NostrReplyWire),
    /// Sign a NIP-09 `kind: 5` event deletion request (NEVER bypassed by `autopublish`).
    Deletion(NostrDeletionWire),
    /// Sign a NIP-18 repost (`kind: 6` or `kind: 16`).
    Repost(NostrRepostWire),
    /// Sign a NIP-02 `kind: 3` follow list (NEVER bypassed by `autopublish`).
    Follows(NostrFollowsWire),
    /// Sign a NIP-23 `kind: 30023` long-form Markdown article (NEVER bypassed by `autopublish`).
    Article(NostrArticleWire),
    /// Sign a NIP-51 `kind: 10000` (mute) or `kind: 10003` (bookmark) list (NEVER bypassed by `autopublish`).
    List(NostrListWire),
    /// Sign a NIP-01 `kind: 0` profile metadata event (NEVER bypassed by `autopublish`).
    Profile(NostrProfileWire),
    /// Sign a NIP-84 `kind: 9802` highlight event (<https://nostr-nips.com/nip-84>).
    Highlight(NostrHighlightWire),
    /// Sign a NIP-34 Git-on-Nostr event (`30617`, `30618`, `1617`–`1619`, or the
    /// optional `10317` Git service list).
    /// Announcements, patches, PRs, service lists, and any Private->Public
    /// escalation are NEVER bypassed by `autopublish`.
    Nip34Git(NostrGitNip34Wire),
    /// Sign a NIP-100 Kanban-on-Nostr event (`30301` Board or `30302` Card).
    /// Board publications (`30301`) are NEVER bypassed by `autopublish`.
    Nip100Kanban(NostrKanbanNip100Wire),
    /// Sign a WoN event (Condition 39101, Offer 39102, Commit 4601, Submission
    /// 39103, Rubric Result 4602, or Escalation 4603). Always requires native approval.
    Won(NostrWonWire),
}

/// The admitted sign request, carried from the tokio dispatch task to the
/// GPUI-side task over a channel (the `WorktreeSpawnRequest` pattern).
pub(crate) struct NostrSignRequest {
    pub(crate) operation: NostrSignOperation,
    pub(crate) grant: String,
    pub(crate) calling_actor: Option<String>,
    pub(crate) reply: oneshot::Sender<Result<serde_json::Value, InferenceErrorPayload>>,
}

pub(crate) const NOSTR_SIGN_QUEUE_CAPACITY: usize = 8;

/// The label on the note approval's affirmative button.
pub const APPROVE_LABEL: &str = "Publish";
/// The label on the note approval's negative button.
pub const DECLINE_LABEL: &str = "Don't publish";
/// The label on the Blossom upload approval's affirmative button.
pub const UPLOAD_APPROVE_LABEL: &str = "Upload";
/// The label on the Blossom upload approval's negative button.
pub const UPLOAD_DECLINE_LABEL: &str = "Don't upload";
/// Affirmative label on zap/nutzap approval modal (never bypassed by autopublish).
pub const ZAP_APPROVE_LABEL: &str = "Approve Zap";
/// Negative label on zap/nutzap approval modal.
pub const ZAP_DECLINE_LABEL: &str = "Decline";
/// Affirmative label on NIP-09 deletion modal (never bypassed by autopublish).
pub const DELETE_APPROVE_LABEL: &str = "Request Deletion";
/// Negative label on NIP-09 deletion modal.
pub const DELETE_DECLINE_LABEL: &str = "Cancel";

mod admission;
#[cfg(test)]
pub(crate) use admission::admit;
pub use admission::validate_nip34_git_payload;
pub(crate) use admission::{
    admit_article, admit_blossom_upload, admit_deletion, admit_follows, admit_highlight,
    admit_list, admit_nip34_git, admit_nip100_kanban, admit_note, admit_nutzap, admit_profile,
    admit_reaction, admit_reply, admit_repost, admit_won, admit_zap_request,
};
use admission::{is_loopback_relay_url, refusal, validate_public_imeta};

/// What the operator is shown when autopublish is off. The whole text is in
/// the detail so what is approved is what is signed.
pub(crate) fn approval_text(npub: &str, relays: &[String]) -> String {
    let identity = if npub.is_empty() {
        "the saved key".to_string()
    } else {
        npub.to_string()
    };
    let targets = if relays.is_empty() {
        "no relay".to_string()
    } else {
        relays.join(", ")
    };
    format!("The Curator wants to publish this note as {identity} to {targets}.")
}

/// Prompt message for approving a Blossom media upload before bytes leave the machine.
pub(crate) fn upload_approval_text(npub: &str, server_urls: &[String]) -> String {
    let identity = if npub.is_empty() {
        "the saved key".to_string()
    } else {
        npub.to_string()
    };
    let targets = if server_urls.is_empty() {
        "no Blossom server".to_string()
    } else {
        server_urls.join(", ")
    };
    format!("The Curator wants to upload media as {identity} to {targets}.")
}

fn note_approval_detail(content: &str, imeta: &[NostrMediaAttachment]) -> String {
    if imeta.is_empty() {
        return content.to_string();
    }
    let mut detail = content.to_string();
    detail.push_str("\n\nMedia attachments (NIP-92 imeta):");
    for att in imeta {
        detail.push_str(&format!(
            "\n- {} ({}, {} bytes, sha256: {})",
            att.url, att.mime_type, att.size, att.sha256
        ));
    }
    detail
}

fn upload_approval_detail(blobs: &[BlossomBlobSummary]) -> String {
    blobs
        .iter()
        .map(|blob| {
            format!(
                "{} ({} bytes, {}, sha256: {})",
                blob.path, blob.size, blob.mime_type, blob.sha256
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the operator's answer index on a prompt built with
/// `[APPROVE_LABEL, DECLINE_LABEL]` is an approval. A closed prompt (the
/// window went away) is not.
pub(crate) fn answer_approves<E>(answer: Result<usize, E>) -> bool {
    matches!(answer, Ok(0))
}

/// Decrypt, check and sign a plain kind 1 note straight from the two
/// slots. Retained for the direct-signing tests; the production path goes
/// through `sign_operation_after_approval`. `configured_npub` is
/// `kask.nostr.npub` as set; empty means none, and then the key's own
/// identity is the identity.
#[cfg(test)]
pub(crate) fn sign_with_slots(
    ncryptsec: &str,
    password: &str,
    configured_npub: &str,
    content: &str,
    created_at: u64,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    sign_operation_with_slots(
        ncryptsec,
        password,
        configured_npub,
        &NostrSignOperation::Note {
            content: content.to_string(),
            created_at,
            relays: Vec::new(),
            imeta: Vec::new(),
            quote: None,
            pow_bits: None,
            hashtags: Vec::new(),
        },
        ApprovalPath::OperatorApproved,
    )
}

pub(crate) fn sign_operation_with_slots(
    ncryptsec: &str,
    password: &str,
    configured_npub: &str,
    operation: &NostrSignOperation,
    approval_path: ApprovalPath,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    let key = hkask_nostr_signer::decrypt_ncryptsec(ncryptsec, password).map_err(|_| {
        refusal(
            "Auth",
            "the saved key did not open under the saved password",
        )
    })?;
    let npub = hkask_nostr_core::encode_npub(&key.x_only_public_key());
    let configured = configured_npub.trim();
    if !configured.is_empty() && configured != npub {
        return Err(refusal(
            "Auth",
            "the saved key is not the identity set in kask.nostr.npub; nothing was signed",
        ));
    }
    let event = sign_operation_with_key(&key, operation, approval_path.disclosure())?;
    if matches!(operation, NostrSignOperation::Won(_)) {
        hkask_won::decode_event(&event).map_err(|error| {
            refusal(
                "InvalidArgument",
                format!("signed WoN event failed its own validation: {error}"),
            )
        })?;
    }
    drop(key);
    serde_json::from_str(&event.to_json()).map_err(|error| {
        refusal(
            "Json",
            format!("the signed event did not serialize: {error}"),
        )
    })
}

fn sign_operation_with_key(
    key: &hkask_nostr_signer::SecretKey,
    operation: &NostrSignOperation,
    disclosure: Option<hkask_nostr_signer::DelegationDisclosure>,
) -> Result<hkask_nostr_core::Event, InferenceErrorPayload> {
    let event = match operation {
        NostrSignOperation::Note {
            content,
            created_at,
            imeta,
            quote,
            pow_bits,
            hashtags,
            ..
        } if imeta.is_empty()
            && quote.is_none()
            && pow_bits.is_none()
            && hashtags.is_empty()
            && disclosure.is_none() =>
        {
            hkask_nostr_signer::sign_event(
                &key,
                hkask_nostr_signer::NOTE_KIND,
                *created_at,
                content,
            )
            .map_err(|error| refusal("Generation", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Note {
            content,
            created_at,
            imeta,
            quote,
            pow_bits,
            hashtags,
            ..
        } => {
            let attachments: Vec<hkask_nostr_signer::ImetaAttachment> = imeta
                .iter()
                .map(|att| hkask_nostr_signer::ImetaAttachment {
                    url: att.url.clone(),
                    mime_type: att.mime_type.clone(),
                    sha256: att.sha256.clone(),
                    size: att.size,
                    dimensions: att.dimensions,
                    fallback_urls: att.fallback_urls.clone(),
                })
                .collect();
            let quote_target = quote.as_ref().map(|q| hkask_nostr_signer::QuoteTarget {
                event_id_hex: q.event_id_hex.clone(),
                author_pubkey_hex: q.author_pubkey_hex.clone(),
                relay_hint: q.relay_hint.clone(),
            });
            hkask_nostr_signer::sign_note_with_imeta_quote_pow_and_hashtags(
                &key,
                *created_at,
                content,
                &attachments,
                quote_target.as_ref(),
                *pow_bits,
                hashtags,
                disclosure,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::BlossomUpload {
            created_at,
            expiration,
            server_domains,
            blobs,
            ..
        } => {
            let hashes: Vec<String> = blobs.iter().map(|blob| blob.sha256.clone()).collect();
            hkask_nostr_signer::sign_blossom_upload_auth(
                &key,
                *created_at,
                *expiration,
                server_domains,
                &hashes,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::ZapRequest(zap) => hkask_nostr_signer::sign_zap_request(
            &key,
            zap.created_at,
            &zap.recipient_pubkey_hex,
            zap.amount_msat,
            &zap.relays,
            zap.lnurl.as_deref(),
            zap.event_id_hex.as_deref(),
            &zap.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Nutzap(nz) => hkask_nostr_signer::sign_nutzap(
            &key,
            nz.created_at,
            &nz.recipient_pubkey_hex,
            &nz.mint_url,
            &nz.proofs_json,
            nz.event_id_hex.as_deref(),
            &nz.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Reaction(rx) => hkask_nostr_signer::sign_reaction(
            &key,
            rx.created_at,
            &rx.target_event_id_hex,
            &rx.target_pubkey_hex,
            &rx.content,
            disclosure,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Reply(reply) => {
            let target = hkask_nostr_signer::ReplyTarget {
                root_event_id_hex: reply.root_event_id_hex.clone(),
                reply_to_event_id_hex: reply.reply_to_event_id_hex.clone(),
                // A top-level reply names one author for both roles. A nested
                // NIP-22 comment may name the root author separately; the
                // immediate parent author is always `target_pubkey_hex`.
                root_author_pubkey_hex: reply
                    .root_author_pubkey_hex
                    .clone()
                    .unwrap_or_else(|| reply.target_pubkey_hex.clone()),
                parent_author_pubkey_hex: reply.target_pubkey_hex.clone(),
                root_kind: reply.root_kind,
            };
            hkask_nostr_signer::sign_reply_with_pow(
                &key,
                reply.created_at,
                &reply.content,
                &target,
                reply.pow_bits,
                disclosure,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Deletion(del) => hkask_nostr_signer::sign_deletion(
            &key,
            del.created_at,
            &del.target_event_ids,
            del.target_kind,
            &del.reason,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Repost(repost) => hkask_nostr_signer::sign_repost(
            &key,
            repost.created_at,
            &repost.target_event_id_hex,
            &repost.target_pubkey_hex,
            repost.target_kind,
            repost.relay_hint.as_deref(),
            disclosure,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Follows(follows) => hkask_nostr_signer::sign_follows(
            &key,
            follows.created_at,
            &follows.followed_pubkeys_hex,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Article(article) => {
            let draft = hkask_nostr_signer::ArticleDraft {
                slug: article.slug.clone(),
                title: article.title.clone(),
                summary: article.summary.clone(),
                published_at: article.published_at,
                hashtags: article.hashtags.clone(),
            };
            hkask_nostr_signer::sign_article(&key, article.created_at, &article.content, &draft)
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Profile(profile) => {
            let meta = hkask_nostr_signer::ProfileMetadata {
                name: profile.name.clone(),
                display_name: profile.display_name.clone(),
                about: profile.about.clone(),
                picture: profile.picture.clone(),
                banner: profile.banner.clone(),
                website: profile.website.clone(),
                nip05: profile.nip05.clone(),
                lud16: profile.lud16.clone(),
                lud06: profile.lud06.clone(),
            };
            hkask_nostr_signer::sign_profile(&key, profile.created_at, &meta)
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Highlight(hl) => {
            let draft = hkask_nostr_signer::HighlightDraft {
                source_event_id_hex: hl.source_event_id_hex.clone(),
                source_address: hl.source_address.clone(),
                source_author_hex: hl.source_author_hex.clone(),
                source_url: hl.source_url.clone(),
                comment: hl.comment.clone(),
            };
            hkask_nostr_signer::sign_highlight(
                &key,
                hl.created_at,
                &hl.quoted_text,
                &draft,
                disclosure,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Nip34Git(git) => hkask_nostr_signer::sign_nip34_git(
            &key,
            git.kind,
            git.created_at,
            git.tags.clone(),
            &git.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Nip100Kanban(kanban) => {
            let mut tags = kanban.tags.clone();
            if kanban.kind == hkask_nostr_signer::KANBAN_CARD_KIND {
                if let Some(d) = disclosure {
                    tags.extend(d.nip32_tags());
                }
            }
            hkask_nostr_signer::sign_nip100_kanban(
                &key,
                kanban.kind,
                kanban.created_at,
                tags,
                &kanban.content,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Won(won) => hkask_nostr_signer::sign_won_event(
            &key,
            won.kind,
            won.created_at,
            won.tags.clone(),
            &won.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::List(list) => match list.kind {
            hkask_nostr_signer::RELAY_LIST_KIND => {
                hkask_nostr_signer::sign_relay_list(&key, list.created_at, &list.relay_urls)
                    .map_err(|error| {
                        refusal("InvalidArgument", format!("signing failed: {error}"))
                    })?
            }
            hkask_nostr_signer::DM_RELAYS_KIND => {
                hkask_nostr_signer::sign_dm_relays(&key, list.created_at, &list.relay_urls)
                    .map_err(|error| {
                        refusal("InvalidArgument", format!("signing failed: {error}"))
                    })?
            }
            hkask_nostr_signer::NUTZAP_INFO_KIND => {
                let p2pk = list.p2pk_pubkey_hex.as_deref().unwrap_or("");
                hkask_nostr_signer::sign_nutzap_info(
                    &key,
                    list.created_at,
                    &list.relay_urls,
                    &list.mint_urls,
                    p2pk,
                )
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
            }
            _ => hkask_nostr_signer::sign_list_with_preserved(
                key,
                list.created_at,
                list.kind,
                &list.event_ids_hex,
                &list.pubkeys_hex,
                &list.preserved_tags,
                list.preserved_content.as_deref().unwrap_or(""),
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        },
    };
    Ok(event)
}

/// Handle one admitted request on the GPUI side. Reads the setting, asks
/// the operator if the setting says so, then signs.
pub(crate) async fn handle(request: NostrSignRequest, cx: &mut AsyncApp) {
    if request.reply.is_closed() {
        return;
    }
    let NostrSignRequest {
        operation,
        grant,
        calling_actor,
        reply,
    } = request;

    let outcome = handle_inner(operation, &grant, calling_actor.as_deref(), cx).await;
    if reply.send(outcome).is_err() {
        tracing::debug!(
            target: "reg.inference",
            "Nostr sign caller disconnected after approval; the signed event was dropped"
        );
    }
}

/// Canonical `DenialLedger` target key for a Nostr signing operation.
fn nostr_target_key(operation: &NostrSignOperation) -> String {
    match operation {
        NostrSignOperation::Note { .. } => "nostr:note".to_string(),
        NostrSignOperation::BlossomUpload { .. } => "nostr:blossom_upload".to_string(),
        NostrSignOperation::ZapRequest(_) => "nostr:zap_request".to_string(),
        NostrSignOperation::Nutzap(_) => "nostr:nutzap".to_string(),
        NostrSignOperation::Reaction(r) => format!("nostr:reaction:{}", r.target_event_id_hex),
        NostrSignOperation::Reply(r) => format!("nostr:reply:{}", r.root_event_id_hex),
        NostrSignOperation::Deletion(_) => "nostr:deletion".to_string(),
        NostrSignOperation::Repost(r) => format!("nostr:repost:{}", r.target_event_id_hex),
        NostrSignOperation::Follows(_) => "nostr:follows".to_string(),
        NostrSignOperation::Article(a) => format!("nostr:article:{}", a.slug),
        NostrSignOperation::List(l) => format!("nostr:list:{}", l.kind),
        NostrSignOperation::Profile(_) => "nostr:profile".to_string(),
        NostrSignOperation::Highlight(_) => "nostr:highlight".to_string(),
        NostrSignOperation::Nip34Git(g) => format!("nostr:git:{}", g.kind),
        NostrSignOperation::Nip100Kanban(k) => format!("nostr:kanban:{}", k.kind),
        NostrSignOperation::Won(w) => format!("nostr:won:{}", w.kind),
    }
}

/// Pure IFC verdict for `SensitiveSink::NostrPublicationOrSigning`, combining
/// the 2D (`Trust × Sensitivity`) decision, per-sink rollout mode, and the
/// caller's shared cross-sink `DenialLedger`.
pub(crate) fn ifc_nostr_verdict(
    ifc_enabled: bool,
    rollout: &hkask_types::ifc::SinkRolloutConfig,
    active_bounds: Option<(
        hkask_types::ifc::TrustLabel,
        hkask_types::ifc::SensitivityLabel,
    )>,
    calling_actor: Option<&str>,
    target_key: &str,
) -> hkask_types::ifc::IfcEnforcedVerdict {
    hkask_types::ifc::evaluate_host_sink_verdict(
        hkask_types::ifc::SensitiveSink::NostrPublicationOrSigning,
        ifc_enabled,
        rollout,
        active_bounds,
        calling_actor,
        target_key,
    )
}

async fn handle_inner(
    operation: NostrSignOperation,
    grant: &str,
    calling_actor: Option<&str>,
    cx: &mut AsyncApp,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    let is_zap_op = matches!(
        operation,
        NostrSignOperation::ZapRequest(_) | NostrSignOperation::Nutzap(_)
    );
    let required_grant = if is_zap_op {
        crate::delegation_grants::NOSTR_ZAP_SIGN
    } else {
        crate::delegation_grants::NOSTR_SIGN
    };

    // Re-check the grant at the admission boundary, as the worktree path does.
    if !crate::delegation_grants::grant_holds(Some(grant), required_grant) {
        return Err(refusal(
            "Auth",
            "the sign grant was revoked before execution",
        ));
    }

    let (autopublish, configured_npub, configured_public_relays, ifc_enabled, ifc_sink_rollout) =
        cx.update(|cx| {
            let settings = KaskSettings::get_global(cx);
            let nostr = &settings.nostr;
            let mut pub_relays = nostr.git.public_relays.clone();
            pub_relays.extend(nostr.seed_relays.iter().cloned());
            (
                nostr.autopublish,
                nostr.npub.clone(),
                pub_relays,
                settings.security.ifc_enabled,
                settings.security.ifc_sink_rollout.clone(),
            )
        });

    // Re-check NIP-34 Private-vs-Public leak gate against live editor settings
    // (including `kask.nostr.git.public_relays` and `kask.nostr.seed_relays`)
    // before prompting or touching the keychain.
    if let NostrSignOperation::Nip34Git(git) = &operation {
        validate_nip34_git_payload(git, &configured_public_relays)?;
    }

    // D109-2: the client-declared relay list is not the authority for the
    // imeta gate. Re-check against the live configured public relays
    // (git public relays + seed relays) so a client that declares loopback
    // targets while broadcasting publicly cannot bypass the media gate.
    if let NostrSignOperation::Note { imeta, .. } = &operation {
        let configured_public = configured_public_relays
            .iter()
            .any(|relay| !is_loopback_relay_url(relay));
        if configured_public {
            validate_public_imeta(imeta)?;
        }
    }

    // Autopublish never bypasses native approval for zaps, nutzaps,
    // deletions, follow lists, articles, profiles, replaceable lists,
    // public/selected Git operations, Kanban boards, or WoN events.
    let always_prompt_op = matches!(
        &operation,
        NostrSignOperation::Deletion(_)
            | NostrSignOperation::Follows(_)
            | NostrSignOperation::Article(_)
            | NostrSignOperation::List(_)
            | NostrSignOperation::Profile(_)
    ) || matches!(
        &operation,
        NostrSignOperation::Nip34Git(git)
            if git.kind != hkask_nostr_signer::GIT_REPO_STATE_KIND
                || git.visibility_escalation
                || git.visibility == "public"
    ) || matches!(
        &operation,
        NostrSignOperation::Nip100Kanban(kanban)
            if kanban.kind == hkask_nostr_signer::KANBAN_BOARD_KIND
    ) || matches!(&operation, NostrSignOperation::Won(_));
    let target_key = nostr_target_key(&operation);
    let ifc_verdict = ifc_nostr_verdict(
        ifc_enabled,
        &ifc_sink_rollout,
        hkask_types::ifc::call_context_bounds_for_actor(calling_actor),
        calling_actor,
        &target_key,
    );
    if ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::Deny {
        return Err(refusal(
            "PolicyDenied",
            "IFC policy blocked Nostr signing: session locked out after repeated hard denials",
        ));
    }
    let ifc_requires_approval =
        ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::RequireApproval;
    let approval_path = if is_zap_op || always_prompt_op || ifc_requires_approval || !autopublish {
        let window = cx
            .update(|cx| {
                cx.active_window()
                    .or_else(|| cx.windows().into_iter().next())
            })
            .ok_or_else(|| {
                refusal(
                    "Unavailable",
                    if is_zap_op {
                        "signing a Nostr zap/nutzap always requires an open editor window for operator approval"
                    } else if always_prompt_op {
                        "this Nostr operation always requires an open editor window for operator approval"
                    } else if ifc_requires_approval {
                        "IFC enforcement requires native operator approval for Nostr publication on a tainted or sensitive turn, but no editor window is open"
                    } else {
                        "autopublish is off and no editor window is open to approve the action"
                    },
                )
            })?;
        let (message, detail, buttons, decline_msg) = prompt_spec(&operation, &configured_npub);
        let answer = cx.update_window(window, |_, window, cx| {
            window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
        });
        let approved = match answer {
            Ok(receiver) => answer_approves(receiver.await),
            Err(_) => false,
        };
        if ifc_enabled
            && ifc_sink_rollout.mode_for(hkask_types::ifc::SensitiveSink::NostrPublicationOrSigning)
                == hkask_types::ifc::SinkRolloutMode::Enforce
        {
            if approved {
                hkask_types::ifc::record_approved_for_actor(calling_actor);
            } else {
                hkask_types::ifc::record_denial_for_actor(calling_actor, &target_key, true);
            }
        }
        if !approved {
            return Err(refusal("Cancelled", decline_msg));
        }
        ApprovalPath::OperatorApproved
    } else {
        ApprovalPath::AutopublishBypassed
    };

    sign_operation_after_approval(operation, &configured_npub, approval_path, cx).await
}

fn prompt_spec(
    operation: &NostrSignOperation,
    configured_npub: &str,
) -> (String, String, [&'static str; 2], &'static str) {
    match operation {
        NostrSignOperation::Note {
            content,
            relays,
            imeta,
            quote,
            hashtags,
            ..
        } => {
            let mut detail = note_approval_detail(content, imeta);
            if !hashtags.is_empty() {
                detail.push_str(&format!("\n\nHashtags (t tags): {}", hashtags.join(", ")));
            }
            if let Some(q) = quote {
                detail.push_str(&format!(
                    "\n\nQuoting event (NIP-10 q tag): {}\nQuoted author: {}",
                    q.event_id_hex, q.author_pubkey_hex
                ));
            }
            (
                approval_text(&configured_npub, relays),
                detail,
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the note; nothing was signed",
            )
        }
        NostrSignOperation::BlossomUpload {
            server_domains,
            server_urls,
            blobs,
            ..
        } => (
            upload_approval_text(&configured_npub, server_urls),
            format!(
                "Signed Blossom domains: {}\n{}",
                server_domains.join(", "),
                upload_approval_detail(blobs)
            ),
            [UPLOAD_APPROVE_LABEL, UPLOAD_DECLINE_LABEL],
            "the operator did not approve the media upload; nothing was signed or uploaded",
        ),
        NostrSignOperation::ZapRequest(zap) => (
            format!(
                "Approve signing NIP-57 Zap Request ({} sats)?",
                zap.amount_msat / 1_000
            ),
            format!(
                "Recipient: {}\nAmount: {} msat\nRelays: {}\nEvent: {}\nMessage: {}",
                zap.recipient_pubkey_hex,
                zap.amount_msat,
                zap.relays.join(", "),
                zap.event_id_hex.as_deref().unwrap_or("<profile zap>"),
                zap.content
            ),
            [ZAP_APPROVE_LABEL, ZAP_DECLINE_LABEL],
            "the operator declined the zap request; nothing was signed",
        ),
        NostrSignOperation::Nutzap(nz) => (
            format!(
                "Approve publishing NIP-61 Nutzap ({} sats, {} proof(s))?",
                nz.amount_sats,
                nz.proofs_json.len()
            ),
            format!(
                "Amount: {} sats\nP2PK lock: {}\nRecipient: {}\nMint: {}\nEvent: {}\nMessage: {}",
                nz.amount_sats,
                nz.p2pk_pubkey_hex,
                nz.recipient_pubkey_hex,
                nz.mint_url,
                nz.event_id_hex.as_deref().unwrap_or("<profile nutzap>"),
                nz.content
            ),
            [ZAP_APPROVE_LABEL, ZAP_DECLINE_LABEL],
            "the operator declined the nutzap; nothing was signed",
        ),
        NostrSignOperation::Reaction(rx) => (
            approval_text(&configured_npub, &rx.relays),
            format!(
                "NIP-25 Reaction: {}\nTarget event: {}\nTarget author: {}",
                rx.content, rx.target_event_id_hex, rx.target_pubkey_hex
            ),
            [APPROVE_LABEL, DECLINE_LABEL],
            "the operator did not approve the reaction; nothing was signed",
        ),
        NostrSignOperation::Reply(reply) => (
            approval_text(&configured_npub, &reply.relays),
            format!(
                "Reply ({} to {}):\n\n{}",
                if reply.root_kind == hkask_nostr_signer::NOTE_KIND {
                    "NIP-10 kind:1"
                } else {
                    "NIP-22 kind:1111"
                },
                reply
                    .reply_to_event_id_hex
                    .as_deref()
                    .unwrap_or(&reply.root_event_id_hex),
                reply.content
            ),
            [APPROVE_LABEL, DECLINE_LABEL],
            "the operator did not approve the reply; nothing was signed",
        ),
        NostrSignOperation::Deletion(del) => (
            format!(
                "Request deletion of {} Nostr event(s) (NIP-09 kind:5)?",
                del.target_event_ids.len()
            ),
            format!(
                "This cannot be undone, and relays are not guaranteed to honor deletion requests.\n\
                     Target event(s): {}\nKind: {}\nRelays: {}\nReason: {}",
                del.target_event_ids.join(", "),
                del.target_kind
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "<unspecified>".to_string()),
                del.relays.join(", "),
                if del.reason.trim().is_empty() {
                    "<none>"
                } else {
                    del.reason.trim()
                }
            ),
            [DELETE_APPROVE_LABEL, DELETE_DECLINE_LABEL],
            "the operator declined the deletion request; nothing was signed",
        ),
        NostrSignOperation::Repost(repost) => (
            format!(
                "Repost Nostr event (NIP-18 kind:{})?",
                if repost.target_kind == hkask_nostr_signer::NOTE_KIND {
                    hkask_nostr_signer::REPOST_KIND
                } else {
                    hkask_nostr_signer::GENERIC_REPOST_KIND
                }
            ),
            format!(
                "Target event: {}\nTarget author: {}\nTarget kind: {}\nRelays: {}",
                repost.target_event_id_hex,
                repost.target_pubkey_hex,
                repost.target_kind,
                repost.relays.join(", ")
            ),
            [APPROVE_LABEL, DECLINE_LABEL],
            "the operator did not approve the repost; nothing was signed",
        ),
        NostrSignOperation::Follows(follows) => (
            format!(
                "Publish updated Nostr follow list ({} followed author(s), NIP-02 kind:3)?",
                follows.followed_pubkeys_hex.len()
            ),
            format!(
                "This replaces your kind:3 contact list across relays.\n\
                     Total followed pubkeys: {}\nRelays: {}",
                follows.followed_pubkeys_hex.len(),
                follows.relays.join(", ")
            ),
            [APPROVE_LABEL, DECLINE_LABEL],
            "the operator did not approve the follow list update; nothing was signed",
        ),
        NostrSignOperation::Article(article) => {
            let preview: String = article.content.chars().take(400).collect();
            (
                format!(
                    "Publish NIP-23 long-form article \"{}\" (kind:30023)?",
                    article.title
                ),
                format!(
                    "Slug (d tag): {}\nLength: {} chars\nRelays: {}\n\nPreview:\n{}",
                    article.slug,
                    article.content.chars().count(),
                    article.relays.join(", "),
                    preview,
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the article; nothing was signed",
            )
        }
        NostrSignOperation::Profile(profile) => {
            let mut lines = Vec::new();
            if let Some(v) = &profile.name {
                lines.push(format!("Name: {v}"));
            }
            if let Some(v) = &profile.display_name {
                lines.push(format!("Display name: {v}"));
            }
            if let Some(v) = &profile.about {
                lines.push(format!("About: {v}"));
            }
            if let Some(v) = &profile.nip05 {
                lines.push(format!("NIP-05: {v}"));
            }
            if let Some(v) = &profile.lud16 {
                lines.push(format!("Lightning Address (lud16): {v}"));
            }
            if let Some(v) = &profile.lud06 {
                lines.push(format!("Legacy LNURL (lud06): {v}"));
            }
            if let Some(v) = &profile.website {
                lines.push(format!("Website: {v}"));
            }
            if let Some(v) = &profile.picture {
                lines.push(format!("Picture: {v}"));
            }
            if let Some(v) = &profile.banner {
                lines.push(format!("Banner: {v}"));
            }
            lines.push(format!("Relays: {}", profile.relays.join(", ")));
            (
                "Publish updated Nostr profile metadata (NIP-01 kind:0)?".to_string(),
                format!(
                    "This replaces your kind:0 profile metadata across relays.\n{}",
                    lines.join("\n")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the profile update; nothing was signed",
            )
        }
        NostrSignOperation::Highlight(hl) => {
            let preview: String = hl.quoted_text.chars().take(400).collect();
            (
                "Publish NIP-84 highlight (kind:9802)?".to_string(),
                format!(
                    "Quoted text:\n{preview}\n\nComment: {}\nSource address: {}\nSource URL: {}\nRelays: {}",
                    hl.comment.as_deref().unwrap_or("<none>"),
                    hl.source_address.as_deref().unwrap_or("<none>"),
                    hl.source_url.as_deref().unwrap_or("<none>"),
                    hl.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the highlight; nothing was signed",
            )
        }
        NostrSignOperation::Nip34Git(git) => {
            let kind_label = match git.kind {
                hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND => {
                    "NIP-34 Repository Announcement (kind:30617)"
                }
                hkask_nostr_signer::GIT_REPO_STATE_KIND => "NIP-34 Repository State (kind:30618)",
                hkask_nostr_signer::GIT_PATCH_KIND => "NIP-34 Patch (kind:1617)",
                hkask_nostr_signer::GIT_PULL_REQUEST_KIND => "NIP-34 Pull Request (kind:1618)",
                hkask_nostr_signer::GIT_PULL_REQUEST_UPDATE_KIND => {
                    "NIP-34 Pull Request Update (kind:1619)"
                }
                hkask_nostr_signer::GIT_ISSUE_KIND => "NIP-34 Issue (kind:1621)",
                hkask_nostr_signer::GIT_STATUS_OPEN_KIND => "NIP-34 Status: Open (kind:1630)",
                hkask_nostr_signer::GIT_STATUS_APPLIED_KIND => "NIP-34 Status: Applied (kind:1631)",
                hkask_nostr_signer::GIT_STATUS_CLOSED_KIND => "NIP-34 Status: Closed (kind:1632)",
                hkask_nostr_signer::GIT_STATUS_DRAFT_KIND => "NIP-34 Status: Draft (kind:1633)",
                hkask_nostr_signer::GIT_SERVICE_LIST_KIND => "NIP-34 Git Service List (kind:10317)",
                _ => "NIP-34 Git Event",
            };
            let visibility_line = if git.visibility_escalation {
                "Visibility: PRIVATE -> PUBLIC ESCALATION"
            } else if git.visibility == "public" {
                "Visibility: PUBLIC"
            } else {
                "Visibility: PRIVATE (local/private relays only)"
            };
            let repo_id = git
                .tags
                .iter()
                .find_map(|t| (t.len() >= 2 && (t[0] == "d" || t[0] == "a")).then(|| t[1].as_str()))
                .unwrap_or("<unspecified>");
            (
                format!("Sign {kind_label}?"),
                format!(
                    "{visibility_line}\nRepository: {repo_id}\nRelays: {}\nTags: {} | Content bytes: {}",
                    git.relays.join(", "),
                    git.tags.len(),
                    git.content.len()
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the NIP-34 Git event; nothing was signed",
            )
        }
        NostrSignOperation::Nip100Kanban(kanban) => {
            let kind_label = if kanban.kind == hkask_nostr_signer::KANBAN_BOARD_KIND {
                "NIP-100 Kanban Board (kind:30301)"
            } else {
                "NIP-100 Kanban Card (kind:30302)"
            };
            let title = kanban
                .tags
                .iter()
                .find_map(|t| (t.len() >= 2 && t[0] == "title").then(|| t[1].as_str()))
                .unwrap_or("<untitled>");
            let tag_lines = kanban
                .tags
                .iter()
                .map(|tag| tag.join(" "))
                .collect::<Vec<_>>()
                .join("\n");
            (
                format!("Publish {kind_label} to Nostr?"),
                format!(
                    "Title: {title}\nRelays: {}\nTags:\n{}\nContent ({} bytes):\n{}\n\nNote: Published Nostr events are public and permanent on external relays.",
                    kanban.relays.join(", "),
                    tag_lines,
                    kanban.content.len(),
                    kanban.content
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the NIP-100 kanban publish; nothing was signed",
            )
        }
        NostrSignOperation::Won(won) => {
            let kind_label = match won.kind {
                hkask_nostr_signer::WON_CONDITION_KIND => "WoN Condition of Work (kind:39101)",
                hkask_nostr_signer::WON_OFFER_KIND => "WoN Offer of Work (kind:39102)",
                hkask_nostr_signer::WON_COMMIT_KIND => "WoN Commit (kind:4601)",
                hkask_nostr_signer::WON_SUBMISSION_KIND => "WoN Submission of Work (kind:39103)",
                hkask_nostr_signer::WON_RUBRIC_RESULT_KIND => "WoN Rubric Result (kind:4602)",
                hkask_nostr_signer::WON_ESCALATION_KIND => "WoN Escalation (kind:4603)",
                _ => "WoN event",
            };
            let d_tag = won
                .tags
                .iter()
                .find_map(|t| (t.len() >= 2 && t[0] == "d").then(|| t[1].as_str()))
                .unwrap_or("<unspecified>");
            (
                format!("Sign {kind_label}?"),
                format!(
                    "Identifier: {d_tag}\nRelays: {}\nTags: {} | Content bytes: {}\n\nNote: Published Nostr events are public and permanent on external relays.",
                    won.relays.join(", "),
                    won.tags.len(),
                    won.content.len()
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the WoN event; nothing was signed",
            )
        }
        NostrSignOperation::List(list) => match list.kind {
            hkask_nostr_signer::RELAY_LIST_KIND => (
                format!(
                    "Publish NIP-65 relay list ({} relay(s), kind:10002)?",
                    list.relay_urls.len()
                ),
                format!(
                    "NIP-65 relays:\n{}\n\nPublishing to relays: {}",
                    list.relay_urls.join("\n"),
                    list.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the NIP-65 relay list; nothing was signed",
            ),
            hkask_nostr_signer::DM_RELAYS_KIND => (
                format!(
                    "Publish NIP-17 DM inbox relay list ({} relay(s), kind:10050)?",
                    list.relay_urls.len()
                ),
                format!(
                    "DM inbox relays:\n{}\n\nPublishing to relays: {}",
                    list.relay_urls.join("\n"),
                    list.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the DM relay list; nothing was signed",
            ),
            hkask_nostr_signer::NUTZAP_INFO_KIND => (
                format!(
                    "Publish NIP-61 nutzap info ({} mint(s), {} relay(s), kind:10019)?",
                    list.mint_urls.len(),
                    list.relay_urls.len()
                ),
                format!(
                    "Mints: {}\nNutzap relays: {}\nP2PK pubkey: {}\nPublishing to relays: {}",
                    list.mint_urls.join(", "),
                    list.relay_urls.join(", "),
                    list.p2pk_pubkey_hex.as_deref().unwrap_or(""),
                    list.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the nutzap info update; nothing was signed",
            ),
            _ => {
                let label = if list.kind == hkask_nostr_signer::BOOKMARK_LIST_KIND {
                    "bookmark list (NIP-51 kind:10003)"
                } else {
                    "mute list (NIP-51 kind:10000)"
                };
                (
                    format!(
                        "Publish updated Nostr {label} ({} event(s), {} pubkey(s))?",
                        list.event_ids_hex.len(),
                        list.pubkeys_hex.len()
                    ),
                    format!(
                        "This replaces your {label} across relays.\nRelays: {}",
                        list.relays.join(", ")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the list update; nothing was signed",
                )
            }
        },
    }
}

/// Rebase a Blossom upload token's validity window onto `now_secs` at
/// post-approval signing time so human review latency on the native confirmation
/// dialog never consumes or expires the token's TTL before the upload starts.
fn rebase_blossom_window(mut operation: NostrSignOperation, now_secs: u64) -> NostrSignOperation {
    if let NostrSignOperation::BlossomUpload {
        created_at,
        expiration,
        ..
    } = &mut operation
    {
        let requested_ttl = expiration.saturating_sub(*created_at).max(300);
        let fresh_created_at = now_secs.saturating_sub(5);
        if fresh_created_at > *created_at {
            *created_at = fresh_created_at;
        }
        let min_expiration = created_at.saturating_add(requested_ttl);
        if *expiration < min_expiration {
            *expiration = min_expiration;
        }
    }
    operation
}

/// Read the two slots and sign `operation` on the background executor.
pub(crate) async fn sign_operation_after_approval(
    operation: NostrSignOperation,
    configured_npub: &str,
    approval_path: ApprovalPath,
    cx: &mut AsyncApp,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let operation = rebase_blossom_window(operation, now_secs);
    let provider: Arc<dyn CredentialsProvider> =
        cx.update(|cx| zed_credentials_provider::global(cx));
    let read = |url: &'static str| {
        let provider = provider.clone();
        let cx = cx.clone();
        async move {
            match provider.read_credentials(url, &cx).await {
                Ok(Some((_, bytes))) if !bytes.is_empty() => {
                    Ok(Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()))
                }
                Ok(_) => Err(refusal(
                    "NotConfigured",
                    "no Nostr key is saved; enter it on Settings > Kask > Nostr",
                )),
                Err(error) => Err(refusal(
                    "Unavailable",
                    format!("the keychain could not be read: {error}"),
                )),
            }
        }
    };
    let use_remote_bunker = cx.update(|cx| {
        cx.has_global::<settings::SettingsStore>()
            && KaskSettings::get_global(cx).nostr.use_remote_bunker
    });
    if use_remote_bunker {
        let bunker_uri = match provider
            .read_credentials(crate::NOSTR_BUNKER_URI_CREDENTIAL_URL, cx)
            .await
        {
            Ok(Some((_, bytes))) if !bytes.is_empty() => {
                Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned())
            }
            Ok(_) => {
                return Err(refusal(
                    "NotConfigured",
                    "use_remote_bunker is enabled, but no NIP-46 bunker URI is saved in keychain slot kask://credentials/nostr_bunker_uri",
                ));
            }
            Err(error) => {
                return Err(refusal(
                    "Unavailable",
                    format!("the keychain could not be read: {error}"),
                ));
            }
        };
        let pubkey_bytes = hkask_nostr_core::decode_npub(configured_npub.trim()).map_err(|_| {
            refusal(
                "InvalidArgument",
                "kask.nostr.npub must be a valid npub when use_remote_bunker is enabled",
            )
        })?;
        let pubkey_hex: String = pubkey_bytes.iter().map(|b| format!("{b:02x}")).collect();
        // Reuse hkask_nostr_signer's full validation & tag construction with a
        // throwaway ephemeral key, then send the exact validated unsigned payload
        // to the NIP-46 bunker and verify the returned signature & fields.
        let ephemeral = nostr_sdk::prelude::Keys::generate();
        let ephemeral_nsec = Zeroizing::new(
            nostr_sdk::prelude::ToBech32::to_bech32(ephemeral.secret_key()).map_err(|error| {
                refusal("Generation", format!("ephemeral nsec failed: {error}"))
            })?,
        );
        let ephemeral_key = hkask_nostr_signer::SecretKey::from_nsec(&ephemeral_nsec)
            .map_err(|error| refusal("Generation", format!("ephemeral key failed: {error}")))?;
        let template =
            sign_operation_with_key(&ephemeral_key, &operation, approval_path.disclosure())?;
        drop(ephemeral_key);
        let mut tags = template.tags().to_vec();
        let pow_bits = match &operation {
            NostrSignOperation::Note { pow_bits, .. } => *pow_bits,
            NostrSignOperation::Reply(reply) => reply.pow_bits,
            _ => None,
        };
        if let Some(bits) = pow_bits {
            tags.retain(|t| t.first().map(String::as_str) != Some("nonce"));
            let nonce_tag = hkask_nostr_core::mine_nip13_nonce(
                &pubkey_bytes,
                template.created_at(),
                template.kind(),
                &tags,
                template.content(),
                bits,
            )
            .ok_or_else(|| refusal("InvalidArgument", "failed to mine NIP-13 nonce"))?;
            tags.push(nonce_tag);
        }
        let approved = crate::nostr_bunker::UnsignedApprovedEvent {
            pubkey_hex,
            created_at: template.created_at(),
            kind: template.kind(),
            tags,
            content: template.content().to_string(),
        };
        let signed = gpui_tokio::Tokio::spawn(cx, async move {
            crate::nostr_bunker::sign_event_via_bunker(&bunker_uri, &approved).await
        })
        .await
        .map_err(|error| refusal("Unavailable", format!("bunker task failed: {error}")))?
        .map_err(|error| refusal("Unavailable", error))?;
        return serde_json::from_str(&signed.to_json()).map_err(|error| {
            refusal(
                "Json",
                format!("the bunker-signed event did not serialize: {error}"),
            )
        });
    }
    let ncryptsec = read(crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL).await?;
    let password = read(crate::NOSTR_PASSWORD_CREDENTIAL_URL).await?;
    let configured_npub = configured_npub.to_string();
    cx.background_executor()
        .spawn(async move {
            sign_operation_with_slots(
                &ncryptsec,
                &password,
                &configured_npub,
                &operation,
                approval_path,
            )
        })
        .await
}

fn read_local_relay_url() -> Option<String> {
    let path = hkask_types::agent_paths::resolve_under_data_dir(
        &hkask_ipc_wire::nostr_wire::local_relay_announcement_path(),
    );
    read_local_relay_url_at(&path)
}

fn read_local_relay_url_at(path: &std::path::Path) -> Option<String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(
                %err,
                path = %path.display(),
                "local Nostr relay announcement unreadable; skipping local relay"
            );
            return None;
        }
    };
    let announcement: hkask_ipc_wire::nostr_wire::LocalRelayAnnouncement =
        match serde_json::from_str(&raw) {
            Ok(announcement) => announcement,
            Err(err) => {
                tracing::warn!(
                    %err,
                    path = %path.display(),
                    "malformed local Nostr relay announcement; skipping local relay"
                );
                return None;
            }
        };
    let address = announcement.address.trim();
    if address.is_empty() {
        tracing::warn!(
            path = %path.display(),
            "local Nostr relay announcement has blank address; skipping local relay"
        );
        return None;
    }
    Some(address.to_string())
}

/// Structured evidence for one post-push NIP-34 publication attempt.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NostrGitPushReceipt {
    pub repo_address: hkask_git_nostr::RepositoryCoordinate,
    pub remote_name: String,
    pub event_id: String,
    pub accepted_relays: Vec<String>,
    pub failed_relays: Vec<String>,
}

/// Sign and publish a NIP-34 `kind: 30618` repository ref-state event after a
/// successful Git push when `kask.nostr.git.announce_state_on_push` is enabled.
///
/// Reuses `nostr_signing::handle` so every leak gate, visibility rule, and
/// mandatory native confirmation prompt applies identically to MCP tool calls.
pub fn announce_git_state_on_push(
    repo_address: hkask_git_nostr::RepositoryCoordinate,
    remote_name: String,
    head_branch: Option<String>,
    refs: Vec<(String, String)>,
    cx: &mut gpui::App,
) {
    let nostr = KaskSettings::get_global(cx).nostr.clone();
    if !nostr.git.announce_state_on_push {
        return;
    }
    let visibility = match nostr.git.default_visibility {
        crate::settings::NostrGitVisibility::Private => {
            hkask_git_nostr::ConnectionVisibility::Private
        }
        crate::settings::NostrGitVisibility::Public => {
            hkask_git_nostr::ConnectionVisibility::Public
        }
    };
    let visibility_str = match visibility {
        hkask_git_nostr::ConnectionVisibility::Private => "private".to_string(),
        hkask_git_nostr::ConnectionVisibility::Public => "public".to_string(),
    };
    let public_relays = if !nostr.git.public_relays.is_empty() {
        nostr.git.public_relays.clone()
    } else {
        nostr.seed_relays.clone()
    };
    let cfg = hkask_git_nostr::GitNostrConfig {
        local_relay_url: read_local_relay_url(),
        public_relays,
        private_relays: nostr.git.private_relays,
    };
    let repo_id = repo_address.repo_id().to_string();
    let unsigned = match hkask_git_nostr::build_repo_state(
        hkask_git_nostr::RepoStateInput {
            repo_id: repo_id.clone(),
            visibility,
            refs,
            head_branch,
            relays_override: Vec::new(),
        },
        &cfg,
    ) {
        Ok(ev) => ev,
        Err(err) => {
            tracing::warn!(%err, repo_id, "skipping NIP-34 kind:30618 announce on push");
            return;
        }
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let target_relays = unsigned.target_relays.clone();
    let wire = NostrGitNip34Wire {
        kind: unsigned.kind,
        created_at: now_secs,
        content: unsigned.content,
        tags: unsigned.tags,
        visibility: visibility_str,
        relays: target_relays.clone(),
        visibility_escalation: false,
    };

    cx.spawn(async move |cx| {
        let server_id = format!("editor-git-push-{}", uuid::Uuid::new_v4());
        let Some(grant) = crate::delegation_grants::grant_for_server(
            &server_id,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        ) else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        handle(
            NostrSignRequest {
                operation: NostrSignOperation::Nip34Git(wire),
                grant,
                calling_actor: None,
                reply: tx,
            },
            cx,
        )
        .await;
        crate::delegation_grants::revoke_delegation_grant(&server_id);

        let signed_json = match rx.await {
            Ok(Ok(val)) => val,
            Ok(Err(err)) => {
                tracing::info!(
                    code = %err.code,
                    message = %err.message,
                    repo_id,
                    "NIP-34 kind:30618 push announce not signed"
                );
                return;
            }
            Err(_) => return,
        };

        let event: nostr_sdk::prelude::Event = match serde_json::from_value(signed_json) {
            Ok(ev) => ev,
            Err(err) => {
                tracing::warn!(%err, repo_id, "signed NIP-34 kind:30618 failed to decode");
                return;
            }
        };

        if let Err(err) = gpui_tokio::Tokio::spawn(cx, async move {
            let client = nostr_sdk::prelude::Client::default();
                let mut added = 0usize;
                for relay in &target_relays {
                    if client.add_relay(relay.as_str()).await.is_ok() {
                        added += 1;
                    }
                }
                if added == 0 {
                    tracing::warn!(repo_id, "no usable relays to publish NIP-34 kind:30618");
                    return;
                }
                client.connect().await;
                match client.send_event(&event).await {
                    Ok(out) if out.success.is_empty() => {
                        tracing::warn!(
                            repo_address = %repo_address,
                            remote_name,
                            failed = out.failed.len(),
                            "no relay accepted NIP-34 kind:30618 on push"
                        );
                    }
                    Ok(out) => {
                        let mut accepted_relays: Vec<String> = out
                            .success
                            .keys()
                            .map(ToString::to_string)
                            .collect();
                        accepted_relays.sort();
                        let mut failed_relays: Vec<String> = out
                            .failed
                            .iter()
                            .map(|(relay, error)| format!("{relay}: {error}"))
                            .collect();
                        failed_relays.sort();
                        let receipt = NostrGitPushReceipt {
                            repo_address: repo_address.clone(),
                            remote_name: remote_name.clone(),
                            event_id: event.id.to_string(),
                            accepted_relays,
                            failed_relays,
                        };
                        match serde_json::to_string(&receipt) {
                            Ok(receipt) => {
                                tracing::info!(%receipt, "published NIP-34 kind:30618 ref-state on push");
                            }
                            Err(err) => {
                                tracing::warn!(%err, repo_address = %repo_address, "failed to serialize NIP-34 push receipt");
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(%err, repo_address = %repo_address, remote_name, "failed to publish NIP-34 kind:30618 on push");
                    }
                }
                client.disconnect().await;
            })
            .await
        {
            tracing::warn!(%err, "NIP-34 kind:30618 push announce task failed");
        }
    })
    .detach();
}

#[cfg(test)]
mod tests;
