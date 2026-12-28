//! Zero-ambient-state Antithesis-style reachability assertions.
//!
//! Grounded in Antithesis's `always` / `sometimes` / `reachable` / `unreachable` assertion
//! catalog and Blood's `pkg/verify/reach.blood`. Pre-declaring required sites with
//! [`ReachTracker::expect`] prevents vacuous passes when a recovery branch or invariant is
//! never reached across a randomized campaign.

use std::collections::HashMap;
use std::fmt;

/// Contract a named reachability site enforces across a test campaign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachKind {
    /// Fails immediately if ever false, AND fails at campaign end if never evaluated.
    Always,
    /// Fails immediately if ever false; passes if never reached.
    AlwaysOrUnreachable,
    /// Never fails mid-trial; fails at campaign end unless true at least once.
    Sometimes,
    /// Never fails mid-trial; fails at campaign end unless reached at least once.
    Reachable,
    /// Fails immediately if ever reached.
    Unreachable,
}

impl ReachKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::AlwaysOrUnreachable => "always_or_unreachable",
            Self::Sometimes => "sometimes",
            Self::Reachable => "reachable",
            Self::Unreachable => "unreachable",
        }
    }
}

impl fmt::Display for ReachKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// When a [`ReachFailure::Contract`] fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachBreach {
    Immediate,
    EndOfRun,
}

/// Accumulated observations for one named reachability site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachSite {
    pub name: String,
    pub kind: ReachKind,
    pub hits: u64,
    pub true_hits: u64,
}

impl ReachSite {
    #[must_use]
    pub const fn false_hits(&self) -> u64 {
        self.hits - self.true_hits
    }
}

/// One violated reachability contract or tracker-configuration mismatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachFailure {
    Contract {
        name: String,
        kind: ReachKind,
        detail: String,
        breach: ReachBreach,
    },
    Mismatch {
        name: String,
        detail: String,
    },
}

impl ReachFailure {
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Contract { detail, .. } | Self::Mismatch { detail, .. } => detail,
        }
    }
}

impl fmt::Display for ReachFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.detail())
    }
}

/// Zero-ambient-state tracker of reachability sites across a run or campaign.
/// Per-trial trackers merge into a campaign tracker via [`ReachTracker::merge`].
#[derive(Debug, Clone, Default)]
pub struct ReachTracker {
    sites: Vec<ReachSite>,
    site_ix: HashMap<String, usize>,
    first_failure: Option<ReachFailure>,
    mismatches: Vec<ReachFailure>,
}

