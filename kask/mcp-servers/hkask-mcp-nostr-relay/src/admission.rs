//! The one admission rule for every path into the event store.
//!
//! Events reach the store two ways: a client publishes over the websocket,
//! or `nostr_relay_sync` fetches from a public relay. The SDK applies its
//! write policy and its kind blacklist only to the first path
//! (`LocalRelay::add_event` applies neither), so both paths call
//! [`Gate::admit`] here and nothing is stored that it refuses.

use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use nostr_sdk::prelude::*;
use serde::Serialize;

use crate::won_policy::{
    EscalationLimiter, KIND_WON_COMMIT, KIND_WON_ESCALATION, WonAdmissionPolicy, WonMetrics,
    commit_has_funding_proof,
};

/// Kinds that are never stored, whoever signed them.
///
/// The store is unencrypted on disk and readable by any local process, so it
/// holds public material only: gift wraps and the other direct-message kinds
/// (operator rulings 2026-11-12).
pub const REJECTED_KINDS: [Kind; 4] = [
    Kind::EncryptedDirectMessage,
    Kind::Seal,
    Kind::PrivateDirectMessage,
    Kind::GiftWrap,
];

/// The path an event arrived on, recorded with each decision.
pub const PATH_WEBSOCKET: &str = "websocket";
pub const PATH_SYNC: &str = "sync";

/// How many decisions the log keeps.
pub const DECISION_LOG_CAPACITY: usize = 200;

/// Maximum Unicode characters in one admitted event's `content` field.
/// Accommodates NIP-23 long-form articles (up to 64k chars) and NIP-34 patches
/// while bounding local LMDB storage against pathological payloads.
/// Advertised directly in NIP-11 `limitation.max_content_length`.
pub const MAX_EVENT_CONTENT_CHARS: usize = 131_072;

/// Maximum number of tags on one admitted event.
/// Accommodates NIP-02 follow lists (up to 2,000 entries) plus metadata tags.
/// Advertised directly in NIP-11 `limitation.max_event_tags`.
pub const MAX_EVENT_TAGS: usize = 2_500;

/// Minimum NIP-13 proof-of-work difficulty required for admitted events (0 = none).
/// Advertised directly in NIP-11 `limitation.min_pow_difficulty`.
pub const MIN_POW_DIFFICULTY: u8 = 0;

/// Maximum seconds into the future an event's `created_at` may sit (15 minutes).
/// Prevents future-dated events from pinning the top of newest-first queries.
/// Advertised directly in NIP-11 `limitation.created_at_upper_limit`.
pub const MAX_FUTURE_CREATED_AT_SECS: u64 = 900;

/// Why an event was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The event's kind is in [`REJECTED_KINDS`].
    KindNotAccepted(u16),
    /// The event's author is not on the operator's allowlist.
    AuthorNotAllowed,
    /// The event's `content` exceeds [`MAX_EVENT_CONTENT_CHARS`].
    ContentTooLong { len: usize, max: usize },
    /// The event's `tags` list exceeds [`MAX_EVENT_TAGS`].
    TooManyTags { count: usize, max: usize },
    /// The event's `created_at` is too far in the future.
    CreatedAtTooFarInFuture { created_at: u64, max_allowed: u64 },
    /// The event carries a NIP-40 `expiration` tag in the past.
    EventExpired,
    /// A WoN Commit lacks the structural funding proof the optional policy requires.
    WonFundingProofMissing,
    /// A WoN Escalation exceeded the optional per-(author, commit) limit.
    WonEscalationRateLimited { limit: usize },
}

impl Refusal {
    /// The text sent to a publishing client and written to the decision log.
    pub fn message(&self) -> String {
        match self {
            Refusal::KindNotAccepted(kind) => {
                format!("kind {kind} is not accepted by this relay")
            }
            Refusal::AuthorNotAllowed => "author is not on this relay's allowlist".to_string(),
            Refusal::ContentTooLong { len, max } => {
                format!("event content length {len} exceeds maximum {max} characters")
            }
            Refusal::TooManyTags { count, max } => {
                format!("event tag count {count} exceeds maximum {max} tags")
            }
            Refusal::CreatedAtTooFarInFuture {
                created_at,
                max_allowed,
            } => {
                format!(
                    "event created_at {created_at} exceeds maximum allowed timestamp {max_allowed}"
                )
            }
            Refusal::EventExpired => "event has expired (NIP-40)".to_string(),
            Refusal::WonFundingProofMissing => {
                "WoN Commit has no structural funding proof".to_string()
            }
            Refusal::WonEscalationRateLimited { limit } => {
                format!("WoN Escalation rate limit reached ({limit} per author and commit)")
            }
        }
    }
}

