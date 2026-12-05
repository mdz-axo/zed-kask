//! Monotonic selection generation for async panel requests.
//!
//! A panel captures the generation before dispatching a request and applies
//! the response only if the generation is still current. This closes the
//! stale-response race where a slow response for a previous selection
//! overwrites the newly selected board/project/transcript.

/// A monotonic generation counter. `bump` on every selection change;
/// `is_current` on the captured value when the response arrives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequestGeneration(u64);

impl RequestGeneration {
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    /// Advance to the next generation and return it.
    pub fn bump(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }

    /// The current generation.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Whether `requested` is still the current generation.
    #[must_use]
    pub const fn is_current(self, requested: u64) -> bool {
        self.0 == requested
    }
}

#[cfg(test)]
mod tests {
    use super::RequestGeneration;

    #[test]
    fn a_response_is_current_only_until_the_next_bump() {
        let mut generation = RequestGeneration::new();
        let first = generation.get();
        assert!(generation.is_current(first));
        let second = generation.bump();
        assert_ne!(first, second);
        assert!(!generation.is_current(first));
        assert!(generation.is_current(second));
    }
}
