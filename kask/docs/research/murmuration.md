# Endogenous Weight Dynamics
## A research program for structured, experience-driven model evolution

**Status:** research proposal; no experiments have been run.  
**Companion artifacts:** [`semantic-map.md`](./semantic-map.md), [`math-pattern-inventory.md`](./math-pattern-inventory.md), and [`endogenous-update.md`](./endogenous-update.md).

### Abstract

Deployed large language models adapt through context, memory, and external retrieval while their parameters normally remain fixed between externally managed training runs. This paper proposes a research program for **endogenous weight dynamics**: a persistent, experience-driven update law that changes a model's parameters while preserving a coherent semantic state. The program uses the murmuration of birds and fish as a source of hypotheses about local interaction, collective order, information propagation, and topological neighborhoods—not as evidence that neural networks already flock. We distinguish forward-pass, training, and edit-time dynamics; map candidate mathematics from collective motion, interacting-particle systems, continual learning, belief revision, and information geometry; and formalize a **minimal-change semantic update** with explicit observation, consequence, and protected-behavior constraints. The proposed methodology proceeds from state and invariant specification through sequential-write instrumentation, candidate update laws, and finally tests for collective dynamical signatures. Success requires both an engineering result—new information is acquired without unlicensed drift—and a scientific result—an update law predicts held-out trajectories better than generic linear, low-rank, gradient-flow, and critical alternatives. The goal is not to make weights resemble a flock, but to discover structured update dynamics whose collective behavior can be measured, falsified, and governed.

## 1. The problem: from frozen states to autonomous trajectories

A fixed-weight language model is not computationally static. Its activations evolve across layers, and in-context learning can adapt behavior without changing parameters. What is fixed is the **durable learning state**.

A sequence of externally trained versions is not automatically a trajectory either. Versions 1.0, 1.1, and 2.0 are frames of one evolving system only if we can establish a common state space, correspondence across versions, and a transition law. Otherwise they are separate artifacts.

The missing design element is therefore an **endogenous, persistent, experience-driven update law**:
\[
\theta_{t+1}=U(\theta_t,o_t,B_t),
\]
where \(\theta_t\) is the parameter state, \(o_t\) an observation or experience, and \(B_t\) the system's belief/provenance state. The law must specify not only how change occurs, but also what must remain viable.

We call the resulting target **semantic homeostasis**: essential capabilities, commitments, and values remain within viable bounds while representations and parameters change. This follows the cybernetic meaning of homeostasis—regulation of essential variables, not immobility—and the methodological lesson of structural biology: solve state before flow, then explain how the state ensemble changes.

## 2. A map of the idea space

The research program occupies the intersection of five literatures.

| Domain | Relevant mathematics | Contribution to the program | Boundary |
|---|---|---|---|
| Collective motion | Vicsek alignment; graph-Laplacian consensus; Toner–Tu hydrodynamics; scale-free correlations; inertial spin waves | Candidate order parameters, interaction graphs, response fronts, and scaling tests | No evidence that LLM weights satisfy the required symmetries, conservation laws, or self-propulsion |
| Neural collective behavior | Ring-attractor allocentric flocking; global/local order; synchronization and fission–fusion | A concrete neural mechanism for collective behavior without an explicit alignment rule | Demonstrated in animal-agent models, not in LLM parameter dynamics |
| Transformer and training dynamics | Self-attention as interacting particles; mean-field training; Wasserstein gradient flow; neural tangent kernels | Exact shared formalisms for some forward-pass and training regimes | “Interacting particles” is a broad genus, not evidence for flocking |
| Continual learning and model editing | EWC, GEM, fast/slow learning, rank-one edits, sequential fact writing | Practical mechanisms for protected updates and benchmarks for forgetting/plasticity | No general guarantee of semantic or logical consistency |
| Belief and information theory | AGM/Katsuno–Mendelsohn minimal change; Bayesian conditioning; KL/Fisher geometry; free-energy dynamics | Semantics for “change only what the evidence requires” and metrics for minimal change | Belief-state semantics do not automatically transfer to neural weights |

Three distinctions keep the map navigable:

1. **Three clocks.** Forward-pass dynamics, training dynamics, and edit-time response are different systems. Evidence on one clock cannot be transferred silently to another.
2. **Three kinds of vectors.** Embedding rows are learned coordinates; hidden activations are contextual states; weight matrices are operators. A token activation may resemble a bird's heading; a weight matrix is closer to a coupling.
3. **Three claim strengths.** Visual resemblance, shared mathematical formalism, and shared universality class are different. Current evidence supports the first and, in restricted settings, the second—not the third.

## 3. The design target: a minimal-change semantic update

Let \(p_\theta(y\mid x)\) be the model's predictive distribution, \(o\) an observation with provenance and trust status, \(\mathcal R(o)\) the consequences licensed by \(o\), and \(\mathcal P\) a protected behavior set. The proposed update schema is
\[
\theta_{t+1}\in\arg\min_\theta\;d_{\mathcal I}(\theta,\theta_t)
\]
subject to
\[
\operatorname{Accept}_o(\theta)=1,\qquad
\operatorname{Consistent}_{\mathcal R(o)}(\theta)=1,\qquad
p_\theta(\cdot\mid x)=p_{\theta_t}(\cdot\mid x)\quad\forall x\in\mathcal P .
\]