/// One recorded admission decision.
#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    /// Unix seconds when the decision was made, or null when the system
    /// clock could not say (a clock before 1970). Never a made-up zero.
    pub at: Option<u64>,
    /// `websocket` or `sync`.
    pub path: &'static str,
    pub event_id: String,
    pub author: String,
    pub kind: u16,
    /// `admitted`, or the refusal text.
    pub outcome: String,
}

/// The allowlist, the kind rule, and a bounded record of what they decided.
#[derive(Debug)]
pub struct Gate {
    authors: BTreeSet<PublicKey>,
    decisions: Mutex<VecDeque<Decision>>,
    admitted: AtomicU64,
    refused: AtomicU64,
    won_policy: Option<WonAdmissionPolicy>,
    escalation_limiter: EscalationLimiter,
    won_metrics: Mutex<WonMetrics>,
}

impl Gate {
    pub fn new(authors: BTreeSet<PublicKey>) -> Self {
        Self {
            authors,
            decisions: Mutex::new(VecDeque::with_capacity(DECISION_LOG_CAPACITY)),
            admitted: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            won_policy: None,
            escalation_limiter: EscalationLimiter::default(),
            won_metrics: Mutex::new(WonMetrics::default()),
        }
    }

    /// Opt into the optional WoN admission policy. The default `Gate::new`
    /// stays generic.
    pub fn with_won_policy(authors: BTreeSet<PublicKey>, won_policy: WonAdmissionPolicy) -> Self {
        Self {
            won_policy: Some(won_policy),
            ..Self::new(authors)
        }
    }

    /// WoN-specific admission counters (zero unless a policy is active).
    pub fn won_metrics(&self) -> WonMetrics {
        *self
            .won_metrics
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The authors whose events are admitted.
    pub fn authors(&self) -> &BTreeSet<PublicKey> {
        &self.authors
    }

    /// The rule itself, with no side effect. The kind rule is checked first,
    /// so a rejected kind is refused even from an allowlisted author.
    pub fn check(&self, event: &Event) -> Result<(), Refusal> {
        if REJECTED_KINDS.contains(&event.kind) {
            return Err(Refusal::KindNotAccepted(event.kind.as_u16()));
        }
        if !self.authors.contains(&event.pubkey) {
            return Err(Refusal::AuthorNotAllowed);
        }
        let content_chars = event.content.chars().count();
        if content_chars > MAX_EVENT_CONTENT_CHARS {
            return Err(Refusal::ContentTooLong {
                len: content_chars,
                max: MAX_EVENT_CONTENT_CHARS,
            });
        }
        let tag_count = event.tags.len();
        if tag_count > MAX_EVENT_TAGS {
            return Err(Refusal::TooManyTags {
                count: tag_count,
                max: MAX_EVENT_TAGS,
            });
        }
        if let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) {
            let now_secs = elapsed.as_secs();
            let max_allowed = now_secs.saturating_add(MAX_FUTURE_CREATED_AT_SECS);
            let created_at = event.created_at.as_secs();
            if created_at > max_allowed {
                return Err(Refusal::CreatedAtTooFarInFuture {
                    created_at,
                    max_allowed,
                });
            }
        }
        if event.is_expired() {
            return Err(Refusal::EventExpired);
        }
        if let Some(policy) = self.won_policy {
            if policy.require_commit_funding_proof
                && event.kind.as_u16() == KIND_WON_COMMIT
                && !commit_has_funding_proof(event)
            {
                return Err(Refusal::WonFundingProofMissing);
            }
        }
        Ok(())
    }

    /// Stateful WoN rate limit, applied only after the static rule passes.
    fn check_won_rate_limit(&self, event: &Event) -> Result<(), Refusal> {
        let Some(policy) = self.won_policy else {
            return Ok(());
        };
        if event.kind.as_u16() == KIND_WON_ESCALATION
            && policy.escalation_limit_per_author > 0
            && !self
                .escalation_limiter
                .check_and_count(event, policy.escalation_limit_per_author)
        {
            return Err(Refusal::WonEscalationRateLimited {
                limit: policy.escalation_limit_per_author,
            });
        }
        Ok(())
    }

