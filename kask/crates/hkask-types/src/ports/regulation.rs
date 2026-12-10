#[derive(Debug, Clone)]
pub struct ConsolidationOutcome {
    pub deleted_count: usize,
    pub failed_count: usize,
    /// The pass was skipped because nothing can have changed since the
    /// last one (the hmems high-water rowid is unchanged) — hang-audit Pr4
    /// over F5: the no-op sweeps (0 rows deleted every observed tick) no
    /// longer pay the pass cost.
    pub skipped: bool,
    /// Low-confidence rows skipped because their entity is knowledge-layer
    /// (outside the auto-prunable episodic prefixes). Zero for a skipped
    /// pass; a positive count is the protected population the sweep left
    /// for operator-approved resolution.
    pub protected_count: usize,
}