impl ReachTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn sites_len(&self) -> usize {
        self.sites.len()
    }

    /// Pre-declare a reachability contract so [`Self::check_all`] catches vacuous passes
    /// even if no trial ever enters the branch recording `name`.
    pub fn expect(&mut self, kind: ReachKind, name: &str) {
        let _ = self.ensure_site(name, kind);
    }

    /// Record an `Always` check: fails immediately when `cond` is false, and requires at
    /// least one evaluation at [`Self::check_all`]. Returns `cond`.
    pub fn always(&mut self, name: &str, cond: bool) -> bool {
        self.record_always(name, ReachKind::Always, cond)
    }

    /// Record an `AlwaysOrUnreachable` check: fails immediately when `cond` is false, passes
    /// if never evaluated. Returns `cond`.
    pub fn always_or_unreachable(&mut self, name: &str, cond: bool) -> bool {
        self.record_always(name, ReachKind::AlwaysOrUnreachable, cond)
    }

    /// Record a `Sometimes` observation: fails at campaign end unless `cond` was true at
    /// least once. Returns `cond`.
    pub fn sometimes(&mut self, name: &str, cond: bool) -> bool {
        if let Some(idx) = self.ensure_site(name, ReachKind::Sometimes) {
            self.add_site_counts(idx, 1, u64::from(cond));
        }
        cond
    }

    /// Mark a `Reachable` checkpoint as reached.
    pub fn reachable(&mut self, name: &str) {
        if let Some(idx) = self.ensure_site(name, ReachKind::Reachable) {
            self.add_site_counts(idx, 1, 1);
        }
    }

    /// Mark an `Unreachable` checkpoint: fails immediately because execution reached it.
    pub fn unreachable(&mut self, name: &str) {
        if let Some(idx) = self.ensure_site(name, ReachKind::Unreachable) {
            let (hits, _) = self.add_site_counts(idx, 1, 0);
            self.note_immediate(ReachFailure::Contract {
                name: name.to_string(),
                kind: ReachKind::Unreachable,
                detail: format!("unreachable '{name}' was reached ({hits} time(s))"),
                breach: ReachBreach::Immediate,
            });
        }
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        self.first_failure.is_some()
    }

    #[must_use]
    pub fn site(&self, name: &str) -> Option<&ReachSite> {
        self.site_ix.get(name).map(|&idx| &self.sites[idx])
    }

    /// Merge all observations from a per-trial tracker `src` into this campaign tracker.
    pub fn merge(&mut self, src: &Self) {
        if self.first_failure.is_none() {
            self.first_failure.clone_from(&src.first_failure);
        }
        for mismatch in &src.mismatches {
            self.note_mismatch(mismatch.clone());
        }
        for site in &src.sites {
            if let Some(idx) = self.ensure_site(&site.name, site.kind) {
                self.add_site_counts(idx, site.hits, site.true_hits);
            }
        }
    }

    /// Evaluate every site's contract, returning all violated sites in registration order.
    #[must_use]
    pub fn check_all(&self) -> Vec<ReachFailure> {
        let mut out = self.mismatches.clone();
        for site in &self.sites {
            match site.kind {
                ReachKind::Always => {
                    let false_hits = site.false_hits();
                    if false_hits > 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Always,
                            detail: format!(
                                "always '{}' failed {false_hits}/{} times",
                                site.name, site.hits
                            ),
                            breach: ReachBreach::Immediate,
                        });
                    } else if site.hits == 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Always,
                            detail: format!(
                                "always '{}' was never evaluated (vacuous pass prevented)",
                                site.name
                            ),
                            breach: ReachBreach::EndOfRun,
                        });
                    }
                }
                ReachKind::AlwaysOrUnreachable => {
                    let false_hits = site.false_hits();
                    if false_hits > 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::AlwaysOrUnreachable,
                            detail: format!(
                                "always_or_unreachable '{}' failed {false_hits}/{} times",
                                site.name, site.hits
                            ),
                            breach: ReachBreach::Immediate,
                        });
                    }
                }
                ReachKind::Sometimes => {
                    if site.hits == 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Sometimes,
                            detail: format!(
                                "sometimes '{}' was never evaluated across the campaign",
                                site.name
                            ),
                            breach: ReachBreach::EndOfRun,
                        });
                    } else if site.true_hits == 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Sometimes,
                            detail: format!(
                                "sometimes '{}' was never true across {} evaluation(s)",
                                site.name, site.hits
                            ),
                            breach: ReachBreach::EndOfRun,
                        });
                    }
                }
                ReachKind::Reachable => {
                    if site.hits == 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Reachable,
                            detail: format!(
                                "reachable '{}' was never reached across the campaign",
                                site.name
                            ),
                            breach: ReachBreach::EndOfRun,
                        });
                    }
                }
                ReachKind::Unreachable => {
                    if site.hits > 0 {
                        out.push(ReachFailure::Contract {
                            name: site.name.clone(),
                            kind: ReachKind::Unreachable,
                            detail: format!(
                                "unreachable '{}' was reached {} time(s)",
                                site.name, site.hits
                            ),
                            breach: ReachBreach::Immediate,
                        });
                    }
                }
            }
        }
        out
    }

    /// Asserting shell over [`Self::check_all`].
    pub fn assert_all(&self) {
        let failures = self.check_all();
        if !failures.is_empty() {
            let joined = failures
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n  - ");
            panic!("reachability assertions failed:\n  - {joined}");
        }
    }

    fn note_immediate(&mut self, failure: ReachFailure) {
        if self.first_failure.is_none() {
            self.first_failure = Some(failure);
        }
    }

    fn note_mismatch(&mut self, mismatch: ReachFailure) {
        if !self.mismatches.contains(&mismatch) {
            if self.first_failure.is_none() {
                self.first_failure = Some(mismatch.clone());
            }
            self.mismatches.push(mismatch);
        } else {
            self.note_immediate(mismatch);
        }
    }

    fn ensure_site(&mut self, name: &str, kind: ReachKind) -> Option<usize> {
        if let Some(&idx) = self.site_ix.get(name) {
            let prev = self.sites[idx].kind;
            if prev != kind {
                self.note_mismatch(ReachFailure::Mismatch {
                    name: name.to_string(),
                    detail: format!("reach site '{name}' declared as {prev} then used as {kind}"),
                });
                None
            } else {
                Some(idx)
            }
        } else {
            let idx = self.sites.len();
            self.site_ix.insert(name.to_string(), idx);
            self.sites.push(ReachSite {
                name: name.to_string(),
                kind,
                hits: 0,
                true_hits: 0,
            });
            Some(idx)
        }
    }

    /// Saturating accumulator that preserves `true_hits <= hits - 1` whenever any false
    /// observation has been recorded, so `u64::MAX` saturation can never mask a failure.
    fn add_site_counts(&mut self, idx: usize, add_hits: u64, add_true: u64) -> (u64, u64) {
        let prev_hits = self.sites[idx].hits;
        let prev_true = self.sites[idx].true_hits;
        let had_false = prev_hits > prev_true || add_hits > add_true;
        let new_hits = prev_hits.saturating_add(add_hits);
        let raw_true = prev_true.saturating_add(add_true);
        let new_true = if had_false && raw_true >= new_hits && new_hits > 0 {
            new_hits - 1
        } else {
            raw_true.min(new_hits)
        };
        self.sites[idx].hits = new_hits;
        self.sites[idx].true_hits = new_true;
        (new_hits, new_true)
    }

    fn record_always(&mut self, name: &str, kind: ReachKind, cond: bool) -> bool {
        if let Some(idx) = self.ensure_site(name, kind) {
            let (hits, true_hits) = self.add_site_counts(idx, 1, u64::from(cond));
            if !cond {
                let false_hits = hits - true_hits;
                self.note_immediate(ReachFailure::Contract {
                    name: name.to_string(),
                    kind,
                    detail: format!(
                        "{kind} '{name}' failed (true={true_hits}, false={false_hits})"
                    ),
                    breach: ReachBreach::Immediate,
                });
            }
        }
        cond
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expect_catches_vacuous_always_and_sometimes() {
        let mut rt = ReachTracker::new();
        rt.expect(ReachKind::Always, "spend_cap_holds");
        rt.expect(ReachKind::Sometimes, "recovery_triggered");
        rt.expect(ReachKind::Reachable, "melt_settled");
        let failures = rt.check_all();
        assert_eq!(failures.len(), 3);
        assert!(failures[0].detail().contains("vacuous pass prevented"));
        assert!(failures[1].detail().contains("never evaluated"));
        assert!(failures[2].detail().contains("never reached"));
    }

    #[test]
    fn merge_combines_trial_observations() {
        let mut campaign = ReachTracker::new();
        campaign.expect(ReachKind::Always, "no_double_spend");
        campaign.expect(ReachKind::Sometimes, "retry_recovered");

        let mut trial1 = ReachTracker::new();
        trial1.always("no_double_spend", true);
        trial1.sometimes("retry_recovered", false);

        let mut trial2 = ReachTracker::new();
        trial2.always("no_double_spend", true);
        trial2.sometimes("retry_recovered", true);

        campaign.merge(&trial1);
        campaign.merge(&trial2);
        campaign.assert_all();
        let site = campaign.site("retry_recovered").unwrap();
        assert_eq!(site.hits, 2);
        assert_eq!(site.true_hits, 1);
    }

    #[test]
    fn saturating_counts_preserve_false_observation() {
        let mut rt = ReachTracker::new();
        let idx = rt.ensure_site("cap", ReachKind::Always).unwrap();
        rt.add_site_counts(idx, u64::MAX, u64::MAX - 1);
        rt.add_site_counts(idx, 10, 10);
        let site = rt.site("cap").unwrap();
        assert_eq!(site.false_hits(), 1);
        assert_eq!(rt.check_all().len(), 1);
    }

    #[test]
    fn kind_mismatch_is_recorded() {
        let mut rt = ReachTracker::new();
        rt.expect(ReachKind::Always, "dup");
        rt.sometimes("dup", true);
        assert!(rt.failed());
        assert!(matches!(rt.check_all()[0], ReachFailure::Mismatch { .. }));
    }
}