    fn record_won_metrics(&self, event: &Event, result: &Result<(), Refusal>) {
        if self.won_policy.is_none() {
            return;
        }
        let mut metrics = self
            .won_metrics
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match event.kind.as_u16() {
            KIND_WON_COMMIT => match result {
                Ok(()) => metrics.commits_admitted += 1,
                Err(Refusal::WonFundingProofMissing) => metrics.commits_refused_funding += 1,
                Err(_) => {}
            },
            KIND_WON_ESCALATION => match result {
                Ok(()) => metrics.escalations_admitted += 1,
                Err(Refusal::WonEscalationRateLimited { .. }) => {
                    metrics.escalations_rate_limited += 1
                }
                Err(_) => {}
            },
            _ => {}
        }
    }

    /// Apply the rule and record the decision.
    pub fn admit(&self, path: &'static str, event: &Event) -> Result<(), Refusal> {
        let result = self
            .check(event)
            .and_then(|()| self.check_won_rate_limit(event));
        self.record_won_metrics(event, &result);
        let outcome = match &result {
            Ok(()) => {
                self.admitted.fetch_add(1, Ordering::Relaxed);
                "admitted".to_string()
            }
            Err(refusal) => {
                self.refused.fetch_add(1, Ordering::Relaxed);
                refusal.message()
            }
        };
        let decision = Decision {
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|elapsed| elapsed.as_secs()),
            path,
            event_id: event.id.to_hex(),
            author: event.pubkey.to_hex(),
            kind: event.kind.as_u16(),
            outcome,
        };
        let mut decisions = self
            .decisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if decisions.len() == DECISION_LOG_CAPACITY {
            decisions.pop_front();
        }
        decisions.push_back(decision);
        result
    }

    /// The most recent decisions, newest first.
    pub fn recent(&self, limit: usize) -> Vec<Decision> {
        let decisions = self
            .decisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        decisions.iter().rev().take(limit).cloned().collect()
    }

    /// Decisions since this process started: `(admitted, refused)`.
    pub fn totals(&self) -> (u64, u64) {
        (
            self.admitted.load(Ordering::Relaxed),
            self.refused.load(Ordering::Relaxed),
        )
    }
}

/// The websocket path's hook into [`Gate`].
#[derive(Debug)]
pub struct WebsocketPolicy(pub Arc<Gate>);