Here \(d_{\mathcal I}\) may be a Fisher/parameter metric, a predictive KL divergence on a declared input distribution, or a combination. If exact protection is infeasible, it can be replaced by a pre-registered bounded-drift constraint.

The schema exposes four requirements that a weight-editing rule must not hide:

- **Observation versus intervention.** Seeing \(X=x\) updates beliefs about causes and effects; doing \(do(X=x)\) replaces a mechanism. These are different updates.
- **Consequence closure.** “Nothing else changed” cannot include behaviors that must change as logical consequences of the new information. It means no *unlicensed* change.
- **Metric and gauge.** Many parameter configurations implement the same function. A minimal-change metric or function-preserving gauge is required to choose among them.
- **Trust and conflict.** A believed observation, a verified observation, and an adversarial instruction must not have equal update authority.

A practical architecture is **fast/slow**: a fast state absorbs immediate experience, while a slow parameter update is proposed only after consolidation criteria are met. This separates reversible adaptation from durable learning and makes the update governable.

```mermaid
flowchart TD
    A[Experience or observation] --> B[Fast state and provenance]
    B --> C{Trusted and consolidation-worthy?}
    C -- No --> D[Retain fast state or discard]
    C -- Yes --> E[Candidate slow update]
    E --> F[Protected-set and consequence checks]
    F -- Fail --> G[Reject, revise, or roll back]
    F -- Pass --> H[Consolidate and record]
    H --> I[Measure retention, plasticity, and response]
```

## 4. Research methodology

### Phase 1 — Specify state, invariants, and semantics

1. Choose a bounded domain in which new facts and their consequences can be generated and checked.
2. Define the **semantic state** as a distribution over behaviors or beliefs, not as raw weights alone.
3. Define the protected set \(\mathcal P\), the consequence relation \(\mathcal R\), the observation model, and the trust/provenance policy.
4. Specify the candidate metrics \(d_{\mathcal I}\) and the function-preserving symmetries that must be quotiented out or aligned.

**Deliverable:** a versioned state-and-invariant specification. No mechanism is implemented before this exists.

### Phase 2 — Instrument sequential learning

1. Use a small open-weight model with accessible activations and checkpoints; replicate on a second model family if the first result is promising.
2. Adopt a sequential fact-writing protocol with invented facts, one write at a time, following the logic of O'Neill et al. (2026). Include both repeated and varied later-write data.
3. Measure:
   - acquisition and flexible use of the new fact;
   - retention of earlier facts and protected capabilities;
   - logical ripple on related and matched-control facts;
   - forward/backward transfer and plasticity;
   - calibration and provenance-sensitive acceptance;
   - predictive KL, Fisher/Jacobian coupling, and spectral change.
4. Include SFT, parameter-efficient updates, distillation, direct editing, and fast/slow baselines as candidates for the pre-registered comparison. Efficacy comparisons will be designed and resolved through the project's experimentation MCP and the `experimental-design` / `hypothesis-testing` lifecycle, not an ad-hoc harness.

**Deliverable:** a reproducible baseline and a failure map showing where each mechanism violates the invariants.

### Phase 3 — Compare candidate update laws

Three families will be compared under the same state-and-invariant specification:

- **Protected optimization:** EWC/GEM-like penalties and projections, generalized to semantic and logical constraints.
- **Information-geometric/free-energy updates:** natural-gradient or stochastic flows with explicit KL/Fisher geometry and a declared noise model.
- **Collective/topological updates:** updates whose interaction graph is independently specified from Fisher blocks, Jacobian influence, or a topological \(k\)-nearest-neighbor relation.

The comparison is not “which looks most like a flock?” It is which law best satisfies the new evidence while minimizing unlicensed drift and preserving plasticity.

**Deliverable:** a versioned DesignSpec and FindingsSpec with pre-registered stopping, falsifiers, and held-out evaluations.

### Phase 4 — Test for collective dynamical signatures

Only after an update law exists do we ask whether its collective modes are flock-like.

1. **State:** measure update directions, natural-gradient directions, or predictive-distribution changes.
2. **Graph:** compare metric neighborhoods with topological \(k\)-neighbor graphs; Parisi's starling result makes the topological alternative scientifically motivated.
3. **Order:** measure global/local alignment and a semantic-consistency order parameter.
4. **Response:** perturb one site and measure front shape, speed, attenuation, and dispersion.
5. **Scaling:** vary width, depth, and number of sequential writes; test finite-size collapse and susceptibility.
6. **Mechanism discrimination:** compare alignment/consensus, generic linear propagation, low-rank/SVD reorganization, gradient flow, critical/SOC alternatives, and—where applicable—detailed-balance or fluctuation–dissipation signatures.

A flocking interpretation survives only if it predicts held-out updates and interventions better than these rivals. A single exponent, a cluster visualization, or the phrase “attention is alignment” is insufficient.

