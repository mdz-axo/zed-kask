#![forbid(unsafe_code)]
//! Secret Nostr operations: everything here reads, derives or uses the
//! identity key.
//!
//! A Nostr key cannot be rotated or recovered, so only the editor process may
//! depend on this crate. No MCP server links it; the server's side of the
//! protocol lives in `hkask-nostr-core`.
//!
//! What "wiped" means here: the buffers this crate owns (the decrypted key,
//! the derived symmetric key, the normalized password) are zeroed when they
//! are dropped. Temporaries inside the dependencies are outside its control.

mod nip49;
mod secret;
mod sign;

pub use nip49::{
    DecryptError, ENCRYPT_LOG_N, EncryptError, MAX_LOG_N, decrypt_ncryptsec, encrypt_nsec,
};
pub use secret::{NsecError, SecretKey};
pub use sign::{
    ARTICLE_KIND, ArticleDraft, BLOSSOM_AUTH_KIND, BOOKMARK_LIST_KIND, COMMENT_KIND, DELETION_KIND,
    DM_RELAYS_KIND, DelegationDisclosure, FOLLOWS_KIND, GENERIC_REPOST_KIND, GIT_ISSUE_KIND,
    GIT_PATCH_KIND, GIT_PULL_REQUEST_KIND, GIT_PULL_REQUEST_UPDATE_KIND,
    GIT_REPO_ANNOUNCEMENT_KIND, GIT_REPO_STATE_KIND, GIT_SERVICE_LIST_KIND,
    GIT_STATUS_APPLIED_KIND, GIT_STATUS_CLOSED_KIND, GIT_STATUS_DRAFT_KIND, GIT_STATUS_OPEN_KIND,
    HIGHLIGHT_KIND, HighlightDraft, ImetaAttachment, KANBAN_BOARD_KIND, KANBAN_CARD_KIND,
    MAX_ARTICLE_CHARS, MAX_BLOSSOM_SERVERS, MAX_DELETION_TARGETS, MAX_FOLLOWS, MAX_GIT_PATCH_BYTES,
    MAX_IMETA_ATTACHMENTS, MAX_KANBAN_CONTENT_BYTES, MAX_LIST_ITEMS, MAX_WON_CONTENT_BYTES,
    MUTE_LIST_KIND, NOTE_KIND, NUTZAP_INFO_KIND, NUTZAP_KIND, PROFILE_KIND, ProfileMetadata,
    QuoteTarget, REACTION_KIND, RELAY_LIST_KIND, REPOST_KIND, ReplyTarget, SignError,
    WON_COMMIT_KIND, WON_CONDITION_KIND, WON_ESCALATION_KIND, WON_OFFER_KIND,
    WON_RUBRIC_RESULT_KIND, WON_SUBMISSION_KIND, ZAP_REQUEST_KIND, sign_article,
    sign_blossom_upload_auth, sign_deletion, sign_dm_relays, sign_event, sign_follows,
    sign_highlight, sign_list_with_preserved, sign_nip34_git, sign_nip100_kanban,
    sign_note_with_imeta_quote_and_pow, sign_note_with_imeta_quote_pow_and_hashtags, sign_nutzap,
    sign_nutzap_info, sign_profile, sign_reaction, sign_relay_list, sign_reply_with_pow,
    sign_repost, sign_won_event, sign_zap_request,
};
