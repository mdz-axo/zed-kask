//! Groce swarm testing masks (`SwarmMask`) with `proptest` shrinkable strategies.
//!
//! Grounded in Groce et al., "Swarm Testing" (ISSTA 2012, doi:10.1145/2338965.2336763) and
//! Blood's `pkg/verify/reach.blood`: disabling random subsets of actions or fault classes per
//! seed prevents mutually interfering operations from masking deep states, while encoding
//! `0 = off` / `1 = on` lets `proptest` shrink away every fault class unnecessary to reproduce
//! a failure.

use proptest::prelude::*;

/// Per-seed Groce swarm subset over up to 64 actions, features, or fault classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SwarmMask {
    bits: u64,
    count: u8,
}

impl SwarmMask {
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.bits
    }

    #[must_use]
    pub const fn count(self) -> u8 {
        self.count
    }

    #[must_use]
    pub const fn all(count: u8) -> Self {
        let n = if count > 64 { 64 } else { count };
        Self {
            bits: mask_of_width(n),
            count: n,
        }
    }

    #[must_use]
    pub const fn from_bits(bits: u64, count: u8) -> Self {
        let n = if count > 64 { 64 } else { count };
        Self {
            bits: bits & mask_of_width(n),
            count: n,
        }
    }

    #[must_use]
    pub const fn enabled(self, idx: u8) -> bool {
        idx < self.count && ((self.bits >> idx) & 1) != 0
    }

    #[must_use]
    pub const fn active_count(self) -> u32 {
        self.bits.count_ones()
    }
}

const fn mask_of_width(n: u8) -> u64 {
    if n == 0 {
        0
    } else if n >= 64 {
        u64::MAX
    } else {
        (1u64 << n) - 1
    }
}

/// Shrinkable `proptest` strategy for `count` optional fault classes (clamped to `0..=64`),
/// including the all-disabled healthy baseline (`bits == 0`). Because each fault is drawn as
/// `bool` (`false` shrinks before `true`), `proptest` automatically turns off every fault
/// unnecessary for a failure.
pub fn swarm_fault_mask_strategy(count: u8) -> impl Strategy<Value = SwarmMask> {
    let n = count.min(64) as usize;
    proptest::collection::vec(any::<bool>(), n..=n).prop_map(move |flags| {
        let mut bits = 0u64;
        for (i, on) in flags.into_iter().enumerate() {
            if on {
                bits |= 1u64 << i;
            }
        }
        SwarmMask::from_bits(bits, n as u8)
    })
}

/// Shrinkable `proptest` strategy for `count` features/actions (clamped to `0..=64`),
/// guaranteeing at least one enabled feature whenever `count > 0`.
pub fn swarm_feature_mask_strategy(count: u8) -> impl Strategy<Value = SwarmMask> {
    let n = count.min(64);
    let first_range = if n == 0 { 0..1u8 } else { 0..n };
    (first_range, swarm_fault_mask_strategy(n)).prop_map(move |(first, base)| {
        if n == 0 {
            SwarmMask::from_bits(0, 0)
        } else {
            SwarmMask::from_bits(base.bits() | (1u64 << first), n)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::test_runner::{Config, TestError, TestRunner};

    #[test]
    fn fault_mask_shrinks_to_single_minimal_fault_bit() {
        let mut runner = TestRunner::new(Config {
            cases: 64,
            ..Config::default()
        });
        // Planted bug triggers whenever fault bit 3 is enabled, regardless of other bits.
        let result = runner.run(&swarm_fault_mask_strategy(8), |mask| {
            prop_assert!(!mask.enabled(3), "planted fault 3 triggered");
            Ok(())
        });
        match result {
            Err(TestError::Fail(_, minimal)) => {
                assert_eq!(
                    minimal.bits(),
                    1u64 << 3,
                    "shrunk mask should isolate bit 3"
                );
                assert_eq!(minimal.active_count(), 1);
            }
            other => panic!("expected shrunk failure isolating bit 3, got {other:?}"),
        }
    }

    #[test]
    fn feature_mask_always_enables_at_least_one_feature() {
        let mut runner = TestRunner::new(Config {
            cases: 64,
            ..Config::default()
        });
        runner
            .run(&swarm_feature_mask_strategy(6), |mask| {
                prop_assert!(mask.active_count() >= 1);
                prop_assert_eq!(mask.count(), 6);
                Ok(())
            })
            .expect("feature mask must always have >=1 active bit");
    }
}