### Phase 5 — Governance and bounded deployment

A self-modifying system requires controls that are part of the mechanism, not an afterthought:

- provenance and trust attached to every accepted observation;
- sandboxed candidate updates and protected invariants;
- human veto, rollback, and version identity;
- separation of fast reversible adaptation from slow durable consolidation;
- adversarial tests for injected facts, conflicting evidence, and unauthorized value change.

“Endogenous” means the update law runs inside the system; it must not mean the system acquires authority to choose its own values.

## 5. Evaluation and falsification

The program has three separable success criteria:

| Level | Success means | Failure means |
|---|---|---|
| **Engineering** | New information is acquired, protected behavior stays within bounds, and updates are reversible and auditable | Forgetting, unlicensed ripple, loss of plasticity, or irreversible drift |
| **Scientific** | A specified update law predicts held-out trajectories and interventions better than generic rivals | A generic linear/low-rank/gradient model explains the data as well |
| **Analogical** | A collective-motion signature is measured with the required order, response, graph, and scaling structure | No such signature appears; another dynamical class fits better |

The central falsifier is:

> If a generic linear, low-rank, or gradient-flow model predicts held-out updates at least as well as the proposed collective mechanism, and no intervention-validated order/response/scaling signature appears, the murmuration hypothesis is rejected for that regime.

## 6. Expected contribution

The program does not assume that meaning is a flock. It asks what would have to be true for that statement to become a testable scientific claim. Its immediate contribution is a disciplined research object: **an endogenous update law with explicit semantic invariants**. Its longer-term contribution is a method for discovering whether the collective dynamics of such a law are best described by flocking, stochastic thermodynamics, information geometry, criticality, or a mechanism not yet named.

The desired endpoint is a model that can learn from experience without silently becoming a different model. Whether its weight dynamics then murmurate is an empirical question.

## Selected references

- Ballerini, M., et al. (2008). [Interaction ruling animal collective behavior depends on topological rather than metric distance](https://pmc.ncbi.nlm.nih.gov/articles/PMC2234121/). *PNAS, 105*(4), 1232–1237.
- Cavagna, A., Giardina, I., & Grigera, T. S. (2018). [The physics of flocking: Correlation as a compass from experiments to theory](https://doi.org/10.1016/j.physrep.2017.11.003). *Physics Reports, 728*, 1–62.
- Chen, L., et al. (2025). [*The inconvenient truth about flocks*](https://arxiv.org/abs/2503.17064). arXiv:2503.17064v2.
- Cohen, R., et al. (2024). [Evaluating the ripple effects of knowledge editing in language models](https://doi.org/10.1162/tacl_a_00644). *TACL*.
- Friston, K. (2010). [The free-energy principle: a unified brain theory?](https://www.nature.com/articles/nrn2787) *Nature Reviews Neuroscience, 11*, 127–138.
- Geshkovski, B., Letrouit, C., Polyanskiy, Y., & Rigollet, P. (2023). [The emergence of clusters in self-attention dynamics](https://arxiv.org/abs/2305.05465). *NeurIPS 36*.
- Geshkovski, B., Letrouit, C., Polyanskiy, Y., & Rigollet, P. (2025). [A mathematical perspective on Transformers](https://arxiv.org/abs/2312.10794). *Bulletin of the AMS, 62*, 427–479.
- Giraldo-Barreto, J., & Holubec, V. (2025). [*Active matter flocking via predictive alignment*](https://arxiv.org/abs/2504.07778). arXiv:2504.07778v2.
- Kirkpatrick, J., et al. (2017). [Overcoming catastrophic forgetting in neural networks](https://doi.org/10.1073/pnas.1611835114). *PNAS, 114*.
- Lopez-Paz, D., & Ranzato, M. (2017). [Gradient episodic memory for continual learning](https://arxiv.org/abs/1706.08840). *NeurIPS 30*.
- Meng, K., Bau, D., Andonian, A., & Belinkov, Y. (2022). [Locating and editing factual associations in GPT](https://arxiv.org/abs/2202.05262). *NeurIPS 36*.
- O'Neill, C., Kirkby, M., Liu, J., & Psenka, M. (2026). [*Can a language model learn facts continually in its weights?*](https://arxiv.org/abs/2607.11020) arXiv:2607.11020v3.
- Rotskoff, G. M., & Vanden-Eijnden, E. (2022). [Trainability and accuracy of artificial neural networks: An interacting particle system approach](https://doi.org/10.1002/cpa.22074). *Communications on Pure and Applied Mathematics*.
- Salahshour, M., & Couzin, I. D. (2025). [Allocentric flocking](https://www.nature.com/articles/s41467-025-64676-5). *Nature Communications, 16*, 9051.
- Tiwari, R., et al. (2026). [*Learning, fast and slow: Towards LLMs that adapt continually*](https://arxiv.org/abs/2605.12484). arXiv:2605.12484v3.
- Toner, J., & Tu, Y. (1998). [Flocks, herds, and schools: A quantitative theory of flocking](https://doi.org/10.1103/PhysRevE.58.4828). *Physical Review E, 58*, 4828.