impl WritePolicy for WebsocketPolicy {
    fn admit_event<'a>(
        &'a self,
        event: &'a Event,
        _addr: &'a SocketAddr,
    ) -> Pin<Box<dyn Future<Output = WritePolicyResult> + Send + 'a>> {
        Box::pin(async move {
            match self.0.admit(PATH_WEBSOCKET, event) {
                Ok(()) => WritePolicyResult::Accept,
                Err(refusal) => {
                    let prefix = match refusal {
                        Refusal::ContentTooLong { .. }
                        | Refusal::TooManyTags { .. }
                        | Refusal::CreatedAtTooFarInFuture { .. }
                        | Refusal::EventExpired
                        | Refusal::WonFundingProofMissing => MachineReadablePrefix::Invalid,
                        Refusal::KindNotAccepted(_)
                        | Refusal::AuthorNotAllowed
                        | Refusal::WonEscalationRateLimited { .. } => {
                            MachineReadablePrefix::Blocked
                        }
                    };
                    WritePolicyResult::reject(prefix, refusal.message())
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(keys: &Keys, kind: Kind) -> Event {
        EventBuilder::new(kind, "text")
            .finalize(keys)
            .expect("event signs")
    }

    #[test]
    fn an_allowlisted_author_is_admitted_and_another_is_refused() {
        let allowed = Keys::generate();
        let stranger = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
        assert_eq!(gate.check(&note(&allowed, Kind::TextNote)), Ok(()));
        assert_eq!(
            gate.check(&note(&stranger, Kind::TextNote)),
            Err(Refusal::AuthorNotAllowed)
        );
    }

    #[test]
    fn every_rejected_kind_is_refused_even_from_an_allowlisted_author() {
        let allowed = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
        for kind in REJECTED_KINDS {
            assert_eq!(
                gate.check(&note(&allowed, kind)),
                Err(Refusal::KindNotAccepted(kind.as_u16())),
                "kind {} must be refused",
                kind.as_u16()
            );
        }
        assert!(REJECTED_KINDS.contains(&Kind::GiftWrap));
    }

    #[test]
    fn an_empty_allowlist_admits_nothing() {
        let gate = Gate::new(BTreeSet::new());
        assert_eq!(
            gate.check(&note(&Keys::generate(), Kind::TextNote)),
            Err(Refusal::AuthorNotAllowed)
        );
    }

    #[test]
    fn oversized_content_and_excessive_tags_are_refused_for_allowlisted_authors() {
        let allowed = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));

        let huge_content = "a".repeat(MAX_EVENT_CONTENT_CHARS + 1);
        let huge_event = EventBuilder::new(Kind::TextNote, huge_content)
            .finalize(&allowed)
            .expect("signs");
        assert_eq!(
            gate.check(&huge_event),
            Err(Refusal::ContentTooLong {
                len: MAX_EVENT_CONTENT_CHARS + 1,
                max: MAX_EVENT_CONTENT_CHARS,
            })
        );

        let too_many_tags: Vec<Tag> = (0..=MAX_EVENT_TAGS)
            .map(|i| Tag::hashtag(format!("t{i}")))
            .collect();
        let tag_heavy = EventBuilder::new(Kind::TextNote, "ok")
            .tags(too_many_tags)
            .finalize(&allowed)
            .expect("signs");
        assert_eq!(
            gate.check(&tag_heavy),
            Err(Refusal::TooManyTags {
                count: MAX_EVENT_TAGS + 1,
                max: MAX_EVENT_TAGS,
            })
        );
    }

    #[test]
    fn expired_nip40_and_far_future_events_are_refused() {
        let allowed = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_secs();

        // Far-future created_at exceeds MAX_FUTURE_CREATED_AT_SECS.
        let future_event = EventBuilder::new(Kind::TextNote, "from the future")
            .custom_created_at(Timestamp::from(now + MAX_FUTURE_CREATED_AT_SECS + 120))
            .finalize(&allowed)
            .expect("signs");
        assert!(matches!(
            gate.check(&future_event),
            Err(Refusal::CreatedAtTooFarInFuture { .. })
        ));

        // NIP-40 expiration in the past is refused.
        let expired = EventBuilder::new(Kind::TextNote, "ephemeral")
            .tag(Tag::expiration(Timestamp::from(now.saturating_sub(60))))
            .finalize(&allowed)
            .expect("signs");
        assert_eq!(gate.check(&expired), Err(Refusal::EventExpired));

        // NIP-40 expiration in the future is admitted.
        let active = EventBuilder::new(Kind::TextNote, "still valid")
            .tag(Tag::expiration(Timestamp::from(now + 3600)))
            .finalize(&allowed)
            .expect("signs");
        assert_eq!(gate.check(&active), Ok(()));
    }

    #[test]
    fn decisions_are_recorded_newest_first_and_bounded() {
        let allowed = Keys::generate();
        let stranger = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
        for _ in 0..DECISION_LOG_CAPACITY {
            let _ = gate.admit(PATH_SYNC, &note(&stranger, Kind::TextNote));
        }
        let last = note(&allowed, Kind::TextNote);
        assert_eq!(gate.admit(PATH_WEBSOCKET, &last), Ok(()));

        let recent = gate.recent(DECISION_LOG_CAPACITY + 50);
        assert_eq!(recent.len(), DECISION_LOG_CAPACITY, "the log is bounded");
        assert_eq!(recent[0].event_id, last.id.to_hex());
        assert_eq!(recent[0].outcome, "admitted");
        assert_eq!(recent[0].path, PATH_WEBSOCKET);
        assert_eq!(recent[1].outcome, Refusal::AuthorNotAllowed.message());
        assert_eq!(gate.totals(), (1, DECISION_LOG_CAPACITY as u64));
        assert!(
            recent[0].at.is_some_and(|at| at > 1_700_000_000),
            "a decision made now carries the clock's reading, {:?}",
            recent[0].at
        );
    }

    #[test]
    fn nip34_git_kinds_are_admitted_for_allowlisted_authors_and_refused_for_strangers() {
        let allowed = Keys::generate();
        let stranger = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
        let nip34_kinds: [u16; 11] = [
            30617, 30618, 1617, 1618, 1619, 1621, 1630, 1631, 1632, 1633, 10317,
        ];
        for raw in nip34_kinds {
            let kind = Kind::from(raw);
            assert_eq!(
                gate.check(&note(&allowed, kind)),
                Ok(()),
                "NIP-34 kind {raw} from an allowlisted author must be admitted"
            );
            assert_eq!(
                gate.check(&note(&stranger, kind)),
                Err(Refusal::AuthorNotAllowed),
                "NIP-34 kind {raw} from a non-allowlisted author must be refused"
            );
        }
    }

    #[test]
    fn nip100_kanban_kinds_are_admitted_for_allowlisted_authors_and_refused_for_strangers() {
        let allowed = Keys::generate();
        let stranger = Keys::generate();
        let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
        for raw in [30301u16, 30302, 1111] {
            let kind = Kind::from(raw);
            assert_eq!(
                gate.check(&note(&allowed, kind)),
                Ok(()),
                "NIP-100/NIP-22 kind {raw} from an allowlisted author must be admitted"
            );
            assert_eq!(
                gate.check(&note(&stranger, kind)),
                Err(Refusal::AuthorNotAllowed),
                "NIP-100/NIP-22 kind {raw} from a non-allowlisted author must be refused"
            );
        }
    }

    mod prop_tests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(32))]

            /// Admission-gate invariants across arbitrary generated events:
            /// 1. Rejected DM/GiftWrap kinds are ALWAYS refused with
            ///    `KindNotAccepted` even from allowlisted authors.
            /// 2. Non-allowlisted authors with safe kinds are ALWAYS refused
            ///    with `AuthorNotAllowed`.
            /// 3. Allowlisted authors with safe kinds and future timestamps
            ///    beyond `MAX_FUTURE_CREATED_AT_SECS` are ALWAYS refused with
            ///    `CreatedAtTooFarInFuture`.
            /// 4. Decision log never exceeds `DECISION_LOG_CAPACITY` and
            ///    `admitted + refused == total`.
            #[test]
            fn admission_gate_enforces_precedence_and_bounds_decision_log(
                specs in prop::collection::vec(
                    (
                        any::<bool>(),          // allowlisted author?
                        0u8..8,                 // kind bucket (0..4 rejected, 4..8 safe)
                        prop_oneof![
                            Just(0i64),         // now
                            1000i64..5000i64,   // too far in the future (>900s)
                        ],
                    ),
                    1..=24
                ),
            ) {
                let allowed = Keys::generate();
                let stranger = Keys::generate();
                let gate = Gate::new(BTreeSet::from([allowed.public_key()]));
                let safe_kinds = [Kind::TextNote, Kind::Metadata, Kind::from(1111u16), Kind::from(30301u16)];
                let now = Timestamp::now().as_secs();

                let mut exp_admitted = 0u64;
                let mut exp_refused = 0u64;

                for (is_allowed, kind_bucket, future_offset) in specs {
                    let signer = if is_allowed { &allowed } else { &stranger };
                    let (kind, is_rejected_kind) = if kind_bucket < 4 {
                        (REJECTED_KINDS[kind_bucket as usize], true)
                    } else {
                        (safe_kinds[(kind_bucket - 4) as usize], false)
                    };
                    let ts = Timestamp::from(now.saturating_add(future_offset as u64));
                    let event = EventBuilder::new(kind, "prop-test")
                        .custom_created_at(ts)
                        .finalize(signer)
                        .expect("signs event");

                    let decision = gate.admit(PATH_WEBSOCKET, &event);
                    if is_rejected_kind {
                        prop_assert_eq!(decision, Err(Refusal::KindNotAccepted(kind.as_u16())));
                        exp_refused += 1;
                    } else if !is_allowed {
                        prop_assert_eq!(decision, Err(Refusal::AuthorNotAllowed));
                        exp_refused += 1;
                    } else if future_offset > MAX_FUTURE_CREATED_AT_SECS as i64 {
                        prop_assert!(
                            matches!(decision, Err(Refusal::CreatedAtTooFarInFuture { .. })),
                            "expected CreatedAtTooFarInFuture, got {decision:?}"
                        );
                        exp_refused += 1;
                    } else {
                        prop_assert_eq!(decision, Ok(()));
                        exp_admitted += 1;
                    }
                }

                let (admitted, refused) = gate.totals();
                prop_assert_eq!(admitted, exp_admitted);
                prop_assert_eq!(refused, exp_refused);
                prop_assert!(gate.recent(DECISION_LOG_CAPACITY + 50).len() <= DECISION_LOG_CAPACITY);
            }
        }
    }

    fn won_commit(keys: &Keys, funded: bool) -> Event {
        let content = if funded {
            serde_json::json!({
                "funding": {
                    "profile": "2-of-3-presigned-v1",
                    "ref": "ab".repeat(32),
                    "output": 0
                }
            })
            .to_string()
        } else {
            "{}".to_string()
        };
        EventBuilder::new(Kind::from_u16(KIND_WON_COMMIT), content)
            .finalize(keys)
            .expect("commit signs")
    }

    fn won_escalation(keys: &Keys, condition: &Event, commit: &Event, arbiter: &Keys) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_WON_ESCALATION), "{}")
            .tags([
                Tag::parse(vec!["e".into(), condition.id.to_hex()]).expect("condition tag"),
                Tag::parse(vec!["e".into(), commit.id.to_hex()]).expect("commit tag"),
                Tag::parse(vec!["p".into(), arbiter.public_key().to_hex()]).expect("arbiter tag"),
            ])
            .finalize(keys)
            .expect("escalation signs")
    }

    #[test]
    fn generic_gate_admits_a_commit_without_funding_proof() {
        let author = Keys::generate();
        let gate = Gate::new(BTreeSet::from([author.public_key()]));
        assert_eq!(
            gate.admit(PATH_WEBSOCKET, &won_commit(&author, false)),
            Ok(())
        );
        assert_eq!(gate.won_metrics(), WonMetrics::default());
    }

    #[test]
    fn won_policy_requires_structural_funding_proof_for_commits() {
        let author = Keys::generate();
        let gate = Gate::with_won_policy(
            BTreeSet::from([author.public_key()]),
            WonAdmissionPolicy {
                require_commit_funding_proof: true,
                escalation_limit_per_author: 0,
            },
        );
        assert_eq!(
            gate.admit(PATH_WEBSOCKET, &won_commit(&author, false)),
            Err(Refusal::WonFundingProofMissing)
        );
        assert_eq!(
            gate.admit(PATH_WEBSOCKET, &won_commit(&author, true)),
            Ok(())
        );
        let metrics = gate.won_metrics();
        assert_eq!(metrics.commits_refused_funding, 1);
        assert_eq!(metrics.commits_admitted, 1);
    }

    #[test]
    fn won_rate_limit_never_suppresses_another_partys_alarm_to_the_arbiter() {
        let alice = Keys::generate();
        let bob = Keys::generate();
        let arbiter = Keys::generate();
        let gate = Gate::with_won_policy(
            BTreeSet::from([alice.public_key(), bob.public_key()]),
            WonAdmissionPolicy {
                require_commit_funding_proof: false,
                escalation_limit_per_author: 1,
            },
        );
        let condition = won_commit(&alice, true);
        let commit = won_commit(&alice, true);
        let alice_first = won_escalation(&alice, &condition, &commit, &arbiter);
        let alice_second = won_escalation(&alice, &condition, &commit, &arbiter);
        let bob_first = won_escalation(&bob, &condition, &commit, &arbiter);

        assert_eq!(gate.admit(PATH_WEBSOCKET, &alice_first), Ok(()));
        assert_eq!(
            gate.admit(PATH_WEBSOCKET, &alice_second),
            Err(Refusal::WonEscalationRateLimited { limit: 1 })
        );
        // Bob's independent alarm to the same human arbiter is not suppressed
        // by Alice's spam.
        assert_eq!(gate.admit(PATH_WEBSOCKET, &bob_first), Ok(()));
        assert!(
            bob_first.tags.iter().any(|tag| tag.len() >= 2
                && tag[0] == "p"
                && tag[1] == arbiter.public_key().to_hex()),
            "the admitted escalation addresses the human arbiter"
        );
        let metrics = gate.won_metrics();
        assert_eq!(metrics.escalations_admitted, 2);
        assert_eq!(metrics.escalations_rate_limited, 1);
    }
}
