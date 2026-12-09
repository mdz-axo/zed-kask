//! Optional WoN admission policy (prototype, disabled by default).
//!
//! The relay is generic by default. This module implements the two optional
//! policies the WoN micro-NIP permits a relay to apply: structural
//! funding-proof admission for Commits and per-author Escalation rate limits.
//! It is not wired to operator settings; a `Gate` opts in with
//! `Gate::with_won_policy`. Retention independence is not a relay feature:
//! Commit validation uses the pinned or archival bytes, never relay history.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use nostr_sdk::prelude::*;
use serde::Serialize;
use serde_json::Value;

pub const KIND_WON_COMMIT: u16 = 4601;
pub const KIND_WON_ESCALATION: u16 = 4603;

/// Build a signed Escalation event for the admission/policy tests. Shared so
/// the two test modules cannot drift on the tag shape.
#[cfg(test)]
pub(crate) fn escalation(keys: &Keys, condition: &Event, commit: &Event, arbiter: &Keys) -> Event {
    EventBuilder::new(Kind::from_u16(KIND_WON_ESCALATION), "{}")
        .tags([
            Tag::parse(vec!["e".into(), condition.id.to_hex()]).expect("condition tag"),
            Tag::parse(vec!["e".into(), commit.id.to_hex()]).expect("commit tag"),
            Tag::parse(vec!["p".into(), arbiter.public_key().to_hex()]).expect("arbiter tag"),
        ])
        .finalize(keys)
        .expect("escalation event")
}

/// The optional WoN admission policy. Both fields are opt-in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WonAdmissionPolicy {
    /// Refuse Commit events whose content has no structural funding proof.
    pub require_commit_funding_proof: bool,
    /// Maximum admitted Escalations per author. 0 = unlimited.
    ///
    /// The count is keyed by author, not by Commit: commit ids are
    /// attacker-chosen, so a per-commit map would be unbounded. The relay
    /// allowlist bounds the author map, and one author's spam cannot suppress
    /// another party's alarm to the human arbiter.
    pub escalation_limit_per_author: usize,
}

/// WoN-specific admission counters, exposed for status/metrics surfaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct WonMetrics {
    pub commits_admitted: u64,
    pub commits_refused_funding: u64,
    pub escalations_admitted: u64,
    pub escalations_rate_limited: u64,
}

/// Structural funding-proof check for a Commit event.
///
/// This is deliberately not chain verification: a relay has no chain source.
/// It checks that the Commit carries the `2-of-3-presigned-v1` funding
/// descriptor the micro-NIP requires, with a 32-byte lowercase-hex reference
/// and an output index.
pub fn commit_has_funding_proof(event: &Event) -> bool {
    if event.kind.as_u16() != KIND_WON_COMMIT {
        return false;
    }
    let Ok(content) = serde_json::from_str::<Value>(&event.content) else {
        return false;
    };
    let funding = content.get("funding").unwrap_or(&Value::Null);
    funding.get("profile").and_then(Value::as_str) == Some("2-of-3-presigned-v1")
        && funding
            .get("ref")
            .and_then(Value::as_str)
            .is_some_and(is_lower_hex_32)
        && funding.get("output").and_then(Value::as_u64).is_some()
}

fn is_lower_hex_32(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Per-author admission counts for Escalations. The map is bounded by the
/// relay allowlist, so it cannot grow with attacker-chosen commit ids.
#[derive(Debug, Default)]
pub struct EscalationLimiter {
    counts: Mutex<BTreeMap<PublicKey, usize>>,
}

impl EscalationLimiter {
    /// Admit and count one Escalation, or refuse it when the author has
    /// reached `limit`. A limit of 0 is unlimited.
    pub fn check_and_count(&self, event: &Event, limit: usize) -> bool {
        if limit == 0 {
            return true;
        }
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(event.pubkey).or_insert(0);
        if *count >= limit {
            return false;
        }
        *count += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(byte: u8) -> Keys {
        Keys::new(SecretKey::from_slice(&[byte; 32]).expect("secret key"))
    }

    fn commit(keys: &Keys, content: String) -> Event {
        EventBuilder::new(Kind::from_u16(KIND_WON_COMMIT), content)
            .finalize(keys)
            .expect("commit event")
    }

    #[test]
    fn funding_proof_is_structural_and_required_only_when_enabled() {
        let author = keys(1);
        let bare = commit(&author, "{}".into());
        assert!(!commit_has_funding_proof(&bare));

        let funded = commit(
            &author,
            serde_json::json!({
                "funding": {
                    "profile": "2-of-3-presigned-v1",
                    "ref": "ab".repeat(32),
                    "output": 0
                }
            })
            .to_string(),
        );
        assert!(commit_has_funding_proof(&funded));

        let wrong_profile = commit(
            &author,
            serde_json::json!({
                "funding": {"profile": "other", "ref": "ab".repeat(32), "output": 0}
            })
            .to_string(),
        );
        assert!(!commit_has_funding_proof(&wrong_profile));
    }

    #[test]
    fn limiter_admits_the_first_escalation_per_author() {
        let limiter = EscalationLimiter::default();
        let author = keys(1);
        let other = keys(3);
        let condition = commit(&author, "condition".into());
        let commit_event = commit(&author, "commit".into());
        let arbiter = keys(2);
        let first = escalation(&author, &condition, &commit_event, &arbiter);
        let second = escalation(&author, &condition, &commit_event, &arbiter);
        let other_author = escalation(&other, &condition, &commit_event, &arbiter);

        assert!(limiter.check_and_count(&first, 1));
        assert!(!limiter.check_and_count(&second, 1));
        // Another party's alarm to the same arbiter is not suppressed by the
        // first author's spam.
        assert!(limiter.check_and_count(&other_author, 1));
    }
}
