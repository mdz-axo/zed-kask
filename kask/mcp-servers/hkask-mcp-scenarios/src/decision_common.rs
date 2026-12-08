//! Shared machinery for the two decision-model call sites — EQM rationale
//! scoring (`eqm`) and MCDA weight/score elicitation (`mcda`). Both speak
//! the same Decisions-API dialect: calibrated per-level probability
//! distributions over a small integer scale. The argmax rule and the test
//! doubles live here, once (audit S-06), so the two modules cannot drift.

/// Map a decision answer to the most probable level — the argmax over the
/// calibrated per-level probabilities (the documented Jev score shape).
/// The wire keys probabilities by `level`; callers own any renumbering
/// into their own rubric scale. Never a fabricated value: a levelless or
/// non-finite answer reads `None`.
pub(crate) fn answer_level(answer: &hkask_ipc_wire::inference_ipc::DecisionAnswer) -> Option<u8> {
    if answer.level_probabilities.is_empty()
        || answer
            .level_probabilities
            .iter()
            .any(|e| !e.probability.is_finite() || e.probability < 0.0)
    {
        return None;
    }
    let best = answer.level_probabilities.iter().max_by(|a, b| {
        a.probability
            .total_cmp(&b.probability)
            .then_with(|| b.level.cmp(&a.level))
    })?;
    (best.probability > 0.0).then_some(best.level)
}

#[cfg(test)]
pub(crate) mod test_support {
    /// A port whose every call is unreachable — the refusal paths under
    /// test must never reach it (validation, the private guard and the
    /// unset-model resolution all precede any port call).
    pub(crate) struct RefusingPort;
    impl hkask_types::InferencePort for RefusingPort {
        fn generate<'a>(
            &'a self,
            _prompt: &str,
            _parameters: &hkask_types::template::LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> hkask_types::InferenceFuture<'a> {
            unreachable!("no port call may precede the refusal paths under test")
        }
    }

    /// The documented Jev score shape (research run b1f1663057722f5d):
    /// probabilities {0: 0.0, 1: 0.79, 2: 0.21} → the argmax level is 1.
    pub(crate) fn jev_fixture_answer() -> hkask_ipc_wire::inference_ipc::DecisionAnswer {
        hkask_ipc_wire::inference_ipc::DecisionAnswer {
            id: "severity".to_string(),
            score: 1.21,
            level_probabilities: vec![
                hkask_ipc_wire::inference_ipc::DecisionLevelProbability {
                    level: 0,
                    probability: 0.0,
                },
                hkask_ipc_wire::inference_ipc::DecisionLevelProbability {
                    level: 1,
                    probability: 0.79,
                },
                hkask_ipc_wire::inference_ipc::DecisionLevelProbability {
                    level: 2,
                    probability: 0.21,
                },
            ],
            confidence: 0.69,
        }
    }

    /// A levelless answer maps to missing, never a fabricated level.
    pub(crate) fn levelless_fixture_answer() -> hkask_ipc_wire::inference_ipc::DecisionAnswer {
        hkask_ipc_wire::inference_ipc::DecisionAnswer {
            id: "q".to_string(),
            score: 0.0,
            level_probabilities: Vec::new(),
            confidence: 0.0,
        }
    }
}
