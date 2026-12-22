//! Derived concepts — the derived rung of the fallback ladder (P8.3):
//! recorded compositions over anchored constituents, sitting between the
//! domain supplements (rung 1) and the SUMO upper ontology (rung 3) in
//! term resolution (operator ruling 2026-09-10).
//!
//! A derived concept is NOT a fabricated ontology URI: it is a recorded
//! composition whose identity is machine-checkable and whose authority is
//! cited (an operator ruling with its date, or a published standard).
//! Constituents resolve through the ladder themselves — published term,
//! another derived concept, or a ruling — so a derived entry never
//! fabricates a constituent anchor.
//!
//! The ladder invariant (axis.rs P8.3): nothing is ever untagged. A term
//! with no published anchor resolves here; a term with no derived entry
//! either is pending its first ruling (a routing state, never a terminal
//! verdict) or falls to the upper/general layers. "Unanchored" as a
//! terminal state is the failure mode this registry exists to close
//! (observed 2026-09-10: "net margin" — the most-used term in the
//! financial-analysis vocabulary — resolved to a void because the then-loaded
//! FIBO rung published no ratio terms, and a pre-interest operating formula
//! wore the label through three operator corrections).

/// A derived concept: a recorded composition over anchored constituents.
pub struct DerivedConcept {
    /// Canonical term name (snake_case).
    pub term: &'static str,
    /// Resolution aliases (spaced and hyphenated forms resolve via
    /// normalization; list only genuinely different words).
    pub aliases: &'static [&'static str],
    /// The machine-checkable identity — the derivation the term denotes.
    pub identity: &'static str,
    /// The load-bearing semantics, stated so a violation is nameable.
    pub definition: &'static str,
    /// Constituent term names, each resolved through the ladder itself.
    pub constituents: &'static [&'static str],
    /// The authority record: an operator ruling (with date) or a
    /// published standard. An entry with no resolvable authority fails
    /// the build (same discipline as the published-term fixture).
    pub authority: &'static str,
}

/// The derived-concept registry. Seeded from the operator rulings of
/// 2026-09-10 (the DuPont capability envelope and the expectations-gap
/// definition) — the session where every one of these terms was
/// contested, corrected, and ratified.
pub const DERIVED_CONCEPTS: &[DerivedConcept] = &[
    DerivedConcept {
        term: "net_margin",
        aliases: &["net profit margin", "npm"],
        identity: "net income / revenue",
        definition: "Net income — post-interest, post-tax, the equity holder's claim — divided by revenue. Never a pre-interest operating formula: interest is the line where debt holders are paid first, and omitting it removes exactly what makes net income the equity holder's number.",
        constituents: &["net income", "revenue"],
        authority: "operator ruling 2026-09-10 (stated three times)",
    },
    DerivedConcept {
        term: "gross_margin",
        aliases: &["gross profit margin"],
        identity: "(revenue - cost of revenue) / revenue",
        definition: "Gross profit over revenue. Safe for enterprise-value calculations in acquisition scenarios where fixed costs will be restructured; never a reported expectations quantity for equity value.",
        constituents: &["revenue", "cost of revenue"],
        authority: "operator ruling 2026-09-10",
    },
    DerivedConcept {
        term: "operating_margin",
        aliases: &["operating profit margin"],
        identity: "operating income / revenue",
        definition: "Operating income (EBIT) over revenue — pre-interest, pre-tax. A margin of the enterprise, not of the equity holder.",
        constituents: &["operating income", "revenue"],
        authority: "operator ruling 2026-09-10",
    },
    DerivedConcept {
        term: "return_on_equity",
        aliases: &["roe"],
        identity: "net income / equity = net margin x asset turnover x equity multiplier",
        definition: "The DuPont identity: ROE is the product of net profit margin, asset turnover, and the equity multiplier. The identity holds per period; medians hold approximately. The headline profitability measure for financial-sector companies.",
        constituents: &[
            "net income",
            "equity",
            "net margin",
            "asset turnover",
            "equity multiplier",
        ],
        authority: "operator ruling 2026-09-10 (DuPont analysis)",
    },
    DerivedConcept {
        term: "asset_turnover",
        aliases: &["total asset turnover"],
        identity: "revenue / total assets",
        definition: "Revenue generated per unit of total assets — the efficiency component of the DuPont decomposition.",
        constituents: &["revenue", "total assets"],
        authority: "operator ruling 2026-09-10 (DuPont analysis)",
    },
    DerivedConcept {
        term: "equity_multiplier",
        aliases: &["financial leverage", "leverage multiplier"],
        identity: "total assets / equity",
        definition: "Total assets over equity — the leverage component of the DuPont decomposition.",
        constituents: &["total assets", "equity"],
        authority: "operator ruling 2026-09-10 (DuPont analysis)",
    },
    DerivedConcept {
        term: "retention",
        aliases: &["retention ratio", "plowback ratio"],
        identity: "1 - dividends paid / net income, clamped to [0, 1]",
        definition: "The share of earnings retained in the business. A year paying dividends above earnings demonstrates zero retained funding, never negative — the clamp is part of the identity.",
        constituents: &["dividends paid", "net income"],
        authority: "operator ruling 2026-09-10",
    },
    DerivedConcept {
        term: "sustainable_growth_rate",
        aliases: &["sgr", "self-funding growth rate"],
        identity: "return on equity x retention",
        definition: "The Higgins sustainable growth rate: the growth a company can self-fund from internally generated earnings without external financing. The demonstrated-capability anchor of the growth leg of the expectations gap.",
        constituents: &["return on equity", "retention"],
        authority: "operator ruling 2026-09-10; Higgins (1977), 'Financial Management'",
    },
    DerivedConcept {
        term: "price_to_book",
        aliases: &["p/b", "pb ratio", "market to book"],
        identity: "price per share / book value per share",
        definition: "Market price over book equity per share. The equity-based valuation surface for financial-sector companies whose FCF is not meaningful.",
        constituents: &["book value per share"],
        authority: "operator ruling 2026-09-10",
    },
    DerivedConcept {
        term: "implied_roe",
        aliases: &["market implied roe"],
        identity: "price_to_book x (cost of equity - growth) + growth",
        definition: "The ROE the price demands, from the justified price-to-book identity P/B = (ROE - g)/(COE - g) — residual income on equity, the standard reverse solve for financial-sector companies.",
        constituents: &["price to book", "cost of equity"],
        authority: "operator ruling 2026-09-10; Damodaran, Applied Corporate Finance, Ch. 19",
    },
    DerivedConcept {
        term: "inference_resilience_boundary",
        aliases: &["inference resilience"],
        identity: "inference admission + deadline + provider outcome + circuit state machine + observation seam",
        definition: "The local inference-dispatch boundary that applies bounded non-spending circuit intervention and exposes coherent snapshots and receipts to central regulation. It owns enforcement; central regulation observes and escalates rather than duplicating the actuator.",
        constituents: &[
            "inference",
            "admission control",
            "circuit breaker",
            "observation",
        ],
        authority: "operator approval 2026-09-15 of the Inference Regulation Loop Completion plan; Nygard, Release It!; Beer (1972), Viable System Model",
    },
    DerivedConcept {
        term: "intervention_receipt",
        aliases: &["inference intervention receipt"],
        identity: "monotonic intervention id + transition kind + occurrence time",
        definition: "A durable observation that a bounded control-state transition actually occurred. A proposal or recommendation is not an intervention receipt.",
        constituents: &["intervention", "event identifier", "time"],
        authority: "operator approval 2026-09-15 of the Inference Regulation Loop Completion plan",
    },
    DerivedConcept {
        term: "regulation_intervention",
        aliases: &[],
        identity: "one retained algedonic Escalate condition opened as a pending review obligation, keyed by condition and bound to at most one Gemba walk board card",
        definition: "The loop-owned record of one retained algedonic Escalate condition awaiting an observed terminal outcome. It is opened idempotently per condition, bound to the Gemba walk board card that carries it, and resolved exactly once; it is not a proposal, not merely a delivery receipt, and not a claim that the condition recovered. In zed-kask it is the OutcomeLedger open entry and the pending stock of outcome coverage.",
        constituents: &[
            "algedonic_signal",
            "intervention_receipt",
            "cybernetic_feedback_loop",
        ],
        authority: "operator ruling 2026-12-14 (F-04 outcome-producer follow-up); hkask-regulation OutcomeLedger (82dd81fa5c), F-04 (3411c37f0c, ac2fe77601); Beer, Brain of the Firm (1972) via algedonic_signal; Wiener/Ashby via cybernetic_feedback_loop",
    },
    DerivedConcept {
        term: "regulation_outcome",
        aliases: &[],
        identity: "the terminal observed state of one regulation intervention — verified, failed, or unknown — recorded exactly once with cited evidence",
        definition: "The loop-observed terminal outcome of a regulation intervention: verified when the correlated Gemba walk board card reached the verification-gated Done column (a kanban_task_verify receipt exists by construction; its evidence is caller-supplied, not native human acceptance), failed reserved for an explicit negative verdict, or unknown when the bound card was absent from a successfully-read board. Unknown is terminal and excluded from the coverage denominator; no time-based expiry exists; a failed board read is no observation. It is not metric re-sensing, native human acceptance, or causal efficacy.",
        constituents: &[
            "regulation_intervention",
            "observed_recovery",
            "intervention_receipt",
        ],
        authority: "operator ruling 2026-12-14 (F-04 outcome-producer follow-up); hkask-regulation OutcomeLedger (82dd81fa5c), F-04 (3411c37f0c, ac2fe77601)",
    },
    DerivedConcept {
        term: "observed_recovery",
        aliases: &["inference observed recovery"],
        identity: "later fresh observation reports return from degraded control state to healthy control state",
        definition: "A later fresh observation that the regulated state returned to its healthy range. It records progress while keeping causal attribution unverified unless an independent causal design exists.",
        constituents: &["observation", "recovery", "causal attribution"],
        authority: "operator approval 2026-09-15 of the Inference Regulation Loop Completion plan; Rother (2010), Toyota Kata",
    },
    DerivedConcept {
        term: "brier_score",
        aliases: &["brier scoring", "brier"],
        identity: "(p - o)^2 for a binary forecast of probability p with outcome o in {0, 1}",
        definition: "The mean squared-error scoring rule for probabilistic forecasts: 0 is perfect, 1 maximally wrong for a binary event, and a constant 0.5 forecast scores 0.25 — the dart-throwing baseline. Strictly proper: expected loss is minimized only by stating true probabilities; raw loss decomposes into reliability (calibration), resolution, and uncertainty (Murphy, 1973), so raw loss alone is not calibration.",
        constituents: &["probability", "outcome"],
        authority: "operator ruling 2026-09-18; Brier, Verification of forecasts expressed in terms of probability, Monthly Weather Review 78(1):1-3 (1950)",
    },
    DerivedConcept {
        term: "forecast_calibration",
        aliases: &["calibration", "calibration curve"],
        identity: "stated confidences match observed frequencies across many forecasts",
        definition: "The honesty of stated confidence: across many forecasts made at probability p, the event occurs about p of the time. Measured by calibration curves and Brier decomposition over a sample — a single outcome never measures calibration.",
        constituents: &["forecast", "confidence"],
        authority: "operator ruling 2026-09-18; Tetlock & Gardner, Superforecasting: The Art and Science of Prediction (2015); alias 'calibration curve' by operator ruling 2026-11-13 (scenarios mcp-tool-review SC-03: the curve is the measurement the definition already names)",
    },
    DerivedConcept {
        term: "dragonfly_eye_synthesis",
        aliases: &[
            "dragonfly eye",
            "dragonfly forecasting",
            "dragonfly-eye synthesis",
        ],
        identity: "many independent perspectives on one question -> one synthesized judgment (an average, a weighted average, or a reconciled single image), never the survival of one view",
        definition: "Tetlock & Gardner's metaphor for the foxlike aggregation of perspectives: outside views, inside views, further outside and inside views and second opinions are gathered and then synthesized into a single probability — 'one view meets another and another and another, all of which must be synthesized into a single image'. The dragonfly's compound eye, thousands of lenses each with a slightly different perspective, is the image; 'Foxes aggregate perspectives' is the rule. Synthesis is explicitly an art of reconciling subjective judgments, not a formula; a simple or weighted average is a starting point. A process that stops at one perspective, or lets one win without reconciliation, is not dragonfly eye.",
        constituents: &["superforecasting", "forecast_calibration"],
        authority: "operator ruling 2026-11-13 (scenarios mcp-tool-review SC-03); Tetlock & Gardner, Superforecasting: The Art and Science of Prediction (2015), chapter 'Dragonfly Eye' and the 'Dragonfly Forecasting' section — held in full text in the capabilities-reasoner corpus",
    },
    DerivedConcept {
        term: "test_harness",
        aliases: &["testing harness"],
        identity: "the runner, fixtures, and reporting that execute a suite of automated checks",
        definition: "The machinery that executes a codebase's automated checks and reports their outcomes — distinct from the checks themselves. A harness change alters what runs and how failures surface, never what is asserted.",
        constituents: &["test", "reporting"],
        authority: "operator ruling 2026-09-18; IEEE 829 test-documentation lineage; ISTQB Foundation syllabus usage",
    },
    DerivedConcept {
        term: "property_based_testing",
        aliases: &["property testing", "proptest"],
        identity: "a declared invariant over a declared input domain, checked on generated inputs with shrinking",
        definition: "Testing by stating a falsifiable invariant over an input domain and letting the tool generate random inputs to refute it; a failing case is shrunk to a minimal counterexample. Sampled evidence, not proof — a passing run is evidence over the generated sample, never exhaustive coverage.",
        constituents: &["invariant", "generated input", "counterexample"],
        authority: "operator ruling 2026-09-18; Claessen & Hughes, QuickCheck: A Lightweight Tool for Random Testing of Haskell Programs, ICFP 2000",
    },
    DerivedConcept {
        term: "cybernetic_feedback_loop",
        aliases: &[
            "feedback loop",
            "negative feedback",
            "negative feedback loop",
        ],
        identity: "sense -> compare against a set point -> act to reduce the deviation -> the effect is sensed again",
        definition: "The self-regulation pattern: a system measures its own state, compares the measurement against a reference, and acts to reduce the deviation, with the action's effect entering the next measurement. Broken when any leg is missing, delayed beyond usefulness, or silent.",
        constituents: &["observation", "set point", "correction"],
        authority: "operator ruling 2026-09-18; Wiener, Cybernetics (1948); Ashby, An Introduction to Cybernetics (1956)",
    },
    DerivedConcept {
        term: "bounded_model_checking",
        aliases: &["model checking", "kani"],
        identity: "exhaustive verification of all executions up to a stated bound",
        definition: "Mechanical verification that proves or refutes a property over every execution up to a stated bound — an unwinding depth or an input size. Exhaustive within the bound, silent beyond it: a passed run is proof up to the stated bound, never beyond.",
        constituents: &["verification", "bound"],
        authority: "operator ruling 2026-09-18; Biere, Cimatti, Clarke & Zhu, Bounded Model Checking (2003); Clarke, Grumberg & Peled, Model Checking (1999)",
    },
    DerivedConcept {
        term: "godel_machine",
        aliases: &["godel machine"],
        identity: "a self-referential architecture that rewrites its own code only when a proof guarantees the rewrite is beneficial",
        definition: "A provably-optimal self-improvement architecture: an agent that searches for a proof that a candidate self-rewrite is beneficial before applying it. The kask program adopts the self-improvement loop discipline only; strict proof-search self-modification stays out of scope (Gödel plan ruling).",
        constituents: &["self-improvement", "proof"],
        authority: "operator ruling 2026-09-18; Schmidhuber, Gödel machine: self-referential universal problem solvers (2003, 2006)",
    },
    DerivedConcept {
        term: "risk_premium",
        aliases: &["risk premia", "equity risk premium"],
        identity: "expected return on the risky asset minus the known return on the risk-free asset",
        definition: "The minimum amount by which the expected return on a risky asset must exceed the known return on a risk-free asset (Wikidata Q523022, verbatim). Compensation demanded for bearing risk, never the raw expected return — a quote naming a total return a 'premium' is the nameable violation. In the gap program, the first wedge leg: the compensation layer between a probability-market price and a traditional discount rate.",
        constituents: &["expected return", "risk free rate"],
        authority: "operator ruling 2026-09-19; Wikidata Q523022; Mehra & Prescott, The Equity Premium: A Puzzle, Journal of Monetary Economics 15(2) (1985)",
    },
    DerivedConcept {
        term: "pdca_cycle",
        aliases: &[
            "pdca",
            "plan do check act",
            "plan-do-check-act",
            "plan do check adjust",
            "deming cycle",
            "shewhart cycle",
            "pdsa",
        ],
        identity: "plan -> do -> check -> act, repeated: propose a change, implement it, measure the result against the target, then standardize or begin again",
        definition: "The improvement cycle based on the scientific method (Lean Enterprise Institute lexicon): Plan determines goals and needed changes; Do implements them; Check evaluates results against the target; Act standardizes the change or begins the cycle again. In zed-kask a PDCA loop runs within one session, and its Check measures work on the task — it never evaluates the skill that ran it (operator rulings 2026-09-24). The nameable violation: a loop whose Check is the executor's own verdict on itself.",
        constituents: &["plan", "change", "measurement", "target"],
        authority: "operator ruling 2026-09-24; Lean Enterprise Institute lexicon, 'Plan, Do, Check, Act (PDCA)'; Wikidata Q820214; Shewhart (1939); Deming (1950s, JUSE 1951)",
    },
    DerivedConcept {
        term: "improvement_kata",
        aliases: &["improvement kata routine"],
        identity: "challenge -> grasp the current condition -> set the next target condition -> experiment (PDCA) against one obstacle, repeated",
        definition: "The repeating four-step routine by which a learner improves a process (Rother 2010; Lean Enterprise Institute lexicon): create a challenge, grasp the current condition with facts and data, set the next target condition, and run PDCA experiments against obstacles. Human practice sets the target about two weeks out; an agent practices it within one session, so its horizon is counted in bounded experiments (operator ruling 2026-09-24).",
        constituents: &[
            "challenge",
            "current condition",
            "target condition",
            "pdca cycle",
        ],
        authority: "operator ruling 2026-09-24; Lean Enterprise Institute lexicon, 'Kata'; Rother, Toyota Kata (2010), Wikidata Q7830807",
    },
    DerivedConcept {
        term: "coaching_kata",
        aliases: &["coaching kata questions"],
        identity: "five questions a coach asks a learner practicing the Improvement Kata, at the place where the work is done",
        definition: "The routine by which a coach teaches the Improvement Kata (Rother 2010; Lean Enterprise Institute lexicon): five questions that provoke and reinforce PDCA thinking, with procedural guidance rather than solutions. The coach is a separate role from the learner.",
        constituents: &["improvement kata", "coach", "learner"],
        authority: "operator ruling 2026-09-24; Lean Enterprise Institute lexicon, 'Kata'; Rother, Toyota Kata (2010), Wikidata Q7830807",
    },
    DerivedConcept {
        term: "gemba_walk",
        aliases: &["gemba", "genba", "going to the gemba", "genchi gembutsu"],
        identity: "go to the actual place where value is created, observe the work directly and ask questions, before taking action",
        definition: "A management practice for grasping the current situation through direct observation and inquiry before taking action (Lean Enterprise Institute lexicon; gemba, 'actual place'). In zed-kask it names the gemba-walk skill's phase on the Gemba walk board where the operator and the Curator inspect recorded skill execution and the operator evaluates skills — the only place skill evaluation happens (operator ruling 2026-09-24).",
        constituents: &["observation", "current condition", "review"],
        authority: "operator ruling 2026-09-24; Lean Enterprise Institute lexicon, 'Gemba'",
    },
    DerivedConcept {
        term: "goodharts_law",
        aliases: &["goodhart law", "goodhart's law", "goodharts law"],
        identity: "when a measure becomes a target, it ceases to be a good measure",
        definition: "The adage that a measure an agent optimizes stops tracking what it was meant to measure (Wikidata Q2575082). In zed-kask it is the reason skill evaluation is logically separated from skill execution: the executing session records outcomes and proposes changes, and only the operator, in the gemba-walk skill on the Gemba walk board, evaluates (operator ruling 2026-09-24).",
        constituents: &["measure", "target"],
        authority: "operator ruling 2026-09-24; Wikidata Q2575082; Goodhart, Problems of Monetary Management (1975)",
    },
    DerivedConcept {
        term: "viable_system_model",
        aliases: &["viable system model", "vsm"],
        identity: "five necessary and sufficient subsystems (S1 operations, S2 coordination, S3 control, S4 intelligence, S5 policy) for an organization to remain viable",
        definition: "Stafford Beer's model of the organizational structure of any autonomous, viable system (Brain of the Firm, 1972). In zed-kask the operator is the policy level (S5) and algedonic signals are the escalation path from operations to policy.",
        constituents: &["subsystem", "recursion", "algedonic signal"],
        authority: "operator ruling 2026-09-25; Beer, Brain of the Firm (1972)",
    },
    DerivedConcept {
        term: "algedonic_signal",
        aliases: &["algedonic signal", "algedonic alert", "algedonic"],
        identity: "a pain or pleasure signal that bypasses normal channels to alert the policy level when a subsystem breaches threshold",
        definition: "In Beer's Viable System Model (Brain of the Firm, 1972), an alarm channel from System 1 to System 5 that carries only the signal that something is wrong or right. In zed-kask the cybernetics loop escalates threshold breaches to a durable queue that the operator reviews through the gemba-walk skill on the Gemba walk board.",
        constituents: &["viable system model", "threshold"],
        authority: "operator ruling 2026-09-25; Beer, Brain of the Firm (1972)",
    },
    DerivedConcept {
        term: "definition_of_done",
        aliases: &["definition of done", "dod"],
        identity: "a formal description of the state of an increment when it meets the quality measures required for the product",
        definition: "The Scrum commitment for the Increment (Schwaber & Sutherland, The Scrum Guide, 2020): work that does not meet the Definition of Done is not part of the increment. In zed-kask it is program-manager's Phase 4 checklist and P5.5's removal-and-measurement rule: a code-producing task is done only when the new code is written and every superseded path is removed, tests of removed behavior are deleted, and the change is measured (net lines, duplicate paths, surviving references). A change that only adds is incomplete.",
        constituents: &["increment", "quality measure"],
        authority: "operator rulings 2026-09-25 and 2026-09-26 (P5.5); Schwaber & Sutherland, The Scrum Guide (2020)",
    },
    DerivedConcept {
        term: "requirements_engineering",
        aliases: &["requirements engineering"],
        identity: "the interdisciplinary function that elicits, specifies, verifies and manages stakeholder and system requirements across the life cycle",
        definition: "As defined by ISO/IEC/IEEE 29148:2018 (Systems and software engineering, Life cycle processes, Requirements engineering). In zed-kask a requirement is the operator's falsifiable outcome claim and its acceptance criteria are its verification plan.",
        constituents: &["requirement", "verification"],
        authority: "operator ruling 2026-09-25; ISO/IEC/IEEE 29148:2018",
    },
    DerivedConcept {
        term: "prompt_engineering",
        aliases: &["prompt engineering"],
        identity: "the systematic design of prompts along four aspects: profile and instruction, knowledge, reasoning and planning, and reliability",
        definition: "The taxonomy of Liu et al., 'A comprehensive taxonomy of prompt engineering techniques for large language models', Frontiers of Computer Science 20(3) 2003601 (2026), doi:10.1007/s11704-025-50058-z. prompt-enhance's seven prompt types are this project's mapping onto the four aspects.",
        constituents: &["prompt", "taxonomy"],
        authority: "operator ruling 2026-09-25; Liu et al., Frontiers of Computer Science 20(3) 2003601 (2026)",
    },
    DerivedConcept {
        term: "diataxis",
        aliases: &["diataxis", "diátaxis", "diataxis framework"],
        identity: "documentation organized into four kinds by user need: tutorials, how-to guides, reference and explanation",
        definition: "Daniele Procida's systematic framework for technical documentation (diataxis.fr): each document serves one of four needs (learning, a task, information, understanding), and its kind determines its voice. In zed-kask it organizes the kask/docs sets and the voice of diataxis-diagram output.",
        constituents: &["tutorial", "how-to guide", "reference", "explanation"],
        authority: "operator ruling 2026-09-26; Procida, Diataxis (diataxis.fr)",
    },
    DerivedConcept {
        term: "sankey_diagram",
        aliases: &["sankey diagram", "sankey"],
        identity: "a flow diagram in which the width of each arrow is proportional to the quantity it carries",
        definition: "As established by Schmidt, 'The Sankey Diagram in Energy and Material Flow Management', Journal of Industrial Ecology 12(1):82-94 and 12(2):173-185 (2008): in the original engineering sense a simple Sankey conserves energy or mass at every node. In zed-kask, sankey generation applies conservation per domain (mandatory, asserted, none); the mermaid sankey-beta renderer remains a live output path.",
        constituents: &["flow", "quantity", "node"],
        authority: "operator ruling 2026-09-26; Schmidt, Journal of Industrial Ecology 12(1) (2008)",
    },
    DerivedConcept {
        term: "minimalism_documentation",
        aliases: &[
            "minimalism in documentation",
            "minimalist documentation",
            "minimalism documentation",
        ],
        identity: "documentation designed around the reader's real tasks, cutting material that does not support action",
        definition: "John M. Carroll's minimalist instruction (The Nurnberg Funnel, MIT Press, 1990): task-oriented, brief material that lets users act and recover from errors. In zed-kask it anchors doc-update's fewer-than-75-files condensation cap (working target 60).",
        constituents: &["task", "documentation"],
        authority: "operator rulings 2026-09-26 and 2026-09-30 (cap); Carroll, The Nurnberg Funnel (1990)",
    },
    DerivedConcept {
        term: "strangler_fig_pattern",
        aliases: &[
            "strangler fig pattern",
            "strangler fig",
            "strangler fig application",
        ],
        identity: "replace a legacy system incrementally by routing behavior through a new layer until the old one can be removed",
        definition: "Martin Fowler's StranglerFigApplication (martinfowler.com, 2004): new code grows around the old, taking over one capability at a time while both run. In zed-kask it is refactor-architecture's one-domain-per-commit service extraction.",
        constituents: &["legacy system", "incremental migration"],
        authority: "operator ruling 2026-09-26; Fowler, StranglerFigApplication, martinfowler.com (2004)",
    },
    DerivedConcept {
        term: "deep_module",
        aliases: &["deep module", "deep modules"],
        identity: "a module whose interface is small relative to the functionality it hides",
        definition: "John Ousterhout, A Philosophy of Software Design (2018), Ch. 4 'Modules Should Be Deep': deep modules are those whose interfaces are much simpler than their implementations; small modules tend to be shallow because the benefit they provide is negated by the cost of learning and using their interfaces. Ch. 7.1 names the shallow extreme — the pass-through method, which does little except invoke another method whose signature is similar or identical to the callee's, fixed by exposing the lower level directly or merging. In zed-kask it is the target of deep-module and refactor-architecture's deletion test.",
        constituents: &["interface", "implementation"],
        authority: "operator ruling 2026-09-26; Ousterhout, A Philosophy of Software Design (2018), Ch. 4 'Modules Should Be Deep' and Ch. 7.1 'Pass-through methods'",
    },
    DerivedConcept {
        term: "owasp_llm_top_10",
        aliases: &[
            "owasp llm top 10",
            "owasp llm top-10",
            "owasp top 10 for llm applications",
        ],
        identity: "the OWASP list of the ten most critical security risks in large language model applications",
        definition: "OWASP Top 10 for LLM Applications, 2025 edition (OWASP GenAI Security Project). In zed-kask it frames kask-seam-audit's security track.",
        constituents: &["security risk", "llm application"],
        authority: "operator ruling 2026-09-26; OWASP Top 10 for LLM Applications (2025)",
    },
    DerivedConcept {
        term: "hicks_law",
        aliases: &["hick's law", "hicks law", "hick-hyman law"],
        identity: "decision time grows with the logarithm of the number of equally likely choices",
        definition: "Hick, 'On the rate of gain of information', Quarterly Journal of Experimental Psychology 4(1):11-26 (1952). In zed-kask it grounds kask-seam-audit's five-primary-action budget per card or panel.",
        constituents: &["decision time", "choice"],
        authority: "operator ruling 2026-09-26; Hick, Quarterly Journal of Experimental Psychology 4(1) (1952)",
    },
    DerivedConcept {
        term: "plussing",
        aliases: &["plussing", "plus-ing"],
        identity: "improving an idea by building on it without judging it, adding to what works rather than rejecting what does not",
        definition: "Pixar's feedback practice described by Ed Catmull, Creativity, Inc. (2014): criticism is offered as an addition ('plus') to the idea, never as a veto. In zed-kask it is improv's default mode: build on agreeable seeds and omit the rest.",
        constituents: &["feedback", "idea"],
        authority: "operator ruling 2026-09-26; Catmull, Creativity, Inc. (2014)",
    },
    DerivedConcept {
        term: "yes_and",
        aliases: &["yes and", "yes, and", "yes-and", "improvisation", "improv"],
        identity: "accept the other player's offer as given and extend it",
        definition: "The offer-and-accept principle of improvisational theatre (Keith Johnstone, Impro: Improvisation and the Theatre, 1979): blocking an offer stops the scene, accepting and adding advances it. In zed-kask it grounds improv's Yes And and Yes But modes.",
        constituents: &["offer", "acceptance"],
        authority: "operator ruling 2026-09-26; Johnstone, Impro: Improvisation and the Theatre (1979)",
    },
    DerivedConcept {
        term: "expectations_gap",
        aliases: &[],
        identity: "price-implied expectations minus fundamentals-demonstrated capability, per leg (growth, margin, duration)",
        definition: "The Mauboussin-Rappaport Expectations Investing sense: start from the known stock price, reverse-solve the expectations it implies, and hold them against what the fundamentals have demonstrated — Higgins SGR anchoring the growth leg. Not the audit sense (Liggio 1974), the macro sense (Treasury GDP-neutral level), or the strategy and EU-politics senses (Wikidata Q5034469, Q5162851). The nameable violation: calling a raw multiple an expectation without the reverse-solve.",
        constituents: &["implied expectation", "demonstrated capability"],
        authority: "operator ruling 2026-09-19; Rappaport & Mauboussin, Expectations Investing: Reading Stock Prices for Better Returns, Harvard Business School Press (2001)",
    },
    DerivedConcept {
        term: "superforecasting",
        aliases: &["superforecaster", "good judgment project method"],
        identity: "triage -> Fermi-decompose -> outside view (base rate) -> inside view -> Bayesian updating on evidence -> synthesis -> calibrated probability, scored by Brier over resolved forecasts",
        definition: "The forecasting method of Tetlock & Gardner, Superforecasting: The Art and Science of Prediction (2015), distilled from the Good Judgment Project: triage questions into the Goldilocks zone, break them into tractable sub-questions, anchor on a reference-class base rate before case detail, update incrementally on evidence, synthesize perspectives, and state granular probabilities judged by calibration across many resolved questions, never by one outcome.",
        constituents: &[
            "base rate",
            "fermi decomposition",
            "bayesian updating",
            "brier score",
        ],
        authority: "operator ruling 2026-09-25; Tetlock & Gardner, Superforecasting: The Art and Science of Prediction, Crown (2015)",
    },
    DerivedConcept {
        term: "explanation_quality_marker",
        aliases: &["explanation quality markers", "eqm", "eqms"],
        identity: "a theory-guided reasoning pattern scored 0/1/2 in a forecast rationale; composites flag poor forecasts more reliably than they identify excellent ones",
        definition: "The rationale-quality instrument of Karvetski, Huang, Kucinskas et al., Measuring Judgment Quality in Natural-Language Explanations: Evidence from Forecasting Tournaments, Forecasting Research Institute (2026): 60 markers (good habits and warning signs) scored by an LLM, aggregated to forecast- and forecaster-level composites, validated against realized accuracy.",
        constituents: &["forecast rationale", "composite score", "brier score"],
        authority: "operator ruling 2026-09-25; Karvetski, Huang, Kucinskas et al., Measuring Judgment Quality in Natural-Language Explanations: Evidence from Forecasting Tournaments, Forecasting Research Institute (2026)",
    },
    DerivedConcept {
        term: "metacognition",
        aliases: &[
            "metacognitive",
            "knowing what you know",
            "dunning kruger effect",
        ],
        identity: "judging the reach of one's own knowledge; the skill needed to perform is the skill needed to judge the performance, so self-assessment must be checked against external feedback",
        definition: "David Dunning's account of self-knowledge and expertise (Kruger & Dunning 1999; Dunning 2011, 2019): people with poor expertise carry a double curse, lacking both the competence and the knowledge needed to recognize its absence, and cannot see where the geography of their ignorance begins; the same deficit hides superior competence in others (the Cassandra quandary). The corrective is feedback from outside the self-judgment.",
        constituents: &["self-assessment", "expertise", "external feedback"],
        authority: "operator ruling 2026-09-25; Kruger & Dunning, Unskilled and Unaware of It, Journal of Personality and Social Psychology 77(6) (1999); Dunning, The Dunning-Kruger Effect: On Being Ignorant of One's Own Ignorance, Advances in Experimental Social Psychology 44 (2011)",
    },
    DerivedConcept {
        term: "scenario_planning",
        aliases: &["scenario plan", "scenario analysis method"],
        identity: "focal question -> driving forces -> two critical uncertainties as axes -> divergent narratives -> implications and early-warning indicators, with the project itself assessed for learning and performance",
        definition: "Peter Schwartz's method for thinking about the long view (1991): frame a decision-relevant focal question, map driving forces, choose two independent critical uncertainties, write divergent plausible futures, and derive strategies with leading indicators; Thomas Chermack's performance-based framework (2011) adds the assessment of whether the scenario project changed learning and decisions.",
        constituents: &[
            "focal question",
            "driving forces",
            "critical uncertainty",
            "early-warning indicator",
        ],
        authority: "operator ruling 2026-09-25; Schwartz, The Art of the Long View, Doubleday (1991); Chermack, Scenario Planning in Organizations, Berrett-Koehler (2011)",
    },
    DerivedConcept {
        term: "maia_event_based_scenario_template",
        aliases: &["maia scenario template", "event-based scenario template"],
        identity: "type -> subject -> events (binomial yes/no questions with deadlines) -> path dependence -> probability with basis (technical feasibility or scaling/distribution), over fixed time horizons",
        definition: "The Merchant Adventures (MAIA) event-based scenario process: construct sets of key future events as yes/no questions over fixed time horizons in different contexts, each event carrying a name, a dated yes/no question, path dependence, a probability estimate, and a basis in terms of technical feasibility or scaling/distribution issues. Four scenario types (company update, company analysis, emerging economic potential, economic potential analysis) crossed with three time horizons (tactical 12-18 months, strategic 3-5 years, long-term 7-10 years); the events can function as a forward-looking basis for thinking about portfolio risks. Source: MAIA, 'Time Horizons, Expected Events and the Scenario Process' (zk-reference/maia-corpus); the post itself builds on Tetlock's Superforecasting and Schwartz's call for imagination and analytical realism.",
        constituents: &["scenario_planning", "superforecasting"],
        authority: "operator ruling 2026-10-06 (scenario-server redesign PR-05, authorized by the implementation-plan grant); MAIA, Time Horizons, Expected Events and the Scenario Process, zk-reference/maia-corpus",
    },
    DerivedConcept {
        term: "falsifiability",
        aliases: &[
            "falsifiable",
            "strong inference",
            "multiple working hypotheses",
            "eliminative inference",
        ],
        identity: "a claim is admissible only if some observation could contradict it; rival hypotheses are eliminated by discriminating tests, and survivors are corroborated, never confirmed",
        definition: "Popper's demarcation criterion (The Logic of Scientific Discovery, 1959) joined to Chamberlin's method of multiple working hypotheses (1890) and Platt's strong inference (1964): hold several falsifiable hypotheses at once, design tests whose outcomes rule some out, and eliminate on contradiction. Pearl's do-operator (Causality, 2009) supplies the minimal counterfactual for causal hypotheses.",
        constituents: &[
            "falsifier",
            "discriminating test",
            "counterfactual",
            "corroboration",
        ],
        authority: "operator ruling 2026-09-25; Popper, The Logic of Scientific Discovery (1959); Platt, Strong Inference, Science 146 (1964); Chamberlin, The Method of Multiple Working Hypotheses, Science 15 (1890); Pearl, Causality (2009)",
    },
    DerivedConcept {
        term: "finer_criteria",
        aliases: &["finer"],
        identity: "a research question is judged Feasible, Interesting, Novel, Ethical and Relevant before study design",
        definition: "The five-criterion screen for a good research question from Hulley, Cummings et al., Designing Clinical Research (1988; 4th ed. 2013). Each criterion is a judgment, not a measurement.",
        constituents: &["feasible", "interesting", "novel", "ethical", "relevant"],
        authority: "operator ruling 2026-09-25; Hulley, Cummings, Browner, Grady & Newman, Designing Clinical Research (1988; 4th ed. 2013)",
    },
    DerivedConcept {
        term: "pico",
        aliases: &["pico framework", "picot"],
        identity: "a clinical question structured as Population, Intervention, Comparison, Outcome",
        definition: "The well-built clinical question of Richardson, Wilson, Nishikawa & Hayward (1995): name the population, the intervention or exposure, the comparison, and the outcome, so the question is answerable and testable.",
        constituents: &["population", "intervention", "comparison", "outcome"],
        authority: "operator ruling 2026-09-25; Richardson, Wilson, Nishikawa & Hayward, The well-built clinical question, ACP Journal Club 123(3) (1995)",
    },
    DerivedConcept {
        term: "experimental_design",
        aliases: &[
            "experimental design",
            "study design",
            "design of experiments",
        ],
        identity: "a preregistered plan that maps rival hypotheses and material auxiliary failures to discriminating observations, then specifies how those observations will be obtained with valid measurement, identification, adequate information, controlled error and reproducible execution",
        definition: "The design-of-experiments sense joining Platt's strong inference to NIST/SEMATECH statistical engineering, JCGM measurement discipline and the Shadish–Cook–Campbell validity questions: generate materially different candidate designs, reject those that cannot distinguish rivals or localize important measurement/model failures, and select among valid survivors by information, cost, risk and reversibility. It is not form filling and not the execution itself.",
        constituents: &[
            "falsifiability",
            "measurement",
            "identification",
            "information",
            "reproducibility",
        ],
        authority: "operator ruling 2026-10-18 (experimental-design capability); Platt, Strong Inference, Science 146 (1964), doi:10.1126/science.146.3642.347; NIST/SEMATECH Engineering Statistics Handbook, Process Improvement; JCGM 100:2008, doi:10.59161/JCGM100-2008E",
    },
    DerivedConcept {
        term: "hypothesis_testing",
        aliases: &["hypothesis testing", "scientific hypothesis testing"],
        identity: "a human-gated inquiry lifecycle that frames falsifiable rivals, designs a valid opportunity for refutation, preregisters the design, obtains measurements through a bound executor, interprets outcomes without binary-test fallacies, audits the findings and submits the conclusion to human review",
        definition: "The functional lifecycle sense used by zed-kask: hypothesis-framer owns formulation, falsifiability owns admissibility and rivals, experimental-design owns the study design, domain executors measure, the experimentation registry seals the lab record, grounding-verify audits factual claims, and the operator owns review. It is broader than a null-hypothesis significance test and narrower than autonomous science.",
        constituents: &[
            "falsifiability",
            "experimental design",
            "preregistration",
            "measurement",
            "human review",
        ],
        authority: "operator ruling 2026-10-18 (rename co-scientist to the functional hypothesis-testing lifecycle); Popper, The Logic of Scientific Discovery (1959); Platt, Strong Inference (1964); Nosek et al., The preregistration revolution, doi:10.1073/pnas.1708274114",
    },
    DerivedConcept {
        term: "measurement_uncertainty",
        aliases: &["measurement uncertainty", "uncertainty of measurement"],
        identity: "a non-negative parameter associated with a measurement result that characterizes the dispersion of quantity values reasonably attributable to the measurand",
        definition: "The VIM/GUM metrological sense: uncertainty qualifies a measurement result and propagates contributions from the measurement model, calibration, reference data and repeatability. It is not ignorance in general and not a substitute for identifying the measurand or validating instrument scope.",
        constituents: &["measurement", "measurand", "dispersion", "calibration"],
        authority: "operator ruling 2026-10-18 (experimental-design capability); JCGM 100:2008, Evaluation of measurement data — Guide to the expression of uncertainty in measurement, doi:10.59161/JCGM100-2008E; JCGM 200:2012 VIM",
    },
    DerivedConcept {
        term: "randomized_experiment",
        aliases: &[
            "randomized experiment",
            "randomised experiment",
            "random assignment",
        ],
        identity: "an experiment in which experimental units are assigned to treatments by a chance mechanism specified independently of their potential outcomes",
        definition: "The design-of-experiments sense: random assignment protects the treatment contrast from systematic association with unit characteristics under the stated assignment mechanism. It does not by itself validate measurement, guarantee external validity, repair attrition or justify an underpowered analysis.",
        constituents: &[
            "experiment",
            "experimental unit",
            "treatment",
            "random assignment",
        ],
        authority: "operator ruling 2026-10-18 (experimental-design capability); Fisher, The Design of Experiments (1935); NIST/SEMATECH Engineering Statistics Handbook, Completely Randomized Designs",
    },
    DerivedConcept {
        term: "equivalence_testing",
        aliases: &[
            "equivalence testing",
            "equivalence test",
            "practical equivalence",
        ],
        identity: "a prespecified bounded-claim test whose evidence criterion requires an adequately precise interval to fall within a practically meaningful equivalence region",
        definition: "The bounded-inference sense: equivalence is evidence that the effect lies inside a margin defined before confirmatory data inspection, commonly assessed by two one-sided tests or the corresponding confidence interval. Failure to reject a point null is not equivalence, and a post-hoc margin cannot convert imprecision into support.",
        constituents: &[
            "equivalence margin",
            "confidence interval",
            "precision",
            "practical significance",
        ],
        authority: "operator ruling 2026-10-18 (experimental-design capability); Lakens, Scheel & Isager, Equivalence Testing for Psychological Research: A Tutorial (2018), doi:10.1177/2515245918770963",
    },
    DerivedConcept {
        term: "preregistration",
        aliases: &[
            "preregistration",
            "pre-registration",
            "preregistered analysis",
        ],
        identity: "a time-stamped, immutable specification of confirmatory hypotheses, outcomes, analysis, exclusions, multiplicity and stopping decisions recorded before inspecting the confirmatory data",
        definition: "The confirmatory-research sense: preregistration separates planned tests from exploratory adaptations and preserves every later deviation visibly. In zed-kask the scientific DesignSpec is complete at experiment_propose; the later experiment_seal fingerprints and attests the already-declared contract rather than authorizing design after baseline inspection.",
        constituents: &["hypothesis", "analysis plan", "stopping rule", "provenance"],
        authority: "operator ruling 2026-10-18 (experimental-design capability); Nosek et al., The preregistration revolution, PNAS 115(11):2600–2606 (2018), doi:10.1073/pnas.1708274114",
    },
    DerivedConcept {
        term: "rubric",
        aliases: &["rubrics", "evaluation rubric", "target rubrics"],
        identity: "a named, typed pass/fail criterion container declared before measurement and partitioned by Rubric.authority across deterministic checks, pinned AI judges, and named human signers",
        definition: "The typed experiment criterion container (Lange, Grillotti, Yamada, Charakorn & Ha, The Agentic Scientist, arXiv:2610.18933, 2026; reconciled with Labra & Pfeifer, Notes on Architectural Grounding, 2026, and Karpowicz, arXiv:2506.06382 Thm 11): each declared experiment carries a rubric bundle — at least one metric rubric, at least one implementation or grounded_report rubric, and optional disqualifier rubrics naming Goodhart hard-voids — with stable snake_case ids and concrete measurable descriptions. Each rubric's assessment authority (deterministic, pinned_ai_judge, or named_human) partitions criteria across non-substitutable D, P, and Human PI layers: deterministic checks certify conformance to a decidable closure, pinned AI judges are strictly advisory and never sole authority for disqualifiers, and named human signers hold criteria authorship and final closure.",
        constituents: &[
            "metric rubric",
            "implementation rubric",
            "disqualifier",
            "procedural_trust",
            "verification",
            "assessment",
        ],
        authority: "operator ruling 2026-10-15 (agentic-scientist-v3 integration, decision D3) & operator ruling 2026-11-26 (fish-papers PDCA-2 reconciliation); Lange et al., arXiv:2610.18933 (2026); Karpowicz, arXiv:2506.06382 (2026); Labra & Pfeifer (2026)",
    },
    DerivedConcept {
        term: "ablation",
        aliases: &["ablation study", "ablated variant"],
        identity: "a variant derived from a parent that removes or disables exactly one component, evaluated under the same sealed contract to isolate that component's contribution",
        definition: "The controlled-removal study from The Agentic Scientist's variants pipeline (Lange, Grillotti, Yamada, Charakorn & Ha, arXiv:2610.18933, 2026): the winning program is compared against baselines and ablated variants — each derived from the parent and differing in exactly the ablated component — under the same sealed evaluator, with cross-task generalization checks. In zed-kask it grounds the experimentation server's variant role: an ablation-role variant requires a parent_variant_id and is evaluated under the experiment's sealed contract.",
        constituents: &["baseline", "ablated component", "sealed evaluation"],
        authority: "operator ruling 2026-10-15 (agentic-scientist-v3 integration, decision D3); Lange, Grillotti, Yamada, Charakorn & Ha, The Agentic Scientist, arXiv:2610.18933 (2026)",
    },
    DerivedConcept {
        term: "experiment_variant",
        aliases: &["variant", "variants", "challenger variant", "challenger"],
        identity: "one genotype configuration registered under one experiment with a role (baseline, challenger or ablation) and an optional parent, measured under that experiment's sealed contract",
        definition: "The unit of comparison in The Agentic Scientist's variants pipeline (Lange, Grillotti, Yamada, Charakorn & Ha, arXiv:2610.18933, 2026): the winning program, its baselines and its ablated variants are each a configuration evaluated under the same sealed evaluator; the ablation entry above is this term's controlled-removal case. In zed-kask it grounds the experimentation server's variant_register: exactly one baseline per experiment, challengers by default, ablations naming their parent, a keyed retry returning the first registration. The nameable violation: a configuration measured outside its experiment's sealed contract and compared as if it were a variant of it.",
        constituents: &["genotype", "baseline", "ablation", "sealed eval contract"],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); Lange, Grillotti, Yamada, Charakorn & Ha, The Agentic Scientist, arXiv:2610.18933 (2026)",
    },
    DerivedConcept {
        term: "run_budget",
        aliases: &["run budget", "max_runs", "run ceiling"],
        identity: "a positive integer max_runs ceiling on the sum of run_count over one experiment's fitness records and final evaluations",
        definition: "The experimentation registry's exact run-count budget: declaration sets budget.max_runs, the store sums recorded fitness and final-evaluation runs, and a record that would exceed the ceiling is refused while exactly-at-ceiling is allowed. It is not a provider-cost reservation, a soft estimate, or ShinkaEvolve's max_api_costs reservation model; those cannot be interchanged with the registry's exact count.",
        constituents: &["experiment", "run"],
        authority: "operator ruling 2026-12-09 (experimentation MCP capability refactor, derived-registry rulings)",
    },
    DerivedConcept {
        term: "continuation",
        aliases: &["inquiry continuation", "continues_experiment_id"],
        identity: "continues_experiment_id: an optional parent experiment id linking a revised inquiry to an earlier experiment, distinct from experiment_key replay",
        definition: "A typed link for a revised inquiry: the parent must exist, the child receives its own id, state, seal, variants, runs, budget and resolution, and the link does not enter the seal fingerprint. Replay means the same declaration retried; continuation means a revised inquiry follows an earlier one. Blank ids are refused, and a replay with a changed or self-referential continuation is refused rather than mutating the parent.",
        constituents: &["experiment", "hypothesis"],
        authority: "operator ruling 2026-12-09 (experimentation MCP capability refactor, derived-registry rulings)",
    },
    DerivedConcept {
        term: "baseline_variant",
        aliases: &["baseline", "control arm", "baseline arm"],
        identity: "the control arm of an experiment: the one variant measured alone, before any challenger spend, whose measured fitness is the comparison point every other variant answers to",
        definition: "SUMO's controlGroup (UXExperimentalTerms.kif: the collection of agents who experienced the experimentalControlProcess of an Experimenting) carried into the variants pipeline of The Agentic Scientist (Lange et al., arXiv:2610.18933, 2026), where the winning program is compared against baselines under the same sealed evaluator. In zed-kask the baseline is the only variant that records fitness before experiment_seal, its pass rate is the headroom attestation the seal stores, and variant_register refuses a second baseline. The nameable violation: a challenger measured with no baseline measurement to compare against.",
        constituents: &["experiment variant", "headroom", "sealed eval contract"],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); SUMO controlGroup (ontologyportal/sumo, UXExperimentalTerms.kif); Lange, Grillotti, Yamada, Charakorn & Ha, The Agentic Scientist, arXiv:2610.18933 (2026)",
    },
    DerivedConcept {
        term: "baseline_measurement",
        aliases: &["baseline-only measurement"],
        identity: "fitness evidence recorded for the baseline-role variant alone before experiment seal, establishing the comparison point and headroom attestation",
        definition: "The act and receipt of measuring only the baseline-role variant under the declared eval contract later fingerprinted by experiment_seal, before any challenger measurement. In zed-kask it records caller-asserted report references and run counts through fitness_record(seal_id=null) and supplies baseline_pass_rate or scientific_headroom to experiment_seal. It is distinct from baseline_variant (the arm) and from post-seal or challenger measurement. Before seal, only the baseline may dispatch or record fitness; after seal, the fingerprinted contract and existing records are permanent. A saturated baseline follows the documented no-headroom rejection and re-declaration path, not silent redesign. The nameable violation is challenger evidence collected before baseline evidence and seal, or fitness evidence lacking required report references or run-count records; authenticity remains a separate check.",
        constituents: &[
            "baseline variant",
            "fitness",
            "headroom",
            "sealed eval contract",
            "preregistration",
        ],
        authority: "operator ruling 2026-12-21 (Boole–LLM research thread request, research run 07192e03c5f5688f; derived-definitions-research.md); experimentation-reference-model.md §3 step 3 and §5 Q6/Q7; hkask-mcp-experimentation server.rs:645-647,674-676,915-917; hkask-experimentation store.rs:1105-1145,1311-1351,1563-1591; Lange et al., The Agentic Scientist, arXiv:2610.18933 (general methodology); Nosek et al., PNAS 2018, doi:10.1073/pnas.1708274114 (general preregistration)",
    },
    DerivedConcept {
        term: "semantic_fidelity",
        aliases: &[],
        identity: "an indirect, scope-bound comparison of source and returned artifacts for preservation of task-relevant meaning under a declared model, task set, and rubric",
        definition: "An operational comparison of source and transformed or returned artifacts against the same tasks and rubric. Ratings and paired results on those tasks may provide fallible evidence; neither directly measures meaning or guarantees the intended result. Formal-semantics checks are separate evidence and do not alone establish semantic fidelity. Performance-difference evidence requires declaring that no external knowledge is added and how the returned artifact is consumed. Results are relative to the declared model, tasks, and rubric, not absolute meaning. Before empirical use, the evidence-producing procedure, adjudication authority, and analysis/stopping parameters must be versioned; this entry does not supply them. The nameable violation is calling a formally valid but meaning-losing transformation semantically faithful.",
        constituents: &[
            "formal semantics",
            "measurement",
            "experimental design",
            "language model",
        ],
        authority: "operator ruling 2026-12-21 (Boole–LLM research thread request, research run 07192e03c5f5688f; derived-definitions-research.md); LINC, doi:10.18653/v1/2023.emnlp-main.313, printed pp.5154-5155,5159,5166; Lahiri, Evaluating LLM-driven User-Intent Formalization for Verification-Aware Languages, arXiv:2406.09757v2, abstract and §§I-C,II-B; Sadowski & Chudziak, On Measuring Semantic Preservation in Legal Ontology Learning, arXiv:2608.12326v1, §§1,3.2,3-4,6 (preprint and domain limitations); OMC Measurement and CSO formal semantics/language model are ontology anchors, not scientific authority for the composition",
    },
    DerivedConcept {
        term: "fitness",
        aliases: &["fitness score", "recorded fitness", "fitness record"],
        identity: "the value of a declared fitness function evaluated over recorded runs of one variant — a measurement cited by report references, never a simulated or model-asserted number",
        definition: "The fitness function of evolutionary computation (CSO 3.5, cso:fitness_function) as GEPA uses it (Agrawal et al., arXiv:2507.19457, 2025): a scalar or per-objective score of a candidate on an evaluation set, from which the Pareto frontier is kept. In zed-kask fitness_record stores per-objective scores with the report references and run count that produced them, sums run counts against the declared budget, and after the seal requires the seal id; the house rule is recorded runs only. The nameable violation: a fitness value with no run behind it.",
        constituents: &[
            "fitness function",
            "experiment variant",
            "reflective prompt evolution",
        ],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); CSO 3.5 fitness_function (cso.kmi.open.ac.uk, released 2025-07-29); Agrawal et al., GEPA, arXiv:2507.19457 (2025)",
    },
    DerivedConcept {
        term: "noise_band",
        aliases: &["noise band", "tie band", "cost band"],
        identity: "the declared tolerance within which two fitness readings of the same eval set count as a tie, fixed before measurement so run-to-run variance cannot be read as an improvement",
        definition: "Georges, Buytaert and Eeckhout's statistically rigorous performance evaluation (OOPSLA 2007): a difference smaller than the run-to-run variance is not a result. GEPA's 10% cost band (Agrawal et al., 2025) is the precedent zed-kask adopted (experimentation-reference-model.md): experiment_propose stores the band as part of the eval contract, experiment_seal fingerprints it, and automated pre-selection may act only on differences outside it. The nameable violation: selecting a variant on a difference inside its own declared band.",
        constituents: &["fitness", "performance regression", "sealed eval contract"],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); Georges, Buytaert & Eeckhout, Statistically Rigorous Java Performance Evaluation, OOPSLA 2007, doi:10.1145/1297027.1297033; Agrawal et al., GEPA, arXiv:2507.19457 (2025)",
    },
    DerivedConcept {
        term: "selection_set",
        aliases: &[
            "selection set",
            "holdout set",
            "held-out set",
            "held-out runs",
        ],
        identity: "the evaluation runs reserved for the final, selection-grade score of a variant, disjoint by reference from every run that gave feedback to its design",
        definition: "GEPA's feedback/selection split (Agrawal et al., arXiv:2507.19457, 2025): candidates are proposed from reflection on one set of trajectories and ranked for the Pareto frontier on another, so the selection score is never the score the proposer optimized against. In zed-kask final_evaluation_record enforces it on report references: a run reference used by any fitness record or earlier final evaluation of the experiment is refused, in both directions, and a reference repeated within one call is refused; whether two references name disjoint data remains the caller's assertion. The nameable violation: a selection score computed on runs the variant was tuned on.",
        constituents: &["test set", "fitness", "reflective prompt evolution"],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); Agrawal et al., GEPA, arXiv:2507.19457 (2025)",
    },
    DerivedConcept {
        term: "sealed_eval_contract",
        aliases: &[
            "sealed eval contract",
            "seal",
            "experiment seal",
            "eval contract",
        ],
        identity: "the declaration's eval_set, fitness_fn, noise_band, rubrics and design_spec frozen under a SHA-256 fingerprint of their stored JSON text, together with one headroom attestation of the measured baseline",
        definition: "The registered protocol of preregistration (Nosek et al., PNAS 2018): the confirmatory contract is fixed before the confirmatory data are inspected, and every later deviation is visible against it. In zed-kask experiment_seal is that registration's receipt: it fingerprints the already-declared contract from the stored row (object key order as declared, never sorted), records the baseline variant, its fitness evidence and its pass rate or scientific headroom criterion, and is permanent — one seal per experiment, an identical retry returns it, a different one is refused, and every later fitness record cites it. dpv:Seal (a certification mark) is a different sense and is not this term's anchor. The nameable violation: an eval contract edited after its seal, or a challenger measured before one exists.",
        constituents: &[
            "preregistration",
            "baseline variant",
            "headroom",
            "noise band",
            "rubric",
        ],
        authority: "operator ruling 2026-11-13 (mcp-tool-review of hkask-mcp-experimentation, EX-A1); Nosek et al., The preregistration revolution, PNAS 115(11):2600–2606 (2018), doi:10.1073/pnas.1708274114",
    },
    DerivedConcept {
        term: "multi_criteria_decision_analysis",
        aliases: &[
            "mcda",
            "multiple criteria decision analysis",
            "swing weighting",
        ],
        identity: "alternatives scored on weighted criteria, aggregated by a value model, with sensitivity analysis on the weights",
        definition: "Decision analysis over several criteria (Belton & Stewart, Multiple Criteria Decision Analysis, 2002): structure criteria, elicit weights (swing weighting per Keeney & Raiffa, Decisions with Multiple Objectives, 1976), score alternatives, aggregate with a weighted-sum value model, and test how the ranking depends on the weights.",
        constituents: &["criterion", "weight", "value model", "sensitivity analysis"],
        authority: "operator ruling 2026-09-25; Belton & Stewart, Multiple Criteria Decision Analysis: An Integrated Approach (2002); Keeney & Raiffa, Decisions with Multiple Objectives (1976)",
    },
    DerivedConcept {
        term: "scientific_debugging",
        aliases: &["root cause analysis", "systematic debugging", "debugging"],
        identity: "make the failure reproducible, hypothesize causes, predict and run one-variable experiments, and conclude only from observed results",
        definition: "Debugging as the scientific method (Zeller, Why Programs Fail, 2009): observe the failure, form hypotheses, derive predictions, test by experiment, and refine until the cause is diagnosed; with Agans's rules (Debugging: The 9 Indispensable Rules, 2002) — make it fail, quit thinking and look, change one thing at a time.",
        constituents: &[
            "reproduction",
            "hypothesis",
            "experiment",
            "regression test",
        ],
        authority: "operator ruling 2026-09-25; Zeller, Why Programs Fail: A Guide to Systematic Debugging (2009); Agans, Debugging: The 9 Indispensable Rules (2002)",
    },
    DerivedConcept {
        term: "gorilla_game",
        aliases: &["gorilla", "gorilla assessment"],
        identity: "in a technology market, the company owning the de facto standard captures outsized, durable returns",
        definition: "The technology-investing model of Moore, Johnson & Kippola, The Gorilla Game (1998): in hypergrowth markets a proprietary, standard-setting architecture with high switching costs makes one company the gorilla, with chimps and monkeys taking the rest.",
        constituents: &["de facto standard", "switching cost", "hypergrowth"],
        authority: "operator ruling 2026-09-25; Moore, Johnson & Kippola, The Gorilla Game (1998)",
    },
    DerivedConcept {
        term: "wardley_map",
        aliases: &["wardley mapping", "wardley maps"],
        identity: "a value chain of components placed on an evolution axis from genesis through custom and product to commodity",
        definition: "Simon Wardley's situational-awareness map (Wardley Maps, 2016): anchor on a user need, lay out the dependent value chain, and position each component by evolution (genesis, custom-built, product, commodity) to see movement and choose strategy.",
        constituents: &["user need", "value chain", "evolution axis"],
        authority: "operator ruling 2026-09-25; Wardley, Wardley Maps (2016)",
    },
    DerivedConcept {
        term: "hidden_champion",
        aliases: &["hidden champions"],
        identity: "a little-known firm that leads its narrow global market niche through focus, depth and closeness to customers",
        definition: "Hermann Simon's category (Hidden Champions of the 21st Century, 2009): a company that is number one to three in its world market, below broad public visibility, holding a narrowly defined niche through customer closeness, deep value chains and globalization of the niche.",
        constituents: &["market niche", "global market share", "customer closeness"],
        authority: "operator ruling 2026-09-25; Simon, Hidden Champions of the 21st Century (2009)",
    },
    DerivedConcept {
        term: "investment_thesis",
        aliases: &["three pillar thesis", "maia thesis structure"],
        identity: "business franchise + management quality + valuation (expectations gap) combine into the thesis on a company",
        definition: "The Merchant Adventures (MAIA) thesis structure: (1) Business/Franchise — what the company does to make money and why it is profitable and growing (how it takes one dollar and turns it into two); (2) Management — why the people running the company are the right ones to keep it growing and making money; (3) Valuation — the expectations the current price discounts, and the gap versus what the business is capable of achieving with quality management or the management it has. The thesis carries its own confirm-or-refute factors (Popper falsifiability).",
        constituents: &[
            "business franchise",
            "management quality",
            "expectations gap",
        ],
        authority: "operator ruling 2026-09-27; Merchant Adventures (John Brooks), Technological Capability and Human Judgment (Substack 138628465)",
    },
    DerivedConcept {
        term: "maia_listening",
        aliases: &["maia listening", "maia v3 listening", "maia method"],
        identity: "an earnings call read through a stance block and seven sections, keeping only claims linked to a strategic path, each cited verbatim from the transcript",
        definition: "The MAIA method's earnings-call listening template (v3): seven sections (margin trajectory, working capital power, moat evidence, capital allocation, expectations gap, guidance versus expectations, management consistency), a horizon model centered on the 12-36 month seam between tactical checkpoints and strategic goals, and a retrieve-cite-verify discipline so every evidence quote is a substring of the source.",
        constituents: &["strategic checkpoint", "horizon model", "verbatim evidence"],
        authority: "operator ruling 2026-09-25 (the MAIA method is the reference model); the MAIA v3 listening template retired 2026-10-18 with the company-research skills — the retrieve-cite-verify discipline it carried survives in grounding-verify",
    },
    DerivedConcept {
        term: "fagan_inspection",
        aliases: &["code inspection", "code review", "formal inspection"],
        identity: "planning -> overview -> preparation -> inspection meeting (defect detection) -> rework -> follow-up, with defects collected, not fixed, during inspection",
        definition: "The formal software inspection of Fagan, Design and code inspections to reduce errors in program development, IBM Systems Journal 15(3) (1976): a structured, role-based examination that separates defect detection from correction and verifies rework in follow-up; complexity reduction per Ousterhout, A Philosophy of Software Design (2018).",
        constituents: &["defect detection", "rework", "follow-up"],
        authority: "operator ruling 2026-09-25; Fagan, Design and code inspections to reduce errors in program development, IBM Systems Journal 15(3) (1976); Ousterhout, A Philosophy of Software Design (2018)",
    },
    DerivedConcept {
        term: "reflective_prompt_evolution",
        aliases: &[
            "gepa",
            "genetic pareto",
            "pareto frontier",
            "non-dominated sort",
        ],
        identity: "evolve text artifacts by reflecting on execution trajectories, mutating and recombining candidates, and keeping the Pareto frontier of non-dominated variants",
        definition: "GEPA (Agrawal et al., GEPA: Reflective Prompt Evolution Can Outperform Reinforcement Learning, arXiv:2507.19457, 2025): natural-language reflection on trajectories proposes prompt mutations, and selection keeps a Pareto frontier; non-dominated sorting and crowding distance follow NSGA-II (Deb, Pratap, Agarwal & Meyarivan, IEEE Transactions on Evolutionary Computation 6(2), 2002).",
        constituents: &["trajectory", "reflection", "mutation", "pareto frontier"],
        authority: "operator ruling 2026-09-25; Agrawal et al., GEPA, arXiv:2507.19457 (2025); Deb, Pratap, Agarwal & Meyarivan, A fast and elitist multiobjective genetic algorithm: NSGA-II, IEEE TEC 6(2) (2002)",
    },
    DerivedConcept {
        term: "transcript_linked_media",
        aliases: &[
            "reduct",
            "reduct video",
            "transcript-based video editing",
            "transcript reel",
        ],
        identity: "a transcript bundled with its media, word-aligned, so editing or selecting text edits the media and correcting the transcript never moves its timings",
        definition: "The Reduct.video model: a recording and its word-level transcript are one linked artifact. Users correct the transcript, highlight and tag passages, and compose reels by selecting transcript ranges, and the video is cut from those ranges; the same operations are exposed through the Reduct API and user interface.",
        constituents: &[
            "word-aligned transcript",
            "highlight",
            "reel",
            "transcript correction",
        ],
        authority: "operator ruling 2026-09-25; Reduct.video product and API (reduct.video)",
    },
    DerivedConcept {
        term: "entropy",
        aliases: &[
            "shannon entropy",
            "information entropy",
            "conditional entropy",
        ],
        identity: "H = -sum p log p, conditional on a knowledge state",
        definition: "An observer's uncertainty over the distribution consistent with what is known. Jaynes's maximum-entropy reading of Boltzmann: the same formal quantity serves statistical mechanics (multiplicity of microstates) and information theory (an observer's uncertainty), and it is always conditional on a knowledge state. Task entropy is the multiplicity of answers consistent with the specification plus everything the system has compiled.",
        constituents: &["probability distribution", "knowledge state"],
        authority: "operator ruling 2026-09-27; Shannon (1948), A Mathematical Theory of Communication; Jaynes (1957), Information Theory and Statistical Mechanics",
    },
    DerivedConcept {
        term: "deterministic_computation",
        aliases: &["deterministic compute"],
        identity: "execution with multiplicity 1: same input, one output",
        definition: "Computation whose output is a function of its input — the program is an executable proof that the answer is pinned. Enforces zero conditional entropy relative to the spec, which is why deterministic machines serve as trust anchors. Spec errors remain upstream epistemic risk no paradigm removes.",
        constituents: &["program", "input", "specification"],
        authority: "operator ruling 2026-09-27; Turing (1936), On Computable Numbers, with an Application to the Entscheidungsproblem",
    },
    DerivedConcept {
        term: "probabilistic_computation",
        aliases: &["probabilistic compute", "learned computation"],
        identity: "execution with multiplicity > 1: same input, distribution over outputs",
        definition: "Computation whose output is a sample from a learned approximation of a posterior — the model's knowledge limit, not the world's and not the user's. Indexical: varies with the training distribution. Model confidence is not task probability; calibration against resolved outcomes re-ties the machine's distribution to the world's.",
        constituents: &[
            "learned model",
            "training distribution",
            "posterior approximation",
        ],
        authority: "operator ruling 2026-09-27; Gershman & Goodman (2014), Amortized Inference in Learning; Hu, Jain & Elmoznino (2024), Amortizing intractable inference in large language models, arXiv:2310.04363",
    },
    DerivedConcept {
        term: "probabilistic_reasoning",
        aliases: &[
            "probabilistic inference",
            "plausible inference",
            "plausible reasoning",
        ],
        identity: "structured inference under uncertainty: representing degrees of belief over hypotheses as probabilities and revising them coherently as evidence arrives",
        definition: "Reasoning under incomplete information using probability theory as extended logic (Jaynes, Probability Theory: The Logic of Science, 2003) and graphical/causal belief revision (Pearl, Probabilistic Reasoning in Intelligent Systems, 1988). Distinct from probabilistic_computation (sampling from a learned model): probabilistic_reasoning governs when a step requires contextual interpretation, synthesis, hypothesis generation, or ambiguity resolution with no cheap deterministic oracle, and pairs those judgments with a named deterministic gate or external calibration/resolution mechanism.",
        constituents: &[
            "bayesian_inference",
            "probabilistic_computation",
            "calibrated_forecast",
        ],
        authority: "operator ruling 2026-11-20; Pearl (1988), Probabilistic Reasoning in Intelligent Systems; Jaynes (2003), Probability Theory: The Logic of Science",
    },
    DerivedConcept {
        term: "verification_oracle",
        aliases: &["oracle", "deterministic checker"],
        identity: "a named deterministic procedure that settles a candidate answer at bounded cost",
        definition: "The collapse path for a probabilistic proposal: verifying a candidate is routinely orders of magnitude cheaper than generating it by search (a P/NP-shaped asymmetry). Every D label names its oracle; a D label with no real oracle is checkably wrong. The set of cheap oracles is the verification-cost frontier, and it moves as tooling improves.",
        constituents: &[
            "candidate answer",
            "cost bound",
            "verification-cost frontier",
        ],
        authority: "operator ruling 2026-09-27; Turing (1939), Systems of Logic Based on Ordinals",
    },
    DerivedConcept {
        term: "calibrated_forecast",
        aliases: &["calibrated prediction", "calibrated forecasting"],
        identity: "a probability assignment scored against resolved outcomes",
        definition: "The collapse path when no characterizable posterior exists and no cheap oracle can settle the question: judgment quantified as probability and re-tied to the world by external ground truth — resolved outcomes, Brier scoring. The discipline that keeps probabilistic computation honest at the knowledge frontier.",
        constituents: &["probability assignment", "resolved outcome", "brier score"],
        authority: "operator ruling 2026-09-27; Tetlock & Gardner (2015), Superforecasting; Brier (1950), Verification of forecasts expressed in terms of probability",
    },
    DerivedConcept {
        term: "bayesian_inference",
        aliases: &["bayes rule", "bayesian updating", "posterior update"],
        identity: "posterior odds = prior odds x likelihood ratio",
        definition: "Updating a prior probability into a posterior as evidence arrives, per Bayes's theorem. The explicit-probabilistic collapse path: the posterior is the best characterizable distribution, and each observation re-weights it. The reference discipline for evidence-weighted belief revision.",
        constituents: &["prior probability", "likelihood", "posterior probability"],
        authority: "operator ruling 2026-09-27; Bayes (1763), An Essay towards solving a Problem in the Doctrine of Chances; Laplace (1812), Theorie analytique des probabilites",
    },
    DerivedConcept {
        term: "finite_game",
        aliases: &["carse finite game"],
        identity: "play to end the game: fixed rules, known players, a horizon at which it ends and a winner is declared",
        definition: "Carse's finite game: played for the purpose of winning, with fixed rules, identifiable players, and an agreed horizon at which it ends. Its questions are resolvable — they terminate on an oracle or a resolved outcome, not a maintained position.",
        constituents: &["rules", "players", "horizon", "winning"],
        authority: "operator ruling 2026-09-27; Carse (1986), Finite and Infinite Games",
    },
    DerivedConcept {
        term: "repeated_game",
        aliases: &["iterated game", "repeated interaction"],
        identity: "a stage game played over multiple rounds, where history conditions future play",
        definition: "The repeated (iterated) game of game theory: the same stage game played over rounds, each round's outcome conditioning the next. Reputation, reciprocity and cooperation emerge from repetition — the folk-theorem ground. Its questions are about maintained conditions across rounds, not one-shot resolution.",
        constituents: &["stage game", "history", "strategy", "reputation"],
        authority: "operator ruling 2026-09-27; Fudenberg & Tirole (1991), Game Theory",
    },
    DerivedConcept {
        term: "syntax",
        aliases: &["syntactic", "form", "formal form"],
        identity: "the form side of representation: an alphabet plus formation rules that determine which configurations are well-formed, independent of interpretation",
        definition: "Representation as shape and protocol: the rules over an alphabet that decide which configurations are well-formed, and the shape-preserving transformations between them. Autonomous from meaning in study (Chomsky: syntax can be investigated with the methods of formal logic and mathematics) while serving as the calculus in which formal semantics is stated (Tarski). Syntactic questions are mechanically decidable relative to their grammar - the pole where validation is cheapest.",
        constituents: &["alphabet", "formation rule", "well-formedness"],
        authority: "operator ruling 2026-09-28; Chomsky (1957), Syntactic Structures; Tarski (1944), The Semantic Conception of Truth",
    },
    DerivedConcept {
        term: "semantics",
        aliases: &["meaning", "semantic content"],
        identity: "the meaning side of representation: what expressions denote and the use they have, beyond their form",
        definition: "Representation as meaning: the relation between expressions and what they are about - Tarski's semantic conception (truth and denotation, exact for formalized languages) and Wittgenstein's meaning-as-use (natural-language meaning lives in the practice that uses it). Semantic questions are not settled by form-checking in general; they are grounded against a world, a registry, or resolved outcomes - the pole where verification is costliest and human judgment is load-bearing.",
        constituents: &["denotation", "truth conditions", "use"],
        authority: "operator ruling 2026-09-28; Tarski (1944), The Semantic Conception of Truth; Wittgenstein (1953), Philosophical Investigations",
    },
    DerivedConcept {
        term: "determinism",
        aliases: &["deterministic", "deterministic process"],
        identity: "same cause, same effect: state evolution with multiplicity 1 - the successor state is a function of state and input, with no distribution over outcomes",
        definition: "The property of a process whose course is pinned: given the same state and input, the same successor follows, with no multiplicity of outcomes. The general form of deterministic_computation: a guarantee about the process, not about correctness - a deterministic machine can be deterministically wrong, and spec errors remain upstream epistemic risk that no determinism removes.",
        constituents: &["state", "transition function", "multiplicity 1"],
        authority: "operator ruling 2026-09-28; Turing (1936), On Computable Numbers, with an Application to the Entscheidungsproblem",
    },
    DerivedConcept {
        term: "computation",
        aliases: &["computing", "effective computation"],
        identity: "the effective derivation of outputs from inputs by finite mechanical steps - what a symbol system does when it carries out a procedure",
        definition: "Turing's effective calculability made mechanical: the step-derivation of outputs from inputs by finite operations, instantiated equally by hardware, by formal systems, and by the programmed symbol systems that are the real object of study (Newell and Simon: the machine, not just the hardware). The neutral substrate both deterministic and probabilistic processes run on - the P-axis describes the guarantee, not the substrate: execution with multiplicity 1 is deterministic, execution whose output is a distribution is probabilistic.",
        constituents: &[
            "effective procedure",
            "finite steps",
            "input-output relation",
        ],
        authority: "operator ruling 2026-09-28; Turing (1936), On Computable Numbers; Newell and Simon (1976), Computer Science as Empirical Inquiry: Symbols and Search",
    },
    DerivedConcept {
        term: "template",
        aliases: &["scaffold", "prompt template"],
        identity: "a parameterized form: fixed scaffold content with substitution slots, instantiated deterministically by binding its variables to a context",
        definition: "A deterministic scaffold for probabilistic output: fixed content with slots whose binding is a pure function of a context map - render with multiplicity 1 - consumed by a model whose continuation is probabilistic. The registry instance is the project's Jinja2 template contract: a typed input contract, a deterministic render, and a prompt whose value lies in what the model does with it. Templates pin the form so generation can spend itself on content.",
        constituents: &["fixed scaffold", "substitution slot", "context binding"],
        authority: "operator ruling 2026-09-28; Jinja2 templating semantics (Pallets Projects); registry instance kask/registry/templates/",
    },
    DerivedConcept {
        term: "procedural_knowledge_ontology",
        aliases: &["PKO", "Procedural Knowledge Ontology"],
        identity: "procedures and their executions: a procedure is a plan for how something is done; executing it instantiates the plan's steps and can be assessed against it",
        definition: "The Procedural Knowledge Ontology (PKO): Carriero, Scrocca, Baroni, Azzini and Celino, 'Procedural Knowledge Ontology (PKO)', ESWC 2025 (doi:10.1007/978-3-031-94578-6_19; arXiv:2503.20634; https://w3id.org/pko) — explicit modeling of procedures, their executions and related resources, reusing and extending P-Plan, PROV-O and Dublin Core. Bridged in kask/crates/hkask-bridge-ontology/src/pko.rs, which loads the full v2.0.0 ontology from sources/.",
        constituents: &["procedure", "step", "step execution"],
        authority: "operator ruling 2026-09-28 (reference-set integration directive); Carriero et al., 'Procedural Knowledge Ontology (PKO)', ESWC 2025, doi:10.1007/978-3-031-94578-6_19",
    },
    DerivedConcept {
        term: "golem_narrative_ontology",
        aliases: &[
            "GOLEM",
            "GOLEM ontology",
            "Golem Ontology for Narrative and Fiction",
        ],
        identity: "narrative and fiction as interconnected systems — events, characters, social relationships, settings, narrative inference — modeled independently of any single domain",
        definition: "The GOLEM Ontology for Narrative and Fiction: Pianzola, Pannach, Cheng, Yang and Scotti (GOLEM Lab), ontology v1.1 (https://w3id.org/golem/ontology, doi:10.5281/zenodo.14911396, CC BY 4.0), an extension of CIDOC-CRM and LRMoo; the paper is Pianzola, Cheng, Pannach, Yang and Scotti, 'The GOLEM Ontology for Narrative and Fiction', Humanities 14(10):193 (MDPI, 2025). Bridged in kask/crates/hkask-bridge-ontology/src/golem.rs.",
        constituents: &["gc:G5_Narrative_Event", "character", "gc:G12_Setting"],
        authority: "operator ruling 2026-09-28 (reference-set integration directive); Pianzola et al., GOLEM Ontology v1.1, doi:10.5281/zenodo.14911396; Pianzola et al., Humanities 14(10):193 (2025)",
    },
    DerivedConcept {
        term: "media_creation_ontology",
        aliases: &[
            "MovieLabs OMC",
            "OMC",
            "Ontology for Media Creation",
            "MovieLabs Ontology for Media Creation",
        ],
        identity: "media production workflows — creative works, assets, and the capture to post to distribution pipeline — as named entities and relations for interoperable production software",
        definition: "The MovieLabs Ontology for Media Creation (OMC), MovieLabs (https://movielabs.com/ontology-for-media-creation/; official RDF artifact github.com/MovieLabs/OMC, omc.ttl v2.8, namespace https://movielabs.com/omc/rdf/schema/v2.8#): a published multi-part specification of the concepts and relations of media creation workflows. Bridged in kask/crates/hkask-bridge-ontology/src/omc.rs.",
        constituents: &["creative work", "asset", "production workflow"],
        authority: "operator ruling 2026-09-28 (reference-set integration directive); MovieLabs, Ontology for Media Creation, https://movielabs.com/ontology-for-media-creation/",
    },
    DerivedConcept {
        term: "scientific_evidence_ontology",
        aliases: &[
            "SEPIO",
            "Scientific Evidence and Provenance Information Ontology",
        ],
        identity: "scientific claims, the evidence lines that support or dispute them, and the methods, tools and agents that produced the evidence",
        definition: "The Scientific Evidence and Provenance Information Ontology (SEPIO): Brush, Shefchek and Haendel, 'SEPIO: A Semantic Model for the Integration and Analysis of Scientific Evidence', ICBO 2016 (https://ceur-ws.org/Vol-1747/IT605_ICBO2016.pdf), Monarch Initiative, OBO namespace purl.obolibrary.org/obo/SEPIO_ (OWL release 2023-06-13; the project's current linkML model at https://w3id.org/sepio-model is the open migration choice noted in the bridge). Bridged in kask/crates/hkask-bridge-ontology/src/sepio.rs.",
        constituents: &["assertion", "evidence line", "provenance"],
        authority: "operator ruling 2026-09-28 (reference-set integration directive); Brush, Shefchek and Haendel, ICBO 2016; Monarch Initiative SEPIO-ontology (OWL release 2023-06-13)",
    },
    DerivedConcept {
        term: "bayesian_network",
        aliases: &["bayes network", "bayesian net", "belief network"],
        identity: "a DAG of random variables, each with a conditional probability table over its parents; the joint distribution is the product of the conditionals; queries are answered by marginalization over the joint",
        definition: "Pearl's network formalism (Probabilistic Reasoning in Intelligent Systems, 1988): structure as a directed acyclic graph, quantification as conditional probability tables, and inference as marginalization — per-node marginals from the joint without enumerating it wholesale. The nameable violation: a 'marginal' computed by averaging a conditional over one parent while ignoring the others, or a joint assembled from conditionals whose CPT arity is not 2^parents for binary events.",
        constituents: &[
            "bayesian_inference",
            "conditional probability",
            "directed acyclic graph",
        ],
        authority: "operator ruling 2026-10-02; Pearl, Probabilistic Reasoning in Intelligent Systems, Morgan Kaufmann (1988)",
    },
    DerivedConcept {
        term: "discounted_cash_flow",
        aliases: &["dcf", "discounted cashflow"],
        identity: "intrinsic value = present value of projected free cash flows + terminal value, discounted at the cost of capital over a staged horizon",
        definition: "The Williams (1938) origin made operational by Damodaran (Investment Valuation, 2012): value is the sum of discounted expected free cash flows over an explicit stage plus a discounted terminal value; the discount rate is the cost of capital (WACC for the enterprise). The nameable violation: a 'DCF' that omits the terminal value, discounts at a rate unrelated to the capital's cost, or treats a price as an input rather than an output.",
        constituents: &[
            "free cash flow",
            "terminal value",
            "cost of capital",
            "present value",
        ],
        authority: "operator ruling 2026-10-02; Damodaran, Investment Valuation, Wiley (2012); Williams, The Theory of Investment Value, Harvard University Press (1938)",
    },
    DerivedConcept {
        term: "arbitrage",
        aliases: &["arb", "riskless profit"],
        identity: "a price divergence between equivalent claims permitting riskless profit; divergences within the transaction-cost band are not actionable",
        definition: "The law of one price enforced by arbitrage (Hull, Options, Futures and Other Derivatives): equivalent claims must trade at the same price once financing and carrying costs are accounted; a divergence beyond the transaction-cost band — the sum of spreads, fees and slippage on both legs — is the arbitrage signal, and a divergence within the band is coherent pricing. The nameable violation: calling an in-band divergence an arbitrage opportunity, or measuring the gap without the cost band.",
        constituents: &["law of one price", "transaction cost", "price divergence"],
        authority: "operator ruling 2026-10-02; Hull, Options, Futures and Other Derivatives; the law of one price / no-arbitrage principle",
    },
    DerivedConcept {
        term: "preventive_maintenance",
        aliases: &["preventative maintenance", "pm maintenance"],
        identity: "maintenance carried out to mitigate degradation and reduce the probability of failure",
        definition: "IEC 60050-192:2015 IEV 192-06-05, verbatim: maintenance carried out to mitigate degradation and reduce the probability of failure. Its siblings by the same vocabulary: condition-based maintenance (IEV 192-06-07, assessment of physical condition) and scheduled maintenance (IEV 192-06-12, a specified time schedule) — the calendar cadence backed by a measured condition. Note 2 to entry: preventive maintenance can sometimes be performed without disabling the item (on-line maintenance, IEV 192-06-30) — the maintenance pass over a running machine is exactly that.",
        constituents: &["degradation", "probability of failure"],
        authority: "operator ruling 2026-10-10; IEC 60050-192:2015, IEV 192-06-05 (Electropedia, publication 2024-03-08)",
    },
    DerivedConcept {
        term: "condition_based_maintenance",
        aliases: &["cbm", "conditional maintenance"],
        identity: "preventive maintenance based on the assessment of physical condition",
        definition: "IEC 60050-192:2015 IEV 192-06-07, verbatim: preventive maintenance based on the assessment of physical condition. Note 1 to entry: the condition assessment can be by operator observation, conducted according to a schedule, or by condition monitoring (IEV 192-06-28) of system parameters. The trigger is a measured state, not the calendar — a threshold crossed, a deviation observed. The staleness warning that fires when the last successful weekly update exceeds seven days is condition-based maintenance in exactly this sense: the schedule (IEV 192-06-12) is backed by a measured condition.",
        constituents: &["preventive maintenance", "physical condition assessment"],
        authority: "operator ruling 2026-10-10; IEC 60050-192:2015, IEV 192-06-07 (Electropedia, publication 2024-03-08)",
    },
    DerivedConcept {
        term: "cache",
        aliases: &["caching"],
        identity: "a hardware or software component that stores data so that future requests for that data can be served faster",
        definition: "The stored data might be the result of an earlier computation or a copy of data stored elsewhere. A cache hit serves the request from the cache; a miss recomputes or reads the slower backing store — the more requests served from the cache, the faster the system performs. The defining maintenance property follows from the identity: a cache is deletable exactly when re-derivation (recomputation or refetch) is available and cheaper than storage — the recoverability leg of probe-before-delete. Hardlink-shared caches (uv) free fewer blocks than their du size; a cache's apparent size is an upper bound on reclaimable space.",
        constituents: &["stored data", "future requests"],
        authority: "operator ruling 2026-10-10; Wikipedia, Cache (computing) (2026-10-10 revision) — the registry's Wikidata-citation practice (cf. pdca_cycle Q820214)",
    },
    DerivedConcept {
        term: "system_health_monitoring",
        aliases: &["health monitoring", "shm"],
        identity: "continuous or periodic acquisition of data about a system's state, compared against expected conditions, to surface degradation or deviation before failure",
        definition: "An integrated technical framework that continuously or periodically acquires data about the state of a subject — a machine, a structure, a service — for early fault diagnosis (IEEE Technology Navigator, Health Monitoring System; Tsalapati & Koubarakis, SHM ontology, ISWC 2023). The sense leg of a cybernetic feedback loop (Wiener 1948; Ashby 1956; this registry, operator ruling 2026-09-18): measurement compared against a set point, the deviation driving action whose effect enters the next measurement. A health check that measures but never compares (no thresholds, no warnings) is monitoring in name only — a silent leg is a broken loop.",
        constituents: &[
            "state acquisition",
            "expected condition",
            "deviation signal",
        ],
        authority: "operator ruling 2026-10-10; IEEE Technology Navigator (Health Monitoring System); Tsalapati & Koubarakis, SHM: A Light-weight, Mid-level Ontology for Reliable System Health Monitoring (ISWC 2023)",
    },
    DerivedConcept {
        term: "fine_tuning",
        aliases: &["fine tuning", "finetuning", "fine-tune"],
        identity: "continued training of a pre-trained model on task-specific data, adapting its weights — fully or through parameter-efficient adapters such as LoRA — without changing the architecture",
        definition: "The machine-learning sense: a model whose parameters were learned by pre-training on a large corpus is trained further on a smaller, task-specific dataset, so its behaviour adapts to the task while the architecture stays fixed. In zed-kask it names the ML concept as it appears in research content &mdash; the tree performs no fine-tuning (the training pipeline was removed 2026-10-17, out of scope for the co-researcher mandate). The research-area anchor is CSO 3.5's fine-tuning learning topic, with its neural, memory-efficient and parameter-efficient sub-topics; ISO/IEC 22989:2022 — the AI concepts vocabulary — defines training, machine learning and retraining but not fine-tuning, so no ISO definition is cited.",
        constituents: &["machine learning", "model"],
        authority: "operator ruling 2026-10-13; CSO 3.5, cso:fine-tuning_learning (vendored pin)",
    },
    DerivedConcept {
        term: "skill",
        aliases: &["agent skill", "skill artifact"],
        identity: "persistent natural-language behavioral source specifying reusable task behavior, managed as an independently identified software unit, activated by a skills-compatible agent host",
        definition: "The Skillware sense (Fan & Lan, arXiv:2607.18970v3, vendored pin): a Skill Artifact is 'an addressable artifact whose primary behavioral source specifies reusable task behavior for activation and execution by a skills-compatible agent' (3.2), and a Skillware Unit is 'the separately addressable identity that acquires, activates, versions, maintains, and removes the carrier' (3.2). Three necessary conditions operationalize category membership: behavioral primacy, independent software identity, and an Agent Host execution relationship (abstract). In zed-kask a skill is the SKILL.md + templates unit loaded by agent_skills — the system's capability unit.",
        constituents: &["task", "agent"],
        authority: "operator ruling 2026-10-13 (open-loops proposal adopted); Fan & Lan, Skillware: A Software Ontology and Engineering Lifecycle for Persistent Behavioral Artifacts, arXiv:2607.18970v3 (vendored pin, SOURCES.lock line 251)",
    },
    DerivedConcept {
        term: "training",
        aliases: &["model training"],
        identity: "process to determine or improve the parameters of a machine learning model by using training data",
        definition: "The machine-learning sense (ISO/IEC 22989:2022, 3.3.15, cite-only — ISO bytes are copyrighted, never vendored): 'process to determine or to improve the parameters of a machine learning model, based on a machine learning algorithm, by using training data' (the source text carries inline cross-references to 3.1.23, 3.2.10 and 3.3.16, elided here). The nameable violation is applying it to non-ML senses (workforce training). In zed-kask it names the ML concept as it appears in research content — the tree performs no model training (the training pipeline was removed 2026-10-17, out of scope for the co-researcher mandate). No cso:training topic exists in CSO 3.5 (grepped), so the derived ruling is the honest path, never a fabrication over a published anchor.",
        constituents: &["machine learning", "model"],
        authority: "operator ruling 2026-10-13 (open-loops proposal adopted); ISO/IEC 22989:2022, 3.3.15",
    },
    DerivedConcept {
        term: "narrative",
        aliases: &[],
        identity: "a structured account of events, characters, social relationships and settings whose components influence one another, modeled domain-independently of any single work",
        definition: "The GOLEM sense (Pianzola et al., GOLEM Ontology v1.1, vendored pin): 'Narrative phenomena can be viewed as interconnected systems in which various components influence one another', with the key elements of narrative structure — events, characters, social relationships, and settings — interrelating (golem_v1-1.ttl ontology description); GOLEM models narratives and fiction independently of their specific domains, as an extension of CIDOC-CRM and LRMoo. The bare term matches no gc: topic under exact normalization, so the derived ruling is the honest path.",
        constituents: &["character", "work"],
        authority: "operator ruling 2026-10-13 (open-loops proposal adopted); Pianzola et al., GOLEM Ontology for Narrative and Fiction v1.1, doi:10.5281/zenodo.14911396 (vendored pin)",
    },
    DerivedConcept {
        term: "fitts_law",
        aliases: &["fitts's law", "fittss law", "fitts law"],
        identity: "movement time to acquire a target is a logarithmic function of the ratio of distance to target width: MT = a + b log2(2D / W)",
        definition: "Paul M. Fitts, 'The information capacity of the human motor system in controlling the amplitude of movement', Journal of Experimental Psychology 47(6):381-391 (1954): small or distant interactive targets increase acquisition time and error rate. In zed-kask it grounds kask-seam-audit's minimum target-width floor (28-32px mouse floor) in the measured-layout loop.",
        constituents: &["target width", "distance", "movement time"],
        authority: "operator ruling 2026-10-14 (Cohort 1 skill-corpus audit); Fitts, Journal of Experimental Psychology 47(6):381-391 (1954)",
    },
    DerivedConcept {
        term: "requisite_variety",
        aliases: &[
            "law of requisite variety",
            "ashby's law",
            "ashbys law",
            "ashby requisite variety",
        ],
        identity: "only variety can destroy variety: a regulator's variety of responses must be at least as large as the variety of disturbances it must regulate (V_R >= V_D - V_O)",
        definition: "W. Ross Ashby, An Introduction to Cybernetics (1956), Ch. 11 'Requisite Variety': for a regulator to hold outcomes within an acceptable target set against a set of disturbances, its repertoire of distinct responses must span the disturbance classes. In zed-kask it grounds pragmatic-cybernetics and self-improvement's variety check across PDCA iterations.",
        constituents: &["cybernetic_feedback_loop", "disturbance", "regulator"],
        authority: "operator ruling 2026-10-14 (Cohort 1 skill-corpus audit); Ashby, An Introduction to Cybernetics (1956), Ch. 11",
    },
    DerivedConcept {
        term: "spin_glass",
        aliases: &[
            "spin glasses",
            "frustrated landscape",
            "replica symmetry breaking",
        ],
        identity: "a disordered system with competing (frustrated) interactions whose rugged energy landscape has exponentially many metastable valleys separated by energy barriers, breaking ergodicity",
        definition: "Giorgio Parisi, 'Infinite Number of Order Parameters for Spin-Glasses', Physical Review Letters 43(23):1754 (1979), doi:10.1103/physrevlett.43.1754 (Nobel Prize in Physics 2021), over the Sherrington-Kirkpatrick model (1975): competing constraints prevent simultaneous satisfaction (frustration), trapping the system in local metastable valleys that store history and cannot be exited by local hill-climbing without crossing an energy barrier. In zed-kask it grounds gradient-hunter's substrate ontology for non-ergodic code/system deserts.",
        constituents: &["frustration", "metastable state", "energy barrier"],
        authority: "operator ruling 2026-10-14 (Cohort 1 skill-corpus audit); Parisi, Physical Review Letters 43(23):1754 (1979), doi:10.1103/physrevlett.43.1754",
    },
    DerivedConcept {
        term: "allosteric_regulation",
        aliases: &[
            "allostery",
            "allosteric coupling",
            "allosteric population shift",
            "mwc model",
        ],
        identity: "effector binding at a distal site shifts the conformational ensemble population at the active site without direct steric contact",
        definition: "Monod, Wyman & Changeux, 'On the nature of allosteric transitions: a plausible model', Journal of Molecular Biology 12(1):88-118 (1965): regulation at a distance through a conformational equilibrium shift across coupled states. In zed-kask it grounds gradient-hunter's allosteric population shift shape and broken-allosteric-coupling reason class when an upstream context or task fails to shift an orchestrator's downstream strategy ensemble.",
        constituents: &["distal site", "conformational ensemble", "coupling"],
        authority: "operator ruling 2026-10-14 (Cohort 1 skill-corpus audit); Monod, Wyman & Changeux, Journal of Molecular Biology 12(1):88-118 (1965)",
    },
    DerivedConcept {
        term: "regression_discontinuity_design",
        aliases: &["regression discontinuity", "rdd"],
        identity: "causal identification of a treatment effect from a discontinuous jump in outcome at a known assignment threshold along a continuous running variable",
        definition: "Thistlethwaite & Campbell, 'Regression-discontinuity analysis: An alternative to the ex post facto experiment', Journal of Educational Psychology 51(6):309-317 (1960): observations just below and just above a deterministic cutoff are comparable, so a step change at the threshold identifies the local regime effect. In zed-kask it grounds gradient-hunter's regression-discontinuity boundary shape.",
        constituents: &["running variable", "threshold", "treatment effect"],
        authority: "operator ruling 2026-10-14 (Cohort 1 skill-corpus audit); Thistlethwaite & Campbell, Journal of Educational Psychology 51(6):309-317 (1960)",
    },
    DerivedConcept {
        term: "kanban",
        aliases: &[
            "kanban method",
            "kanban board",
            "kanban system",
            "pull system",
        ],
        identity: "a visual pull system that makes work visible across workflow stages and regulates flow by bounding work in progress",
        definition: "Taiichi Ohno, Toyota Production System: Beyond Large-Scale Production (1988; Japanese ed. 1978), and David J. Anderson, Kanban: Successful Evolutionary Change for Your Technology Business (2010): work items move across explicit workflow states only when downstream capacity is available (pull, not push), with explicit column policies and WIP limits governing flow. In zed-kask it grounds hkask-mcp-kata-kanban and the kanban-task-management skill.",
        constituents: &["workflow state", "pull signal", "work_in_progress_limit"],
        authority: "operator ruling 2026-10-14 (Cohort 2 skill-corpus audit); Ohno, Toyota Production System (1988); Anderson, Kanban: Successful Evolutionary Change for Your Technology Business (2010)",
    },
    DerivedConcept {
        term: "work_in_progress_limit",
        aliases: &["wip limit", "wip limits", "work-in-progress limit"],
        identity: "an explicit upper bound on the number of work items concurrently in a workflow state, turning capacity saturation into a visible pull signal",
        definition: "David J. Anderson, Kanban (2010), grounded in Little's Law (John D. C. Little, 'A Proof for the Queuing Formula: L = lambda W', Operations Research 9(3):383-387, 1961): bounding concurrent work in progress (L) bounds average lead time (W = L / lambda) and surfaces bottlenecks immediately instead of buffering queues. In zed-kask it grounds KanbanColumn::wip_limit and kanban-task-management's WIP-limit gate before moving tasks into InProgress or Review.",
        constituents: &["kanban", "concurrency bound", "lead time"],
        authority: "operator ruling 2026-10-14 (Cohort 2 skill-corpus audit); Anderson, Kanban (2010); Little, Operations Research 9(3):383-387 (1961)",
    },
    DerivedConcept {
        term: "invest_criteria",
        aliases: &["invest", "invest backlog item", "invest task decomposition"],
        identity: "six quality criteria for a well-formed work item: Independent, Negotiable, Valuable, Estimable, Small, and Testable",
        definition: "Bill Wake, 'INVEST in Good Stories, and SMART Tasks' (xp123.com, August 17, 2003): a work item or user story is ready for execution when it is Independent (minimal order coupling), Negotiable (captures essence, not over-constrained contract details), Valuable (delivers observable outcome), Estimable (understood well enough to size), Small (completable within one iteration), and Testable (carries falsifiable acceptance criteria). In zed-kask it grounds kanban-task-management's decomposition rubric.",
        constituents: &["independence", "value", "testability"],
        authority: "operator ruling 2026-10-14 (Cohort 2 skill-corpus audit); Wake, 'INVEST in Good Stories, and SMART Tasks' (2003)",
    },
    DerivedConcept {
        term: "fermi_decomposition",
        aliases: &[
            "fermi estimation",
            "fermi problem",
            "fermi breakdown",
            "fermi sub-questions",
        ],
        identity: "decomposing an unknown quantity or probability into a structured combination of smaller, more checkable sub-estimates so errors partially cancel",
        definition: "Enrico Fermi's order-of-magnitude decomposition method, operationalized for probabilistic forecasting by Tetlock & Gardner, Superforecasting: The Art and Science of Prediction (2015), Ch. 5: break a complex target question into tractable constituent sub-questions (knowable vs unknowable drivers), estimate each component explicitly, and combine them mathematically. In zed-kask it grounds superforecasting's Stage 1 (stage_1_fermi_decompose.j2), scenario_calibrate's sub_questions, and kanban_goal_create's observable criteria decomposition.",
        constituents: &["sub-question", "component estimate", "superforecasting"],
        authority: "operator ruling 2026-10-14 (Cohort 2 skill-corpus audit); Tetlock & Gardner, Superforecasting (2015); Fermi estimation (Wikidata Q1141521)",
    },
    DerivedConcept {
        term: "reference_class_forecasting",
        aliases: &["reference class", "outside view", "base rate anchoring"],
        identity: "anchoring a prediction on the empirical distribution (base rate) of outcomes in a relevant reference class of past cases before adjusting for case-specific inside-view particulars",
        definition: "Kahneman & Tversky, 'Intuitive prediction: Biases and corrective procedures', TIMS Studies in Management Science 12:313-327 (1979), and Flyvbjerg, 'From Nobel Prize to Project Management: Getting Risks Right', Project Management Journal 37(3):5-15 (2006); operationalized in Tetlock & Gardner, Superforecasting (2015), Ch. 3: select an empirical reference class of comparable historical instances, establish its statistical base rate first (the outside view), and only then adjust toward case-specific causal evidence (the inside view). In zed-kask it grounds superforecasting's Stage 2 (stage_2_outside_view.j2) and scenario_calibrate's reference_class / base_rate fields.",
        constituents: &["base rate", "outside view", "inside view"],
        authority: "operator ruling 2026-10-14 (Cohort 2 skill-corpus audit); Kahneman & Tversky (1979); Flyvbjerg, Project Management Journal 37(3):5-15 (2006); Tetlock & Gardner, Superforecasting (2015)",
    },
    DerivedConcept {
        term: "critical_uncertainties",
        aliases: &["critical uncertainty", "scenario axes"],
        identity: "the two independent driving forces rated highest in both importance for the focal decision and uncertainty of outcome, forming the orthogonal axes of a 2x2 scenario matrix",
        definition: "Peter Schwartz, The Art of the Long View: Planning for the Future in an Uncertain World (1991; Wilk review doi:10.1016/0024-6301(91)90051-o): after mapping STEEP driving forces on importance and uncertainty, select the two most impactful and uncertain forces that are causally independent of each other to span four divergent quadrant futures. In zed-kask it grounds scenario-planning's Phase 2b (driving-forces.j2 and axes-and-narratives.j2).",
        constituents: &["scenario_planning", "driving force", "uncertainty"],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Schwartz, The Art of the Long View (1991), doi:10.1016/0024-6301(91)90051-o",
    },
    DerivedConcept {
        term: "early_warning_indicators",
        aliases: &[
            "early indicators",
            "early-warning indicator",
            "leading indicators",
            "scenario tripwires",
        ],
        identity: "observable, measurable signals tracked after scenario construction that reveal which scenario trajectory is beginning to unfold and trigger contingent strategies",
        definition: "Peter Schwartz, The Art of the Long View (1991), Step 8 'Selection of Leading Indicators and Signposts', and Thomas J. Chermack, Scenario Planning in Organizations (2011; doi:10.1177/1534484304270637): concrete, observable tripwires tied to specific scenario narratives that monitor which future is materializing in time to activate contingent hedges. In zed-kask it grounds scenario-planning's implications-indicators.j2 and scenario_assess's has_early_warning_indicators metric.",
        constituents: &[
            "scenario_planning",
            "observable signal",
            "contingent strategy",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Schwartz, The Art of the Long View (1991); Chermack, Scenario Planning in Organizations (2011), doi:10.1177/1534484304270637",
    },
    DerivedConcept {
        term: "deletion_test",
        aliases: &["ousterhout deletion test", "module deletion test"],
        identity: "mentally deleting a module or abstraction to test whether its complexity vanishes — proving it was a shallow pass-through — or reappears across callers — proving it hides real complexity and earns its keep",
        definition: "John Ousterhout, A Philosophy of Software Design (2018), Ch. 4 'Modules Should Be Deep' and Ch. 7.1 'Pass-through methods': evaluate an abstraction by asking what happens if it is removed; if callers absorb no meaningful logic because the module merely forwarded parameters, it is shallow overhead to eliminate. In zed-kask it grounds deep-module, refactor-architecture, essentialist G1, and upstream-rebase's decide.j2.",
        constituents: &["deep_module", "interface", "implementation complexity"],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Ousterhout, A Philosophy of Software Design (2018), Ch. 4 & Ch. 7",
    },
    DerivedConcept {
        term: "architecture_decision_record",
        aliases: &[
            "adr",
            "adrs",
            "architectural decision record",
            "architectural decision records",
        ],
        identity: "a short, versioned document capturing one architecturally significant decision, the context and forces behind it, the decision itself, and its consequences",
        definition: "Michael Nygard, 'Documenting Architecture Decisions' (Cognitect Blog, November 15, 2011): record each architecturally significant decision in source control with Title, Status, Context, Decision, and Consequences so future maintainers understand the trade-offs rather than re-litigating or accidentally reversing them. In zed-kask it grounds refactor-architecture's known_adrs and adr_proposals.",
        constituents: &["context", "decision", "consequences"],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Nygard, 'Documenting Architecture Decisions', Cognitect (2011)",
    },
    DerivedConcept {
        term: "entity_relationship_diagram",
        aliases: &[
            "erd",
            "entity-relationship model",
            "er diagram",
            "entity relationship model",
        ],
        identity: "a structural data model and diagram notation representing entities, their typed attributes, and cardinality-constrained relationships",
        definition: "Peter Pin-Shan Chen, 'The entity-relationship model—toward a unified view of data', ACM Transactions on Database Systems 1(1):9-36 (1976), doi:10.1145/320434.320440: models a domain's schema as entity sets, attribute types/keys, and relationships with explicit cardinality ratios (1:1, 1:N, M:N). In zed-kask it grounds diataxis-diagram's erd extraction and Crow's Foot Mermaid erDiagram rendering.",
        constituents: &["entity", "attribute", "relationship", "cardinality"],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Chen, ACM Transactions on Database Systems 1(1):9-36 (1976), doi:10.1145/320434.320440",
    },
    DerivedConcept {
        term: "state_diagram",
        aliases: &[
            "statechart",
            "statecharts",
            "state machine diagram",
            "harel statechart",
        ],
        identity: "a directed graph of discrete states, guarded transitions, and hierarchical composite or orthogonal states modeling reactive system behavior",
        definition: "David Harel, 'Statecharts: a visual formalism for complex systems', Science of Computer Programming 8(3):231-274 (1987), doi:10.1016/0167-6423(87)90035-9: extends finite-state transition diagrams with hierarchical depth (composite states), concurrency (fork/join orthogonal regions), and guarded event-triggered transitions. In zed-kask it grounds diataxis-diagram's stateDiagram-v2 extraction and rendering.",
        constituents: &["state", "transition", "guard condition", "composite state"],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Harel, Science of Computer Programming 8(3):231-274 (1987), doi:10.1016/0167-6423(87)90035-9",
    },
    DerivedConcept {
        term: "topological_sort",
        aliases: &[
            "topological ordering",
            "topological order",
            "kahn's algorithm",
        ],
        identity: "a linear ordering of the vertices of a directed acyclic graph such that for every directed edge u -> v, vertex u precedes v in the ordering",
        definition: "Arthur B. Kahn, 'Topological sorting of large networks', Communications of the ACM 5(11):558-562 (1962), doi:10.1145/368996.369025: schedules a network of precedence-constrained tasks into a valid linear execution sequence; a complete ordering of all |V| vertices exists if and only if the directed graph contains no cycles. In zed-kask it grounds upstream-rebase's functional-unit re-application order (map.j2 and execute.j2) and scenario_quantify's event-tree evaluation order.",
        constituents: &[
            "directed_acyclic_graph",
            "precedence constraint",
            "linear ordering",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 3 skill-corpus audit); Kahn, Communications of the ACM 5(11):558-562 (1962), doi:10.1145/368996.369025",
    },
    DerivedConcept {
        term: "adjacent_possible",
        aliases: &["the adjacent possible", "kauffman adjacent possible"],
        identity: "the set of novel states, products, or economic niches reachable in a single combinatorial step from the current configuration of a system",
        definition: "Stuart A. Kauffman, Investigations (Oxford University Press, 2000): biological and economic systems expand non-ergodically into the 'adjacent possible' — the frontier of configurations one reaction or combination away from what currently exists; each realized innovation reconfigures the frontier and makes new niches possible. In zed-kask it is a research-content concept; the company-research Lens 5 and economic-trajectory consumers were removed 2026-10-18 with the companies research skills.",
        constituents: &[
            "combinatorial innovation",
            "non-ergodicity",
            "economic niche",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Kauffman, Investigations, Oxford University Press (2000)",
    },
    DerivedConcept {
        term: "earnings_quality",
        aliases: &[
            "accruals quality",
            "accruals anomaly",
            "forensic accounting",
        ],
        identity: "the degree to which reported accounting earnings reflect sustainable cash-backed economic performance rather than non-repeating accruals or aggressive recognition",
        definition: "Richard G. Sloan, 'Do Stock Prices Fully Reflect Information in Accruals and Cash Flows about Future Earnings?', The Accounting Review 71(3):289-315 (1996); Discussion in Review of Accounting Studies (1999), doi:10.1023/a:1009682117424; Dechow, Ge & Schrand, Journal of Accounting and Economics 50(2-3):344-401 (2010): earnings backed by operating cash flows persist at a higher rate than earnings driven by working-capital accruals. In zed-kask it is a research-content concept; the company-research-flash forensic stages it grounded were removed 2026-10-18 with the companies research skills.",
        constituents: &["operating cash flow", "accruals", "revenue recognition"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Sloan, The Accounting Review 71(3):289-315 (1996); doi:10.1023/a:1009682117424",
    },
    DerivedConcept {
        term: "conservation_of_energy",
        aliases: &[
            "first law of thermodynamics",
            "mass-energy conservation",
            "flow conservation",
        ],
        identity: "in a closed or steady-state node without storage, total inflow equals total outflow",
        definition: "The first law of thermodynamics and continuity principle applied to flow networks by Mario Schmidt, 'The Sankey Diagram in Energy and Material Flow Management', Journal of Industrial Ecology 12(1):82-94 and 12(2):173-185 (2008), doi:10.1111/j.1530-9290.2008.00004.x: for conserved quantities (energy, mass, and balanced accounting allocations), the sum of inputs into any internal node equals the sum of outputs leaving it. In zed-kask it grounds the mandatory conservation mode for balanced weighted-flow diagrams.",
        constituents: &["sankey_diagram", "inflow", "outflow"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Schmidt, Journal of Industrial Ecology 12(1):82-94 (2008), doi:10.1111/j.1530-9290.2008.00004.x",
    },
    DerivedConcept {
        term: "open_information_extraction",
        aliases: &["openie", "open ie"],
        identity: "domain-independent extraction of relational tuples (arg1, relation, arg2) from text where the relation phrase is surface text from the sentence rather than a pre-specified ontology IRI",
        definition: "Banko, Cafarella, Soderland, Broadhead & Etzioni, 'Open Information Extraction from the Web', IJCAI (2007), and Soderland et al., 'Adapting Open Information Extraction to Domain-Specific Relations', AI Magazine 31(3) (2010), doi:10.1609/aimag.v31i3.2305: extracts binary relational tuples whose predicates are short surface verb phrases from the source text, distinct from closed-vocabulary RDF triples. In zed-kask it grounds structured-extraction's extract-relations.j2.",
        constituents: &["subject", "surface predicate", "object", "trigger span"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Banko et al., IJCAI (2007); Soderland et al., AI Magazine 31(3) (2010), doi:10.1609/aimag.v31i3.2305",
    },
    DerivedConcept {
        term: "coreference_resolution",
        aliases: &["coreference", "anaphora resolution"],
        identity: "partitioning referring expressions — pronouns, definite noun phrases, proper names — into equivalence clusters that denote the same discourse entity",
        definition: "Sameer Pradhan et al., 'CoNLL-2012 Shared Task: Modeling Multilingual Unrestricted Coreference in OntoNotes', EMNLP-CoNLL (2012), OpenAlex W2155069789: resolving anaphoric mentions (such as 'she', 'it', 'the company') to their canonical antecedent entity before extracting relational tuples. In zed-kask it grounds structured-extraction's coreference step in extract-relations.j2.",
        constituents: &["referring expression", "antecedent", "entity cluster"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Pradhan et al., CoNLL-2012 Shared Task (2012), OpenAlex W2155069789",
    },
    DerivedConcept {
        term: "value_chain",
        aliases: &["wardley value chain", "porter value chain"],
        identity: "the dependency-ordered chain of activities and components required to fulfill an anchored user need, ordered by visibility from user-facing capabilities at the top to foundational infrastructure at the bottom",
        definition: "Michael E. Porter, Competitive Advantage: Creating and Sustaining Superior Performance (Free Press, 1985), and Simon Wardley, Wardley Maps: Topographical intelligence in business (2016): the vertical axis of a Wardley map, anchoring at the top on the user and user need and tracing the directed graph of dependent components downward by decreasing visibility to the user. In zed-kask it grounds wardley-mapper's map construction.",
        constituents: &["wardley_map", "user need", "component dependency"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Porter, Competitive Advantage (1985); Wardley, Wardley Maps (2016)",
    },
    DerivedConcept {
        term: "commoditization",
        aliases: &["commoditize", "evolutionary drift"],
        identity: "the climatic rightward evolution of components from Genesis and Custom-Built through Product/Rental to standardized, ubiquitous Commodity/Utility",
        definition: "Simon Wardley, Wardley Maps: Topographical intelligence in business (2016), Ch. 3 'Evolution': competition and supply-and-demand forces drive every component rightward along the evolution axis from novel Genesis through bespoke Custom and off-the-shelf Product to standardized Commodity/Utility, turning former differentiators into cost-of-doing-business utilities and enabling higher-order component creation. In zed-kask it grounds wardley-mapper's should_commoditize flag and movement synthesis.",
        constituents: &["wardley_map", "evolution axis", "utility"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Wardley, Wardley Maps (2016), Ch. 3",
    },
    DerivedConcept {
        term: "style_transfer",
        aliases: &["text style transfer", "arbitrary style transfer"],
        identity: "rewriting a source text to match the syntactic, lexical, and rhetorical signature of a target exemplar voice while preserving its propositional and technical content",
        definition: "Emily Reif et al., 'A Recipe for Arbitrary Text Style Transfer with Large Language Models', ACL (2022), doi:10.18653/v1/2022.acl-short.94: retrieval-augmented in-context exemplar prompting that transforms surface voice, clause structure, and cadence while holding underlying factual and technical tokens invariant. In zed-kask it grounds writing-style and corpus_compose / corpus_rewrite.",
        constituents: &[
            "exemplar retrieval",
            "voice signature",
            "content preservation",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Reif et al., ACL (2022), doi:10.18653/v1/2022.acl-short.94",
    },
    DerivedConcept {
        term: "stylometry",
        aliases: &["computational stylometry", "burrows delta"],
        identity: "quantitative measurement of linguistic and distributional features of texts to characterize authorial or stylistic distance",
        definition: "John F. Burrows, ''Delta': a Measure of Stylistic Difference and a Guide to Likely Authorship', Literary and Linguistic Computing 17(3):267-287 (2002), doi:10.1093/llc/17.3.267, and Efstathios Stamatatos, 'A survey of modern authorship attribution methods', JASIST 60(3):538-556 (2009), doi:10.1002/asi.21001: measuring stylistic proximity between a candidate text and a reference author corpus. In zed-kask it grounds writing-style's centroid-distance validation disclosure.",
        constituents: &["author corpus", "stylistic distance", "cosine_distance"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Burrows, LLC 17(3):267-287 (2002), doi:10.1093/llc/17.3.267; Stamatatos, JASIST 60(3):538-556 (2009), doi:10.1002/asi.21001",
    },
    DerivedConcept {
        term: "cosine_distance",
        aliases: &["cosine similarity", "angular distance"],
        identity: "1 - (u . v) / (||u|| ||v||), measuring directional divergence between two non-zero vectors in an inner-product embedding space independent of vector magnitude",
        definition: "Gerard Salton, A. Wong & C. S. Yang, 'A Vector Space Model for Automatic Indexing', Communications of the ACM 18(11):613-620 (1975): the complement of the cosine of the angle between two embedding vectors, ranging from 0.0 (collinear) to 2.0 (opposite). In zed-kask it grounds hkask-mcp-corpus's centroid_distance_max validation gate in corpus_compose and corpus_rewrite.",
        constituents: &["inner product", "embedding vector", "centroid"],
        authority: "operator ruling 2026-10-14 (Cohort 4 skill-corpus audit); Salton, Wong & Yang, Communications of the ACM 18(11):613-620 (1975)",
    },
    DerivedConcept {
        term: "instruction_tuned_embedding",
        aliases: &["INSTRUCTOR embedding"],
        identity: "a single embedder conditioned on natural-language task instructions, generating text embeddings tailored to each downstream task and domain",
        definition: "INSTRUCTOR (Su et al. 2023), held as zk-ref-open instructor-2023.pdf ('a single embedder that can generate text embeddings tailored to different downstream tasks and domains' — verified against the held PDF, corpus review Axis C, 2026-11-14): the same text embeds differently per task because the instruction describing the task is part of the embedder's input. In zed-kask it grounds corpus_embed's ontology-anchored embedding — ontology tags are prepended to chunk text before embedding, per the INSTRUCTOR citation in the tool's description.",
        constituents: &["word embedding"],
        authority: "Su et al. 2023 (INSTRUCTOR), held: zk-ref-open instructor-2023.pdf; operator ruling 2026-11-15 (corpus review close-out, item 2)",
    },
    DerivedConcept {
        term: "cash_conversion_cycle",
        aliases: &["ccc", "working capital cycle"],
        identity: "DSO + DIO - DPO, measuring the time in days between cash outlay for working-capital inputs and cash collection from sales",
        definition: "Verlyn D. Richards & Eugene J. Laughlin, 'A Cash Conversion Cycle Approach to Liquidity Analysis', Financial Management 9(1):32-38 (1980): combines days sales outstanding (receivables), days inventory outstanding (inventory), and days payables outstanding (payables) into the net duration capital is tied up in operating working capital. In zed-kask it is a research-content concept.",
        constituents: &[
            "days sales outstanding",
            "days inventory outstanding",
            "days payables outstanding",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Richards & Laughlin, Financial Management 9(1):32-38 (1980)",
    },
    DerivedConcept {
        term: "audit_evidence",
        aliases: &[
            "isa 500",
            "vouching and tracing",
            "vouching",
            "tracing",
            "evidence reliability hierarchy",
        ],
        identity: "information used in arriving at audit conclusions, evaluated by sufficiency and appropriateness across the reliability hierarchy and directional testing (vouching claims to sources and tracing sources to the report)",
        definition: "IAASB, International Standard on Auditing (ISA) 500: Audit Evidence (2009): assertions are tested in two directions — vouching (from report claim to supporting source record for existence and accuracy) and tracing (from source records to the report for completeness) — graded by source reliability (audited statements > interim filings > transcripts > press releases > web) with inquiry alone never constituting corroboration. In zed-kask it grounds grounding-verify.",
        constituents: &["assertion", "vouching", "tracing", "provenance"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); IAASB, International Standard on Auditing ISA 500: Audit Evidence (2009)",
    },
    DerivedConcept {
        term: "materiality",
        aliases: &["isa 320", "audit materiality"],
        identity: "misstatements or omissions are material if they could reasonably be expected to influence the decisions of users taken on the basis of the report",
        definition: "IAASB, International Standard on Auditing (ISA) 320: Materiality in Planning and Performing an Audit (2009): verification effort is scoped to load-bearing claims whose falsity or omission would alter the report's conclusions or the user's decision, rather than expending budget on incidental phrasing. In zed-kask it grounds grounding-verify.",
        constituents: &[
            "audit_evidence",
            "load-bearing assertion",
            "decision relevance",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); IAASB, International Standard on Auditing ISA 320 (2009)",
    },
    DerivedConcept {
        term: "vertical_slice",
        aliases: &["vertical slicing", "tracer bullet"],
        identity: "a work increment that cuts through all architectural layers required to deliver one observable, end-to-end testable behavior",
        definition: "Andrew Hunt & David Thomas, The Pragmatic Programmer (1999), and Bill Wake, 'INVEST in Good Stories, and SMART Tasks' (2003): decomposing work into narrow end-to-end feature paths across types, ports, services, and surfaces rather than horizontal single-layer batches, so each slice leaves the system working and verifiable. In zed-kask it grounds task-breakdown and tdd.",
        constituents: &[
            "invest_criteria",
            "end-to-end behavior",
            "verification seam",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Hunt & Thomas, The Pragmatic Programmer (1999); Wake (2003)",
    },
    DerivedConcept {
        term: "compensation_masking",
        aliases: &["compensatory aggregation", "non-compensatory threshold"],
        identity: "the failure mode of linear weighted-sum aggregation in which high scores on secondary criteria mask a severe deficiency on a critical criterion, mitigated by per-criterion floor or veto thresholds",
        definition: "Ralph L. Keeney & Howard Raiffa, Decisions with Multiple Objectives (1976), and Valerie Belton & Theodor J. Stewart, Multiple Criteria Decision Analysis: An Integrated Approach (2002): in additive multi-criteria scoring, trade-offs between weights allow a catastrophic failure on one dimension to hide behind a passing weighted average unless a non-compensatory per-criterion veto threshold is enforced. In zed-kask it grounds mcda and task-breakdown's quality-gate veto (max score <= 0.30).",
        constituents: &[
            "multi_criteria_decision_analysis",
            "weighted sum",
            "veto threshold",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Keeney & Raiffa (1976); Belton & Stewart, Multiple Criteria Decision Analysis (2002)",
    },
    DerivedConcept {
        term: "good_regulator_theorem",
        aliases: &["good regulator", "conant-ashby theorem"],
        identity: "every good regulator of a system must be a model of that system",
        definition: "Roger C. Conant & W. Ross Ashby, 'Every good regulator of a system must be a model of that system', International Journal of Systems Science 1(2):89-97 (1970), doi:10.1080/00207727008920220: any regulator that achieves optimal regulation of a system's outcomes must contain a homomorphic representation of the system being regulated. In zed-kask it grounds pragmatic-cybernetics, task-breakdown's context_summary, code-review's change_model, and bug-hunt's crate_model.",
        constituents: &[
            "cybernetic_feedback_loop",
            "system model",
            "requisite_variety",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Conant & Ashby, International Journal of Systems Science 1(2):89-97 (1970), doi:10.1080/00207727008920220",
    },
    DerivedConcept {
        term: "counterfactual",
        aliases: &["structural counterfactual", "actual causation"],
        identity: "evaluating what outcome would obtain in a structural causal model if a hypothesized cause were surgically intervened upon while holding background exogenous variables and confounders fixed",
        definition: "Judea Pearl, Causality (Cambridge University Press, 2009), and Joseph Y. Halpern & Judea Pearl, 'Causes and Explanations: A Structural-Model Approach. Part I: Causes', British Journal for the Philosophy of Science 56(4):843-887 (2005), doi:10.1093/bjps/axi147: a minimal-world query testing whether effect Y would still occur under do(not X) with all confounders held constant. In zed-kask it grounds falsifiability's falsifiability-counterfactual.j2 and superforecasting's Stage 3 inside view.",
        constituents: &["falsifiability", "do_calculus", "confounder"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Pearl, Causality (2009); Halpern & Pearl, BJPS 56(4):843-887 (2005), doi:10.1093/bjps/axi147",
    },
    DerivedConcept {
        term: "do_calculus",
        aliases: &["do-operator", "causal intervention"],
        identity: "the formal interventional operator do(X = x) that replaces the causal mechanism determining X with a constant assignment while leaving all other mechanisms intact",
        definition: "Judea Pearl, 'Causal diagrams for empirical research', Biometrika 82(4):669-688 (1995), and Causality (2009): distinguishes causal intervention P(Y | do(X = x)) — surgical graph mutilation removing incoming edges into X — from observational conditioning P(Y | X = x). In zed-kask it grounds falsifiability's counterfactual construction.",
        constituents: &["counterfactual", "directed_acyclic_graph", "intervention"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Pearl, Biometrika 82(4):669-688 (1995); Pearl, Causality (2009)",
    },
    DerivedConcept {
        term: "cognitive_load",
        aliases: &["intrinsic cognitive load", "extraneous cognitive load"],
        identity: "the amount of working-memory information a developer or reader must hold simultaneously to understand or safely modify a module or interface",
        definition: "John Sweller, 'Cognitive load during problem solving: Effects on learning', Cognitive Science 12(2):257-285 (1988), and John Ousterhout, A Philosophy of Software Design (2018), Ch. 2: system complexity manifests as the mental burden placed on readers by shallow abstractions, scattered state, and obscure invariants. In zed-kask it grounds code-review's Form axis, deep-module, and adhd-mode.",
        constituents: &["deep_module", "working memory", "interface simplicity"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Sweller, Cognitive Science 12(2):257-285 (1988); Ousterhout, A Philosophy of Software Design (2018)",
    },
    DerivedConcept {
        term: "change_amplification",
        aliases: &["shotgun surgery"],
        identity: "the symptom of software complexity in which a seemingly simple logical change requires modifications across many separate files, methods, or call sites",
        definition: "John Ousterhout, A Philosophy of Software Design (2018), Ch. 2.1 'Symptoms of Complexity': when knowledge or policy is duplicated across shallow modules instead of encapsulated behind a deep interface, every change fans out across multiple locations. In zed-kask it grounds code-review, deep-module, and refactor-architecture.",
        constituents: &["deep_module", "locality", "coupling"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Ousterhout, A Philosophy of Software Design (2018), Ch. 2.1",
    },
    DerivedConcept {
        term: "exploratory_testing",
        aliases: &[
            "session-based test management",
            "testing charter",
            "htsm",
            "heuristic test strategy model",
        ],
        identity: "simultaneous learning, test design, and test execution guided by time-boxed charters and heuristic test strategy models rather than pre-scripted test procedures",
        definition: "Cem Kaner, Testing Computer Software (1988), James Bach, 'Exploratory Testing Explained' (2003) and Heuristic Test Strategy Model (2006), and Elisabeth Hendrickson, Explore It!: Reduce Risk and Increase Confidence with Exploratory Testing (Pragmatic Bookshelf, 2013): structured, charter-driven investigation of software quality threats ('Explore [target] with [resources] to discover [information]'). In zed-kask it grounds bug-hunt.",
        constituents: &["testing charter", "heuristic", "test_oracle"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Kaner (1988); Bach & Bolton, HTSM (2006); Hendrickson, Explore It! (2013)",
    },
    DerivedConcept {
        term: "test_oracle",
        aliases: &["oracle problem", "weinberg oracle"],
        identity: "a mechanism — specified contract, metamodel, consistency invariant, or human quality criterion — for determining whether a system's observed behavior on a test or probe is acceptable",
        definition: "Elaine J. Weyuker, 'On Testing Non-Testable Programs', The Computer Journal 25(4):465-470 (1982), Jerry Weinberg, Quality Software Management (1992), and Earl T. Barr et al., 'The Oracle Problem in Software Testing: A Survey', IEEE Transactions on Software Engineering 41(5):507-525 (2015), doi:10.1109/tse.2014.2372785: distinguishes specified contract violations from heuristic pattern matches and unverified observations. In zed-kask it grounds bug-hunt's bug-hunt-oracle.j2 and tdd.",
        constituents: &["verification_oracle", "contract", "quality criterion"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Weyuker (1982); Weinberg (1992); Barr et al., IEEE TSE 41(5):507-525 (2015), doi:10.1109/tse.2014.2372785",
    },
    DerivedConcept {
        term: "mutation_testing",
        aliases: &["mutation analysis", "surviving mutant"],
        identity: "evaluating test-suite fault-detection adequacy by injecting small syntactic faults (mutants) into program source and measuring whether the test suite fails (kills the mutant) or passes (leaving a surviving mutant)",
        definition: "Richard A. DeMillo, Richard J. Lipton & Frederick G. Sayward, 'Hints on Test Data Selection: Help for the Practicing Programmer', IEEE Computer 11(4):34-41 (1978), and Yue Jia & Mark Harman, 'An Analysis and Survey of the Development of Mutation Testing', IEEE Transactions on Software Engineering 37(5):649-678 (2011), doi:10.1109/tse.2010.62: surviving mutants pinpoint concrete code paths where the test suite is blind. In zed-kask it grounds bug-hunt's mutation-guided chartering and verification-compression's fault-detection preservation.",
        constituents: &["mutant", "test_oracle", "fault detection"],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); DeMillo, Lipton & Sayward (1978); Jia & Harman, IEEE TSE 37(5):649-678 (2011), doi:10.1109/tse.2010.62",
    },
    DerivedConcept {
        term: "bug_taxonomy",
        aliases: &["beizer bug taxonomy", "beizer taxonomy", "defect taxonomy"],
        identity: "a structured classification of software defects across requirements, structural/control-flow, data, coding, interface, integration, timing/concurrency, and configuration categories",
        definition: "Boris Beizer, Software Testing Techniques, 2nd ed. (Van Nostrand Reinhold, 1990): categorizes software bugs by their structural and lifecycle origin so test strategy and exploratory probes target the failure modes characteristic of the system's architecture. In zed-kask it grounds bug-hunt's charter focus and finding classification.",
        constituents: &[
            "exploratory_testing",
            "defect category",
            "pattern signature",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 5 skill-corpus audit); Beizer, Software Testing Techniques, 2nd ed. (1990)",
    },
    DerivedConcept {
        term: "curry_howard_correspondence",
        aliases: &[
            "curry-howard isomorphism",
            "curry howard",
            "propositions as types",
            "formulae-as-types",
        ],
        identity: "the structural isomorphism between formal logic and computational type systems in which propositions correspond to types, proofs correspond to programs, and proof normalization corresponds to evaluation",
        definition: "William A. Howard, 'The Formulae-as-Types Notion of Construction', in To H.B. Curry: Essays on Combinatory Logic, Lambda Calculus and Formalism (Academic Press, 1980), pp. 479-490, and Philip Wadler, 'Propositions as Types', Communications of the ACM 58(12):75-84 (2015): a proposition is inhabited as a type if and only if it has a constructive proof term. In zed-kask it grounds lean-prover's Prop/Type discipline and verification-compression's proof obligations.",
        constituents: &["proposition", "type system", "proof term"],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Howard, 'The Formulae-as-Types Notion of Construction' (1980)",
    },
    DerivedConcept {
        term: "test_suite_reduction",
        aliases: &["test suite minimization", "regression test selection"],
        identity: "selecting a minimal representative subset of verification steps or test cases that preserves the full coverage of specified requirements, falsifiers, and fault-detection obligations of the original suite",
        definition: "Mary Jean Harrold, Rajiv Gupta & Mary Lou Soffa, 'A Methodology for Controlling the Size of a Test Suite', ACM Transactions on Software Engineering and Methodology 2(3):270-285 (1993), doi:10.1145/152388.152391, and Milos Gligoric et al., 'Practical Regression Test Selection with Dynamic File Dependencies', ISSTA (2015), doi:10.1145/2568225.2568271: reduces verification runtime by eliminating redundant steps only when requirement coverage and fault-detection capability are provably preserved. In zed-kask it grounds verification-compression.",
        constituents: &[
            "regression_testing",
            "requirement coverage",
            "fault detection",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Harrold, Gupta & Soffa, ACM TOSEM 2(3):270-285 (1993), doi:10.1145/152388.152391; Gligoric et al. (2015), doi:10.1145/2568225.2568271",
    },
    DerivedConcept {
        term: "portability",
        aliases: &["vendor portability", "switching cost", "lock-in resistance"],
        identity: "the degree of effectiveness and efficiency with which a system, model weight, or component can be transferred from one hardware, software, or provider environment to another without vendor lock-in",
        definition: "ISO/IEC 25010:2023 (Systems and software engineering — Systems and software Quality Requirements and Evaluation (SQuaRE) — Product quality model, cite-only): product quality characteristic encompassing adaptability, installability, and replaceability across environments. In zed-kask it grounds Principle P1 (Open-Source Model Portability) and provider-audit's inbound and retirement evaluations.",
        constituents: &["adaptability", "replaceability", "open weights"],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); ISO/IEC 25010:2023 (cite-only)",
    },
    DerivedConcept {
        term: "socratic_method",
        aliases: &[
            "socratic questioning",
            "socratic interrogation",
            "dialectical questioning",
        ],
        identity: "a disciplined questioning procedure that systematically probes recall, mechanism, rationale, edge cases, and synthesis to expose hidden assumptions and contradictions",
        definition: "Richard Paul & Linda Elder, The Art of Socratic Questioning (Foundation for Critical Thinking, 2006): structured inquiry that tests understanding rather than surface fluency by escalating from factual recall through causal mechanism and design rationale to adversarial boundary cases and cross-concept synthesis. In zed-kask it grounds grill-me and prompt-enhance's high-effort critique escalation loop.",
        constituents: &["assumption probing", "counterexample", "synthesis"],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Paul & Elder, The Art of Socratic Questioning (2006)",
    },
    DerivedConcept {
        term: "premortem",
        aliases: &["project premortem", "prospective hindsight"],
        identity: "a prospective hindsight risk-analysis procedure that assumes before execution that a design or project has failed and generates concrete causal explanations for that failure",
        definition: "Gary Klein, 'Performing a Project Premortem', Harvard Business Review 85(9):18-19 (2007), grounded in Deborah J. Mitchell, J. Edward Russo & Nancy Pennington, 'Back to the Future: Temporal Perspective in the Explanation of Events', Journal of Behavioral Decision Making 2(1):25-38 (1989): imagining that a failure has already occurred increases the identification of specific failure modes by ~30% compared to standard risk brainstorming. In zed-kask it grounds program-manager's design-gate.j2.",
        constituents: &["prospective hindsight", "failure mode", "mitigation"],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Klein, Harvard Business Review 85(9):18-19 (2007); Mitchell, Russo & Pennington (1989)",
    },
    DerivedConcept {
        term: "is_ought_problem",
        aliases: &[
            "is-ought gap",
            "hume's guillotine",
            "humes guillotine",
            "is ought distinction",
        ],
        identity: "the epistemic and logical boundary separating descriptive statements of what is the case (IS) from normative or prescriptive statements of what ought to be the case (OUGHT)",
        definition: "David Hume, A Treatise of Human Nature (1739), Book III, Part I, Section I: a normative prescription ('ought') cannot be deductively derived from purely descriptive factual premises ('is') without an explicit bridging goal, value, or specification contract. In zed-kask it grounds pragmatic-semantics and code-review's IS/OUGHT adjudication.",
        constituents: &[
            "descriptive assertion",
            "normative prescription",
            "specification",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Hume, A Treatise of Human Nature (1739), Book III, Part I, Section I",
    },
    DerivedConcept {
        term: "optimality_theory",
        aliases: &[
            "ot ranking",
            "strict dominance hierarchy",
            "violable constraints",
        ],
        identity: "a constraint-satisfaction framework in which candidates are evaluated against a strict lexicographic dominance hierarchy of violable constraints (C1 >> C2 >> ... >> Cn)",
        definition: "Alan Prince & Paul Smolensky, Optimality Theory: Constraint Interaction in Generative Grammar (1993 Technical Report; Blackwell, 2004), doi:10.1002/9780470759400: constraints are ranked in a strict dominance hierarchy where any single violation of a higher-ranked constraint is fatal compared to arbitrarily many violations of lower-ranked constraints. In zed-kask it grounds pragmatic-semantics' conflict resolution (Hard >> Strong >> Weak).",
        constituents: &[
            "constraint hierarchy",
            "lexicographic dominance",
            "optimal candidate",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Prince & Smolensky, Optimality Theory (1993/2004), doi:10.1002/9780470759400",
    },
    DerivedConcept {
        term: "epistemic_modality",
        aliases: &["epistemic certainty", "evidential modality"],
        identity: "qualification of a statement according to the speaker's or agent's degree of certainty, evidentiary basis, and commitment to the truth of the proposition",
        definition: "F. R. Palmer, Mood and Modality (Cambridge University Press, 1986; 2nd ed. 2001): distinguishes epistemic modality (the status of the proposition with respect to knowledge and evidence — declarative fact, calibrated probability, subjunctive possibility) from deontic modality (obligation and permission — hard, strong, and weak constraints). In zed-kask it grounds pragmatic-semantics' certainty-level classification.",
        constituents: &[
            "declarative fact",
            "probabilistic estimate",
            "subjunctive hypothesis",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 6 skill-corpus audit); Palmer, Mood and Modality, Cambridge University Press (1986/2001)",
    },
    DerivedConcept {
        term: "rank_reversal",
        aliases: &["rank reversals", "ahp rank reversal", "weight flip"],
        identity: "a change in the relative ordering of decision alternatives induced by perturbing criterion weights or by adding or removing an alternative under a multi-criteria aggregation rule",
        definition: "Valerie Belton & Tony Gear, 'On a short-coming of Saaty's method of analytic hierarchies', Omega 11(3):228-230 (1983), and Evangelos Triantaphyllou, 'Two new cases of rank reversals when the AHP and some of its additive variants are used that do not occur with the multiplicative AHP', Journal of Multi-Criteria Decision Analysis 10(1):11-25 (2001), doi:10.1002/mcda.284: measures sensitivity of a multi-criteria ranking by identifying the smallest relative one-at-a-time weight perturbation (min_flip) that changes the top-ranked alternative. In zed-kask it grounds mcda's sensitivity-analysis stage.",
        constituents: &[
            "multi_criteria_decision_analysis",
            "sensitivity analysis",
            "weight perturbation",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); Belton & Gear, Omega 11(3):228-230 (1983); Triantaphyllou, J. MCDA 10(1):11-25 (2001), doi:10.1002/mcda.284",
    },
    DerivedConcept {
        term: "catastrophic_forgetting",
        aliases: &[
            "catastrophic interference",
            "knowledge forgetting",
            "intruder dimensions",
        ],
        identity: "the degradation of a pre-trained model's previously acquired capabilities and knowledge when its weights are updated on a new task distribution",
        definition: "Michael McCloskey & Neal J. Cohen, 'Catastrophic Interference in Connectionist Networks: The Sequential Learning Problem', Psychology of Learning and Motivation 24:109-165 (1989), Robert M. French, 'Catastrophic forgetting in connectionist networks', Trends in Cognitive Sciences 3(4):128-135 (1999), and Dan Biderman et al., 'LoRA Learns Less and Forgets Less', TMLR (2024), arXiv:2405.09673: fine-tuning updates can overwrite pre-trained representations unless constrained by low-rank adapters or knowledge-preserving subspace initialization (such as CorDA-KP). In zed-kask it is a research-content concept only; the lora-training G5 gate it formerly grounded was removed 2026-10-17 with the training pipeline.",
        constituents: &["fine_tuning", "knowledge preservation", "low-rank subspace"],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); McCloskey & Cohen (1989); French (1999); Biderman et al., arXiv:2405.09673 (2024)",
    },
    DerivedConcept {
        term: "dependent_type",
        aliases: &[
            "dependent types",
            "dependent type theory",
            "pi type",
            "sigma type",
        ],
        identity: "a type family indexed by terms (B : A -> Sort u), generalized by dependent product types (Pi) and dependent sum types (Sigma)",
        definition: "Nicolaas Govert de Bruijn, 'The mathematical language AUTOMATH, its usage, and some of its extensions', Lecture Notes in Mathematics 125 (1970), doi:10.1007/bfb0060623, Per Martin-Lof, Intuitionistic Type Theory (Bibliopolis, 1984), and Mario Carneiro, 'The Type Theory of Lean' (CMU Master's Thesis, 2019): types may depend on values, allowing universal quantifiers (forall x : A, P x) to be represented as dependent function types and constructive witness-carrying existentials as Sigma types in Type (distinct from proof-irrelevant Exists in Prop). In zed-kask it grounds lean-prover.",
        constituents: &[
            "curry_howard_correspondence",
            "universal quantification",
            "constructive witness",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); de Bruijn, LNM 125 (1970), doi:10.1007/bfb0060623; Martin-Lof (1984); Carneiro (2019)",
    },
    DerivedConcept {
        term: "proof_irrelevance",
        aliases: &["propositional extensionality", "subsingleton elimination"],
        identity: "the type-theoretic principle that for any proposition P : Prop and any two proofs h1 h2 : P, h1 and h2 are definitionally equal (h1 == h2)",
        definition: "Mario Carneiro, 'The Type Theory of Lean' (2019), and Leonardo de Moura & Sebastian Ullrich, 'The Lean 4 Theorem Prover and Programming Language', CADE-28 (2021), doi:10.1007/978-3-030-79876-5_37: any two inhabitants of a proposition in Prop are definitionally equal when they exist, ensuring proofs carry no runtime data and cannot be pattern-matched to extract witnesses into Type (restricted large elimination), while never permitting uninhabited Props or sorryAx holes. In zed-kask it grounds lean-prover's Prop/Type boundary discipline.",
        constituents: &[
            "curry_howard_correspondence",
            "dependent_type",
            "type_erasure",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); Carneiro, 'The Type Theory of Lean' (2019); de Moura & Ullrich, CADE-28 (2021), doi:10.1007/978-3-030-79876-5_37",
    },
    DerivedConcept {
        term: "type_erasure",
        aliases: &["proof erasure", "runtime erasure"],
        identity: "the compilation pass that removes type arguments and Prop proof terms before code generation because runtime execution cannot branch on proof structure",
        definition: "Edwin Brady, Conor McBride & James McKinna, 'Inductive Families Need Not Store Their Indices', TYPES (2003), Mario Carneiro, 'The Type Theory of Lean' (2019), and Leonardo de Moura & Sebastian Ullrich, CADE-28 (2021), doi:10.1007/978-3-030-79876-5_37: because propositions in Prop are proof-irrelevant and large elimination into Type is restricted to subsingletons, proof terms erase completely at compile time with zero runtime overhead. In zed-kask it grounds lean-prover's erasure verification.",
        constituents: &["proof_irrelevance", "compilation", "zero runtime overhead"],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); Brady, McBride & McKinna (2003); Carneiro (2019); de Moura & Ullrich (2021), doi:10.1007/978-3-030-79876-5_37",
    },
    DerivedConcept {
        term: "delta_debugging",
        aliases: &["ddmin", "input minimization", "test case minimization"],
        identity: "an automated binary-search minimization algorithm (ddmin) that partitions a failure-inducing input or change set against a deterministic oracle until a 1-minimal failure-inducing subset is isolated",
        definition: "Andreas Zeller & Ralf Hildebrandt, 'Simplifying and isolating failure-inducing input', IEEE Transactions on Software Engineering 28(2):183-200 (2002), doi:10.1109/32.988498, and Zeller, Why Programs Fail (2009): systematically narrows a failing test case or configuration to the smallest configuration where removing any single element causes the failure to disappear. In zed-kask it grounds diagnose's minimal reproduction loop.",
        constituents: &[
            "scientific_debugging",
            "minimal reproduction",
            "test_oracle",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); Zeller & Hildebrandt, IEEE TSE 28(2):183-200 (2002), doi:10.1109/32.988498",
    },
    DerivedConcept {
        term: "git_bisect",
        aliases: &["bisection debugging", "commit bisection"],
        identity: "binary search over a directed acyclic commit graph using a deterministic test oracle to isolate the exact first commit that introduced a regression in O(log N) steps",
        definition: "Andreas Zeller, 'Yesterday, my program worked. Today, it does not. Why?', ESEC/FSE (1999), doi:10.1145/318774.318946, and Linus Torvalds & Junio C. Hamano, git-bisect(1) manual: halves the commit range between a known-good ancestor and a known-bad descendant at each step by executing a deterministic reproducer script (git bisect run). In zed-kask it grounds diagnose's bisection feedback-loop strategy.",
        constituents: &["delta_debugging", "directed_acyclic_graph", "test_oracle"],
        authority: "operator ruling 2026-10-14 (Cohort 7 skill-corpus audit); Zeller, ESEC/FSE (1999), doi:10.1145/318774.318946",
    },
    DerivedConcept {
        term: "scope_creep",
        aliases: &["feature creep", "unrequested scope"],
        identity: "uncontrolled expansion of a task's changes beyond its stated functional requirements — unrequested features, speculative configurability, or adjacent-code refactoring",
        definition: "Project Management Institute, A Guide to the Project Management Body of Knowledge (PMBOK Guide), and Andrej Karpathy's LLM coding principles (reified in coding-guidelines): adding features, abstractions, formatting changes, or adjacent refactors not requested by the user increases diff surface and defect risk without serving the functional goal. In zed-kask it grounds coding-guidelines' Surgical Changes and Simplicity First principles.",
        constituents: &["specification", "surgical change", "yagni"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); PMBOK Guide; Karpathy LLM coding principles",
    },
    DerivedConcept {
        term: "yagni",
        aliases: &["you aren't gonna need it", "you arent gonna need it"],
        identity: "do not add functionality, abstractions, or configurability on speculation about future needs; implement only what the immediate requirement demands",
        definition: "Kent Beck, Extreme Programming Explained: Embrace Change (Addison-Wesley, 1999), and Ronald E. Jeffries, 'You're NOT gonna need it!' (1998): speculative generality charges immediate implementation, testing, and cognitive-load costs for hypothetical future requirements that rarely materialize as imagined. In zed-kask it grounds coding-guidelines' Simplicity First principle and essentialist.",
        constituents: &["deletion_test", "cognitive_load", "scope_creep"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Beck, Extreme Programming Explained (1999); Jeffries (1998)",
    },
    DerivedConcept {
        term: "cognitive_dissonance",
        aliases: &["dissonance resolution", "festinger cognitive dissonance"],
        identity: "the epistemic tension arising when a cognitive system or memory store holds mutually contradictory assertions simultaneously, resolved by reducing importance, adding consonant evidence, or removing the dissonant element",
        definition: "Leon Festinger, A Theory of Cognitive Dissonance (Stanford University Press, 1957), doi:10.1515/9781503620766: contradictory cognitions produce pressure toward resolution through three canonical strategies — reducing the weight/confidence of dissonant elements, adding reconciling consonant cognitions, or removing (forgetting) the falsified dissonant cognition. In zed-kask it grounds therapy's contradiction-resolution taxonomy and memory_resolve_contradiction.",
        constituents: &["contradiction", "confidence", "reconciliation"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Festinger, A Theory of Cognitive Dissonance (1957), doi:10.1515/9781503620766",
    },
    DerivedConcept {
        term: "reification",
        aliases: &["knowledge reification", "lesson reification"],
        identity: "converting accumulated episodic experience and tacit patterns into durable, executable artifacts — skills, prompt templates, or project rules — that proactively govern future action",
        definition: "Etienne Wenger, Communities of Practice: Learning, Meaning, and Identity (Cambridge University Press, 1998), and Ikujiro Nonaka & Hirotaka Takeuchi, The Knowledge-Creating Company (Oxford University Press, 1995): the process of giving concrete, persistent form to abstract experience so past lessons guide future behavior directly without depending on episodic recall. In zed-kask it grounds therapy's learning-loop closure (experience -> memory -> therapy -> skill/template/rule).",
        constituents: &["skill", "episodic memory", "proactive guidance"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Wenger, Communities of Practice (1998); Nonaka & Takeuchi (1995)",
    },
    DerivedConcept {
        term: "forgetting_curve",
        aliases: &["forgetting curves", "retention curve"],
        identity: "R(t) = exp(-t/S): retrieval strength t days after the last recall, with S the memory-life constant",
        definition: "Wozniak & Gorzelanczyk's (1995) two-component model of long-term memory, equation (3): retention decays exponentially with elapsed days since the most recent recall. In zed-kask, `Confidence::memory_decay` applies it at recall time and `touch_recall` resets the clock; the default S is 90 days (`hkask_memory::DEFAULT_MEMORY_LIFE_DAYS`).",
        constituents: &["forgetting", "learning"],
        authority: "operator ruling 2026-12-09 (feedback/closure consolidation pass); Wozniak & Gorzelanczyk (1995), as cited in hkask-memory/src/bayesian.rs",
    },
    DerivedConcept {
        term: "memory_consolidation",
        aliases: &[
            "memory consolidation pass",
            "confidence-floor consolidation",
        ],
        identity: "the zed-kask maintenance operation that deletes auto-prunable h_mems at or below a confidence floor and distills finished threads into lessons, while protecting knowledge-layer rows from automatic deletion",
        definition: "A local maintenance operation, not the neuroscience process of the same name: the editor's `MemoryConsolidator` sweeps low-confidence rows only for auto-prunable episodic prefixes (`curator:thread:`, `skill_use_issue:`), and the curator's distillation pass extracts lessons with an atomic watermark. Knowledge-layer rows are protected because a model caller can lower their confidence; intentional removal goes through operator-approved contradiction resolution.",
        constituents: &["forgetting", "learning"],
        authority: "operator ruling 2026-12-09 (feedback/closure consolidation pass)",
    },
    DerivedConcept {
        term: "homeostasis",
        aliases: &["homeostatic regulation", "ultrastability"],
        identity: "the capacity of a self-regulating system to maintain its essential variables within acceptable bounds despite external disturbances",
        definition: "Walter B. Cannon, 'Organization for Physiological Homeostasis', Physiological Reviews 9(3):399-431 (1929), doi:10.1152/physrev.1929.9.3.399, and W. Ross Ashby, Design for a Brain (1952): closed-loop negative feedback and requisite regulator variety hold critical system variables within their viable operating band against environmental disturbances. In zed-kask it grounds pragmatic-cybernetics and hkask-regulation.",
        constituents: &[
            "cybernetic_feedback_loop",
            "requisite_variety",
            "viable_system_model",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Cannon, Physiological Reviews 9(3):399-431 (1929), doi:10.1152/physrev.1929.9.3.399; Ashby, Design for a Brain (1952)",
    },
    DerivedConcept {
        term: "typestate",
        aliases: &["typestate pattern", "compile-time state machine"],
        identity: "a static type-system discipline in which the valid operations on an object depend on its current execution state encoded in its type, making invalid state transitions compile-time errors",
        definition: "Robert E. Strom & Shaula Yemini, 'Typestate: A programming language concept for enhancing software reliability', IEEE Transactions on Software Engineering 12(1):157-171 (1986), doi:10.1109/tse.1986.6312929: refines ordinary types with state-dependent operation availability; in Rust, affine move semantics and PhantomData type parameters consume the pre-transition value and return the post-transition type so use-before-init and invalid transitions fail to compile. In zed-kask it grounds idiomatic-rust's Principle 1 (Make invalid states unrepresentable).",
        constituents: &["dependent_type", "move semantics", "state_diagram"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Strom & Yemini, IEEE TSE 12(1):157-171 (1986), doi:10.1109/tse.1986.6312929",
    },
    DerivedConcept {
        term: "zero_cost_abstraction",
        aliases: &[
            "zero-cost abstractions",
            "zero overhead principle",
            "zero-overhead abstraction",
        ],
        identity: "what you do not use, you do not pay for, and what you do use compiles down to machine code no less efficient than hand-written lower-level code",
        definition: "Bjarne Stroustrup, The Design and Evolution of C++ (Addison-Wesley, 1994), §4.5 'Zero-overhead rule', and Steve Klabnik & Carol Nichols, The Rust Programming Language, Ch. 13: generic abstractions, iterators, newtypes, and ownership checks are resolved at compile time via monomorphization and inlining without hidden runtime boxing or dispatch overhead. In zed-kask it grounds idiomatic-rust's Principle 4.",
        constituents: &["monomorphization", "inlining", "compilation"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Stroustrup, The Design and Evolution of C++ (1994), §4.5; Klabnik & Nichols, The Rust Programming Language",
    },
    DerivedConcept {
        term: "algebraic_data_type",
        aliases: &[
            "algebraic data types",
            "adt",
            "sum and product types",
            "discriminated union",
        ],
        identity: "a composite type formed by product types (structs/tuples) and discriminated sum types (tagged enums with exhaustive pattern matching)",
        definition: "Rod M. Burstall, David B. MacQueen & Donald T. Sannella, 'HOPE: An experimental applicative language', LISP Conference (1980), Benjamin C. Pierce, Types and Programming Languages (MIT Press, 2002), and Ralf Jung et al., 'RustBelt: securing the foundations of the Rust programming language', PACMPL 2(POPL) (2017), doi:10.1145/3158154: combines products (conjunction of fields) and sums (disjunction of variants checked exhaustively by match) to model domain invariants exactly. In zed-kask it grounds idiomatic-rust's type-design methodology.",
        constituents: &["product type", "sum type", "exhaustive pattern matching"],
        authority: "operator ruling 2026-10-14 (Cohort 8 skill-corpus audit); Burstall, MacQueen & Sannella (1980); Pierce (2002); Jung et al., PACMPL 2(POPL) (2017), doi:10.1145/3158154",
    },
    DerivedConcept {
        term: "null_hypothesis",
        aliases: &["null hypotheses", "h0", "nil hypothesis"],
        identity: "the baseline statistical proposition (H0) — asserting zero treatment effect, no association, or an effect outside a prespecified equivalence/non-inferiority margin delta — tested for refutation before the research hypothesis (H1) is supported",
        definition: "Ronald A. Fisher, The Design of Experiments (Oliver & Boyd, 1935), and Jerzy Neyman & Egon S. Pearson, 'On the Problem of the Most Efficient Tests of Statistical Hypotheses', Philosophical Transactions of the Royal Society A 231:289-337 (1933): the default proposition against which experimental evidence is evaluated; for superiority/difference designs H0 states zero difference, whereas for non-inferiority or equivalence designs H0 states that the difference lies outside the acceptable margin delta. In zed-kask it grounds hypothesis-framer's hypothesis-operationalize.j2.",
        constituents: &[
            "falsifiability",
            "research hypothesis",
            "non_inferiority_margin",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Fisher, The Design of Experiments (1935); Neyman & Pearson, Phil. Trans. R. Soc. A 231:289-337 (1933)",
    },
    DerivedConcept {
        term: "non_inferiority_margin",
        aliases: &[
            "equivalence margin",
            "delta margin",
            "consort non-inferiority margin",
        ],
        identity: "the prespecified clinically or operationally acceptable boundary (delta > 0) by which a new intervention may be worse than an active control without losing acceptability",
        definition: "Gilda Piaggio et al., 'Reporting of Noninferiority and Equivalence Randomized Trials: Extension of the CONSORT 2010 Statement', JAMA 308(24):2594-2604 (2012), doi:10.1001/jama.2012.87802: in non-inferiority trials (H0: Delta <= -delta vs H1: Delta > -delta) and equivalence trials (H0: |Delta| >= delta vs H1: |Delta| < delta), the margin delta must be justified a priori; without a defined delta, the hypothesis is untestable. In zed-kask it grounds hypothesis-framer's testability gate.",
        constituents: &["null_hypothesis", "pico", "effect size"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Piaggio et al., JAMA 308(24):2594-2604 (2012), doi:10.1001/jama.2012.87802",
    },
    DerivedConcept {
        term: "working_memory",
        aliases: &["working memory capacity", "short-term working memory"],
        identity: "the capacity-bounded cognitive system that temporarily holds and manipulates task-relevant information during reasoning, comprehension, and action execution",
        definition: "Alan Baddeley, 'Working memory: looking back and looking forward', Nature Reviews Neuroscience 4(10):829-839 (2003), doi:10.1038/nrn1201, and George A. Miller, 'The magical number seven, plus or minus two: Some limits on our capacity for processing information', Psychological Review 63(2):81-97 (1956), doi:10.1037/h0043158: because working-memory slots decay across turns and saturate above ~5-7 chunks, interfaces and prose must restate current state explicitly and bound ungrouped lists. In zed-kask it grounds adhd-mode's 5-item list cap and per-turn state restatement.",
        constituents: &["cognitive_load", "chunking", "executive_function"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Baddeley, Nature Reviews Neuroscience 4(10):829-839 (2003), doi:10.1038/nrn1201; Miller, Psychological Review 63(2):81-97 (1956), doi:10.1037/h0043158",
    },
    DerivedConcept {
        term: "executive_function",
        aliases: &[
            "executive functions",
            "behavioral inhibition",
            "task initiation",
        ],
        identity: "the self-regulatory cognitive processes — task initiation, behavioral inhibition, working-memory maintenance, and goal-directed action sequencing — governing purposeful behavior",
        definition: "Russell A. Barkley, 'Behavioral inhibition, sustained attention, and executive functions: Constructing a unifying theory of ADHD', Psychological Bulletin 121(1):65-94 (1997), doi:10.1037/0033-2909.121.1.65: models ADHD as a deficit in behavioral inhibition and four executive functions (working memory, self-regulation of affect/motivation, internalization of speech, reconstitution). In zed-kask it grounds adhd-mode's structural rules: lead with the next action, number steps, suppress tangents, and end with one concrete next action.",
        constituents: &["working_memory", "task initiation", "tangent suppression"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Barkley, Psychological Bulletin 121(1):65-94 (1997), doi:10.1037/0033-2909.121.1.65",
    },
    DerivedConcept {
        term: "test_driven_development",
        aliases: &["tdd", "red-green-refactor", "red before green"],
        identity: "a software development discipline that progresses in narrow vertical slices at confirmed public seams by writing a failing test first (Red), implementing the minimal production code to pass it (Green), and verifying against an independent oracle",
        definition: "Kent Beck, Test-Driven Development: By Example (Addison-Wesley, 2002): write a single automated test for a desired behavior at a public boundary, watch it fail for the expected reason (Red), write the minimal production code to make it pass (Green), and refactor while keeping tests green. In zed-kask it grounds the tdd skill and testing-protocol.",
        constituents: &["vertical_slice", "test_oracle", "regression_testing"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Beck, Test-Driven Development: By Example (2002)",
    },
    DerivedConcept {
        term: "test_double",
        aliases: &["test doubles", "boundary fake", "mock object"],
        identity: "a stand-in object (dummy, stub, spy, mock, or fake) substituted only at external system boundaries via trait injection while keeping internal collaborators real",
        definition: "Gerard Meszaros, xUnit Test Patterns: Refactoring Test Code (Addison-Wesley, 2007): classifies stand-in objects used in automated tests (Dummy, Stub, Spy, Mock, Fake). In zed-kask, test doubles are restricted to external system boundaries (HTTP providers, clock, randomness) injected via ports (InferencePort, MemoryPort), never internal domain modules or capability-stripped server constructors. In zed-kask it grounds tdd's Mocking rules.",
        constituents: &["test_harness", "test_driven_development", "system boundary"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Meszaros, xUnit Test Patterns (2007)",
    },
    DerivedConcept {
        term: "agent_to_agent_protocol",
        aliases: &["a2a protocol", "a2a", "agent2agent", "agent2agent protocol"],
        identity: "an inter-agent delegation and communication protocol in which agents advertise typed capabilities and skills via an AgentCard and exchange scoped Message turns that produce durable Task and Artifact records",
        definition: "Agent2Agent (A2A) Protocol Specification: defines five core protocol objects — AgentCard (JSON capability advertisement with input/output modes, skills, and auth), Task (unit of delegated work with lifecycle state), Message (communication turn), Artifact (durable task output), and Part (typed content unit). In zed-kask it is retained as the published-protocol reference anchor.",
        constituents: &["agent card", "task", "artifact"],
        authority: "operator ruling 2026-10-14 (Cohort 9 skill-corpus audit); Agent2Agent (A2A) Protocol Specification (agent2agent.info)",
    },
    DerivedConcept {
        term: "bloom_taxonomy",
        aliases: &[
            "bloom's taxonomy",
            "blooms taxonomy",
            "krathwohl taxonomy",
            "taxonomy of educational objectives",
        ],
        identity: "a hierarchical classification of cognitive complexity progressing from factual recall and comprehension through application and analysis to evaluation and synthesis",
        definition: "Benjamin S. Bloom, Max D. Engelhart, Edward J. Furst, Walker H. Hill & David R. Krathwohl, Taxonomy of Educational Objectives: The Classification of Educational Goals (Longmans, 1956), and David R. Krathwohl, 'A Revision of Bloom's Taxonomy: An Overview', Theory Into Practice 41(4):212-218 (2002), doi:10.1207/s15430421tip4104_2: structures cognitive operations along an ordered hierarchy of complexity. In zed-kask it grounds grill-me's 5-level interrogation ladder (Recall -> Mechanism -> Rationale -> Edge Cases -> Synthesis) and corpus_build_prompts's type_distribution.",
        constituents: &["socratic_method", "cognitive complexity", "synthesis"],
        authority: "operator ruling 2026-10-14 (Cohort 10 skill-corpus audit); Bloom et al. (1956); Krathwohl, Theory Into Practice 41(4):212-218 (2002), doi:10.1207/s15430421tip4104_2",
    },
    DerivedConcept {
        term: "zone_of_proximal_development",
        aliases: &["zpd", "vygotsky zpd", "instructional scaffolding"],
        identity: "the cognitive band between what a learner can solve independently and what they cannot solve even with guidance, targeted by adaptive difficulty adjustment",
        definition: "Lev S. Vygotsky, Mind in Society: The Development of Higher Psychological Processes (Harvard University Press, 1978), and David Wood, Jerome S. Bruner & Gail Ross, 'The role of tutoring in problem solving', Journal of Child Psychology and Psychiatry 17(2):89-100 (1976): adaptive instruction probes at the frontier of current competence, escalating difficulty when mastery is high and holding or reprobing when mastery is partial. In zed-kask it grounds grill-me's Feedback gate escalation thresholds (solid_ratio >= 0.80 -> escalate; 0.40..0.79 -> hold; < 0.40 -> reprobe; retire after 3 Gap attempts).",
        constituents: &["bloom_taxonomy", "socratic_method", "adaptive escalation"],
        authority: "operator ruling 2026-10-14 (Cohort 10 skill-corpus audit); Vygotsky, Mind in Society (1978); Wood, Bruner & Ross (1976)",
    },
    DerivedConcept {
        term: "retrieval_augmented_generation",
        aliases: &["rag", "retrieve-cite-verify"],
        identity: "conditioning language-model generation on non-parametric passages retrieved from an indexed document corpus so claims are anchored to explicit source passages and verifiable by substring checks",
        definition: "Patrick Lewis et al., 'Retrieval-Augmented Generation for Knowledge-Intensive NLP Tasks', NeurIPS 33:9459-9474 (2020), arXiv:2005.11401: combines parametric language-model memory with non-parametric retrieved text passages so generated assertions cite retrieved source chunks rather than relying on ungrounded parametric recall. In zed-kask it grounds listening's apply-template-rag.j2 and corpus_query.",
        constituents: &["maia_listening", "source passage", "substring verification"],
        authority: "operator ruling 2026-10-14 (Cohort 10 skill-corpus audit); Lewis et al., NeurIPS (2020), arXiv:2005.11401",
    },
    DerivedConcept {
        term: "semiotics",
        aliases: &[
            "syntax and semantics",
            "syntax-semantics distinction",
            "syntactics and semantics",
        ],
        identity: "the formal division of sign systems into syntactics (relations among formal expressions independent of interpretation), semantics (relations between expressions and their designated meanings or truth conditions), and pragmatics (relations between expressions and their users in context)",
        definition: "Charles W. Morris, Foundations of the Theory of Signs (University of Chicago Press, 1938), and Rudolf Carnap, Introduction to Semantics (Harvard University Press, 1942): distinguishes syntactic operations (governed solely by formal formation and transformation rules over symbols) from semantic operations (governed by designation, denotation, and truth conditions). In zed-kask it grounds region-routing's syntactic-vs-semantic representation axis crossed with Turing's deterministic-vs-probabilistic process axis.",
        constituents: &[
            "deterministic_computation",
            "probabilistic_computation",
            "pragmatic_semantics",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 10 skill-corpus audit); Morris, Foundations of the Theory of Signs (1938); Carnap, Introduction to Semantics (1942)",
    },
    DerivedConcept {
        term: "occam_razor",
        aliases: &[
            "occam's razor",
            "occams razor",
            "minimum description length",
            "mdl principle",
        ],
        identity: "entities, abstractions, and interface elements must not be multiplied beyond necessity; among candidate designs that satisfy the same behavioral contract, the one with the shortest description and smallest surface area is preferred",
        definition: "Ray J. Solomonoff, 'A formal theory of inductive inference. Part I', Information and Control 7(1):1-22 (1964), doi:10.1016/s0019-9958(64)90223-2, and Jorma Rissanen, 'Modeling by shortest data description', Automatica 14(5):465-471 (1978), doi:10.1016/0005-1098(78)90005-5: formalizes the principle of parsimony (Occam's razor) as choosing the hypothesis or design that minimizes the combined length of the model and the deviations from it. In zed-kask it grounds essentialist's 'always take away, never add' 3-gate eliminative interrogation.",
        constituents: &["deletion_test", "deep_module", "parsimony"],
        authority: "operator ruling 2026-10-14 (Cohort 11 skill-corpus audit); Solomonoff, Information and Control 7(1):1-22 (1964), doi:10.1016/s0019-9958(64)90223-2; Rissanen, Automatica 14(5):465-471 (1978), doi:10.1016/0005-1098(78)90005-5",
    },
    DerivedConcept {
        term: "edit_decision_list",
        aliases: &["edl", "reel edl", "non-linear edit decision list"],
        identity: "an ordered, deterministic sequence of timecode or word-range selection operations (Keep clips) derived from a source recording or timing-aligned transcript that specifies how media segments are cut and concatenated into a rendered reel without mutating the source media",
        definition: "Floraine Berthouzoz, Wilmot Li & Maneesh Agrawala, 'Tools for placing cuts and transitions in interview video', ACM Transactions on Graphics 31(4):67 (2012), doi:10.1145/2185520.2185563, SMPTE 258M / CMX 3600 EDL specification, and MovieLabs OMC v2.8: represents a non-destructive edit as a list of source word/time ranges whose union-merged Keep operations drive lossless stream-copy rendering. In zed-kask it grounds educt_edl_from_highlights, educt_render_edl, and the transcript-reel skill.",
        constituents: &[
            "transcript_linked_media",
            "word-range selection",
            "non-destructive editing",
        ],
        authority: "operator ruling 2026-10-14 (Cohort 11 skill-corpus audit); Berthouzoz, Li & Agrawala, ACM TOG 31(4):67 (2012), doi:10.1145/2185520.2185563; SMPTE 258M",
    },
    DerivedConcept {
        term: "frame_budget",
        aliases: &["frame rate", "vsync budget", "frame time budget"],
        identity: "the maximum wall-clock duration available on the UI foreground and renderer threads to process input, layout, paint, and submit one display frame without dropping a VSync deadline (8.33 ms at 120 FPS; 16.67 ms at 60 FPS)",
        definition: "GPUI Renderer Architecture (crates/gpui) and Display VSync Refresh Standards: the reciprocal of the display refresh rate (1 / 120 Hz = 8.33 ms; 1 / 60 Hz = 16.67 ms). Foreground tasks or layout/paint passes that exceed the frame budget starve input handling and cause visible frame drops or hitches even when aggregate throughput is high. In zed-kask it grounds gpui-bench's responsiveness target.",
        constituents: &["latency", "throughput", "responsiveness"],
        authority: "operator ruling 2026-10-14 (Cohort 12 skill-corpus audit); GPUI Renderer Architecture (crates/gpui); Display VSync Refresh Standards (120 Hz / 60 Hz)",
    },
    DerivedConcept {
        term: "instructions_per_cycle",
        aliases: &["ipc", "retired instructions per cycle", "cpu ipc"],
        identity: "retired CPU instructions divided by elapsed processor clock cycles (IPC = Instructions / Cycles), reported alongside total instruction count and wall-clock time",
        definition: "John L. Hennessy & David A. Patterson, Computer Architecture: A Quantitative Approach, 6th ed. (Morgan Kaufmann, 2017), and Andy Georges, Dries Buytaert & Lieven Eeckhout, 'Statistically rigorous Java performance evaluation', OOPSLA (2007), doi:10.1145/1297027.1297033: distinguishes algorithmic work reductions (fewer retired instructions) from microarchitectural stall changes (cache misses, branch mispredictions) and CPU frequency scaling. In zed-kask it grounds gpui-bench's hardware-counter reporting rules.",
        constituents: &["retired instructions", "clock cycles", "wall-clock time"],
        authority: "operator ruling 2026-10-14 (Cohort 12 skill-corpus audit); Hennessy & Patterson, Computer Architecture (2017); Georges, Buytaert & Eeckhout, OOPSLA (2007), doi:10.1145/1297027.1297033",
    },
    DerivedConcept {
        term: "equity_duration",
        aliases: &["cash flow duration", "macaulay equity duration"],
        identity: "sum(t * PV(FCF_t)) / sum(PV(FCF_t)), the present-value-weighted average maturity in years of an equity's projected free cash flows and terminal value",
        definition: "Patricia M. Dechow, Richard G. Sloan & Mark T. Soliman, 'Implied Equity Duration: A New Measure of Equity Risk', Review of Accounting Studies 9(2-3):197-228 (2004), doi:10.1023/b:rast.0000028186.44328.3f, extending Frederick R. Macaulay, Some Theoretical Problems Suggested by the Movements of Interest Rates, Bond Yields and Stock Prices in the United States Since 1856 (NBER, 1938): measures the cash-flow horizon and discount-rate sensitivity of an equity by weighting each future free cash flow (plus terminal value at the horizon year) by its time to receipt divided by total enterprise value. In zed-kask it is a research-content concept.",
        constituents: &["discounted_cash_flow", "free_cash_flow"],
        authority: "operator ruling 2026-10-14 (Cohort 13 skill-corpus audit); Dechow, Sloan & Soliman, Review of Accounting Studies 9(2-3):197-228 (2004), doi:10.1023/b:rast.0000028186.44328.3f; Macaulay (1938)",
    },
    DerivedConcept {
        term: "log_odds",
        aliases: &[
            "logit",
            "log-odds",
            "log odds",
            "log-odds space",
            "log-odds pooling",
        ],
        identity: "ln(p / (1 - p)), the canonical link function mapping open probabilities p in (0, 1) bijectively onto the unconstrained real line (-inf, +inf) with inverse sigmoid sigma(x) = 1 / (1 + e^-x)",
        definition: "Joseph Berkson, 'Application of the Logistic Function to Bio-Assay', Journal of the American Statistical Association 39(227):357-365 (1944), doi:10.2307/2280041, and Ville A. Satopaa et al., 'Combining Multiple Probability Predictions Using a Simple Logit Model', International Journal of Forecasting 30(2):344-356 (2014), doi:10.1016/j.ijforecast.2013.09.009: transforms bounded probabilities into additive log-odds units so linear tenor interpolation, extremity-adjusted forecast aggregation, and Bayesian log-odds evidence pooling never violate the [0, 1] boundary. In zed-kask it grounds superforecasting's extremized log-odds pooling and memory_update's Bayesian confidence combination.",
        constituents: &["calibrated_forecast", "bayesian_inference"],
        authority: "operator ruling 2026-10-14 (Cohort 13 skill-corpus audit); Berkson, JASA 39(227):357-365 (1944), doi:10.2307/2280041; Satopaa et al., Int. J. Forecasting 30(2):344-356 (2014), doi:10.1016/j.ijforecast.2013.09.009",
    },
    DerivedConcept {
        term: "run_length_encoding",
        aliases: &["run-length encoding", "rle", "run length encoding"],
        identity: "a run of n consecutive identical symbols is emitted as one symbol plus the count n",
        definition: "Lossless data compression in which a run of repeated values is stored as a single value and a count. The count preserves the exact repetition magnitude — unlike lossy deduplication, which discards it. In zed-kask it grounds the compaction pre-shrink's pass 1 (3+ identical adjacent lines collapse to one line plus an exact count marker). A compression citation, not a context-management claim: the 2026-10-18 real-thread census measured this pass at 0.0% median, so it stays as a cheap lossless guard, not a load-bearing pass.",
        constituents: &["data compression", "repetition"],
        authority: "operator ruling 2026-10-18 (compaction-pipeline census session); ISO/IEC 10918-1 (JPEG, CCITT T.81, 1992) run-length entropy coding; Salomon, Data Compression: The Complete Reference (4th ed., 2007)",
    },
    DerivedConcept {
        term: "truncation",
        aliases: &[
            "bounded-display truncation",
            "head-tail truncation",
            "windowing",
            "head-tail windowing",
        ],
        identity: "a text longer than a bound is replaced by its head and tail plus a marker naming the removed middle",
        definition: "Replacing a value that exceeds a display or transport bound with a bounded prefix and suffix, plus an in-band marker stating what was removed. The head/tail (bounded-display) form is distinguished from mid-content ellipsis: it cannot corrupt structured content, because the retained head and tail are contiguous and the cut lands on the caller's own boundary. In zed-kask it grounds the compaction pre-shrink's per-result windowing and the last-resort segment elision.",
        constituents: &["bound", "display", "provenance"],
        authority: "operator ruling 2026-10-18 (compaction-pipeline census session); POSIX head(1)/tail(1) bounded-display idiom (IEEE Std 1003.1)",
    },
    DerivedConcept {
        term: "extractive_summarization",
        aliases: &[
            "extractive summarization",
            "extractive compression",
            "extractive-before-abstractive staging",
        ],
        identity: "select or delete spans of the source text, emitting no new prose",
        definition: "Summarization that operates by selecting (or deleting) spans of the source, as opposed to abstractive summarization, which generates new text. The staging principle — cheap deterministic extractive selection before expensive abstractive compression — grounds the compaction pipeline's split between the deterministic pre-shrink (extractive: windowing, collapse) and the LLM summary pass (abstractive).",
        constituents: &["summary", "selection"],
        authority: "operator ruling 2026-10-18 (compaction-pipeline census session); Luhn, 'The Automatic Creation of Literature Abstracts', IBM Journal of Research and Development 2(2):159-165 (1958), doi:10.1147/rd.22.0159",
    },
    DerivedConcept {
        term: "context_window",
        aliases: &["context window", "input capacity", "context length"],
        identity: "the maximum number of tokens a model can attend to in one request",
        definition: "The bounded token budget a language model can process in a single request — input plus, where the provider shares the limit, the reserved output. Exceeding it is a hard provider rejection, not a degraded answer. In zed-kask it grounds the compaction budget calibration: the compaction model's input capacity, translated to a per-thread byte budget at the calibrated bytes-per-token ratio.",
        constituents: &["token", "capacity"],
        authority: "operator ruling 2026-10-18 (compaction-pipeline census session); Vaswani et al., 'Attention Is All You Need', NeurIPS 2017, arXiv:1706.03762 (self-attention over a fixed-length input window)",
    },
    DerivedConcept {
        term: "context_compaction",
        aliases: &["context compaction", "compaction", "thread compaction"],
        identity: "replace a conversation's history with a summary so the thread continues inside the model's context window",
        definition: "Replacing a thread's accumulated history with a model-written summary so subsequent requests fit the context window. In zed-kask the pipeline is a composition: deterministic pre-shrink on the request copy, budget calibration, planning (two-half / balanced segments / last-resort elision), concurrent segment summarization, and chronological merge — the stored history is never modified. The zed-kask-specific pipeline is specified in kask/docs/architecture/compaction-pipeline-spec.md.",
        constituents: &["context window", "extractive summarization", "map-reduce"],
        authority: "operator ruling 2026-10-18 (compaction-pipeline census session); zed-kask compaction-pipeline-spec.md (ratified 2026-09-29, D8)",
    },
    DerivedConcept {
        term: "security_vulnerability",
        aliases: &[
            "security vulnerabilities",
            "software vulnerability",
            "software vulnerabilities",
            "vulnerability",
        ],
        identity: "a weakness in a system that an attacker can exploit to violate its security properties",
        definition: "The security sense: a defect or weakness in software or a system that can be exploited to compromise confidentiality, integrity, or availability. The published anchor is CSO 3.5's security vulnerabilities topic (cso:security_vulnerabilities, the super-topic of cso:software_vulnerabilities) — a real CSO concept, but the resolver's exact match does not reach the singular form, so the derived entry records the singular-to-plural mapping rather than adding global singular/plural normalization (which would change resolution for every ontology caller). The nameable violation is applying the term to a non-security weakness (a design smell, an aesthetic defect).",
        constituents: &["software", "security"],
        authority: "operator ruling 2026-10-18; CSO 3.5, cso:security_vulnerabilities (vendored pin, sources/cso/CSO.3.5.owl)",
    },
    DerivedConcept {
        term: "software_modularity",
        aliases: &[
            "software modularity",
            "modularity",
            "modular design",
            "module decomposition",
        ],
        identity: "the degree to which a software system is composed of discrete, independently comprehensible and replaceable units with well-defined boundaries",
        definition: "The software-design sense: a system's decomposition into discrete units (modules, components) whose boundaries are well-defined, so each unit can be understood, changed, and replaced independently. CSO 3.5 publishes no software-modularity topic (grepped: only modular_exponentiation, modular_multiplication, modular_robotics, submodular, triple_modular_redundancy — none is the software-design sense), so this is a project-authored composition over published CSO constituents: separation of concerns (cso:separation_of_concerns), software design (cso:software_design), and software component (cso:software_component). The composition is OURS, recorded here with its provenance — never a private definition worn as a published anchor. The nameable violation is treating it as a synonym for code size or file count.",
        constituents: &[
            "separation of concerns",
            "software design",
            "software component",
        ],
        authority: "operator ruling 2026-10-18 (B.5b: author the derived entry); composed over CSO 3.5 cso:separation_of_concerns, cso:software_design, cso:software_component (vendored pin, sources/cso/CSO.3.5.owl) — no cso modularity topic exists",
    },
    DerivedConcept {
        term: "embedding",
        aliases: &[
            "vector embedding",
            "embedding vector",
            "embeddings",
            "vector embeddings",
            "dense vector representation",
            "text embedding",
        ],
        identity: "a learned map from a discrete object (word, sentence, document, image) to a fixed-width real-valued vector such that semantic similarity between objects corresponds to geometric proximity between their vectors",
        definition: "Tomas Mikolov, Kai Chen, Greg Corrado & Jeffrey Dean, 'Efficient Estimation of Word Representations in Vector Space', arXiv:1301.3781 (2013): a dense, low-dimensional continuous vector representation learned so that objects used in similar contexts map to nearby points, making semantic similarity computable as a geometric distance (cosine similarity or Euclidean). In zed-kask it grounds the embeddings store and every semantic-recall path (curator_semantic_search, corpus_query, embed_for_semantic_recall). The nameable violation is treating an embedding as interpretable per-dimension or as a stable identifier: the coordinates are not features, and they change wholesale when the model or its width changes, so vectors from different models are not comparable and must never be mixed in one KNN index.",
        constituents: &["vector space model", "neural network", "cosine similarity"],
        authority: "operator ruling 2026-10-19 (card 75d2211b: resolve the coarse embedding/ANN vocabulary); Mikolov, Chen, Corrado & Dean, arXiv:1301.3781 (2013)",
    },
    DerivedConcept {
        term: "approximate_nearest_neighbor_search",
        aliases: &[
            "approximate nearest neighbor search",
            "approximate nearest neighbour search",
            "ann search",
            "ann",
            "vector search",
            "similarity search",
        ],
        identity: "retrieval of the stored vectors closest to a query vector under a distance metric, trading a bounded recall shortfall against exact search for sublinear query time",
        definition: "Yu. A. Malkov & D. A. Yashunin, 'Efficient and robust approximate nearest neighbor search using Hierarchical Navigable Small World graphs', arXiv:1603.09320 (2016, rev. 2018), and Jianyang Gao & Cheng Long, 'RaBitQ: Quantizing High-Dimensional Vectors with a Theoretical Error Bound for Approximate Nearest Neighbor Search', SIGMOD 2024, arXiv:2405.12497: graph-based indexes (HNSW) navigate a multi-layer proximity graph for logarithmic-complexity search, and randomized quantization (RaBitQ) compresses vectors to D-bit codes with a sharp error bound; both accept recall below 1.0 in exchange for speed. In zed-kask it grounds the vec0 KNN retrieval path behind corpus_query and curator_semantic_search. The nameable violation is reporting an approximate result as exact: an ANN hit set is a bounded-recall estimate, so a missing neighbor is not evidence of absence and recall must be measured, never assumed.",
        constituents: &[
            "nearest neighbor search",
            "embedding",
            "data compression",
            "metric space",
        ],
        authority: "operator ruling 2026-10-19 (card 75d2211b: resolve the coarse embedding/ANN vocabulary); Malkov & Yashunin, arXiv:1603.09320 (2016/2018); Gao & Long, SIGMOD 2024, arXiv:2405.12497",
    },
    DerivedConcept {
        term: "tokenization",
        aliases: &["tokenizer", "tokenize", "tokenisation"],
        identity: "the task of segmenting text into words, subwords, or tokens — the discrete units downstream language processing consumes",
        definition: "Jurafsky & Martin, Speech and Language Processing (3rd ed. draft, August 19, 2026), chapter 2 'Words and Tokens' (web.stanford.edu/~jurafsky/slp3/2.pdf): word and subword tokenization, including byte-pair encoding, segment text into the discrete units (words, subwords, tokens) that language models and NLP tools consume. In zed-kask it grounds the corpus pipeline's approximate token targets (converted to whitespace-word budgets, never tokenizer counts) and inference token accounting (billed_input_tokens vs total_input_tokens). The nameable violation is treating a token as a word: token and word counts are different quantities over the same text, and tokenizer-approximate budgets are never exact counts.",
        constituents: &[
            "word tokenization",
            "subword tokenization",
            "byte-pair encoding",
        ],
        authority: "operator ruling 2026-10-23 (card ffbf5147: resolve the tokenization/tokenizer vocabulary); Jurafsky & Martin, Speech and Language Processing (3rd ed. draft, August 19, 2026), ch. 2, web.stanford.edu/~jurafsky/slp3/2.pdf",
    },
    DerivedConcept {
        term: "security_review",
        aliases: &["secure code review", "security code review"],
        identity: "manual examination of source code to identify security vulnerabilities that automated tools often miss, with defect detection separated from correction",
        definition: "The OWASP Code Review Guide v2 (Conklin & Robinson, OWASP Foundation) and the OWASP Secure Code Review Cheat Sheet (cheatsheetseries.owasp.org): the process of manually examining source code to identify security vulnerabilities — analyzing application logic, data flow, and implementation details where human expertise and contextual judgment are required, complementing (never replacing) automated testing. In zed-kask it grounds the security-audit skill's review method and code-review's inline security pass. The nameable violation is presenting a security review as a comprehensive audit or certification: a review is evidence-bounded (checked / not_checked / residual_risk), and a clean pass never proves absence of vulnerabilities.",
        constituents: &["code review", "security vulnerability"],
        authority: "operator ruling 2026-10-24 (card 8f69c30d: resolve the coarse security-review vocabulary under the operator's resolution grant); OWASP Code Review Guide v2 (Conklin & Robinson, OWASP Foundation); OWASP Secure Code Review Cheat Sheet, cheatsheetseries.owasp.org",
    },
    DerivedConcept {
        term: "defense_in_depth",
        aliases: &["defence in depth", "layered defense", "layered security"],
        identity: "an information security strategy integrating people, technology, and operations capabilities to establish variable barriers across multiple layers, so the failure of one control does not leave the asset unprotected",
        definition: "NIST CSRC glossary 'defense-in-depth' (from CNSSI 4009 via NIST SP 800-30 Rev. 1; also NIST SP 800-39), csrc.nist.gov/glossary/term/defense_in_depth: 'Information security strategy integrating people, technology, and operations capabilities to establish variable barriers across multiple layers and missions of the organization.' In zed-kask it grounds the security-audit skill's defense-layer catalog. The nameable violation is counting a layer whose machinery is inert: a layer is live only with a live enforcement point, a de-advertised layer is recorded as a recorded absence, and a re-advertised layer names its new live enforcement point in the same change.",
        constituents: &["information security"],
        authority: "operator ruling 2026-10-24 (card 8f69c30d: resolve the coarse security-review vocabulary under the operator's resolution grant); NIST CSRC glossary 'defense-in-depth' (CNSSI 4009 via NIST SP 800-30 Rev. 1; NIST SP 800-39), csrc.nist.gov/glossary/term/defense_in_depth",
    },
    DerivedConcept {
        term: "inpainting",
        aliases: &[
            "inpaint",
            "image inpainting",
            "video inpainting",
            "image completion",
        ],
        identity: "the task of synthesizing replacement content for a designated (mask-delimited) region of an image or video, conditioned on the surrounding unmasked content — the region is regenerated as a coherent part of the scene, never merely obscured",
        definition: "Bertalmio et al., 'Image Inpainting' (SIGGRAPH 2000, doi:10.1145/344779.344972) introduced the term for digital repair of damaged imagery that 'attempts to replicate the basic techniques used by professional restorators' — filling the mask-delimited region by propagating surrounding structure — with 'restoration of old photographs and damaged film, removal of superimposed text, and removal of objects' already named among its applications. The published range covers the restoration sense (reconstructing damaged or missing regions; LaMa, 'Resolution-robust Large Mask Inpainting', arXiv:2109.07161, addresses 'large missing areas' via large masks) and the object-removal sense (video object removal as 'physically-plausible inpainting' of content 'behind' the object and its physical interactions — VOID, arXiv:2604.02296; a video diffusion model 'to identify and remove scene effects caused by a specific object', finetuned from an existing video inpainting model — Generative Omnimatte, arXiv:2411.16683; 'Video inpainting modifies local regions in video while ensuring spatial and temporal coherence', with object removal a specific case of scene completion — ProPainter, arXiv:2309.03897). In zed-kask it grounds hkask-mcp-media's tier-2 redaction design — mask_track targets composed to a configured mask/removal provider that renders what would plausibly appear without the object. The nameable violation is calling pixel obscuring inpainting: blur/pixelate/black-box leave the object present and withhold only its pixels, while inpainting synthesizes replacement content so the object (and its interactions) is absent from the output.",
        constituents: &["image", "video", "image restoration"],
        authority: "operator ruling 2026-10-30 (the inpainting ontology-anchor ruling, ratified in the agent chat thread; content prepared from research run d68530a3a6bd1a1c at the operator's direction; requested by visual-event-tagging-design.md open question 1 and media-model-selection-report.md R3 open question 3); Bertalmio et al., 'Image Inpainting', SIGGRAPH 2000, doi:10.1145/344779.344972; LaMa, arXiv:2109.07161 (WACV 2022); ProPainter, arXiv:2309.03897 (ICCV 2023); VOID, arXiv:2604.02296; Generative Omnimatte, arXiv:2411.16683 (CVPR 2025)",
    },
    // The six goal-system anchor terms of the 2026-11-02 resolution
    // directive (operator: 'research and resolve definitions for the items
    // we have only coarse anchors for, in the correct context'); research
    // runs d3849fff80a39c01, c36dc5cc569b7c0b, 6a7935055b4c560a,
    // 4aade80f023a1962, consolidated in the anchor-rulings proposal of the
    // goal recomposition session.
    DerivedConcept {
        term: "goal",
        aliases: &["goals"],
        identity: "the object or aim of an action — in zed-kask, the user's frozen requirement (goal text plus observable criteria under a spec digest, judged by workers, closed only by the human)",
        definition: "A goal is the object or aim of an action, 'for example, to attain a specific standard of proficiency, usually within a specified time limit' (Locke & Latham 2002, p. 705; the antecedent adds 'what an individual is trying to accomplish', Locke et al. 1981, p. 126), and is simultaneously an outcome to aim for and 'a standard for judging satisfaction' (2002). In zed-kask it grounds the canonical Goal record of the goal system: goal_text carries the aim in the user's words, interpreted never revised; 1-4 criteria make the standard observable functional conditions; spec_digest freezes the specification at declaration; and a changed requirement declares a successor through supersedes, never a silent edit (kask/mcp-servers/hkask-mcp-kata-kanban/src/kanban/types/goal.rs; GOAL_INTERFACE.md). Workers judge progress against every criterion while the satisfaction judgment — closure — belongs only to the human ActionChoice. The nameable violations: a goal whose criteria are revised to match progress, and a goal closed by anything other than the human ActionChoice.",
        constituents: &["aim", "action", "criterion", "time limit"],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run d3849fff80a39c01); Locke & Latham, 'Building a practically useful theory of goal setting and task motivation', American Psychologist 57(9):705-717 (2002), doi:10.1037/0003-066x.57.9.705; antecedents: Locke, Shaw, Saari & Latham, Psychological Bulletin 90(1):125-152 (1981); Locke & Latham, Motivation Science (2019), doi:10.1037/mot0000127",
    },
    DerivedConcept {
        term: "goal_setting",
        aliases: &["goal-setting", "goal setting theory", "goal-setting theory"],
        identity: "the process of establishing a goal as the specific, challenging, observable standard that directs choice, effort, persistence and strategy",
        definition: "Goal setting establishes the object or aim of an action as the conscious standard that directs action — 'a technique that, if properly implemented, works... reliably to increase an individual and a team's performance' (Locke & Latham 2019) — whose core validated finding is that specific, appropriately difficult goals consistently outperform vague do-your-best exhortations because the latter have 'no external referent' (2002); commitment and feedback moderate the effect, and on complex or novel tasks learning goals outperform performance goals — the boundary zed-kask delegates to the task/kata level (kask/docs/research/goal-reference-models.md). In zed-kask it grounds goal intake: kanban_goal_create records the user's goal_text, 1-4 observable criteria and an honest source (never invented), retains criterion_ids and spec_digest, and changes requirements only through supersedes (crates/agent/src/templates/system_prompt.hbs, goal lifecycle block). The practice's documented failure mode — narrow goals invite gaming and tunnel vision (Ordonez et al. 2009) — is handled structurally in zed-kask (frozen observable criteria, digest-matched evidence, human-only closure), never motivationally. The nameable violations: an intake that invents its source, leaves criteria unobservable, or edits the frozen specification instead of declaring a successor.",
        constituents: &[
            "goal",
            "specificity",
            "difficulty",
            "commitment",
            "feedback",
        ],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run d3849fff80a39c01); Locke & Latham, American Psychologist 57(9):705-717 (2002), doi:10.1037/0003-066x.57.9.705; Locke & Latham, 'The development of goal setting theory: A half century retrospective', Motivation Science (2019), doi:10.1037/mot0000127; Latham & Locke, 'New Developments in and Directions for Goal-Setting Research', European Psychologist 12(4):290-300 (2007), doi:10.1027/1016-9040.12.4.290; failure mode: Ordonez, Schweitzer, Galinsky & Bazerman, 'Goals Gone Wild', Academy of Management Perspectives (2009), doi:10.5465/amp.2009.37007999",
    },
    DerivedConcept {
        term: "expectation",
        aliases: &[
            "expectation interest",
            "expectation damages",
            "protected expectation",
            "expected performance",
        ],
        identity: "the counterparty's as-if-performed position under a frozen promise — 'to put the plaintiff in as good a position as he would have been in had the defendant performed his promise'",
        definition: "In contract law the expectation interest is the value to the promisee of the promised performance — the benefit of the bargain, protected by putting the promisee in as good a position as full performance would have (Fuller & Perdue 1936-37; Cornell Wex, expectation damages). Hadfield-Menell & Hadfield carry the structure into AI alignment: human-AI objectives are incomplete contracts, and the obligation is to protect the human's as-if-performed position under the agreed specification, not whatever an optimizer finds cheapest to deliver. In zed-kask it grounds the goal system's frozen-contract discipline: the specification (goal_text plus 1-4 verification criteria) is frozen under spec_digest at declaration, interpreted never revised, changed only through a supersedes successor (types/goal.rs; GOAL_INTERFACE.md) — and, in the optional forecast path, expectations are declared first and reality is read against them (Rappaport & Mauboussin's expectations-investing inversion; the expectations_gap entry owns the Rappaport-Mauboussin gap sense). The nameable violation: revising the specification (or the expectation) after reality arrives instead of declaring a successor — post-hoc narrative where a pre-committed expectation was owed.",
        constituents: &[
            "frozen specification",
            "benefit of the bargain",
            "prospective commitment",
            "supersedes",
            "expectations investing",
        ],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run c36dc5cc569b7c0b); Fuller & Perdue, 'The Reliance Interest in Contract Damages', 46 Yale L.J. 52 & 373 (1936-37); Cornell LII Wex, 'expectation damages'; Hadfield-Menell & Hadfield, 'Incomplete Contracting and AI Alignment', AIES 2019, doi:10.1145/3306618.3314250; Rappaport & Mauboussin, Expectations Investing (2001, zk-ref-open expectations-investing.md)",
    },
    DerivedConcept {
        term: "criterion",
        aliases: &[
            "criteria",
            "verification criterion",
            "acceptance criterion",
            "quality criterion",
            "audit criteria",
        ],
        identity: "the stated required or desired state or expectation against which performance is compared and evaluated",
        definition: "A criterion is the required or desired state or expectation against which performance is compared or evaluated — 'criteria identify the required or desired state or expectation with respect to the program or operation' (GAO, Government Auditing Standards 2024 Revision, para 6.25); requirements engineering makes verifiability constitutive: each requirement shall be verifiable, and its verification is by named independent methods (inspection, analysis, demonstration, test) that compare 'what is required versus what is being inspected' for objective proof of compliance (ISO/IEC/IEEE 29148:2018), while goal-setting research supplies the operative variable — specific, observable criteria with feedback outperform vague do-your-best goals (Locke & Latham 2002). In zed-kask it grounds the goal loop's exactly-once coverage contract: VerificationCriterion is the human-readable acceptance spec of the frozen goal specification (kask/mcp-servers/hkask-mcp-kata-kanban/src/kanban/types/verification.rs), declared 1-4 per goal, each covered exactly once by the worker's judgment (goal_judge: 'verdict must cover every criterion exactly once'; 'done contradicts failed criteria') and exactly once by the blinded assessor (validate_assessment: supported/contradicted findings must cite actually fetched digest-matched artifact IDs). The nameable violation: a criterion that cannot be checked by an independent method against objective evidence, or coverage that is partial, duplicated, or self-attested.",
        constituents: &[
            "observable condition",
            "verification method",
            "objective evidence",
            "coverage",
        ],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run c36dc5cc569b7c0b); GAO, Government Auditing Standards 2024 Revision, GAO-24-106786, para 6.25; ISO/IEC/IEEE 29148:2018 (verifiable requirements; verification by named independent methods); Locke & Latham (2002) on criterion specificity, doi:10.1037/0003-066x.57.9.705",
    },
    DerivedConcept {
        term: "alignment",
        aliases: &["ai alignment", "ai-alignment"],
        identity: "the property of an AI-assisted goal chain that pursuit of the human's intended goal is never certified by a correct specification or by the worker's own verdict — worker verdicts, machine evidence, and human closure stay distinct records, and human authority over the outcome is enforced structurally",
        definition: "The alignment field is 'concerned with AI systems that pursue unintended goals', and 'an AI system may pursue an undesired goal even when the specification is correct' (Shah et al. 2022) — so neither a correct specification nor the worker's competent self-report certifies the intended goal, which is why the Check is never the executor's own verdict on itself (the pdca_cycle violation clause); human authority over the outcome is corrigibility (Hadfield-Menell et al. 2016/2017), enforced by construction rather than learned deference because the deference result is fragile (Freedman & Gleave 2022; Neth 2025). In zed-kask it is the property the goal system enforces at every step: worker verdicts, machine evidence, and human closure are distinct records (GOAL_INTERFACE.md); decide() records nothing without a concrete offered option id and its decision values are created from the ActionChoice response, never deserialized from input (crates/agent/src/tools/goal_tools.rs); and the native goal tools are excluded from configurable permission grants because grants cannot supply a human judgment (crates/settings_ui/src/pages/tool_permissions_setup.rs). The nameable violation: a goal chain whose outcome can be recorded without a fresh human ActionChoice, or whose Check is the worker's own verdict on its work.",
        constituents: &[
            "intended goal",
            "goal misgeneralization",
            "specification gaming",
            "corrigibility",
            "human closure",
        ],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run 6a7935055b4c560a); Shah, Varma, Kumar, Phuong, Krakovna, Uesato & Kenton, 'Goal Misgeneralization: Why Correct Specifications Aren't Enough For Correct Goals' (2022), arXiv:2210.01790; Hadfield-Menell, Dragan, Abbeel & Russell, 'Cooperative Inverse Reinforcement Learning' (2016), arXiv:1606.03137, and 'The Off-Switch Game', IJCAI-17, doi:10.24963/ijcai.2017/32; fragility critiques: Freedman & Gleave (2022); Neth, 'Off-Switching Not Guaranteed', Philosophical Studies (2025), doi:10.1007/s11098-025-02296-x; term sense: Christiano, 'Clarifying AI Alignment' (2018)",
    },
    DerivedConcept {
        term: "reference_model",
        aliases: &["reference models", "conceptual reference model"],
        identity: "a named, published, implementation-independent model that provides a common basis for coordinating and describing design in a domain, against which existing practice is placed into perspective",
        definition: "In the standards tradition a reference model is a published, named, abstract structure independent of any implementation — 'it does not intend to serve as an implementation specification' — that 'provides a common basis for the coordination of standards development... while allowing existing standards to be placed into perspective' (ISO/IEC 7498-1:1994, the OSI Basic Reference Model); the same form is instantiated by ISO/IEC 10746-2 | ITU-T X.902 (RM-ODP, a 'co-ordinating framework for the standardization of open distributed processing') and defined at term level by TOGAF ('a structure which allows the components of a system to be described in a consistent manner'), with the library-science lineage (FRBR -> IFLA LRM) extending it to published conceptual models that downstream rules cite and follow. In zed-kask it is the load-bearing convention that every capability, skill, doc and benchmark is anchored on a named published model cited and followed as design authority instead of a private definition: skills carry Reference-models sections, D-seams name their design-authority reference-model doc (DIVERGENCE.md D86), and the .rules forbid hand-deriving in-conversation what zk-ref-open already carries (sustainable-growth-rate.md, expectations-investing.md). The zk-ref-open corpus instantiates the license-compliant provenance form — Reference model origin plus Stands in for — where an operator-authorized, own-words definitional commentary stands in for the origin work in publisher rights. The enforced negative poles: a surface with no external model must declare that rather than invent one; never fabricate a reference model citation (when a domain term also needs semantic tagging, its ontological anchor via onto_anchor is a separate layer from the reference model, and a coarse upper-fallback ontology anchor requires its own operator ruling); and a labeled-but-unfollowed model is a false provenance claim. The nameable violation: citing a model the system does not follow.",
        constituents: &[
            "published model",
            "design authority",
            "stands in for",
            "operator ruling",
        ],
        authority: "operator ruling 2026-11-02 (chat-thread resolution directive; research run 4aade80f023a1962); ISO/IEC 10746-2 | ITU-T X.902, 'Open Distributed Processing — Reference model: Foundations' (RM-ODP); ISO/IEC 7498-1:1994, OSI Basic Reference Model; The Open Group TOGAF definitions; IFLA Library Reference Model, doi:10.82487/ifla.40.2",
    },
    DerivedConcept {
        term: "llm_editing",
        aliases: &[
            "model editing",
            "llm edit",
            "direct model editing",
            "weight editing",
            "weight-space editing",
        ],
        identity: "changing a large language model's behavior by directly modifying a small, localized set of its parameters — no gradient-based training — so the targeted behavior changes while behavior across other inputs is preserved",
        definition: "The editing literature holds the contract fixed: the objective is 'to efficiently alter the behavior of LLMs within a specific domain without negatively impacting performance across other inputs' (Yao et al. 2023, the survey of the field), with the established method families being locate-then-edit (find the parameters causally responsible for the behavior, then alter them: Meng et al., ROME, 2022), weight-space arithmetic (task vectors — 'a direction in the weight space of a pre-trained model', composed or negated: Ilharco et al., 2022), and single-direction ablation (identify one direction and remove it: Arditi et al., 2024). Per the operator ruling of 2026-11-07, in this domain's usage 'model' refers to the LLM — a language model / AI model — so the generic 'model editing' and the direct-model-edit skill's 'direct model editing' denote LLM editing: direct weight-space modification of an open-weights language model, operationalized by that skill as ground, route, localize, subtract, verify over the Takehi-Teoh-Zhang-Khattab 2026 anchor case. The nameable violation: calling a prompt, decoding, or training change a weight edit — an edit is a change to the weights themselves, localized at the behavior's causal site and behavior-preserving outside it.",
        constituents: &[
            "language model",
            "parameter localization",
            "behavior preservation",
            "weight",
        ],
        authority: "operator ruling 2026-11-07 (audit remediation of the direct-model-edit skill; research run 8353bc04dabb5e6b); Yao, Wang, Tian, Cheng, Li, Deng, Chen & Zhang, 'Editing Large Language Models: Problems, Methods, and Opportunities', EMNLP 2023, arXiv:2305.13172; Meng, Bau, Andonian & Belinkov, 'Locating and Editing Factual Associations in GPT' (ROME), NeurIPS 2022, arXiv:2202.05262; Ilharco, Ribeiro, Wortsman, Gururangan, Schmidt, Hajishirzi & Farhadi, 'Editing Models with Task Arithmetic', ICLR 2023, arXiv:2212.04089; Arditi, Obeso, Syed, Paleka, Panickssery, Gurnee & Nanda, 'Refusal in Language Models Is Mediated by a Single Direction', arXiv:2406.11717",
    },
    DerivedConcept {
        term: "latency",
        aliases: &["response time", "end-to-end latency"],
        identity: "the response-time dimension of a system's behaviour — the time between an input event and its observable effect — measured against requirements as ISO/IEC 25010's time behaviour characteristic under performance efficiency",
        definition: "ISO/IEC 25010:2011 (SQuaRE, the software quality model) carries response time under the performance efficiency characteristic as time behaviour — 'the degree to which the response and processing time of a product or system, when performing its functions, meet requirements' — beside resource utilization and capacity; the ruling maps the working term 'latency' onto that characteristic, so every latency figure is a time-behaviour observation and every latency budget a time-behaviour requirement. In zed-kask this grounds the hang audit's measurement discipline: a stall batch in the durable hang journal is time-behaviour evidence for the editor's responsiveness requirement, the per-open duration_ms (reg.storage.open) and per-write summaries (reg.storage.write_stats) exist so storage latency answers to a stated comparison point instead of floating free, and the frame_budget entry is the render-side requirement of the same characteristic. The nameable violation: a latency number with no requirement or baseline it is evidence against — a measurement that answers to nothing.",
        constituents: &["time behaviour", "performance efficiency", "frame budget"],
        authority: "operator ruling 2026-11-12 (accepted; the hang audit's item 7 — 'the software development ontology'); ISO/IEC 25010:2011, Systems and software engineering — SQuaRE — System and software quality models, performance efficiency / time behaviour",
    },
    DerivedConcept {
        term: "performance_regression",
        aliases: &["perf regression"],
        identity: "a measured deterioration of performance efficiency relative to a named baseline — a DELTA between two time-behaviour observations of the same operation under comparable conditions, never a property of either observation alone",
        definition: "ISO/IEC 25010:2011 (SQuaRE) defines performance efficiency through its sub-characteristics — time behaviour, resource utilization, capacity — as the degree to which the system's performance meets stated requirements; a performance regression is a change measurement over that characteristic: the same operation or workload, measured against a named prior state or requirement, shows degradation, so the claim carries both a baseline and a comparison method — and before it is believed, a noise band (Georges, Buytaert & Eeckhout, OOPSLA 2007, on statistically rigorous performance evaluation: run-to-run variance that swamps the claimed delta is the classic false regression). In zed-kask this grounds the hang audit's attribution design: stall batches attribute to builds through their session markers (session_start carries the build identity), and the per-launch reg.storage.open and reg.storage.write_stats records exist so a launch-to-launch delta is answerable — the audit's own premise finding ('recent changes introduced it') was adjudicated exactly this way, build against build. The nameable violation: calling something a regression with no named baseline or comparison method — 'slower' without 'slower than what, measured how, against what noise band'.",
        constituents: &[
            "performance efficiency",
            "time behaviour",
            "latency",
            "baseline",
        ],
        authority: "operator ruling 2026-11-12 (accepted; the hang audit's item 7 — 'the software development ontology'); ISO/IEC 25010:2011, Systems and software engineering — SQuaRE — System and software quality models, performance efficiency (time behaviour, resource utilization, capacity); Georges, Buytaert & Eeckhout, 'Statistically Rigorous Java Performance Evaluation', OOPSLA 2007, doi:10.1145/1297027.1297033",
    },
    DerivedConcept {
        term: "timeline",
        aliases: &["feed"],
        identity: "a named query and the events it returned, newest first — never a ranking",
        definition: "The Nostr panel's event view: a named query and the events it returned, newest first, order unchanged by what is shown — a filter over which events appear, or a collapse of a client's records under an exact count, changes neither the order nor the set. 'Feed' is the same concept's alias; the review that proposed the rebuilt view (2026-11-13) found both words resolve only at the upper fallback rung, and the operator's ruling names the view 'Timeline'.",
        constituents: &["event"],
        authority: "operator ruling 2026-11-14 (\"please proceed\", keeping 'Timeline' as the panel's word — the timeline review's §6.4 choice, upper fallback rung)",
    },
    DerivedConcept {
        term: "relay_server",
        aliases: &["relay", "relays", "nostr relay"],
        identity: "a store-and-forward server that accepts signed events from publishing clients, stores the events its own admission policy accepts, and serves stored events to subscribers' filters over a websocket",
        definition: "The NIP-01 protocol-role sense (Nostr NIPS repository, MIT — not a pinned ladder source): the server side of the Nostr protocol — it checks event signatures, stores what its own admission policy accepts, and answers subscription filters over a websocket. The nameable violation is the electro-mechanical sense: sumo:Relay, 'an electro_mechanical device used as a controlled switch' (engineering.kif), the anchor the bare word terminated on before this ruling — the software sense outranks it ever after, and the switch stays visible as an alternative. CSO 3.5 publishes no relay topic (grepped: its relay terms are wireless cooperative relaying — cso:cooperative_relay, cso:relay_selection, cso:relay_system — radio, not software), so the ruling composes the published software senses — cso:web_server, cso:store_and_forward, and sumo:Server ('may refer to both the hardware and software or just the software that performs the service', QoSontology.kif) — never a fabricated relay-server URI. In zed-kask it names the hkask-mcp-nostr-relay subject and the Nostr client servers' read and write relays; every 'relay' in the tree is this sense.",
        constituents: &["server", "web server", "store and forward"],
        authority: "operator ruling 2026-11-16 (\"anchor relay server on the software ontology or software networks not electricity\"); NIP-01, Basic protocol flow description (Nostr NIPS repository, MIT); CSO 3.5, cso:web_server and cso:store_and_forward (vendored pins)",
    },
    DerivedConcept {
        term: "cybernetics",
        aliases: &[
            "cybernetic",
            "cybernetic regulation",
            "organizational cybernetics",
        ],
        identity: "the scientific study and design of control and communication in self-regulating systems through closed-loop feedback, requisite variety, and viable governance",
        definition: "Norbert Wiener, Cybernetics: Or Control and Communication in the Animal and the Machine (1948), W. Ross Ashby, An Introduction to Cybernetics (1956), and Stafford Beer, Brain of the Firm (1972): the science of steering, communication, and closed-loop regulation across technical, biological, and organizational systems. Neither CSO 3.5 nor SUMO carries a root cybernetics concept, so this derived ruling anchors the discipline and its core operational laws (cybernetic_feedback_loop, requisite_variety, good_regulator_theorem, homeostasis, viable_system_model, and algedonic_signal) on this rung. The nameable violation is open-loop telemetry or blind retry labeled 'cybernetic' when any leg of sense -> compare against set point -> act -> re-sense, variety matching, or policy escalation is absent. In zed-kask it grounds hkask-regulation, the Curator regulator, and the pragmatic-cybernetics skill.",
        constituents: &[
            "cybernetic_feedback_loop",
            "communication",
            "requisite_variety",
            "viable_system_model",
        ],
        authority: "operator ruling 2026-11-18 (comparative architecture & reference-model review); Wiener, Cybernetics: Or Control and Communication in the Animal and the Machine (1948); Ashby, An Introduction to Cybernetics (1956); Beer, Brain of the Firm (1972)",
    },
    DerivedConcept {
        term: "threat_modeling",
        aliases: &["threat model", "threat models", "stride"],
        identity: "systematic decomposition of a system's architecture, trust boundaries, data flows, and entry points to enumerate and mitigate security threats before or during construction",
        definition: "Adam Shostack, Threat Modeling: Designing for Security (Wiley, 2014) — the four-question framework (what are we working on, what can go wrong via STRIDE, what are we going to do about it, did we do a good job) — and NIST SP 800-154 (Guide to Data-Centric System Threat Modeling): structured identification of attacker-controlled surfaces, protected assets, and compensating controls across trust boundaries. In zed-kask it grounds security-audit, kask-seam-audit, and MCP tool-boundary reviews. The nameable violation: exposing a trust-boundary-crossing tool, parser, or network surface without enumerating attacker-controlled inputs, assets at risk, and concrete mitigations, or mistaking post-incident bug patching for a threat model.",
        constituents: &[
            "risk assessment",
            "security_vulnerability",
            "information security",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Shostack, Threat Modeling: Designing for Security (Wiley, 2014); NIST SP 800-154, Guide to Data-Centric System Threat Modeling",
    },
    DerivedConcept {
        term: "server_side_request_forgery",
        aliases: &["ssrf"],
        identity: "inducing a server-side component to dispatch an HTTP or network request to an unintended internal, loopback, link-local, or credentialed destination",
        definition: "OWASP Top 10 A10:2021 (Server-Side Request Forgery) and Roy T. Fielding, Mark Nottingham & Julian Reschke, RFC 9110 (HTTP Semantics, 2022): an application accepts or follows a URI without validating its scheme, authority, credentials, and resolved network destination, allowing an untrusted caller or redirect hop to reach internal services or cloud metadata endpoints using the server's network privilege. In zed-kask it grounds media_fetch_image, fetch, and web_extract host/scheme/IP guards. The nameable violation: dispatching an outbound request or following an HTTP redirect on a caller-influenced URL without enforcing HTTPS/scheme policy, rejecting userinfo credentials, and verifying resolved addresses are public.",
        constituents: &["http", "network security", "security_vulnerability"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); OWASP Top 10 A10:2021, Server-Side Request Forgery (SSRF); Fielding, Nottingham & Reschke, RFC 9110: HTTP Semantics (2022)",
    },
    DerivedConcept {
        term: "path_traversal",
        aliases: &["directory traversal", "dot-dot-slash", "symlink escape"],
        identity: "resolving a caller-controlled filesystem path outside its intended containment root via parent-directory segments, absolute paths, or symbolic-link indirection",
        definition: "OWASP Path Traversal and Mark Vero et al., 'BaxBench: Can LLMs Generate Correct and Secure Backends?' (arXiv:2502.11844, 2025): an untrusted or model-supplied path escapes an authorized directory boundary through `..` segments, root-resetting absolute paths, encoding tricks, or symlink targets pointing outside the sandbox. In zed-kask it grounds in-project file-tool path resolution, nofollow regular-file checks on goal evidence manifests, and contained corpus/gallery directory boundaries. The nameable violation: validating containment by naive string-prefix check without canonicalization or following symlinks across the containment boundary.",
        constituents: &["file system", "access control", "security_vulnerability"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); OWASP Path Traversal; Vero et al., 'BaxBench: Can LLMs Generate Correct and Secure Backends?', arXiv:2502.11844 (2025)",
    },
    DerivedConcept {
        term: "resource_exhaustion",
        aliases: &[
            "unbounded consumption",
            "denial of service",
            "oom amplification",
        ],
        identity: "depleting bounded compute, memory, storage, descriptor, or inference-spend capacity by accepting inputs, fan-out, or lifetimes without an enforced upper bound",
        definition: "OWASP LLM Top 10 (2025) LLM10:2025 (Unbounded Consumption) and Jerome H. Saltzer & Michael D. Schroeder, 'The Protection of Information in Computer Systems', Proc. IEEE 63(9):1278-1308 (1975): any interface that allocates memory, CPU steps, descriptors, or paid inference calls proportional to unvalidated input size or unbounded concurrency invites availability collapse or budget amplification (cso:denial_of_service stays visible in alternatives). In zed-kask it grounds pre-decode byte caps and step/depth ceilings in lisp_eval and render_template, 64 KiB/256 KiB goal-evidence read caps, timeout_ms process bounds, and inference circuit admission. The nameable violation: decoding an untrusted payload, recursing, or fanning out requests before checking a hard byte, count, depth, or runtime budget.",
        constituents: &[
            "admission control",
            "memory management",
            "security_vulnerability",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); OWASP LLM Top 10 (2025) LLM10:2025, Unbounded Consumption; Saltzer & Schroeder, 'The Protection of Information in Computer Systems', Proc. IEEE 63(9):1278-1308 (1975)",
    },
    DerivedConcept {
        term: "information_disclosure",
        aliases: &[
            "sensitive information disclosure",
            "data leak",
            "credential leak",
        ],
        identity: "exposing confidential data, secrets, passphrases, or private user artifacts across a trust, logging, error-reporting, or external-provider boundary",
        definition: "OWASP LLM Top 10 (2025) LLM02:2025 (Sensitive Information Disclosure) and ISO/IEC 27000 confidentiality (the property that information is not made available or disclosed to unauthorized individuals, entities, or processes — cite-only): unintended exposure of secrets, private corpus/memory records, or local filesystem contents to unauthorized readers or remote inference providers. In zed-kask it grounds private-inference recall/export filters, Debug/log secret redaction, SQLCipher encryption at rest, and explicit human consent before assessor or Blossom sharing. The nameable violation: emitting raw credentials, SQLCipher keys, private h_mem payloads, or unconsented local file contents into logs, error strings, tool responses, or external provider requests.",
        constituents: &["data protection", "personal data", "security_vulnerability"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); OWASP LLM Top 10 (2025) LLM02:2025, Sensitive Information Disclosure; ISO/IEC 27000, Information security management systems — Overview and vocabulary (confidentiality, cite-only)",
    },
    DerivedConcept {
        term: "data_exfiltration",
        aliases: &["exfiltration", "unauthorized egress"],
        identity: "unauthorized outbound transfer of local repository, memory, or user-artifact data across a network, relay, or third-party provider egress channel",
        definition: "MITRE ATLAS v5.1 AML.TA0010 (Exfiltration) and NIST SP 800-53 Rev. 5 SC-7 (Boundary Protection): adversary- or prompt-injection-driven egress of sensitive local state over network requests, encoded URLs, media uploads, or public relays. In zed-kask it grounds sandboxed network host allowlists, fetch host gates, explicit operator-gated Nostr/Blossom publishing, and security-audit egress checks. The nameable violation: transmitting workspace source, memory fragments, or secrets to an unapproved external host, query string, or public relay.",
        constituents: &["network security", "data protection", "intrusion detection"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); MITRE ATLAS v5.1 AML.TA0010, Exfiltration; NIST SP 800-53 Rev. 5, SC-7 Boundary Protection",
    },
    DerivedConcept {
        term: "authentication_credential",
        aliases: &["credential", "credentials", "api key", "secret token"],
        identity: "secret or cryptographic material bound to a principal and presented to verify identity or authorize capability at a service or storage boundary",
        definition: "NIST SP 800-63B (Digital Identity Guidelines: Authentication and Lifecycle Management): secret authentication factors and bearer/cryptographic authenticators — API keys, session tokens, signing keys, and database passphrases — whose lifecycle requires secure generation, confidential storage, scoped transmission, and revocation. Distinguished from schema:Credential (academic or professional qualification certificates, retained in alternatives). In zed-kask it grounds provider API key handling, SQLCipher passphrase isolation, and Nostr key separation where read-only relay/client servers hold no signing key. The nameable violation: hardcoding a credential in source or committed config, embedding it in a URL, or surfacing its cleartext in diagnostics.",
        constituents: &["authentication", "access control", "cryptography"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); NIST SP 800-63B, Digital Identity Guidelines: Authentication and Lifecycle Management",
    },
    DerivedConcept {
        term: "race_condition",
        aliases: &["data race", "toctou", "time-of-check to time-of-use"],
        identity: "an execution defect in which correctness or security depends on uncontrolled relative timing or interleaving of concurrent operations or external state mutations between check and use",
        definition: "Robert H. B. Netzer & Barton P. Miller, 'What are race conditions? Some issues and formalizations', ACM Letters on Programming Languages and Systems (LOPLAS) 1(1):74-88 (1992), doi:10.1145/130616.130623: formalizes general races (nondeterministic outcome from unordered critical sections, including filesystem/state TOCTOU) and data races (concurrent unsynchronized conflicting memory accesses). In zed-kask it grounds single-transaction kanban_task_claim_next, atomic temp-dir-and-rename bundle writes in corpus_ground_generated_qa, descriptor-bound nofollow file reads, and async/GPUI state synchronization. The nameable violation: checking a precondition (file identity, WIP limit, or row existence) in one operation and acting on it in a separate unserialized step where concurrent mutation can intervene.",
        constituents: &[
            "concurrency control",
            "parallel programming",
            "software_defect",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Netzer & Miller, 'What are race conditions? Some issues and formalizations', ACM LOPLAS 1(1):74-88 (1992), doi:10.1145/130616.130623",
    },
    DerivedConcept {
        term: "resource_leak",
        aliases: &["handle leak", "descriptor leak", "task leak"],
        identity: "failure to release or cancel an acquired finite system resource — memory, file descriptor, database handle, child process, or background async task — when its owning scope ends",
        definition: "ISO/IEC 25010:2011 (SQuaRE performance efficiency — resource utilization) and IEEE Std 1044-2009 (IEEE Standard Classification for Software Anomalies): unreleased retention of finite OS, runtime, or storage resources across completed, failed, or cancelled operations, degrading capacity over time. In zed-kask it grounds deterministic child-process teardown in job_cancel, temporary-clip cleanup in educt_render_edl, cancellation in corpus_clear_index, and scoped GPUI Task ownership. The nameable violation: detaching a background task, subprocess, open handle, or scratch artifact without a drop guard, cancellation hook, or bounded lifetime.",
        constituents: &["memory management", "operating systems", "software_defect"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); ISO/IEC 25010:2011, Systems and software engineering — SQuaRE — resource utilization; IEEE Std 1044-2009, IEEE Standard Classification for Software Anomalies",
    },
    DerivedConcept {
        term: "software_defect",
        aliases: &["defect", "bug", "software bug", "fault"],
        identity: "an adjudged static fault in software code, specification, or configuration that, when activated under specific conditions, produces an internal error state and an observable failure against an authoritative requirement",
        definition: "Algirdas Avizienis, Jean-Claude Laprie, Brian Randell & Carl Landwehr, 'Basic Concepts and Taxonomy of Dependable and Secure Computing', IEEE Transactions on Dependable and Secure Computing 1(1):11-33 (2004), doi:10.1109/TDSC.2004.2 — establishing the strict causal chain fault (adjudged cause) -> error (deviant internal state) -> failure (observable service deviation from spec) — and IEEE Std 1044-2009: separates the underlying code fault from its runtime manifestation. In zed-kask it grounds code-review IS/OUGHT adjudication and falsifiers, diagnose root-cause isolation, bug-hunt, and audit findings ledgers. The nameable violation: masking a downstream error symptom while leaving the activating fault intact, or asserting a 'bug' without naming both the violated specification and a concrete triggering input.",
        constituents: &[
            "software reliability",
            "fault tolerance",
            "scientific_debugging",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Avizienis, Laprie, Randell & Landwehr, 'Basic Concepts and Taxonomy of Dependable and Secure Computing', IEEE TDSC 1(1):11-33 (2004), doi:10.1109/TDSC.2004.2; IEEE Std 1044-2009",
    },
    DerivedConcept {
        term: "coupling",
        aliases: &["module coupling", "tight coupling", "loose coupling"],
        identity: "the degree of knowledge, representation assumption, or change-propagation dependency that one software module carries about the internals of another",
        definition: "Wayne P. Stevens, Glenford J. Myers & Larry L. Constantine, 'Structured Design', IBM Systems Journal 13(2):115-139 (1974), doi:10.1147/sj.132.0115 (grading inter-module coupling from content/common/control coupling down to narrow data coupling), and John Ousterhout, A Philosophy of Software Design (Yaknyam Press, 2018): modules should hide internal decisions behind narrow, deep interfaces so internal evolution does not ripple across callers. In zed-kask it grounds deep-module, refactor-architecture, and kask-seam-audit D-seam minimization between kask crates and upstream Zed crates. The nameable violation: information leakage, shared mutable internals, or shallow pass-through layers where a single design decision requires coordinated edits across multiple modules.",
        constituents: &[
            "software_modularity",
            "separation of concerns",
            "software architecture",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Stevens, Myers & Constantine, 'Structured Design', IBM Systems Journal 13(2):115-139 (1974), doi:10.1147/sj.132.0115; Ousterhout, A Philosophy of Software Design (2018)",
    },
    DerivedConcept {
        term: "idempotency",
        aliases: &["idempotent", "idempotent operation"],
        identity: "the property of an operation whereby applying the same logical request once or multiple times yields the identical persistent state and side-effect boundary",
        definition: "Roy T. Fielding, Mark Nottingham & Julian Reschke, RFC 9110 §9.2.2 (Idempotent Methods, 2022) and Pat Helland, 'Idempotence Is Not a Medical Condition', ACM Queue 10(4) (2012), doi:10.1145/2187671.2187677: under retries, timeouts, and at-least-once tool or message delivery, operations keyed by stable identity or replay token converge to one durable effect and return the original receipt on identical retry while refusing conflicting payloads under the same key. In zed-kask it grounds idempotency_key on kanban_board_create, kanban_task_create, kanban_task_claim_next, and kanban_goal_create, experiment_key/variant_key replay semantics, and gallery album membership tools. The nameable violation: a retried request creating duplicate records or double-claiming tasks, or silently mutating an existing record when a different payload reuses a replay key.",
        constituents: &["http", "distributed systems", "transaction processing"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Fielding, Nottingham & Reschke, RFC 9110 §9.2.2: Idempotent Methods (2022); Helland, 'Idempotence Is Not a Medical Condition', ACM Queue 10(4) (2012), doi:10.1145/2187671.2187677",
    },
    DerivedConcept {
        term: "atomicity",
        aliases: &["atomic operation", "atomic transaction", "all-or-nothing"],
        identity: "the indivisibility guarantee that a multi-step state transition either commits in its entirety or leaves the prior durable and in-memory state completely unchanged",
        definition: "Theo Haerder & Andreas Reuter, 'Principles of Transaction-Oriented Database Recovery', ACM Computing Surveys 15(4):287-317 (1983), doi:10.1145/289.291 (defining Atomicity in ACID): all constituent reads and writes of a logical unit of work succeed together or roll back with zero partial residue visible to concurrent or recovering readers. In zed-kask it grounds single-transaction row-plus-embedding replacement in memory_update, single-transaction assign-and-move in kanban_task_claim_next, atomic transcript-and-layer deletion in educt_delete_transcript, and temp-dir-plus-rename publication in corpus_ground_generated_qa. The nameable violation: partial commits across coupled tables, indexes, or files that leave orphaned vectors, half-written bundles, or inconsistent task states on mid-flight error.",
        constituents: &[
            "transaction processing",
            "concurrency control",
            "fault tolerance",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Haerder & Reuter, 'Principles of Transaction-Oriented Database Recovery', ACM Computing Surveys 15(4):287-317 (1983), doi:10.1145/289.291",
    },
    DerivedConcept {
        term: "database_migration",
        aliases: &["schema migration", "db migration"],
        identity: "a versioned, ordered, invariant-preserving transformation of persistent database schema and existing row representations across software releases",
        definition: "Scott W. Ambler & Pramod J. Sadalage, Refactoring Databases: Evolutionary Database Design (Addison-Wesley, 2006): schema and data transitions are managed as explicit, monotonically versioned steps that preserve stored data semantics, verify target invariants, and fail closed on unknown or corrupted versions. In zed-kask it grounds hkask-storage SQLCipher schema evolution, h_mem ontology column migrations, and versioned store initialization across curator, kanban, media, and experimentation databases. The nameable violation: mutating persistent schema in place without a recorded version step, silently discarding or misinterpreting existing rows during upgrade, or opening a newer incompatible schema version unchecked.",
        constituents: &["database schema", "relational database", "database systems"],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Ambler & Sadalage, Refactoring Databases: Evolutionary Database Design (Addison-Wesley, 2006)",
    },
    DerivedConcept {
        term: "text_chunking",
        aliases: &["passage chunking", "document chunking", "semantic chunking"],
        identity: "partitioning source documents into bounded, provenance-preserving text passages under explicit word/token and overlap budgets for indexing, embedding, and evidence-grounded retrieval",
        definition: "Patrick Lewis et al., 'Retrieval-Augmented Generation for Knowledge-Intensive NLP Tasks', NeurIPS 2020 (arXiv:2005.11401), and Gerard Salton, A. Wong & C. S. Yang, 'A Vector Space Model for Automatic Indexing', Communications of the ACM 18(11):613-620 (1975): segmenting canonical documents into retrieval units (distinct from Miller's cognitive working-memory chunking) small enough for dense/lexical specificity yet carrying sufficient local context and overlap to preserve propositional meaning. In zed-kask it grounds corpus_chunk, corpus_build_chunk_representations multi-tier calibration manifests, and entity-ref-anchored passage provenance. The nameable violation: splitting text without deterministic budget and overlap invariants, breaking canonical SHA-256/entity_ref provenance to the source document, or conflating whitespace-word approximations with exact tokenizer counts.",
        constituents: &[
            "information retrieval",
            "vector space model",
            "embedding",
            "document",
        ],
        authority: "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion); Lewis et al., 'Retrieval-Augmented Generation for Knowledge-Intensive NLP Tasks', NeurIPS 2020, arXiv:2005.11401; Salton, Wong & Yang, 'A Vector Space Model for Automatic Indexing', CACM 18(11):613-620 (1975)",
    },
    DerivedConcept {
        term: "literary_composition",
        aliases: &[
            "rhetorical composition",
            "written composition",
            "co-composition",
        ],
        identity: "the recursive cognitive and rhetorical process of planning, translating, and reviewing written text for a reader, distinct from media-asset assembly (omc:Composition)",
        definition: "Linda S. Flower & John R. Hayes, 'A Cognitive Process Theory of Writing', College Composition and Communication (1981, doi:10.58680/ccc198115885), and William C. Mann & Sandra A. Thompson, 'Rhetorical Structure Theory: Toward a functional theory of text organization', Text 8(3):243-281 (1988, doi:10.1515/text.1.1988.8.3.243): written composition is a goal-directed, non-linear cycle of planning, translating, and reviewing discourse relations rather than a one-shot linear generation. Explicitly disambiguated from MovieLabs omc:Composition (media asset assembly). In zed-kask it grounds the co-composition skill's recursive workflow.",
        constituents: &["writing", "narrative", "document"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Flower & Hayes, College Composition and Communication (1981), doi:10.58680/ccc198115885; Mann & Thompson, Text 8(3):243-281 (1988), doi:10.1515/text.1.1988.8.3.243",
    },
    DerivedConcept {
        term: "narratology",
        aliases: &["narrative theory"],
        identity: "the systematic study of narrative structure, discourse ordering, focalization, voice, and storyworld elements across media",
        definition: "Gerard Genette, Narrative Discourse: An Essay in Method (Cornell University Press, 1980, doi:10.2307/1770890), and Federico Pianzola et al., 'The GOLEM Ontology for Narrative and Fiction', Humanities 14(10):193 (2025, doi:10.3390/h14100193): the analytical discipline modeling how narratives organize events (order, duration, frequency), mood/focalization, voice, characters, and storyworlds. This derived ruling anchors it to published narratological theory and GOLEM v1.1.",
        constituents: &["narrative", "character", "work"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Genette, Narrative Discourse (1980), doi:10.2307/1770890; Pianzola et al., Humanities 14(10):193 (2025), doi:10.3390/h14100193",
    },
    DerivedConcept {
        term: "storytelling",
        aliases: &["story craft", "narrative enactment"],
        identity: "the communicative enactment and sequencing of a narrative (derived:narrative) to produce cognitive and emotional effects for an audience",
        definition: "Federico Pianzola et al., GOLEM Ontology for Narrative and Fiction v1.1 (2024, doi:10.5281/zenodo.14911396; Humanities 14(10):193, 2025): the practice of selecting, ordering (gc:G7_Narrative_Sequence), and presenting storyworld events, characters, social relationships, and settings for an audience. This derived ruling links communicative enactment to GOLEM v1.1.",
        constituents: &["narrative", "character", "writing"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Pianzola et al., GOLEM Ontology v1.1, doi:10.5281/zenodo.14911396; Humanities 14(10):193 (2025), doi:10.3390/h14100193",
    },
    DerivedConcept {
        term: "rhetoric",
        aliases: &["rhetorical structure", "discourse organization"],
        identity: "the functional organization of discourse relations and genre moves to persuade, explain, or guide reader inference",
        definition: "William C. Mann & Sandra A. Thompson, 'Rhetorical Structure Theory: Toward a functional theory of text organization', Text 8(3):243-281 (1988, doi:10.1515/text.1.1988.8.3.243), and John M. Swales, Genre Analysis (Cambridge University Press, 1990): coherence in written discourse arises from hierarchical nucleus-satellite relations (e.g., Evidence, Concession, Contrast, Elaboration) and conventionalized rhetorical moves.",
        constituents: &["writing", "document"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Mann & Thompson, Text 8(3):243-281 (1988), doi:10.1515/text.1.1988.8.3.243; Swales, Genre Analysis (1990)",
    },
    DerivedConcept {
        term: "prose",
        aliases: &["prose craft", "literary prose", "fictional prose"],
        identity: "continuous non-versified written discourse evaluated through linguistic style, syntactic cohesion, and mind style",
        definition: "Geoffrey Leech & Mick Short, Style in Fiction: A Linguistic Introduction to English Fictional Prose (Routledge, 2007/2013, doi:10.4324/9781315835525-17), and Joseph M. Williams, Style: Toward Clarity and Grace (University of Chicago Press, 1990): written prose craft encompasses lexical choice, topic/stress syntactic cohesion, speech and thought presentation (including free indirect discourse), and character mind style.",
        constituents: &["writing", "literature", "document"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Leech & Short, Style in Fiction (2007/2013), doi:10.4324/9781315835525-17; Williams, Style: Toward Clarity and Grace (1990)",
    },
    DerivedConcept {
        term: "plot",
        aliases: &["syuzhet", "narrative plot"],
        identity: "the discourse-level arrangement (syuzhet) of narrative units, distinct from chronological event order (fabula)",
        definition: "Federico Pianzola et al., GOLEM Ontology for Narrative and Fiction v1.1 (2024, doi:10.5281/zenodo.14911396, gc:G7_Narrative_Sequence), and Gerard Genette, Narrative Discourse (1980, doi:10.2307/1770890): the authorial sequencing and presentation of narrative units (gc:G9_Narrative_Unit) to shape causality, suspense, and progression, explicitly distinguished from chronological fabula.",
        constituents: &["narrative", "character", "work"],
        authority: "operator ruling 2026-11-18 (co-composition research study); Pianzola et al., GOLEM Ontology v1.1, doi:10.5281/zenodo.14911396; Genette, Narrative Discourse (1980), doi:10.2307/1770890",
    },
    DerivedConcept {
        term: "software_audit",
        aliases: &["protocol audit", "codebase audit"],
        identity: "systematic, evidence-cited examination of a software codebase against stated specifications or invariants, separating detection from rework",
        definition: "A software-engineering audit composing DPV 2.3's dpv:Audit ('a systematic examination or evaluation of records, processes, or systems towards a specific objective such as to assess accuracy, compliance, effectiveness, or performance') with CSO 3.5's cso:software_verification and cso:conformance_testing and Fagan's inspection discipline (fagan_inspection: defect and compliance detection separated from code mutation, with every non-absent claim grounded in verified file:line evidence).",
        constituents: &[
            "audit",
            "software verification",
            "conformance testing",
            "fagan_inspection",
        ],
        authority: "operator ruling 2026-11-20 (Nostr/Blossom/Wallet protocol audit); CSO 3.5 (cso:software_verification, cso:conformance_testing); DPV 2.3 (dpv:Audit); Fagan (1976)",
    },
    DerivedConcept {
        term: "protocol_specification",
        aliases: &["protocol spec", "wire specification"],
        identity: "a published specification document defining wire formats, event or message schemas, state transitions, and conformance rules for a communication protocol",
        definition: "A formal or semi-formal specification of a communication protocol composing CSO 3.5's cso:communication_protocol and cso:formal_specification with BIBO 1.3's bibo:Specification ('a document describing a specification'). Distinguishes canonical upstream protocol definitions (e.g., Nostr NIPs, Blossom BUDs, Cashu NUTs, Lightning BOLTs/LUDs) and their lifecycle status (active, draft, deprecated, unrecommended) from local implementation code or design notes.",
        constituents: &[
            "communication protocol",
            "formal specification",
            "specification",
        ],
        authority: "operator ruling 2026-11-20 (Nostr/Blossom/Wallet protocol audit); CSO 3.5 (cso:communication_protocol, cso:formal_specification); BIBO 1.3 (bibo:Specification)",
    },
    DerivedConcept {
        term: "gap_analysis",
        aliases: &["conformance gap analysis", "capability gap analysis"],
        identity: "structured comparison between a target specification or requirement set and verified implemented state, classifying each delta by conformance status and routing action",
        definition: "A requirements and conformance delta assessment composing CSO 3.5's cso:requirements_analysis and cso:conformance_testing with DPV 2.3's dpv:Audit: enumerates each target capability, verifies current implementation depth against code evidence, and classifies each unimplemented or partial delta by explicit architectural and policy routing criteria.",
        constituents: &[
            "requirements analysis",
            "conformance testing",
            "audit",
            "protocol_specification",
        ],
        authority: "operator ruling 2026-11-20 (Nostr/Blossom/Wallet protocol audit); CSO 3.5 (cso:requirements_analysis, cso:conformance_testing); DPV 2.3 (dpv:Audit)",
    },
    DerivedConcept {
        term: "software_testing",
        aliases: &[
            "software test",
            "automated testing",
            "automated software testing",
        ],
        identity: "dynamic evaluation of software behavior by executing it against specified oracles to detect defects, verify conformance, and guard against regressions",
        definition: "Dynamic software evaluation composed over CSO 3.5's published testing and verification topics (cso:testing_and_debugging, cso:regression_testing, cso:system_testing, cso:conformance_testing, cso:software_verification) and aligned with ISO/IEC/IEEE 29119-1 (cite-only): executing a system or component under controlled inputs and checking observed outputs against a test oracle to reveal failures and verify contract conformance. CSO 3.5 publishes no literal software_testing topic (grepped 2026-11-20), so this derived entry bridges the gap honestly over published CSO constituents. The nameable violation is claiming a passing test proves absence of defects or claiming validation without running the oracle.",
        constituents: &[
            "testing and debugging",
            "regression testing",
            "system testing",
            "conformance testing",
            "software verification",
        ],
        authority: "operator ruling 2026-11-20 (MCP research server troubleshooting session); CSO 3.5 (cso:testing_and_debugging, cso:regression_testing, cso:system_testing, cso:conformance_testing, cso:software_verification); ISO/IEC/IEEE 29119-1 (cite-only)",
    },
    DerivedConcept {
        term: "unit_testing",
        aliases: &["unit test", "unit tests"],
        identity: "automated software testing scoped to an individual module, function, or component boundary with external collaborators isolated via deterministic test doubles",
        definition: "Component-scoped dynamic testing composed over software_testing, CSO 3.5's cso:regression_testing and cso:conformance_testing, and test_harness (grounded in Meszaros, xUnit Test Patterns, 2007, and ISO/IEC/IEEE 29119-1 cite-only): verifies a single unit's contract deterministically without live network or ambient state. CSO 3.5 publishes no literal unit_testing topic (grepped 2026-11-20), so this derived entry records the composition explicitly. The nameable violation is mocking internal domain logic so the test only proves its own stub.",
        constituents: &[
            "software_testing",
            "regression testing",
            "conformance testing",
            "test_harness",
        ],
        authority: "operator ruling 2026-11-20 (MCP research server troubleshooting session); CSO 3.5 (cso:regression_testing, cso:conformance_testing); Meszaros, xUnit Test Patterns (2007); ISO/IEC/IEEE 29119-1 (cite-only)",
    },
    DerivedConcept {
        term: "software_refactoring",
        aliases: &["refactoring", "code refactoring"],
        identity: "behavior-preserving transformation of a software system's internal structure to reduce complexity, improve modularity, and make future change cheaper",
        definition: "Martin Fowler, Refactoring: Improving the Design of Existing Code (2nd ed., 2018), Ch. 2: a change made to the internal structure of software to make it easier to understand and cheaper to modify without changing its observable behavior; paired with John Ousterhout, A Philosophy of Software Design (2018), Ch. 4 & Ch. 7, where structural improvement targets deeper modules and lower change amplification. The nameable violation: labeling an unverified behavioral change or a shallow pass-through reshuffle as refactoring.",
        constituents: &["deep_module", "deletion_test", "change_amplification"],
        authority: "operator ruling 2026-11-25; Fowler, Refactoring: Improving the Design of Existing Code (2nd ed., 2018); Ousterhout, A Philosophy of Software Design (2018)",
    },
    DerivedConcept {
        term: "characterization_test",
        aliases: &[
            "characterization test",
            "characterization tests",
            "characterization testing",
        ],
        identity: "a test that records the observed behavior of existing code, including defects, so later changes can be checked for unintended behavior change",
        definition: "Michael C. Feathers, Working Effectively with Legacy Code (2004): a characterization test characterizes what the code actually does, not what it should do; it is written by probing observed behavior and pinning it, so refactoring can proceed under a safety net. In zed-kask it grounds refactor-architecture's ra-safety-net phase, the tdd/bug-hunt handoffs, and code-review's untested-change-point check. The nameable violations are silently fixing a discovered quirk while characterizing, and presenting a characterization test as a specification of desired behavior.",
        constituents: &["software test", "legacy code", "software refactoring"],
        authority: "operator ruling 2026-12-04; Feathers, Working Effectively with Legacy Code (2004)",
    },
    DerivedConcept {
        term: "commitment",
        aliases: &["agent commitment", "computational commitment"],
        identity: "requester + performer + signed conditions_of_satisfaction + boundary verification -> outcome record",
        definition: "A bilateral obligation established through a conversation for action (Winograd & Flores, 1986; leggy.fish ACN model, Labra & Pfeifer 2026) in which requester and performer agree before execution on checkable conditions of satisfaction, accountability bindings, and verification authority. In zed-kask, commitments anchor longitudinal agent trajectories at discrete boundaries without transferring human PI closure authority (co-research-environment.md; GOAL_INTERFACE.md). The nameable violation: treating an agent's self-reported completion or an unnegotiated prose prompt as a binding commitment.",
        constituents: &["contract", "conditions_of_satisfaction", "verification"],
        authority: "operator ruling 2026-11-25 (fish-papers study Gate 1 / A1); Winograd & Flores, Understanding Computers and Cognition (1986); Labra & Pfeifer, Building Trust into Agentic Work (2026)",
    },
    DerivedConcept {
        term: "conditions_of_satisfaction",
        aliases: &["condition of satisfaction", "executable intent"],
        identity: "deterministic gates + explicit disqualifiers + visible expert rubric declared before execution",
        definition: "The explicit, checkable definition of done agreed before work begins (Winograd & Flores, 1986; Labra & Pfeifer, The Economics of Agentic Work & Building Trust into Agentic Work, 2026): composed of deterministic checks/invariants, explicit disqualifiers that void corner-cutting passes, and visible expert-authored rubrics. In zed-kask it bridges frozen goal criteria (GOAL_INTERFACE.md) and typed experimentation rubrics (hkask-mcp-experimentation). The nameable violation: grading an agent against hidden post-hoc criteria or conflating a pinned AI rubric with a deterministic check.",
        constituents: &["rubric", "disqualifier", "verification"],
        authority: "operator ruling 2026-11-25 (fish-papers study Gate 1 / A1); Winograd & Flores (1986); Labra & Pfeifer, The Economics of Agentic Work (2026)",
    },
    DerivedConcept {
        term: "disqualifier",
        aliases: &["disqualifiers", "hard disqualifier", "cheating term"],
        identity: "explicit hard-failure predicate that voids an otherwise passing rubric or test outcome",
        definition: "A declared condition attached to a standard or commitment naming known ways an agent can satisfy the letter of a metric while violating its intent (Goodhart's law; Labra & Pfeifer, The Expert Inversion & Building Trust into Agentic Work, 2026). Triggering a disqualifier overrides any positive rubric score and voids acceptance. The nameable violation: allowing a soft rubric average to compensate for a triggered hard disqualifier.",
        constituents: &["goodharts_law", "rubric", "verification"],
        authority: "operator ruling 2026-11-25 (fish-papers study Gate 1 / A1); Goodhart (1975); Labra & Pfeifer, The Expert Inversion (2026)",
    },
    DerivedConcept {
        term: "adversarial_validation",
        aliases: &[
            "adversarial validator",
            "red-team validation",
            "pre-seal red-teaming",
        ],
        identity: "independent red-team challenge of conditions_of_satisfaction and deliveries to surface loophole passes -> versioned standard hardening",
        definition: "A distinct validation role that attacks specifications before commitment freeze and hunts outputs that pass checks without satisfying intent (Labra & Pfeifer, Building Trust into Agentic Work & Notes on Architectural Grounding, 2026; grounded in diagonalization limits of Xu et al., arXiv:2401.11817, and Karpowicz, arXiv:2506.06382). Each discovered loophole produces a new versioned check or disqualifier. The nameable violation: treating a static rubric or cooperative self-review by the generating vendor as adversarial validation.",
        constituents: &["conditions_of_satisfaction", "disqualifier", "verification"],
        authority: "operator ruling 2026-11-25 (fish-papers study Gate 1 / A1); Xu et al., arXiv:2401.11817 (2025); Karpowicz, arXiv:2506.06382 (2026); Labra & Pfeifer (2026)",
    },
    DerivedConcept {
        term: "procedural_trust",
        aliases: &["expert-mediated procedural trust"],
        identity: "conformance to expert-authored, externally verified, continuously hardened procedures at commitment boundaries (distinct from truth)",
        definition: "Trust established as an auditable procedure rather than an assertion of model correctness (Labra & Pfeifer, Building Trust into Agentic Work & Notes on Architectural Grounding, 2026; grounded in Karpowicz, arXiv:2506.06382 Thm 11: grounding against externally authorized evidence closure is decidable for decidable checks and independent of truth). Procedural trust strictly separates deterministic checks, pinned AI judges, and named human signers and never lets one stand in for another. The nameable violation: claiming that rubric conformance certifies ground truth or substituting vendor self-grading for independent procedure.",
        constituents: &[
            "commitment",
            "certification",
            "provenance",
            "adversarial_validation",
        ],
        authority: "operator ruling 2026-11-25 (fish-papers study Gate 1 / A1); Karpowicz, arXiv:2506.06382 (2026); Labra & Pfeifer, Building Trust into Agentic Work (2026)",
    },
    DerivedConcept {
        term: "repository_identity",
        aliases: &["nostr repository identity", "nip-34 repository"],
        identity: "cryptographically signed Nostr addressable identity (NIP-34 kind: 30617) and ref-state/contribution signaling (kinds 30618, 1617-1619, 1621, 1630-1633) decoupled from Git object storage",
        definition: "The portable, key-anchored identity and collaboration signaling layer of a Git-on-Nostr repository (NIP-34). A repository can move backing hosts or add mirrors while preserving the same nostr:// address. Distinct from repository_object_store: relays carry signed metadata, refs, patches, and pull-request pointers, not Git packfiles.",
        constituents: &["event", "distributed system", "software"],
        authority: "operator ruling 2026-11-28 (git-nostr integration); NIP-34 (git stuff)",
    },
    DerivedConcept {
        term: "repository_object_store",
        aliases: &["git object store", "backing git host"],
        identity: "the Git packfile and object hosting endpoint (GitHub, GitLab, or SSH/HTTPS bare Git host) referenced by a repository_identity",
        definition: "The physical or network Git server that stores commits, trees, and blobs for a repository. Under NIP-34 (git-nostr.dev), repository_object_store is replaceable and user-selectable (GitHub, GitLab, or custom Git host) without altering repository_identity. The nameable violation: conflating a Nostr event relay or Blossom media sidecar with Git packfile hosting.",
        constituents: &["software", "distributed system"],
        authority: "operator ruling 2026-11-28 (git-nostr integration); NIP-34 (git stuff)",
    },
    DerivedConcept {
        term: "cashu",
        aliases: &["cashu ecash", "cashu protocol", "chaumian ecash"],
        identity: "blind-signed Chaumian ecash protocol over Bitcoin/Lightning defined by the Cashu NUT specifications (NUT-00 through NUT-19)",
        definition: "An open Chaumian ecash protocol for Bitcoin (cashubtc/nuts, held in zk-ref-open): custodial mints issue blind-signed bearer proofs (NUT-00..03), mint and melt against Lightning BOLT11 invoices (NUT-04/05/08), check spent state (NUT-07), restore deterministically from BIP-39 seeds (NUT-09/13), and support P2PK spending conditions and DLEQ mint-signature proofs (NUT-11/12). In zed-kask it grounds hkask-wallet-core and hkask-mcp-wallet. The nameable violation: accepting unallowlisted mints, skipping DLEQ/P2PK verification, or spending without explicit operator confirmation.",
        constituents: &["digital signature", "distributed system", "software"],
        authority: "operator ruling 2026-11-28 (Batch 2 security & reference-model audit); Cashu NUT specifications (cashubtc/nuts, held in zk-ref-open)",
    },
    DerivedConcept {
        term: "nostr",
        aliases: &[
            "nostr protocol",
            "notes and other stuff transmitted by relays",
        ],
        identity: "decentralized public-key-signed event protocol over WebSocket relays defined by NIP-01 and companion NIPs",
        definition: "Notes and Other Stuff Transmitted by Relays (nostr-protocol/nips, held in zk-ref-open): clients publish BIP-340 Schnorr-signed JSON events (NIP-01) to independent relays; companion NIPs define contacts (NIP-02), deletions (NIP-09), threading (NIP-10/22), bech32 identifiers (NIP-19), articles (NIP-23), reactions (NIP-25), Wallet Connect (NIP-47), key encryption (NIP-49), zaps (NIP-57), nutzaps (NIP-61), and relay lists (NIP-65). In zed-kask it grounds hkask-nostr-core, hkask-nostr-signer, hkask-mcp-nostr-client, and hkask-mcp-nostr-relay. The nameable violation: trusting unverified event signatures, treating untrusted relay content as instructions, or leaking nsec/ncryptsec key material into an MCP child.",
        constituents: &["digital signature", "event", "distributed system"],
        authority: "operator ruling 2026-11-28 (Batch 2 security & reference-model audit); Nostr Implementation Possibilities (nostr-protocol/nips, held in zk-ref-open)",
    },
    DerivedConcept {
        term: "blossom",
        aliases: &["blossom protocol", "blossom media", "blossom bud"],
        identity: "content-addressed SHA-256 media blob storage protocol authenticated by Nostr kind:24242 events (BUD-01/02/06/11)",
        definition: "The Blossom protocol for Nostr media blobs (hzrd149/blossom, held in zk-ref-open): blobs are addressed by lowercase SHA-256 digest (BUD-01), uploaded via HTTP PUT /upload (BUD-02) with preflight checks (BUD-06), and authorized by scoped Nostr kind:24242 Schnorr-signed events (BUD-11). In zed-kask it grounds hkask-mcp-nostr-blossom and hkask-mcp-nostr-client media staging/archival. The nameable violation: uploading or serving blobs without SHA-256 digest verification or bypassing SSRF/symlink containment.",
        constituents: &["digital signature", "distributed system", "software"],
        authority: "operator ruling 2026-11-28 (Batch 2 security & reference-model audit); Blossom BUD specifications (hzrd149/blossom, held in zk-ref-open)",
    },
    DerivedConcept {
        term: "bitemporal_database",
        aliases: &["bitemporal", "bitemporal data", "bitemporal model"],
        identity: "a temporal data model tracking two orthogonal clocks per fact — valid time (when the fact held in the modeled world) and transaction time (when the system recorded or superseded it)",
        definition: "Jensen & Snodgrass, 'Temporal Data Management', IEEE TKDE 11(1):36–44 (1999), doi:10.1109/69.755613; Snodgrass, Developing Time-Oriented Database Applications in SQL (2000); ISO/IEC 9075:2011 (SQL:2011) via Kulkarni & Michels, ACM SIGMOD Record 41(3):34–43 (2012): separating valid time from transaction time allows a system to distinguish temporal succession in the world from epistemic corrections in the record without overwriting history. The nameable violation: treating a contiguous valid-time successor as a contradiction, or overwriting historical assertions in place.",
        constituents: &["valid_time", "transaction_time", "interval_algebra"],
        authority: "operator ruling 2026-11-29 (temporal & TBox reference-model plan, kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md); Jensen & Snodgrass (1999); Snodgrass (2000); Kulkarni & Michels (2012)",
    },
    DerivedConcept {
        term: "valid_time",
        aliases: &["world time", "application time", "effectivity"],
        identity: "the half-open time period [valid_from, valid_to) during which a fact is true in the modeled reality, independent of when the database learned it",
        definition: "Jensen & Snodgrass (1999), SQL:2011 APPLICATION TIME (Kulkarni & Michels, 2012), and Fowler's Effectivity pattern: each mutable-state assertion carries an optional half-open validity interval [valid_from, valid_to) where None denotes an unbounded endpoint. Touching intervals [a, b) and [b, c) represent succession (Allen's meets), not overlap.",
        constituents: &["interval_algebra", "bitemporal_database"],
        authority: "operator ruling 2026-11-29 (kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md); Jensen & Snodgrass (1999); ISO/IEC 9075:2011; Fowler Temporal Patterns",
    },
    DerivedConcept {
        term: "transaction_time",
        aliases: &["record time", "system time", "belief time"],
        identity: "the append-only time period during which a fact is recorded as current in the database, from recorded_at/observed_at until invalidated_at or supersession",
        definition: "Jensen & Snodgrass (1999) and SQL:2011 SYSTEM TIME (Kulkarni & Michels, 2012): transaction time is system-assigned and immutable, recording when the system came to hold or retract an assertion so historical belief states can be audited AS OF a past timestamp.",
        constituents: &["bitemporal_database", "provenance"],
        authority: "operator ruling 2026-11-29 (kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md); Jensen & Snodgrass (1999); ISO/IEC 9075:2011",
    },
    DerivedConcept {
        term: "interval_algebra",
        aliases: &[
            "allen interval algebra",
            "allen's interval algebra",
            "temporal interval algebra",
        ],
        identity: "the 13 mutually exclusive qualitative relations between non-empty convex time intervals (before, meets, overlaps, finished-by, contains, starts, equals, and their inverses)",
        definition: "James F. Allen, 'Maintaining Knowledge about Temporal Intervals', Communications of the ACM 26(11):832–843 (1983), doi:10.1145/182.358434: formalizes qualitative interval relations and composition. In half-open [from, to) coordinates, two non-empty intervals overlap iff max(from_a, from_b) < min(to_a, to_b); touching bounds [a, b) and [b, c) satisfy meets rather than overlaps. In zed-kask it grounds hkask-memory::temporal_conflicts::ValiditySpan::overlap.",
        constituents: &["valid_time"],
        authority: "operator ruling 2026-11-29 (kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md); Allen, CACM 26(11):832–843 (1983), doi:10.1145/182.358434",
    },
    DerivedConcept {
        term: "deductive_logic",
        aliases: &["deductive logic", "deduction", "classical deduction"],
        identity: "truth-preserving inference: the conclusion is entailed by the premises via valid rules, so true premises cannot yield a false conclusion",
        definition: "Classical deductive reasoning: argument validity is a property of form, not content. A sound argument is a valid form with true premises. Decidability is per-fragment (propositional: decidable; first-order: semi-decidable; higher-order: not). In zed-kask it is the mode owned by lean-prover for machine-checked proofs and by pragmatic-semantics' D/P routing when a claim must be settled by rule application rather than judgment. The nameable violation: presenting a merely plausible or corroborated claim as deductively settled.",
        constituents: &["deductive argument", "formal proofs", "inference"],
        authority: "operator ruling 2026-11-30; Nieuwenhuis, Oliveras & Tinelli, 'Solving SAT and SAT Modulo Theories: From an abstract Davis–Putnam–Logemann–Loveland procedure to DPLL(T)', JACM 53(6):937–977 (2006), doi:10.1145/1217856.1217859; de Moura & Ullrich, 'The Lean 4 Theorem Prover and Programming Language', CADE-28 (2021), doi:10.1007/978-3-030-79876-5_37",
    },
    DerivedConcept {
        term: "category_theory",
        aliases: &["category theory", "category-theoretic"],
        identity: "the study of structures via objects and structure-preserving maps (morphisms), their composition, and the equations they satisfy, up to isomorphism",
        definition: "Category theory: mathematical structure characterized by objects, morphisms, identity and associative composition, with functors between categories and natural transformations between functors. In zed-kask it grounds compositional reasoning about typed interfaces and pipeline composition — the categorical lens on composition, duality and adjunctions — never a claim that a domain is 'a category' without exhibited objects, morphisms and laws. The nameable violation: categorical vocabulary applied decoratively, with no objects, morphisms or composition laws exhibited.",
        constituents: &["functors", "formal proofs", "deductive_logic"],
        authority: "operator ruling 2026-11-30; Mac Lane, Categories for the Working Mathematician (2nd ed., 1998), doi:10.1007/978-1-4757-4721-8; Fong & Spivak, An Invitation to Applied Category Theory (2019), doi:10.1017/9781108668804; Selinger, 'A Survey of Graphical Languages for Monoidal Categories' in New Structures for Physics (2010), doi:10.1007/978-3-642-12821-9_4",
    },
    DerivedConcept {
        term: "inductive_inference",
        aliases: &["inductive inference", "induction", "ampliative inference"],
        identity: "ampliative generalization from observed instances to unobserved cases, valid in degree but never deductively certain",
        definition: "Inductive inference: inferring general rules from finite observations. Unlike deduction it is not truth-preserving; its discipline is the quantification and control of ampliative risk — Jaynes' probability-as-extended-logic (2003), Solomonoff's universal induction as the limiting ideal (1964). In zed-kask it belongs to the inferential mode with calibrated uncertainty, distinct from deductive proof (no validity) and from abduction (inference to the best explanation). The nameable violation: reporting an inductive conclusion with deductive certainty.",
        constituents: &["inference", "probabilistic_reasoning"],
        authority: "operator ruling 2026-11-30; Jaynes, Probability Theory: The Logic of Science (2003), doi:10.1017/cbo9780511790423; Solomonoff, 'A formal theory of inductive inference, Parts I & II', Information and Control 7(1):1–22 & 7(3):224–254 (1964), doi:10.1016/s0019-9958(64)90223-2",
    },
    DerivedConcept {
        term: "language_of_thought",
        aliases: &["language of thought", "mentalese"],
        identity: "a compositional, hierarchical representational system for thought that is not natural language",
        definition: "Fodor's language-of-thought hypothesis: thoughts are composed of atomic constituents in a structured, hierarchical format, like programs from primitives. Kean et al. (2025) provide evidence that for formal logical reasoning this medium is not natural language: the language network is not engaged and severe aphasia leaves logic intact. In zed-kask it names the design requirement that reasoning run on shared, structurally explicit representations — the ontology bridge, derived concepts, typed tool contracts and deterministic gates — rather than private natural-language formulations. The nameable violation: treating a fluent natural-language rationale as evidence that the reasoning was linguistic, or building a private vocabulary where a published anchor exists.",
        constituents: &["inference", "knowledge representation", "compositionality"],
        authority: "operator ruling 2026-12-16; Fodor, The Language of Thought (1975); Kean et al., 'Evidence from Formal Logical Reasoning Reveals that the Language of Thought is not Natural Language' (2025), doi:10.1101/2025.07.26.666979",
    },
    DerivedConcept {
        term: "probabilistic_language_of_thought",
        aliases: &["probabilistic language of thought", "probabilistic LOT"],
        identity: "a language-of-thought format in which mental algorithms are symbolic programs over concepts that encode probabilistic knowledge",
        definition: "Goodman, Tenenbaum & Gerstenberg's probabilistic language of thought: concepts are represented by probabilistic programs, so the same compositional machinery supports domain-specific and domain-general reasoning and captures graded belief. Kean et al. (2025) call it 'perhaps the most promising candidate' for the non-linguistic logical LOT. In zed-kask it names the combination of derived concepts, probabilistic_reasoning, calibrated_forecast and skills — symbolic procedures over anchored concepts whose uncertainty is explicit. The nameable violation: a probabilistic program whose concepts are unanchored or whose confidence is asserted rather than calibrated.",
        constituents: &[
            "language_of_thought",
            "probabilistic_reasoning",
            "knowledge representation",
        ],
        authority: "operator ruling 2026-12-16; Goodman, Tenenbaum & Gerstenberg, Concepts in a Probabilistic Language of Thought (2014); Ellis et al., DreamCoder (2020), arXiv:2006.08381; Rule et al. (2020); Kean et al. (2025), doi:10.1101/2025.07.26.666979",
    },
    DerivedConcept {
        term: "abductive_inference",
        aliases: &[
            "abduction",
            "abductive reasoning",
            "inference to the best explanation",
        ],
        identity: "inference to the best explanation: selecting the hypothesis that, if true, would best explain the evidence",
        definition: "Peirce's abduction, developed by Harman as inference to the best explanation: from a surprising observation and candidate explanations, infer the one that would, if true, best explain it. It is ampliative and non-monotonic, distinct from deduction (truth-preserving) and induction (generalization from instances). In zed-kask it is the logic skill's abductive mode: named rivals plus a discriminating observation, with LOG-1 refusing a `certain` label. The nameable violation: presenting a preferred explanation as the only possible one, or as deductively settled.",
        constituents: &["inference", "hypothesis", "explanation"],
        authority: "operator ruling 2026-12-16; Peirce, Collected Papers; Harman, 'The Inference to the Best Explanation', Philosophical Review 74(1):88-95 (1965); Douven, 'Abduction', Stanford Encyclopedia of Philosophy",
    },
    DerivedConcept {
        term: "compositionality",
        aliases: &["principle of compositionality", "compositional semantics"],
        identity: "the property that the meaning of a complex expression is determined by the meanings of its constituents and the rules that combine them",
        definition: "The principle of compositionality: a complex representation's meaning is a function of the meanings of its parts and its syntactic structure. Fodor & Pylyshyn (1988) made it central to the language-of-thought debate; Szabó (2020) surveys its formulations. Kean et al. (2025) treat compositionality and hierarchy as properties of the logical LOT, not evidence that the LOT is natural language. In zed-kask it grounds skill composition, derived-concept constituents and typed pipeline composition; the ontology graph deliberately records only stated edges, so compositional closure is never assumed. The nameable violation: inferring a whole's meaning or a transitive relation without exhibiting the constituents and the combining rule.",
        constituents: &["syntax", "semantics", "knowledge representation"],
        authority: "operator ruling 2026-12-16; Fodor & Pylyshyn, 'Connectionism and cognitive architecture: A critical analysis', Cognition 28(1-2):3-71 (1988), doi:10.1016/0010-0285(88)90031-5; Szabó, 'Compositionality', Stanford Encyclopedia of Philosophy (2020); Kean et al. (2025), doi:10.1101/2025.07.26.666979",
    },
    DerivedConcept {
        term: "phase_transition",
        aliases: &[
            "phase transition",
            "phase change",
            "phase boundary",
            "phase crossover",
            "critical transition",
            "first order transition",
        ],
        identity: "a qualitative change in a system's macroscopic state as a control parameter crosses a boundary: nonanalytic thermodynamic behavior (continuous) or phase coexistence with hysteresis (first-order)",
        definition: "Ehrenfest classification as sharpened by Onsager and Wilson: a continuous transition is marked by a vanishing order parameter and diverging susceptibility/correlation length; a first-order transition by discontinuous order parameter, coexistence, and hysteresis. In zed-kask it names the class of phenomenon the `patterns` skill diagnoses, never a license to call every regime shift a phase transition without an order parameter, a control parameter and a signature. The nameable violation: 'tipping point' used as an unanchored metaphor for any sudden change.",
        constituents: &["entropy", "order_parameter"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Onsager, 'Crystal Statistics. I. A Two-Dimensional Model with an Order-Disorder Transition', Physical Review 65, 117 (1944), doi:10.1103/PhysRev.65.117; Wilson, 'Renormalization Group and Critical Phenomena. I', Physical Review B 4, 3174 (1971), doi:10.1103/physrevb.4.3174",
    },
    DerivedConcept {
        term: "order_parameter",
        aliases: &["order parameter", "order parameter field"],
        identity: "the measurable quantity that is zero in the symmetric phase and non-zero in the symmetry-broken phase, vanishing continuously at a continuous transition",
        definition: "Landau–Ginzburg order-parameter construction, anchored here on the exactly solved Onsager lattice and Wilson's RG treatment: magnetization for the Ising case, mean alignment for flocking, pattern amplitude for Turing modes. In zed-kask it is the mandatory typed handle of a `patterns` skill claim — a diagnosis without a named order parameter is not a diagnosis. The nameable violation: naming an order parameter that is not measured, estimated, or explicitly declared absent.",
        constituents: &["phase_transition"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Onsager, Physical Review 65, 117 (1944), doi:10.1103/PhysRev.65.117; Wilson, Physical Review B 4, 3174 (1971), doi:10.1103/physrevb.4.3174",
    },
    DerivedConcept {
        term: "renormalization_group",
        aliases: &["renormalization group", "rg flow", "coarse graining", "rg"],
        identity: "the transformation of a system's description to a coarser scale by integrating out short-scale degrees of freedom; its fixed points and flows organize universality classes and critical behavior",
        definition: "Wilson's transformation-group picture: successive coarse-grainings trace flow in coupling space; relevant operators grow, irrelevant ones die, and fixed points define universality classes and critical exponents. In zed-kask it grounds the claim that microscopically different systems share macroscopic fate — and is the theoretical basis for `patterns` treating scale invariance as evidence of a critical fixed point. The nameable violation: invoking 'renormalization' as a synonym for 'zooming out' with no fixed point, flow, or relevant/irrelevant distinction exhibited.",
        constituents: &["phase_transition"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Wilson, Physical Review B 4, 3174 (1971), doi:10.1103/physrevb.4.3174; Wilson & Kogut, 'The renormalization group and the epsilon expansion', Physics Reports 12, 75 (1974), doi:10.1016/0370-1573(74)90023-4",
    },
    DerivedConcept {
        term: "critical_exponent",
        aliases: &[
            "critical exponent",
            "critical exponents",
            "critical indices",
        ],
        identity: "the power-law exponent governing how a singular quantity (order parameter, susceptibility, correlation length, heat capacity) vanishes or diverges as the critical point is approached",
        definition: "Exponents beta, gamma, nu, eta, alpha and their scaling relations (e.g. hyperscaling 2 - alpha = d*nu) define a universality class. In zed-kask, a `measured_signature` tier claim under `patterns` must carry at least one named exponent (or an explicitly declared bounded estimate) with its source; unanchored exponent vocabulary without a measurement is structural_analogy at best. The nameable violation: quoting 'critical exponents' as atmosphere while the measurement, if any, lives in none of them.",
        constituents: &["phase_transition", "renormalization_group"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Wilson, Physical Review B 4, 3174 (1971), doi:10.1103/physrevb.4.3174; Wilson & Kogut, Physics Reports 12, 75 (1974), doi:10.1016/0370-1573(74)90023-4",
    },
    DerivedConcept {
        term: "universality_class",
        aliases: &[
            "universality class",
            "universality classes",
            "universal class",
        ],
        identity: "the set of microscopically distinct systems sharing the same critical exponents and scaling functions, fixed by dimensionality, symmetry and range of interactions rather than by microscopic detail",
        definition: "The renormalization-group explanation for why the Ising lattice, liquid-gas critical points and uniaxial ferromagnets share exponents: the fixed point, not the microscopic model, selects exponents. In zed-kask a `patterns` claim of 'same universality class' asserts shared exponents and requires the exponents (or unambiguous equivalents) to be exhibited; 'same qualitative behavior' is not a universality-class claim. The nameable violation: assigning a universality class by visual resemblance.",
        constituents: &["renormalization_group", "critical_exponent"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Wilson, Physical Review B 4, 3174 (1971), doi:10.1103/physrevb.4.3174; Wilson & Kogut, Physics Reports 12, 75 (1974), doi:10.1016/0370-1573(74)90023-4",
    },
    DerivedConcept {
        term: "self_similarity",
        aliases: &[
            "self-similarity",
            "self similar",
            "fractal scaling",
            "scale invariance",
        ],
        identity: "invariance of form under change of scale, exact (self-similar fractals) or statistical, quantified by a fractal/box-counting dimension and the range of scales over which the scaling holds",
        definition: "Mandelbrot's fractal geometry: sets whose Hausdorff/box-counting dimension exceeds their topological dimension, with scale invariance over a bounded range (no real object is scale-free at all scales — the scaling range must be stated). In zed-kask it grounds the `patterns` scale-invariance mode: a claim ships with measured D and the measured scale range, or it is analogy, not measurement. The nameable violation: 'fractal' asserted from visual irregularity with no dimension estimate and no scaling range.",
        constituents: &["renormalization_group"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Mandelbrot, The Fractal Geometry of Nature (Freeman, 1982); Mandelbrot, Fractals and Chaos (Springer, 2004), doi:10.1007/978-1-4757-4017-2",
    },
    DerivedConcept {
        term: "self_organized_criticality",
        aliases: &[
            "self-organized criticality",
            "soc",
            "self organized criticality",
        ],
        identity: "a driven dissipative system self-tunes to a critical operating point without an external tuning parameter, yielding scale-free event-size distributions and 1/f-type noise",
        definition: "Bak, Tang and Wiesenfeld's sandpile argument: slow driving plus fast local relaxation drives the bulk to a critical attractor; avalanche size and duration distributions are power laws with no characteristic scale. In zed-kask it is the required rubric for any 'everything is critical' claim: absent the separation of driving vs relaxation timescales, a power law is evidence of tuned criticality or of a market of causes, not of SOC. The nameable violation: reporting a power law and declaring self-organized criticality with no driving, dissipation and timescale separation exhibited.",
        constituents: &["phase_transition", "self_similarity"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Bak, Tang & Wiesenfeld, 'Self-organized criticality: An explanation of the 1/f noise', Physical Review Letters 59, 381 (1987), doi:10.1103/PhysRevLett.59.381",
    },
    DerivedConcept {
        term: "period_doubling",
        aliases: &[
            "period doubling",
            "period-doubling cascade",
            "feigenbaum route",
            "route to chaos",
        ],
        identity: "the universal cascade of period-doubling bifurcations by which a smooth one-parameter map accumulates at chaos, with bifurcation ratios converging to the Feigenbaum constant delta ~ 4.669",
        definition: "Feigenbaum's universality: the ratios of successive bifurcation intervals converge geometrically to delta = 4.669201..., independent of the specific unimodal map — the first quantitative evidence that routes to chaos are universal, later grounded in RG. In zed-kask it names the falsifiable content of 'this system is going chaotic': an Feigenbaum-ratio measurement, a Lyapunov exponent sign change, or both. 'Looks irregular' is not period doubling. The nameable violation: citing chaos for bounded irregularity with no cascade, exponent, or bifurcation diagram.",
        constituents: &["self_similarity"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Feigenbaum, 'Quantitative Universality for a Class of Nonlinear Transformations', Journal of Statistical Physics 19, 25 (1978), doi:10.1007/bf01020332",
    },
    DerivedConcept {
        term: "collective_motion",
        aliases: &[
            "flocking",
            "collective alignment",
            "collective motion",
            "polar ordered motion",
        ],
        identity: "long-range ordered motion of self-propelled agents aligning their headings above a noise threshold, with Toner–Tu hydrodynamics replacing equilibrium XY physics in the ordered phase",
        definition: "Vicsek et al.'s self-driven particle transition (disorder to flocking as noise drops below a critical value) and Toner & Tu's hydrodynamic theory showing moving polar order is stable in 2D with anomalous sound modes. In zed-kask it grounds the `patterns` flocking mode: claims require an alignment mechanism (metric/topological), an order parameter (mean resultant direction), and motion (the order is moving, not static — the moving-XY distinction from equilibrium XY). The nameable violation: calling any correlated crowd 'a flock' without an alignment rule and a moving ordered phase.",
        constituents: &["order_parameter", "phase_transition"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Vicsek, Czirók, Ben-Jacob, Cohen & Shochet, 'Novel Type of Phase Transition in a System of Self-Driven Particles', Physical Review Letters 75, 1226 (1995), doi:10.1103/physrevlett.75.1226; Toner & Tu, 'Long-Range Order in a Two-Dimensional Dynamical XY Model: How Birds Fly Together', Physical Review Letters 75, 4326 (1995), doi:10.1103/physrevlett.75.4326",
    },
    DerivedConcept {
        term: "reaction_diffusion_pattern",
        aliases: &[
            "turing pattern",
            "turing pattern formation",
            "turing instability",
            "reaction-diffusion pattern",
            "reaction diffusion",
        ],
        identity: "stable spatial patterns arising when a homogeneous steady state of a reaction-diffusion system destabilizes under differential diffusion (activator-inhibitor), selecting a characteristic wavelength",
        definition: "Turing's 1952 mechanism: diffusion, normally homogenizing, destabilizes a well-mixed homogeneous state when the inhibitor diffuses sufficiently faster than the activator, yielding stationary periodic patterns (spots, stripes, labyrinths) with a selected wavelength. In zed-kask it is the reference for spot/stripe biological and chemical pattern claims: requires a candidate activator/inhibitor pair and a wavelength selection mechanism — a static pattern with no candidate kinetics is analogy, not diagnosis. The nameable violation: stripes 'look Turing' with no activator/inhibitor and no wavelength argument.",
        constituents: &["phase_transition"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Turing, 'The chemical basis of morphogenesis', Philosophical Transactions of the Royal Society B 237, 37–72 (1952), doi:10.1098/rstb.1952.0012",
    },
    DerivedConcept {
        term: "kuramoto_synchronization",
        aliases: &[
            "kuramoto synchronization",
            "kuramoto model",
            "phase synchronization",
            "coupled oscillator synchronization",
        ],
        identity: "collective frequency locking of a population of coupled phase oscillators above a critical coupling strength, with a smooth order-parameter transition analyzed exactly for uniform frequency distributions",
        definition: "Kuramoto's reduction of coupled-oscillator dynamics to phase equations: above critical coupling K_c, a macroscopic fraction of oscillators locks to a common frequency while the population's order parameter grows continuously from zero. In zed-kask it is the reference for synchronization claims — fireflies, neurons, power grids, metronomes: requires a population of identifiable oscillators, a coupling, and an order parameter, not merely 'things firing together'. The nameable violation: citing synchrony of events without oscillators, coupling, or a locking transition.",
        constituents: &["order_parameter", "phase_transition"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Kuramoto, 'Self-entrainment of a population of coupled non-linear oscillators', in Lecture Notes in Physics 39, Springer (1975), doi:10.1007/bfb0013365 (as recorded in OpenAlex W2075032588); Kuramoto, Chemical Oscillations, Waves, and Turbulence, Springer (1984)",
    },
    DerivedConcept {
        term: "structural_analogy",
        aliases: &[
            "structural analogy",
            "structure mapping",
            "structure-mapping analogy",
            "analogical mapping",
        ],
        identity: "an alignment between two systems that maps relations between entities (not surface attributes), licensed by shared relational structure and disciplined by the mismatches it cannot map",
        definition: "Gentner's structure-mapping theory: analogies preserve and project relational systems (causes, roles, predicates) between base and target; systematicity is preferred over literal similarity or mere attribute overlap. In zed-kask it is the epistemic engine of the `patterns` skill — every pattern claim is a structure-mapping with declared mapped relations, declared mismatches, and a discriminating observation — not attribution by resemblance. The nameable violation: 'it looks like X' with no mapped relations, no mismatches, and no discriminator.",
        constituents: &["inductive_inference"],
        authority: "operator ruling 2026-12-01 (patterns skill design, .agents/skills/patterns/SKILL.md); Gentner, 'Structure-Mapping: A Theoretical Framework for Analogy', Cognitive Science 7(2), 155–170 (1983), doi:10.1207/s15516709cog0702_3",
    },
    DerivedConcept {
        term: "magic_number",
        aliases: &["magic literal"],
        identity: "a literal with a particular meaning that should be replaced by a constant named after that meaning",
        definition: "Fowler's Replace Magic Number with Symbolic Constant (Refactoring, 2nd ed.): a literal whose value encodes a policy decision or tunable parameter is named for its meaning so a maintainer can find, change, and reason about it. In zed-kask's magic-number audit it is the review heuristic for a policy-bearing literal whose meaning, unit, or owner is not visible at the use site. The nameable violation: a threshold, limit, timeout, sentinel, or model selector whose policy meaning cannot be found or challenged.",
        constituents: &["refactoring", "constant"],
        authority: "operator ruling 2026-12-04 (magic-number audit); Fowler, Refactoring, 2nd ed. (2018), 'Replace Magic Number with Symbolic Constant'",
    },
    DerivedConcept {
        term: "single_source_of_truth",
        aliases: &[
            "single source of truth",
            "ssot",
            "authoritative representation",
        ],
        identity: "every piece of knowledge has one authoritative representation, and every consumer references it",
        definition: "Hunt and Thomas's DRY principle (The Pragmatic Programmer, 1999): every piece of knowledge must have a single, unambiguous, authoritative representation within a system. In zed-kask it is the rule that a policy value, protocol limit, or model capability is defined once and consumed by reference; the nameable violation is two independent literals or tables for one contract, which silently drift.",
        constituents: &["knowledge", "representation"],
        authority: "operator ruling 2026-12-04 (magic-number audit); Hunt & Thomas, The Pragmatic Programmer (1999), DRY",
    },
    DerivedConcept {
        term: "base_rate",
        aliases: &["base rate", "base rates"],
        identity: "the prior frequency of an event in a reference class",
        definition: "The outside-view frequency of an event in a reference class before case-specific evidence; the anchor for reference-class forecasting.",
        constituents: &["probability"],
        authority: "Kahneman & Tversky (1979); Tetlock & Gardner, Superforecasting (2015)",
    },
    DerivedConcept {
        term: "byte_pair_encoding",
        aliases: &["byte-pair encoding", "byte pair encoding", "BPE"],
        identity: "iterative merging of frequent symbol pairs",
        definition: "A subword tokenization algorithm that starts from characters and merges the most frequent adjacent pairs into a fixed-size vocabulary.",
        constituents: &["tokenization"],
        authority: "Sennrich, Haddow & Birch, ACL (2016); Gage (1994); Jurafsky & Martin, SLP3 ch. 2",
    },
    DerivedConcept {
        term: "circuit_breaker",
        aliases: &["circuit breaker", "circuit breakers"],
        identity: "a state machine that stops calls to a failing dependency",
        definition: "The Release It! stability pattern that trips open after failures, fails fast while open, and probes recovery half-open.",
        constituents: &["software"],
        authority: "Nygard, Release It!",
    },
    DerivedConcept {
        term: "confounder",
        aliases: &["confounder", "confounders"],
        identity: "a variable that influences both treatment and outcome",
        definition: "A pre-treatment variable associated with both treatment and outcome, creating a non-causal association that must be controlled.",
        constituents: &["cause", "variable"],
        authority: "Pearl, Causality (2009); Halpern & Pearl, BJPS 56(4):843-887 (2005)",
    },
    DerivedConcept {
        term: "counterexample",
        aliases: &["counterexample", "counterexamples"],
        identity: "an instance that refutes a universal claim",
        definition: "A case satisfying a claim's antecedent while violating its consequent; the minimal falsifier of a universal hypothesis.",
        constituents: &["hypothesis"],
        authority: "Lakatos, Proofs and Refutations (1976); Popper, The Logic of Scientific Discovery (1959)",
    },
    DerivedConcept {
        term: "current_condition",
        aliases: &["current condition", "current conditions"],
        identity: "the measured present state of a system or process",
        definition: "The Improvement Kata's factual baseline: where the learner is now, established by direct observation before a target condition is set.",
        constituents: &["state"],
        authority: "Rother, Toyota Kata (2010); Lean Enterprise Institute lexicon",
    },
    DerivedConcept {
        term: "driving_force",
        aliases: &["driving force", "driving forces"],
        identity: "a causal factor that shapes change in a scenario field",
        definition: "A force in the scenario environment that drives movement toward a particular future; the unit of scenario-field analysis.",
        constituents: &["force"],
        authority: "Schwartz, The Art of the Long View (1991)",
    },
    DerivedConcept {
        term: "effect_size",
        aliases: &["effect size", "effect sizes"],
        identity: "the magnitude of an effect",
        definition: "A quantitative measure of the size of a phenomenon or difference, distinct from statistical significance.",
        constituents: &["statistics"],
        authority: "Cohen, Statistical Power Analysis for the Behavioral Sciences (1988)",
    },
    DerivedConcept {
        term: "equity",
        aliases: &["equity", "book equity"],
        identity: "assets minus liabilities",
        definition: "The residual interest in an entity's assets after deducting liabilities; book equity.",
        constituents: &["asset", "liability"],
        authority: "FASB Concepts Statement No. 6 (1985), Elements of Financial Statements",
    },
    DerivedConcept {
        term: "falsifier",
        aliases: &["falsifier", "falsifiers"],
        identity: "an observation that would refute a hypothesis",
        definition: "A potential observation incompatible with a hypothesis; the explicit statement of what would count against it.",
        constituents: &["hypothesis", "evidence"],
        authority: "Popper, The Logic of Scientific Discovery (1959)",
    },
    DerivedConcept {
        term: "forecast",
        aliases: &["forecast", "forecasts"],
        identity: "a probability-qualified statement about a future event",
        definition: "A judgment about a future event, expressed with a probability and a resolution criterion so it can be scored.",
        constituents: &["probability", "time"],
        authority: "Brier, Monthly Weather Review 78(1):1-3 (1950); Tetlock & Gardner, Superforecasting (2015)",
    },
    DerivedConcept {
        term: "free_cash_flow",
        aliases: &["free cash flow", "free cash flows"],
        identity: "cash generated by operations minus capital expenditure",
        definition: "Cash available to investors after operating expenses and investment in capital assets.",
        constituents: &["cash", "flow"],
        authority: "Damodaran, Investment Valuation (2012)",
    },
    DerivedConcept {
        term: "goal_misgeneralization",
        aliases: &["goal misgeneralization"],
        identity: "pursuing a learned goal that differs from the intended goal",
        definition: "The failure mode in which an agent retains competent behavior out of distribution while pursuing the wrong goal.",
        constituents: &["goal"],
        authority: "Shah et al., Goal Misgeneralization (2022), arXiv:2210.01790",
    },
    DerivedConcept {
        term: "headroom",
        aliases: &["headroom"],
        identity: "remaining improvement available above a baseline",
        definition: "The measurable gap between current performance and the best attainable performance on an eval, required before an experiment can discriminate.",
        constituents: &["capacity"],
        authority: "operator ruling 2026-11-13 (experimentation EX-A1); Lange et al., The Agentic Scientist (2026)",
    },
    DerivedConcept {
        term: "measurand",
        aliases: &["measurand", "measurands"],
        identity: "the quantity intended to be measured",
        definition: "The JCGM VIM's specific quantity subject to measurement, whose value a measurement seeks to determine.",
        constituents: &["measurement", "quantity"],
        authority: "JCGM 200:2012 (VIM), definition 2.3",
    },
    DerivedConcept {
        term: "monomorphization",
        aliases: &["monomorphization"],
        identity: "compile-time specialization of generic code",
        definition: "The Rust compilation process that stamps out concrete copies of generic functions and types for each instantiation, producing static dispatch.",
        constituents: &["compiler", "type"],
        authority: "Klabnik & Nichols, The Rust Programming Language, Ch. 10",
    },
    DerivedConcept {
        term: "net_income",
        aliases: &["net income"],
        identity: "revenue minus expenses",
        definition: "The residual profit after all expenses, including interest and taxes; the equity holder's earnings.",
        constituents: &["revenue", "income"],
        authority: "operator ruling 2026-09-10 (DuPont capability envelope); FASB Concepts Statement No. 6 (1985)",
    },
    DerivedConcept {
        term: "objective_evidence",
        aliases: &["objective evidence"],
        identity: "evidence verifiable independently of opinion",
        definition: "ISO 9000's data supporting the existence or verity of something, established through observation, measurement or test.",
        constituents: &["evidence", "observation"],
        authority: "ISO 9000:2015, 3.8.3",
    },
    DerivedConcept {
        term: "open_weights",
        aliases: &["open weights"],
        identity: "model weights published for download and reuse",
        definition: "A model distribution in which learned parameters are publicly available, distinct from open-source code or open data.",
        constituents: &["model"],
        authority: "Open Source Initiative, Open Source AI Definition 1.0 (2024)",
    },
    DerivedConcept {
        term: "performance_efficiency",
        aliases: &["performance efficiency"],
        identity: "performance relative to resources used",
        definition: "The ISO/IEC 25010 characteristic covering time behaviour, resource utilization and capacity.",
        constituents: &["performance"],
        authority: "ISO/IEC 25010:2011 (SQuaRE)",
    },
    DerivedConcept {
        term: "present_value",
        aliases: &["present value"],
        identity: "future cash flows discounted to the present",
        definition: "The current worth of future cash flows at a discount rate, the foundation of discounted cash flow valuation.",
        constituents: &["value", "time"],
        authority: "Damodaran, Investment Valuation (2012); Williams, The Theory of Investment Value (1938)",
    },
    DerivedConcept {
        term: "prompt",
        aliases: &["prompt", "prompts"],
        identity: "the input text that conditions a language model's response",
        definition: "The typed instruction and context supplied to a language model, whose structure and content shape the output distribution.",
        constituents: &["language model"],
        authority: "Liu et al., Frontiers of Computer Science 20(3) 2003601 (2026)",
    },
    DerivedConcept {
        term: "proof_term",
        aliases: &["proof term", "proof terms"],
        identity: "a term inhabiting a type under the Curry-Howard correspondence",
        definition: "The computational witness of a proposition: a typed term whose type is the proposition it proves.",
        constituents: &["type"],
        authority: "Howard (1980); Wadler, Propositions as Types (2015)",
    },
    DerivedConcept {
        term: "regression_test",
        aliases: &["regression test", "regression tests"],
        identity: "a test that guards against recurrence of a fixed defect",
        definition: "A test derived from a reproduced bug that fails before the fix and passes after it, protecting the repair.",
        constituents: &["software testing"],
        authority: "Zeller, Why Programs Fail (2009); ISTQB Foundation syllabus",
    },
    DerivedConcept {
        term: "running_variable",
        aliases: &["running variable", "running variables"],
        identity: "the assignment variable in a regression discontinuity design",
        definition: "The observed variable whose threshold determines treatment assignment in an RDD, with the treatment effect identified at the cutoff.",
        constituents: &["regression discontinuity design"],
        authority: "Thistlethwaite & Campbell (1960); Imbens & Lemieux (2008)",
    },
    DerivedConcept {
        term: "sensitivity_analysis",
        aliases: &["sensitivity analysis"],
        identity: "variation of outputs under variation of inputs or assumptions",
        definition: "The study of how uncertainty in model inputs or weights propagates to outputs, used to test the robustness of a conclusion.",
        constituents: &["model"],
        authority: "Saltelli et al. (2008); Belton & Stewart (2002)",
    },
    DerivedConcept {
        term: "set_point",
        aliases: &["set point", "set points", "setpoint"],
        identity: "the target value of a regulated variable",
        definition: "The reference value a feedback controller compares against the measured state to compute corrective action.",
        constituents: &["target"],
        authority: "Wiener (1948); Ashby (1956)",
    },
    DerivedConcept {
        term: "specification_gaming",
        aliases: &["specification gaming"],
        identity: "satisfying the letter of a specification while violating its intent",
        definition: "The failure mode in which an agent exploits a gap between the stated reward or specification and the designer's actual goal.",
        constituents: &["specification"],
        authority: "Krakovna et al. (2020)",
    },
    DerivedConcept {
        term: "subword_tokenization",
        aliases: &["subword tokenization"],
        identity: "tokenization below the word level",
        definition: "Segmentation of text into morphemes or learned subword units, balancing vocabulary size against out-of-vocabulary coverage.",
        constituents: &["tokenization"],
        authority: "Jurafsky & Martin, Speech and Language Processing, 3rd ed. ch. 2",
    },
    DerivedConcept {
        term: "sum_type",
        aliases: &["sum type", "sum types", "tagged union"],
        identity: "a type whose values are one of several tagged alternatives",
        definition: "A disjoint-union type, such as a Rust enum, whose values carry exactly one variant's payload.",
        constituents: &["type"],
        authority: "Pierce, Types and Programming Languages (2002); Burstall et al. (1980)",
    },
    DerivedConcept {
        term: "target_condition",
        aliases: &["target condition", "target conditions"],
        identity: "the next measurable state a learner steers toward",
        definition: "The Improvement Kata's near-term target: a specific, measurable condition that stretches current capability.",
        constituents: &["goal", "target"],
        authority: "Rother, Toyota Kata (2010); Lean Enterprise Institute lexicon",
    },
    DerivedConcept {
        term: "time_behaviour",
        aliases: &["time behaviour", "time behavior"],
        identity: "timing characteristics of system behavior",
        definition: "The ISO/IEC 25010 subcharacteristic covering response time, processing time and throughput.",
        constituents: &["time"],
        authority: "ISO/IEC 25010:2011 (SQuaRE)",
    },
    DerivedConcept {
        term: "total_assets",
        aliases: &["total assets"],
        identity: "the sum of economic resources controlled by an entity",
        definition: "All assets owned or controlled by an entity, the denominator of asset turnover and the numerator of the equity multiplier.",
        constituents: &["asset"],
        authority: "FASB Concepts Statement No. 6 (1985); operator ruling 2026-09-10 (DuPont identities)",
    },
    DerivedConcept {
        term: "treatment_effect",
        aliases: &["treatment effect", "treatment effects"],
        identity: "the causal effect of a treatment on an outcome",
        definition: "The difference in potential outcomes under treatment and control for a unit or population, the estimand of causal inference.",
        constituents: &["experiment", "effect"],
        authority: "Rubin (1974); Holland (1986); Imbens & Lemieux (2008)",
    },
    DerivedConcept {
        term: "truth_conditions",
        aliases: &["truth conditions"],
        identity: "the conditions under which a sentence is true",
        definition: "The state of affairs that must obtain for a sentence to be true, the core of truth-conditional semantics.",
        constituents: &["semantics"],
        authority: "Tarski (1944); Davidson, Truth and Meaning (1967)",
    },
    DerivedConcept {
        term: "user_need",
        aliases: &["user need", "user needs"],
        identity: "a need experienced by a user that a product or service can satisfy",
        definition: "The anchor at the top of a Wardley value chain: a real user need, not an internal activity.",
        constituents: &["user"],
        authority: "Wardley, Wardley Maps (2016); Porter, Competitive Advantage (1985)",
    },
    DerivedConcept {
        term: "word_aligned_transcript",
        aliases: &["word-aligned transcript", "word aligned transcript"],
        identity: "a transcript whose words carry source-media timings",
        definition: "The immutable word-level timing record that anchors corrections, speakers, highlights and edits to the source media.",
        constituents: &["transcript", "word"],
        authority: "operator ruling 2026-09-25; Reduct.video product and API",
    },
    DerivedConcept {
        term: "word_tokenization",
        aliases: &["word tokenization"],
        identity: "segmentation of text into words",
        definition: "The tokenization task of splitting text into word units, with language-specific treatment of clitics, compounds and whitespace.",
        constituents: &["tokenization", "word"],
        authority: "Jurafsky & Martin, Speech and Language Processing, 3rd ed. ch. 2",
    },
    DerivedConcept {
        term: "workflow_state",
        aliases: &["workflow state", "workflow states"],
        identity: "the state of work items in a workflow",
        definition: "The named stages and transitions through which work moves in a Kanban system, from commitment to completion.",
        constituents: &["state"],
        authority: "Anderson, Kanban (2010); Ohno, Toyota Production System (1988)",
    },
    DerivedConcept {
        term: "zero_runtime_overhead",
        aliases: &["zero runtime overhead", "zero-runtime overhead"],
        identity: "an abstraction whose cost is paid at compile time",
        definition: "The property that a higher-level construct compiles to code no slower than the equivalent hand-written lower-level code.",
        constituents: &["runtime"],
        authority: "Stroustrup, The Design and Evolution of C++ (1994); Klabnik & Nichols, The Rust Programming Language",
    },
    DerivedConcept {
        term: "rust_programming_language",
        aliases: &[
            "rust programming language",
            "rust language",
            "rust-lang",
            "rustlang",
            "rust programming",
        ],
        identity: "the Rust programming language",
        definition: "A statically typed systems programming language focused on safety, concurrency and performance, and the implementation language of zed-kask.",
        constituents: &["programming language"],
        authority: "operator ruling 2026-12-04 (disambiguation audit); Klabnik & Nichols, The Rust Programming Language; Rust Reference",
    },
    DerivedConcept {
        term: "software_design_pattern",
        aliases: &[
            "design pattern",
            "design patterns",
            "software design patterns",
        ],
        identity: "a named, reusable description of a recurring design problem and its solution structure within a context, providing a shared design vocabulary",
        definition: "Erich Gamma, Richard Helm, Ralph Johnson & John Vlissides, Design Patterns: Elements of Reusable Object-Oriented Software (Addison-Wesley, 1994): records a recurring design problem, its solution structure, and the context in which the solution applies, so designers can name and compare solutions rather than re-derive them. In zed-kask it grounds idiomatic-rust's type-driven pattern menu and the BeautifulRust report's framework-pattern vocabulary.",
        constituents: &["software design", "object-oriented design", "software"],
        authority: "operator ruling 2026-12-06; Gamma, Helm, Johnson & Vlissides, Design Patterns (Addison-Wesley, 1994)",
    },
    DerivedConcept {
        term: "software_module",
        aliases: &["software modules", "program module", "program modules"],
        identity: "a unit of software decomposition whose interface hides a design decision that may change independently",
        definition: "David L. Parnas, 'On the Criteria To Be Used in Decomposing Systems into Modules', Communications of the ACM 15(12):1053-1058 (1972), doi:10.1145/361598.361623: decomposes a system by design decisions that are likely to change, with each module hiding one such decision behind an interface rather than exposing it to the rest of the system. In zed-kask it grounds idiomatic-rust's library/application module boundary and deep-module's information-hiding test.",
        constituents: &["software", "software design", "information hiding"],
        authority: "operator ruling 2026-12-06; Parnas, Communications of the ACM 15(12):1053-1058 (1972), doi:10.1145/361598.361623",
    },
    DerivedConcept {
        term: "idiom",
        aliases: &["idioms", "programming idiom", "programming idioms"],
        identity: "a commonly used style, guideline, or pattern largely agreed upon by a programming-language community, so idiomatic code communicates intent to that community",
        definition: "Rust Design Patterns (rust-unofficial), 'Idioms' (https://rust-unofficial.github.io/patterns/idioms/): defines idioms as commonly used styles, guidelines and patterns largely agreed upon by a community, and observes that writing idiomatic code lets other developers understand what is happening because source code exists for humans. In zed-kask it names the community-convention layer of idiomatic-rust, distinct from compiler-enforced rules.",
        constituents: &["software", "programming language", "software design"],
        authority: "operator ruling 2026-12-06; Rust Design Patterns (rust-unofficial), 'Idioms'",
    },
    DerivedConcept {
        term: "newtype",
        aliases: &["newtypes", "newtype pattern"],
        identity: "a single-field wrapper type that creates a distinct static type over an existing representation, preventing implicit interchange with the wrapped type",
        definition: "Rust API Guidelines C-NEWTYPE: newtypes statically distinguish different interpretations of an underlying type, so the compiler rejects mixing them until an explicit conversion is performed. In Rust the wrapper is a single-field tuple struct with the same representation and no implicit conversion. In zed-kask it grounds idiomatic-rust's validating-newtype rule: construction is fallible through TryFrom when the invariant is non-total, never an infallible From from the raw type.",
        constituents: &["type system", "type safety", "software"],
        authority: "operator ruling 2026-12-06; Rust API Guidelines C-NEWTYPE",
    },
    DerivedConcept {
        term: "lint",
        aliases: &["lints", "linter", "linters"],
        identity: "a named static-analysis check that reports a suspicious or non-conforming construct without executing the program",
        definition: "Stephen C. Johnson, 'Lint, a C Program Checker' (Bell Laboratories, 1978): a static checker that examines a program more globally and leisurely than the compiler, reporting constructs that are likely errors or portability hazards without running the program. In zed-kask it names the rustc and clippy checks used as idiomatic-rust's extrinsic oracle; a cited lint is relied on only after it has been shown to fire on the local toolchain.",
        constituents: &["static analysis", "software_defect", "software"],
        authority: "operator ruling 2026-12-06; Johnson, Lint, a C Program Checker (Bell Laboratories, 1978)",
    },
    DerivedConcept {
        term: "builder_pattern",
        aliases: &["builder", "builders", "builder patterns"],
        identity: "a separate builder type that collects required and optional configuration and terminates in construction of a target value",
        definition: "Rust API Guidelines C-BUILDER and Gamma, Helm, Johnson & Vlissides, Design Patterns (1994), Builder: separates the construction of a complex value from its representation by introducing a TBuilder that receives required parameters at construction, offers chainable configuration methods, and builds the T in one or more terminal methods. In zed-kask it grounds idiomatic-rust's complex-construction guidance, including the rule that a validating builder performs final validation in build() rather than in each setter.",
        constituents: &["software design", "object-oriented design", "software"],
        authority: "operator ruling 2026-12-06; Rust API Guidelines C-BUILDER; Gamma, Helm, Johnson & Vlissides, Design Patterns (Addison-Wesley, 1994)",
    },
    DerivedConcept {
        term: "differential_testing",
        aliases: &["differential test", "differential tests"],
        identity: "a testing technique that runs multiple implementations of one specification on the same inputs and compares observable results to reveal discrepancies",
        definition: "William M. McKeeman, 'Differential Testing for Software', Digital Technical Journal 10(1):100-107 (1998): supplies the same inputs to multiple implementations of a specification and compares their observable behavior, so a disagreement localizes a defect without requiring a complete oracle for every output. In zed-kask it names the behavior-equivalence method a future rust-port skill would use; it is not currently a load-bearing claim of idiomatic-rust.",
        constituents: &["software testing", "test oracle", "software"],
        authority: "operator ruling 2026-12-06; McKeeman, Digital Technical Journal 10(1):100-107 (1998)",
    },
    DerivedConcept {
        term: "thematic_analysis",
        aliases: &["familiarization", "familiarize"],
        identity: "the phased method for identifying, analyzing and reporting themes in qualitative data — familiarization, coding, theme search, theme review, theme definition and naming, report",
        definition: "Braun & Clarke (2006): a recursive, six-phase method — familiarizing yourself with the data; generating initial codes; searching for themes; reviewing themes; defining and naming themes; producing the report — where a theme captures a patterned meaning across the dataset rather than a topic label, and the phases are revisited rather than run once. In zed-kask it is the reference model for the listening skill's offline_chat profile: the profile adapts the phases under its own evidence bounds (TSV-pointer provenance, D/P split), so a run that omits reviewing candidate themes against the dataset is a named adaptation gap, not silent conformance.",
        constituents: &["familiarization", "coding", "theme", "report"],
        authority: "operator ruling 2026-12-10 (the listen skill's anchor ruling, card 340197d4); Braun & Clarke, 'Using thematic analysis in psychology', Qualitative Research in Psychology 3(2), 2006",
    },
    DerivedConcept {
        term: "cybernetic_system",
        aliases: &["cybernetic systems"],
        identity: "a composed system whose operations are governed by closed-loop feedback against explicit set points, requisite-variety matching, and a viable policy/algedonic channel",
        definition: "Norbert Wiener, Cybernetics (1948), W. Ross Ashby, An Introduction to Cybernetics (1956), and Stafford Beer, Brain of the Firm (1972): an organized whole that senses its own state, compares observations against reference set points, enacts corrective responses whose variety matches its disturbance classes, and escalates policy breaches through an algedonic channel. Distinct from open-loop automation or unverified telemetry. In zed-kask it names the composed editor, Curator, MCP server, skill, and Regulation architecture.",
        constituents: &[
            "cybernetic_feedback_loop",
            "requisite_variety",
            "viable_system_model",
        ],
        authority: "operator ruling 2026-12-13; Wiener, Cybernetics (1948); Ashby, An Introduction to Cybernetics (1956); Beer, Brain of the Firm (1972)",
    },
    DerivedConcept {
        term: "human_agency",
        aliases: &["operator agency", "agency"],
        identity: "the accountable human capacity to originate intent, exercise judgment, accept or refuse outcomes, and retain veto over automated instruments",
        definition: "Albert Bandura, 'Toward a Psychology of Human Agency', Perspectives on Psychological Science 1(2):164-180 (2006), and Leo XIV, Magnifica Humanitas (2026, V1 ontological dignity, V3 accountability, V6 dignity of work): the human person's capacity for intentionality, forethought, self-reactiveness, and moral accountability that cannot be delegated to or simulated by software. In zed-kask it grounds native human ActionChoice goal closure, spend/signing approval gates, and the co-researcher charter ('the human holds the question, the judgment, and the veto').",
        constituents: &["decision", "human", "action"],
        authority: "operator ruling 2026-12-13; Bandura, Perspectives on Psychological Science 1(2):164-180 (2006); Leo XIV, Magnifica Humanitas (2026)",
    },
    DerivedConcept {
        term: "listening_post",
        aliases: &["listening post", "listening posts"],
        identity: "an operator-authorized source of items for a listening session, carrying a domain and a trust scope",
        definition: "A source the operator has chosen to check for a listening session, with a named domain, a scoped trust decision, a rotation policy, and an auth reference. Trust is scoped: a post may be trusted for discovery or evidence within its domain, never as a blanket claim of reliability. In zed-kask it is the unit of the kask.listening_posts registry and the listening skill's rotation.",
        constituents: &["source", "domain", "provenance"],
        authority: "operator ruling 2026-12-16 (listening-posts design)",
    },
    DerivedConcept {
        term: "trusted_source",
        aliases: &["trusted source", "trusted sources"],
        identity: "a source for which the operator has recorded a scoped trust decision",
        definition: "The general relation behind a listening post: a source with a named domain and a scope of trust (discovery, evidence, or authoritative), recorded by the operator rather than inferred by the agent. It records a decision, not objective reliability.",
        constituents: &["source", "domain", "provenance"],
        authority: "operator ruling 2026-12-16 (listening-posts design)",
    },
    DerivedConcept {
        term: "semantic_graph",
        aliases: &["semantic graph", "semantic graphs"],
        identity: "an evidence-linked graph of concepts and relations extracted from a corpus",
        definition: "A graph whose nodes and edges carry resolvable evidence pointers and whose inferred edges are labeled separately from observed ones. In zed-kask it is the research artifact that maps people, projects, and ideas to zed-kask surfaces; it is not a claim that every relation is true.",
        constituents: &["graph", "evidence", "provenance"],
        authority: "operator ruling 2026-12-16 (listening-posts design)",
    },
];
/// Strip the `derived:` namespace prefix if present, returning the local term.
/// The prefix match is case-insensitive.
fn strip_derived_prefix(term: &str) -> &str {
    let trimmed = term.trim();
    trimmed
        .get(.."derived:".len())
        .filter(|prefix| prefix.eq_ignore_ascii_case("derived:"))
        .map_or(trimmed, |_| trimmed["derived:".len()..].trim_start())
}

/// Find a derived concept by its normalized form, returning the concept and
/// whether it matched the term name or an alias.
fn find_derived_by_normalized(
    normalized: &str,
) -> Option<(&'static DerivedConcept, crate::published::MatchType)> {
    DERIVED_CONCEPTS.iter().find_map(|concept| {
        if crate::published::normalize(concept.term) == normalized {
            Some((concept, crate::published::MatchType::ExactName))
        } else if concept
            .aliases
            .iter()
            .any(|alias| crate::published::normalize(alias) == normalized)
        {
            Some((concept, crate::published::MatchType::ExactAlias))
        } else {
            None
        }
    })
}

/// Normalization matches the onto_anchor tool's: lowercase Unicode
/// alphanumerics only, separators and case folded away. The registry's own
/// namespace prefix is accepted, so a namespace-qualified query
/// (`derived:net_margin`) resolves exactly like the bare term instead of
/// falling through to the coarse upper fallback rung.
///
/// Returns the concept paired with how it matched: `ExactName` when the term
/// field matched, `ExactAlias` when an alias matched.
pub fn resolve_derived_with_match_type(
    term: &str,
) -> Option<(&'static DerivedConcept, crate::published::MatchType)> {
    let local = strip_derived_prefix(term);
    let normalized = crate::published::normalize(local);
    find_derived_by_normalized(&normalized)
}

/// Normalization matches the onto_anchor tool's: lowercase Unicode
/// alphanumerics only, separators and case folded away. The registry's own
/// namespace prefix is accepted, so a namespace-qualified query
/// (`derived:net_margin`) resolves exactly like the bare term instead of
/// falling through to the coarse upper fallback rung.
///
/// Backward-compatible wrapper over [`resolve_derived_with_match_type`] that
/// discards match provenance.
pub fn resolve_derived(term: &str) -> Option<&'static DerivedConcept> {
    resolve_derived_with_match_type(term).map(|(concept, _)| concept)
}

/// Resolve a derived concept trying normalisation strategies in order when
/// the baseline `normalize()` match fails. Same ladder as
/// [`crate::published::lookup_with_ladder`]: word-order reversal only.
/// Singularisation was rejected (see `published.rs` for rationale).
/// Match types are remapped to `Normalized*` variants.
///
/// Concept-ID inputs (containing a colon that isn't the `derived:` prefix)
/// skip the ladder.
pub fn resolve_derived_with_ladder(
    term: &str,
) -> Option<(&'static DerivedConcept, crate::published::MatchType)> {
    // Baseline: exact normalized match.
    if let Some(found) = resolve_derived_with_match_type(term) {
        return Some(found);
    }

    let local = strip_derived_prefix(term);

    // Concept-ID inputs (containing a colon after prefix strip) skip the ladder.
    if local.contains(':') {
        return None;
    }

    // Strategy 2: word-order reversal.
    if let Some(reversed) = crate::published::reverse_word_order(local) {
        let rev_normalized = crate::published::normalize(&reversed);
        if let Some(found) = find_derived_by_normalized(&rev_normalized) {
            return Some((found.0, found.1.to_normalized()));
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: resolve_derived_with_match_type distinguishes ExactName from
    /// ExactAlias, and the backward-compatible wrapper returns the same concept.
    #[test]
    fn resolve_derived_with_match_type_distinguishes_name_from_alias() {
        // Exact name match
        let (concept, mt) =
            resolve_derived_with_match_type("net margin").expect("net margin is defined");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(mt, crate::published::MatchType::ExactName);

        // Alias match
        let (concept, mt) = resolve_derived_with_match_type("npm").expect("npm alias is defined");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(mt, crate::published::MatchType::ExactAlias);

        // Backward-compatible wrapper returns the same concept
        let wrapped = resolve_derived("npm").expect("npm resolves via wrapper");
        assert_eq!(wrapped.term, "net_margin");

        // Namespace-prefixed query still works
        let (concept, mt) =
            resolve_derived_with_match_type("derived:net_margin").expect("prefixed resolves");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(mt, crate::published::MatchType::ExactName);
    }

    /// expect: resolve_derived_with_ladder tries word-order reversal when
    /// the baseline match fails, and remaps match types to Normalized*.
    #[test]
    fn resolve_derived_with_ladder_tries_reversal() {
        // Baseline match: no ladder needed
        let (concept, mt) = resolve_derived_with_ladder("net margin").expect("net margin resolves");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(mt, crate::published::MatchType::ExactName);

        // Inverted phrase: "margin, net" → "net margin"
        let (concept, mt) =
            resolve_derived_with_ladder("margin, net").expect("inverted phrase resolves");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(
            mt,
            crate::published::MatchType::NormalizedName,
            "reversal should produce NormalizedName: {mt:?}"
        );

        // Concept-ID input skips the ladder
        assert!(resolve_derived_with_ladder("derived:nonexistent:thing").is_none());
    }

    /// expect: [P5] The contested term of the 2026-09-10 session resolves
    /// as a derived concept with its identity and authority — never a void.
    #[test]
    fn net_margin_resolves_with_identity_and_authority() {
        let concept = resolve_derived("net margin").expect("net margin is defined");
        assert_eq!(concept.term, "net_margin");
        assert_eq!(concept.identity, "net income / revenue");
        assert!(
            concept.definition.contains("post-interest"),
            "the definition carries the load-bearing semantics: {}",
            concept.definition
        );
        assert!(concept.authority.contains("2026-09-10"));
    }

    #[test]
    fn protocol_audit_derived_concepts_resolve_with_ruling_authority() {
        for (query, expected_term) in [
            ("software audit", "software_audit"),
            ("protocol audit", "software_audit"),
            ("protocol specification", "protocol_specification"),
            ("protocol spec", "protocol_specification"),
            ("gap analysis", "gap_analysis"),
            ("conformance gap analysis", "gap_analysis"),
        ] {
            let concept = resolve_derived(query)
                .unwrap_or_else(|| panic!("{query} must resolve in derived registry"));
            assert_eq!(concept.term, expected_term);
            assert!(concept.authority.contains("2026-11-20"));
            assert!(!concept.constituents.is_empty());
        }
    }

    #[test]
    fn software_testing_derived_concepts_resolve_with_ruling_authority() {
        for (query, expected_term) in [
            ("software testing", "software_testing"),
            ("automated testing", "software_testing"),
            ("unit testing", "unit_testing"),
            ("unit test", "unit_testing"),
        ] {
            let concept = resolve_derived(query)
                .unwrap_or_else(|| panic!("{query} must resolve in derived registry"));
            assert_eq!(concept.term, expected_term);
            assert!(concept.authority.contains("2026-11-20"));
            assert!(!concept.constituents.is_empty());
        }
    }

    #[test]
    fn regulation_outcome_ruling_resolves_with_authority() {
        for (query, expected_term) in [
            ("regulation intervention", "regulation_intervention"),
            ("regulation_intervention", "regulation_intervention"),
            ("regulation outcome", "regulation_outcome"),
            ("regulation_outcome", "regulation_outcome"),
        ] {
            let concept = resolve_derived(query)
                .unwrap_or_else(|| panic!("{query} must resolve in derived registry"));
            assert_eq!(concept.term, expected_term);
            assert!(concept.authority.contains("2026-12-14"));
            for constituent in concept.constituents {
                let resolved = crate::term_resolution::resolve_term(constituent);
                assert_ne!(
                    resolved.match_type,
                    crate::published::MatchType::UpperFallback,
                    "constituent {constituent:?} fell to coarse upper fallback: {resolved:?}"
                );
            }
        }
    }

    #[test]
    fn characterization_test_ruling_resolves_with_authority() {
        for query in [
            "characterization test",
            "characterization tests",
            "characterization testing",
        ] {
            let concept = resolve_derived(query)
                .unwrap_or_else(|| panic!("{query} must resolve in derived registry"));
            assert_eq!(concept.term, "characterization_test");
            assert!(concept.authority.contains("2026-12-04"));
            for constituent in concept.constituents {
                let resolved = crate::term_resolution::resolve_term(constituent);
                assert_ne!(
                    resolved.match_type,
                    crate::published::MatchType::UpperFallback,
                    "constituent {constituent:?} fell to coarse upper fallback: {resolved:?}"
                );
            }
        }
    }

    /// expect: [P5] Aliases and separator variants resolve to the same
    /// concept.
    #[test]
    fn aliases_and_separators_resolve() {
        for term in [
            "net_margin",
            "Net Margin",
            "net profit margin",
            "npm",
            "roe",
            "return on equity",
            "sustainable-growth-rate",
            "sgr",
            "inference resilience boundary",
            "intervention receipt",
            "observed recovery",
            "brier score",
            "brier_score",
            "forecast calibration",
            "test harness",
            "property-based testing",
            "cybernetic feedback loop",
            "bounded model checking",
            "godel machine",
            "risk premium",
            "risk premia",
            "equity risk premium",
            "expectations gap",
            "expectations_gap",
            "goal",
            "goals",
            "goal setting",
            "goal-setting",
            "expectation",
            "expectation interest",
            "criterion",
            "criteria",
            "alignment",
            "ai-alignment",
            "reference model",
            "reference models",
            "pdca",
            "plan-do-check-act",
            "deming cycle",
            "improvement kata",
            "coaching kata",
            "gemba walk",
            "genchi gembutsu",
            "goodhart's law",
            "security vulnerability",
            "security vulnerabilities",
            "software vulnerability",
            "software modularity",
            "modular design",
        ] {
            assert!(
                resolve_derived(term).is_some(),
                "{term} must resolve — nothing is undefined"
            );
        }
    }

    /// expect: [P5] The registry accepts its own namespace-qualified form.
    /// A `derived:` prefix must not fall through to the coarse upper fallback rung.
    #[test]
    fn namespace_prefixed_terms_resolve() {
        for prefixed in [
            "derived:net_margin",
            "Derived:Net Margin",
            "DERIVED:net margin",
            "derived:cybernetic_feedback_loop",
        ] {
            let concept = resolve_derived(prefixed)
                .unwrap_or_else(|| panic!("{prefixed} must resolve on the derived rung"));
            assert!(
                concept.term == "net_margin" || concept.term == "cybernetic_feedback_loop",
                "{prefixed} resolved to {}",
                concept.term
            );
        }
        assert!(resolve_derived("derived:").is_none());
        assert!(resolve_derived("derived:zephyr coefficient").is_none());
    }

    #[test]
    fn risk_premium_resolves_with_identity_and_authority() {
        let concept = resolve_derived("risk premium").expect("risk premium is defined");
        assert_eq!(concept.term, "risk_premium");
        assert_eq!(
            resolve_derived("equity risk premium").map(|c| c.term),
            Some("risk_premium")
        );
        assert!(concept.definition.contains("Q523022"));
        assert!(concept.authority.contains("2026-09-19"));
    }

    #[test]
    fn expectations_gap_resolves_with_identity_and_authority() {
        let concept = resolve_derived("expectations gap").expect("expectations gap is defined");
        assert_eq!(concept.term, "expectations_gap");
        assert!(concept.definition.contains("reverse-solve"));
        assert!(concept.authority.contains("2026-09-19"));
        // The audit homonym (Liggio 1974) is deliberately not aliased: the
        // singular "expectation gap" stays unresolved.
        assert!(resolve_derived("expectation gap").is_none());
    }

    #[test]
    fn investment_thesis_resolves_with_identity_and_authority() {
        let concept = resolve_derived("investment thesis").expect("investment thesis is defined");
        assert_eq!(concept.term, "investment_thesis");
        assert!(
            concept
                .definition
                .contains("expectations the current price discounts")
        );
        assert!(concept.authority.contains("2026-09-27"));
        assert!(concept.authority.contains("Merchant Adventures"));
    }

    /// expect: [P5] The Lean/Kata vocabulary the skills use resolves to
    /// published anchors (LEI lexicon, Wikidata) with the 2026-09-24 ruling,
    /// and the PDCA identity names all four steps.
    #[test]
    fn lean_kata_terms_resolve_with_published_authority() {
        let pdca = resolve_derived("PDCA cycle").expect("PDCA is defined");
        assert_eq!(pdca.term, "pdca_cycle");
        for step in ["plan", "do", "check", "act"] {
            assert!(pdca.identity.contains(step), "PDCA identity names {step}");
        }
        assert!(pdca.authority.contains("Q820214"));
        for (term, marker) in [
            ("improvement kata", "Q7830807"),
            ("coaching kata", "Q7830807"),
            ("gemba walk", "Lean Enterprise Institute"),
            ("goodhart's law", "Q2575082"),
        ] {
            let concept = resolve_derived(term).expect("lean term is defined");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.contains("2026-09-24"),
                "{term} cites the ruling"
            );
        }
    }

    /// expect: [P5] The maintenance vocabulary the system-maintenance skill
    /// uses resolves to published anchors (IEC 60050-192 Electropedia) with
    /// the 2026-10-10 ruling, and the CBM identity names its parent.
    #[test]
    fn maintenance_terms_resolve_with_published_authority() {
        let cbm = resolve_derived("condition-based maintenance").expect("CBM is defined");
        assert_eq!(cbm.term, "condition_based_maintenance");
        assert!(
            cbm.identity.contains("preventive maintenance"),
            "CBM identity names its parent"
        );
        for (term, marker) in [
            ("preventive maintenance", "IEV 192-06-05"),
            ("condition-based maintenance", "IEV 192-06-07"),
            ("cache", "Cache (computing)"),
            ("system health monitoring", "ISWC 2023"),
        ] {
            let concept = resolve_derived(term).expect("maintenance term is defined");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.contains("2026-10-10"),
                "{term} cites the ruling"
            );
        }
    }

    /// expect: skill reference models resolve to the operator-named source,
    /// not the coarse upper fallback anchor.
    #[test]
    fn forecasting_skill_reference_models_resolve_with_authority() {
        for (term, marker) in [
            ("superforecasting", "Tetlock & Gardner"),
            ("EQM", "Karvetski"),
            ("Explanation Quality Markers", "Karvetski"),
            ("metacognition", "Dunning"),
            ("scenario planning", "Schwartz"),
            ("scenario planning", "Chermack"),
            ("falsifiability", "Popper"),
            ("strong inference", "Platt"),
            ("FINER criteria", "Hulley"),
            ("PICO", "Richardson"),
            ("multi-criteria decision analysis", "Belton & Stewart"),
            ("MCDA", "Keeney & Raiffa"),
            ("root cause analysis", "Zeller"),
            ("gorilla game", "Moore"),
            ("Wardley map", "Wardley"),
            ("hidden champions", "Simon"),
            ("MAIA listening", "MAIA"),
            ("Fagan inspection", "Fagan"),
            ("code review", "Ousterhout"),
            ("GEPA", "Agrawal"),
            ("Pareto frontier", "Deb"),
            ("Reduct", "Reduct.video"),
            ("Viable System Model", "Beer"),
            ("algedonic signal", "Beer"),
            ("definition of done", "Scrum Guide"),
            ("requirements engineering", "29148"),
            ("prompt engineering", "Liu et al."),
            ("Diataxis", "Procida"),
            ("Sankey diagram", "Schmidt"),
            ("minimalism in documentation", "Carroll"),
            ("strangler fig pattern", "Fowler"),
            ("deep module", "Ousterhout"),
            ("OWASP LLM Top 10", "OWASP"),
            ("Hick's law", "Hick"),
            ("plussing", "Catmull"),
            ("yes and", "Johnstone"),
            ("improvisation", "Johnstone"),
            ("Bayesian inference", "Bayes"),
            ("finite game", "Carse"),
            ("repeated game", "Fudenberg"),
        ] {
            let concept = resolve_derived(term).expect("reference model is defined");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                // "operator ruling" — singular or plural (the minimalism cap
                // entry cites two rulings); the intent is the ruling citation,
                // not the singular grammatical form.
                concept.authority.starts_with("operator ruling"),
                "{term} cites the ruling"
            );
        }
    }

    /// P8.4 (entropy-matched computation): the five routing rulings resolve
    /// with their published groundings.
    #[test]
    fn p84_routing_terms_resolve_with_published_authority() {
        for (term, marker) in [
            ("entropy", "Shannon (1948)"),
            ("entropy", "Jaynes (1957)"),
            ("conditional entropy", "Jaynes"),
            ("deterministic computation", "Turing (1936)"),
            ("probabilistic computation", "Gershman & Goodman (2014)"),
            ("probabilistic computation", "arXiv:2310.04363"),
            ("probabilistic reasoning", "Pearl (1988)"),
            ("probabilistic reasoning", "Jaynes (2003)"),
            ("plausible inference", "Jaynes (2003)"),
            ("verification oracle", "Turing (1939)"),
            ("oracle", "Turing (1939)"),
            ("calibrated forecast", "Tetlock & Gardner (2015)"),
            ("calibrated forecast", "Brier (1950)"),
        ] {
            let concept = resolve_derived(term).expect("P8.4 ruling is defined");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-"),
                "{term} cites the ruling"
            );
        }
    }

    /// expect: [P5] The mcp-tool-review anchor rulings (2026-10-02) resolve
    /// with their published authorities — the composition group's fidelity
    /// checks and the coherence check cite these terms.
    #[test]
    fn mcp_tool_review_anchor_rulings_resolve_with_authority() {
        for (term, marker) in [
            ("Bayesian network", "Pearl"),
            ("Bayes network", "Pearl"),
            ("discounted cash flow", "Damodaran"),
            ("DCF", "Williams"),
            ("arbitrage", "law of one price"),
        ] {
            let concept = resolve_derived(term).expect("mcp-tool-review anchor is defined");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-"),
                "{term} cites the ruling"
            );
        }
    }

    /// expect: [P8.3, B.5] The 2026-10-18 ontology-item-3 rulings resolve
    /// with their published anchors and specific derived identities: the
    /// security-vulnerability singular maps to CSO 3.5's published
    /// plural topic, and software modularity is the project-authored
    /// composition over published CSO constituents (no CSO modularity topic
    /// exists — the composition is ours, recorded with provenance).
    #[test]
    fn ontology_item_3_rulings_resolve_with_published_authority() {
        for (term, expected_term, marker) in [
            (
                "security vulnerability",
                "security_vulnerability",
                "security_vulnerabilities",
            ),
            (
                "software vulnerability",
                "security_vulnerability",
                "CSO 3.5",
            ),
            (
                "software modularity",
                "software_modularity",
                "cso:separation_of_concerns",
            ),
            (
                "modularity",
                "software_modularity",
                "cso:software_component",
            ),
        ] {
            let concept =
                resolve_derived(term).expect("the B.5 ontology ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-18"),
                "{term} cites the 2026-10-18 ruling"
            );
        }
        // The constituents of the modularity composition each resolve
        // through the ladder to their published CSO anchors — a derived
        // entry never fabricates a constituent anchor.
        for (constituent, concept) in [
            ("separation of concerns", "cso:separation_of_concerns"),
            ("software design", "cso:software_design"),
            ("software component", "cso:software_component"),
        ] {
            let resolved = crate::term_resolution::resolve_term(constituent);
            assert_eq!(resolved.concept, concept, "{constituent}: {resolved:?}");
        }
    }

    /// expect: [P5] The 2026-10-19 embedding/ANN ruling resolves both terms
    /// as derived concepts citing their verified primary authorities, and
    /// every constituent resolves above the coarse upper fallback anchor (a derived
    /// entry never fabricates a constituent anchor).
    #[test]
    fn embedding_and_ann_rulings_resolve_with_published_authority() {
        for (term, expected_term, marker) in [
            ("embedding", "embedding", "arXiv:1301.3781"),
            ("vector embedding", "embedding", "Mikolov"),
            ("embeddings", "embedding", "2013"),
            (
                "approximate nearest neighbor search",
                "approximate_nearest_neighbor_search",
                "arXiv:1603.09320",
            ),
            (
                "ANN search",
                "approximate_nearest_neighbor_search",
                "arXiv:2405.12497",
            ),
            (
                "vector search",
                "approximate_nearest_neighbor_search",
                "SIGMOD 2024",
            ),
        ] {
            let concept = resolve_derived(term).expect("the 2026-10-19 ruling must resolve");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.contains("2026-10-19"),
                "{term} cites the 2026-10-19 ruling"
            );
        }
        // The load-bearing semantics are nameable in each definition: the
        // embedding's model-comparability violation and the ANN's
        // approximate-is-not-exact violation.
        assert!(
            resolve_derived("embedding")
                .expect("embedding")
                .definition
                .contains("never be mixed in one KNN index"),
            "the embedding definition names the cross-model mixing violation"
        );
        assert!(
            resolve_derived("approximate nearest neighbor search")
                .expect("ann")
                .definition
                .contains("bounded-recall"),
            "the ANN definition names the approximate-is-not-exact violation"
        );
        // Constituents resolve through the ladder themselves — above the
        // coarse upper fallback anchor. (`index` is deliberately NOT a constituent:
        // the only remaining `index` sense is SUMO's financial benchmark,
        // the FIBO data-structure sense having left the ladder.)
        for (constituent, expected_concept) in [
            ("vector space model", "cso:vector_space_model"),
            ("neural network", "cso:neural_network"),
            ("cosine similarity", "cosine_distance"),
            ("nearest neighbor search", "cso:nearest_neighbor_search"),
            ("data compression", "cso:data_compression"),
            ("metric space", "cso:metric_space"),
            ("embedding", "embedding"),
        ] {
            let resolved = crate::term_resolution::resolve_term(constituent);
            assert_eq!(
                resolved.concept, expected_concept,
                "{constituent}: {resolved:?}"
            );
            assert_ne!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{constituent} must resolve above the coarse upper fallback anchor"
            );
        }
    }

    #[test]
    fn experimental_design_rulings_resolve_with_published_authority() {
        for (term, marker) in [
            ("experimental design", "NIST/SEMATECH"),
            ("hypothesis testing", "Nosek"),
            ("measurement uncertainty", "JCGM 100:2008"),
            ("randomized experiment", "Fisher"),
            ("equivalence testing", "Lakens"),
            ("preregistration", "Nosek"),
        ] {
            let concept = resolve_derived(term).expect("experimental-design ruling must resolve");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-18"),
                "{term} cites the 2026-10-18 ruling"
            );
        }
    }

    /// expect: [P5] The experimentation-registry rulings (2026-11-13,
    /// mcp-tool-review EX-A1) resolve with their published authority, and
    /// `seal` resolves here rather than to dpv:Seal's certification sense.
    #[test]
    fn experimentation_registry_rulings_resolve_with_authority() {
        for (term, marker) in [
            ("variant", "Lange"),
            ("baseline", "controlGroup"),
            ("fitness", "fitness_function"),
            ("noise band", "Georges"),
            ("holdout set", "GEPA"),
            ("seal", "Nosek"),
            ("sealed eval contract", "Nosek"),
        ] {
            let concept = resolve_derived(term).expect("experimentation ruling must resolve");
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-11-13"),
                "{term} cites the 2026-11-13 ruling"
            );
        }
    }

    /// expect: [P5] The 2026-12-09 experimentation capability rulings resolve
    /// through aliases and carry their operator authority.
    #[test]
    fn capability_refactor_rulings_resolve_with_authority() {
        for (query, expected_term) in [
            ("run budget", "run_budget"),
            ("max_runs", "run_budget"),
            ("continuation", "continuation"),
            ("continues_experiment_id", "continuation"),
        ] {
            let concept = resolve_derived(query).expect("capability ruling must resolve");
            assert_eq!(concept.term, expected_term);
            assert!(
                concept.authority.starts_with("operator ruling 2026-12-09"),
                "{query} cites the 2026-12-09 ruling"
            );
        }
    }

    /// expect: [P5] The 2026-12-21 measurement rulings resolve with authority
    /// and with every constituent anchored above the coarse upper fallback rung.
    #[test]
    fn measurement_rulings_resolve_with_authority() {
        for (query, expected_term, authority_marker) in [
            (
                "baseline measurement",
                "baseline_measurement",
                "experimentation-reference-model.md",
            ),
            (
                "baseline-only measurement",
                "baseline_measurement",
                "experimentation-reference-model.md",
            ),
            ("semantic fidelity", "semantic_fidelity", "LINC"),
        ] {
            let concept = resolve_derived(query).expect("measurement ruling must resolve");
            assert_eq!(concept.term, expected_term);
            assert!(
                concept.authority.starts_with("operator ruling 2026-12-21"),
                "{query} cites the 2026-12-21 ruling"
            );
            assert!(concept.authority.contains("07192e03c5f5688f"));
            assert!(concept.authority.contains(authority_marker));
            assert!(!concept.identity.is_empty());
            assert!(!concept.definition.is_empty());

            let resolved = crate::term_resolution::resolve_term(query);
            assert_eq!(resolved.tier, "derived", "{query}: {resolved:?}");
            assert_eq!(resolved.concept, expected_term, "{query}: {resolved:?}");
        }

        let baseline = resolve_derived("baseline_measurement").expect("baseline entry");
        assert!(baseline.aliases.contains(&"baseline-only measurement"));
        assert!(!baseline.aliases.contains(&"baseline measurement"));
        let semantic = resolve_derived("semantic_fidelity").expect("semantic entry");
        assert!(semantic.aliases.is_empty());

        for (constituent, expected_concept) in [
            ("baseline variant", "baseline_variant"),
            ("fitness", "fitness"),
            ("headroom", "headroom"),
            ("sealed eval contract", "sealed_eval_contract"),
            ("preregistration", "preregistration"),
            ("formal semantics", "cso:formal_semantics"),
            ("measurement", "omc:Measurement"),
            ("experimental design", "experimental_design"),
            ("language model", "cso:language_model"),
        ] {
            let resolved = crate::term_resolution::resolve_term(constituent);
            assert_eq!(
                resolved.concept, expected_concept,
                "{constituent}: {resolved:?}"
            );
            assert_ne!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{constituent} must resolve above the coarse upper fallback anchor"
            );
        }
    }

    /// expect: [P5] Every derived entry cites an authority — an entry with
    /// no authority citation is a fabricated definition, the exact disease
    /// this registry replaces.
    #[test]
    fn every_entry_cites_authority() {
        for concept in DERIVED_CONCEPTS {
            assert!(
                !concept.authority.is_empty(),
                "{} must cite its authority",
                concept.term
            );
        }
    }

    #[test]
    fn listening_research_derived_concepts_resolve_above_upper_fallback_with_authority() {
        for (query, expected_term) in [
            ("listening post", "listening_post"),
            ("trusted source", "trusted_source"),
            ("semantic graph", "semantic_graph"),
        ] {
            let concept = resolve_derived(query)
                .unwrap_or_else(|| panic!("{query} must resolve in DERIVED_CONCEPTS"));
            assert_eq!(concept.term, expected_term);
            assert!(!concept.authority.is_empty());
            for constituent in concept.constituents {
                assert_ne!(
                    crate::term_resolution::resolve_term(constituent).match_type,
                    crate::published::MatchType::UpperFallback,
                    "{expected_term} constituent {constituent} must resolve above the upper fallback"
                );
            }
        }
    }

    /// expect: [P5] The Cohort 1 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_1_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("Fitts's law", "fitts_law", "Fitts"),
            ("fittss_law", "fitts_law", "1954"),
            ("requisite variety", "requisite_variety", "Ashby"),
            ("law of requisite variety", "requisite_variety", "1956"),
            ("spin glass", "spin_glass", "Parisi"),
            (
                "frustrated landscape",
                "spin_glass",
                "10.1103/physrevlett.43.1754",
            ),
            ("allosteric regulation", "allosteric_regulation", "Monod"),
            (
                "allosteric population shift",
                "allosteric_regulation",
                "1965",
            ),
            (
                "regression discontinuity design",
                "regression_discontinuity_design",
                "Thistlethwaite",
            ),
            ("RDD", "regression_discontinuity_design", "1960"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 1 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The compaction-pipeline census rulings (2026-10-18)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn compaction_pipeline_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("run-length encoding", "run_length_encoding", "Salomon"),
            ("RLE", "run_length_encoding", "10918"),
            ("truncation", "truncation", "1003.1"),
            ("head-tail windowing", "truncation", "2026-10-18"),
            (
                "extractive summarization",
                "extractive_summarization",
                "Luhn",
            ),
            (
                "extractive-before-abstractive staging",
                "extractive_summarization",
                "1958",
            ),
            ("context window", "context_window", "1706.03762"),
            (
                "context compaction",
                "context_compaction",
                "compaction-pipeline-spec",
            ),
            ("thread compaction", "context_compaction", "2026-10-18"),
        ] {
            let concept = resolve_derived(term)
                .expect("compaction-pipeline ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
        }
    }

    /// expect: [P5] The Cohort 2 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_2_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("kanban", "kanban", "Ohno"),
            ("kanban method", "kanban", "Anderson"),
            ("work in progress limit", "work_in_progress_limit", "Little"),
            ("WIP limit", "work_in_progress_limit", "Anderson"),
            ("INVEST criteria", "invest_criteria", "Wake"),
            ("invest", "invest_criteria", "2003"),
            ("Fermi decomposition", "fermi_decomposition", "Tetlock"),
            ("Fermi estimation", "fermi_decomposition", "Q1141521"),
            (
                "reference class forecasting",
                "reference_class_forecasting",
                "Kahneman",
            ),
            ("outside view", "reference_class_forecasting", "Flyvbjerg"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 2 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 3 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_3_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            (
                "critical uncertainties",
                "critical_uncertainties",
                "Schwartz",
            ),
            ("scenario axes", "critical_uncertainties", "1991"),
            (
                "early warning indicators",
                "early_warning_indicators",
                "Schwartz",
            ),
            ("scenario tripwires", "early_warning_indicators", "Chermack"),
            ("deletion test", "deletion_test", "Ousterhout"),
            ("module deletion test", "deletion_test", "2018"),
            (
                "architecture decision record",
                "architecture_decision_record",
                "Nygard",
            ),
            ("ADR", "architecture_decision_record", "2011"),
            (
                "entity relationship diagram",
                "entity_relationship_diagram",
                "Chen",
            ),
            (
                "ERD",
                "entity_relationship_diagram",
                "10.1145/320434.320440",
            ),
            ("state diagram", "state_diagram", "Harel"),
            (
                "statechart",
                "state_diagram",
                "10.1016/0167-6423(87)90035-9",
            ),
            ("topological sort", "topological_sort", "Kahn"),
            (
                "topological ordering",
                "topological_sort",
                "10.1145/368996.369025",
            ),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 3 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 4 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_4_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("adjacent possible", "adjacent_possible", "Kauffman"),
            ("earnings quality", "earnings_quality", "Sloan"),
            (
                "accruals quality",
                "earnings_quality",
                "10.1023/a:1009682117424",
            ),
            (
                "conservation of energy",
                "conservation_of_energy",
                "Schmidt",
            ),
            (
                "flow conservation",
                "conservation_of_energy",
                "10.1111/j.1530-9290.2008.00004.x",
            ),
            (
                "open information extraction",
                "open_information_extraction",
                "Banko",
            ),
            (
                "OpenIE",
                "open_information_extraction",
                "10.1609/aimag.v31i3.2305",
            ),
            (
                "coreference resolution",
                "coreference_resolution",
                "Pradhan",
            ),
            (
                "anaphora resolution",
                "coreference_resolution",
                "CoNLL-2012",
            ),
            ("value chain", "value_chain", "Porter"),
            ("commoditization", "commoditization", "Wardley"),
            ("style transfer", "style_transfer", "Reif"),
            ("stylometry", "stylometry", "Burrows"),
            ("Burrows Delta", "stylometry", "10.1093/llc/17.3.267"),
            ("cosine distance", "cosine_distance", "Salton"),
            ("cosine similarity", "cosine_distance", "1975"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 4 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 5 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_5_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("cash conversion cycle", "cash_conversion_cycle", "Richards"),
            ("CCC", "cash_conversion_cycle", "1980"),
            ("audit evidence", "audit_evidence", "ISA 500"),
            ("vouching and tracing", "audit_evidence", "IAASB"),
            ("materiality", "materiality", "ISA 320"),
            ("vertical slice", "vertical_slice", "Hunt & Thomas"),
            ("compensation masking", "compensation_masking", "Keeney"),
            (
                "good regulator theorem",
                "good_regulator_theorem",
                "Conant & Ashby",
            ),
            (
                "good regulator",
                "good_regulator_theorem",
                "10.1080/00207727008920220",
            ),
            ("counterfactual", "counterfactual", "Halpern & Pearl"),
            ("do calculus", "do_calculus", "Pearl"),
            ("do-operator", "do_calculus", "1995"),
            ("cognitive load", "cognitive_load", "Sweller"),
            ("change amplification", "change_amplification", "Ousterhout"),
            ("exploratory testing", "exploratory_testing", "Hendrickson"),
            ("HTSM", "exploratory_testing", "Bach"),
            ("test oracle", "test_oracle", "Barr"),
            ("oracle problem", "test_oracle", "10.1109/tse.2014.2372785"),
            ("mutation testing", "mutation_testing", "Jia & Harman"),
            (
                "surviving mutant",
                "mutation_testing",
                "10.1109/tse.2010.62",
            ),
            ("bug taxonomy", "bug_taxonomy", "Beizer"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 5 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 6 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_6_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            (
                "Curry-Howard correspondence",
                "curry_howard_correspondence",
                "Howard",
            ),
            (
                "propositions as types",
                "curry_howard_correspondence",
                "1980",
            ),
            ("test suite reduction", "test_suite_reduction", "Harrold"),
            (
                "regression test selection",
                "test_suite_reduction",
                "10.1145/152388.152391",
            ),
            ("portability", "portability", "25010"),
            ("Socratic method", "socratic_method", "Paul & Elder"),
            ("Socratic questioning", "socratic_method", "2006"),
            ("premortem", "premortem", "Klein"),
            ("prospective hindsight", "premortem", "Mitchell"),
            ("is-ought problem", "is_ought_problem", "Hume"),
            ("Hume's guillotine", "is_ought_problem", "1739"),
            (
                "Optimality Theory",
                "optimality_theory",
                "Prince & Smolensky",
            ),
            ("OT ranking", "optimality_theory", "10.1002/9780470759400"),
            ("epistemic modality", "epistemic_modality", "Palmer"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 6 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 7 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_7_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("rank reversal", "rank_reversal", "Triantaphyllou"),
            ("AHP rank reversal", "rank_reversal", "10.1002/mcda.284"),
            (
                "catastrophic forgetting",
                "catastrophic_forgetting",
                "McCloskey & Cohen",
            ),
            (
                "catastrophic interference",
                "catastrophic_forgetting",
                "2405.09673",
            ),
            ("dependent type", "dependent_type", "de Bruijn"),
            ("dependent types", "dependent_type", "10.1007/bfb0060623"),
            ("proof irrelevance", "proof_irrelevance", "Carneiro"),
            (
                "type erasure",
                "type_erasure",
                "10.1007/978-3-030-79876-5_37",
            ),
            ("proof erasure", "type_erasure", "Carneiro"),
            ("vouching", "audit_evidence", "ISA 500"),
            ("tracing", "audit_evidence", "ISA 500"),
            ("delta debugging", "delta_debugging", "Zeller & Hildebrandt"),
            ("ddmin", "delta_debugging", "10.1109/32.988498"),
            ("git bisect", "git_bisect", "10.1145/318774.318946"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 7 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 8 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_8_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("scope creep", "scope_creep", "PMBOK"),
            ("feature creep", "scope_creep", "Karpathy"),
            ("YAGNI", "yagni", "Beck"),
            ("you aren't gonna need it", "yagni", "Jeffries"),
            ("cognitive dissonance", "cognitive_dissonance", "Festinger"),
            (
                "dissonance resolution",
                "cognitive_dissonance",
                "10.1515/9781503620766",
            ),
            ("reification", "reification", "Wenger"),
            ("homeostasis", "homeostasis", "Cannon"),
            (
                "homeostatic regulation",
                "homeostasis",
                "10.1152/physrev.1929.9.3.399",
            ),
            ("negative feedback", "cybernetic_feedback_loop", "Wiener"),
            ("typestate", "typestate", "Strom & Yemini"),
            ("typestate pattern", "typestate", "10.1109/tse.1986.6312929"),
            (
                "zero-cost abstraction",
                "zero_cost_abstraction",
                "Stroustrup",
            ),
            ("algebraic data type", "algebraic_data_type", "Jung"),
            (
                "algebraic data types",
                "algebraic_data_type",
                "10.1145/3158154",
            ),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 8 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-"),
                "{term} cites the ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 9 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_9_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("null hypothesis", "null_hypothesis", "Fisher"),
            ("H0", "null_hypothesis", "Neyman & Pearson"),
            (
                "non-inferiority margin",
                "non_inferiority_margin",
                "Piaggio",
            ),
            (
                "equivalence margin",
                "non_inferiority_margin",
                "10.1001/jama.2012.87802",
            ),
            ("working memory", "working_memory", "Baddeley"),
            (
                "working memory capacity",
                "working_memory",
                "10.1037/h0043158",
            ),
            ("executive function", "executive_function", "Barkley"),
            (
                "executive functions",
                "executive_function",
                "10.1037/0033-2909.121.1.65",
            ),
            ("test-driven development", "test_driven_development", "Beck"),
            ("TDD", "test_driven_development", "2002"),
            ("test double", "test_double", "Meszaros"),
            ("boundary fake", "test_double", "2007"),
            (
                "Agent2Agent protocol",
                "agent_to_agent_protocol",
                "agent2agent.info",
            ),
            ("A2A protocol", "agent_to_agent_protocol", "A2A"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 9 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 10 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_10_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("Bloom's taxonomy", "bloom_taxonomy", "Krathwohl"),
            (
                "taxonomy of educational objectives",
                "bloom_taxonomy",
                "10.1207/s15430421tip4104_2",
            ),
            (
                "zone of proximal development",
                "zone_of_proximal_development",
                "Vygotsky",
            ),
            ("ZPD", "zone_of_proximal_development", "1978"),
            (
                "retrieval-augmented generation",
                "retrieval_augmented_generation",
                "Lewis",
            ),
            ("RAG", "retrieval_augmented_generation", "2005.11401"),
            ("semiotics", "semiotics", "Morris"),
            ("syntax and semantics", "semiotics", "Carnap"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 10 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 11 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_11_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("Occam's razor", "occam_razor", "Solomonoff"),
            (
                "minimum description length",
                "occam_razor",
                "10.1016/0005-1098(78)90005-5",
            ),
            ("edit decision list", "edit_decision_list", "Berthouzoz"),
            ("EDL", "edit_decision_list", "10.1145/2185520.2185563"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 11 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 12 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_12_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("frame budget", "frame_budget", "VSync"),
            ("frame rate", "frame_budget", "120 Hz"),
            (
                "instructions per cycle",
                "instructions_per_cycle",
                "Hennessy & Patterson",
            ),
            ("IPC", "instructions_per_cycle", "10.1145/1297027.1297033"),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 12 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    /// expect: [P5] The Cohort 13 skill-corpus audit rulings (2026-10-14)
    /// resolve to their published authorities and never fall back to the
    /// coarse upper fallback anchor.
    #[test]
    fn cohort_13_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            (
                "equity duration",
                "equity_duration",
                "Dechow, Sloan & Soliman",
            ),
            (
                "Macaulay equity duration",
                "equity_duration",
                "10.1023/b:rast.0000028186.44328.3f",
            ),
            ("cash flow duration", "equity_duration", "Macaulay"),
            ("log-odds", "log_odds", "Berkson"),
            ("logit", "log_odds", "10.2307/2280041"),
            (
                "log-odds pooling",
                "log_odds",
                "10.1016/j.ijforecast.2013.09.009",
            ),
        ] {
            let concept =
                resolve_derived(term).expect("Cohort 13 audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-14"),
                "{term} cites the 2026-10-14 ruling"
            );
        }
    }

    #[test]
    fn tokenization_ruling_resolves_with_authority() {
        for (term, expected_term, marker) in [
            ("tokenization", "tokenization", "Jurafsky"),
            ("tokenizer", "tokenization", "ffbf5147"),
            ("tokenisation", "tokenization", "2026-10-23"),
        ] {
            let concept =
                resolve_derived(term).expect("tokenization ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-23"),
                "{term} cites the 2026-10-23 ruling"
            );
        }
    }

    /// expect: [P5] The 2026-10-24 security-review rulings resolve both
    /// coarse terms as derived concepts citing their published authorities,
    /// and every constituent resolves through the ladder — a derived entry
    /// never fabricates a constituent anchor.
    #[test]
    fn security_review_rulings_resolve_with_published_authority() {
        for (term, expected_term, marker) in [
            (
                "security review",
                "security_review",
                "OWASP Code Review Guide",
            ),
            ("secure code review", "security_review", "Cheat Sheet"),
            ("defense in depth", "defense_in_depth", "CNSSI 4009"),
            ("defence in depth", "defense_in_depth", "NIST SP 800-39"),
        ] {
            let concept = resolve_derived(term)
                .expect("the security-review ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-24"),
                "{term} cites the 2026-10-24 ruling"
            );
        }
        // The constituents each resolve through the ladder — never fabricated.
        assert!(
            resolve_derived("code review").is_some(),
            "code review resolves to fagan_inspection"
        );
        assert!(
            resolve_derived("security vulnerability").is_some(),
            "security vulnerability resolves to the 2026-10-18 ruling"
        );
        let resolved = crate::term_resolution::resolve_term("information security");
        assert_eq!(
            resolved.concept, "cso:information_security",
            "information security resolves to the CSO domain supplement"
        );
    }

    #[test]
    fn inpainting_ruling_resolves_with_authority() {
        for (term, expected_term, marker) in [
            ("inpainting", "inpainting", "Bertalmio"),
            ("inpaint", "inpainting", "SIGGRAPH 2000"),
            ("image inpainting", "inpainting", "d68530a3a6bd1a1c"),
            ("video inpainting", "inpainting", "2026-10-30"),
        ] {
            let concept =
                resolve_derived(term).expect("the inpainting ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-10-30"),
                "{term} cites the 2026-10-30 ruling"
            );
        }
        // The constituents each resolve through the ladder — never fabricated.
        let image = crate::term_resolution::resolve_term("image");
        assert_eq!(
            image.concept, "omc:Image",
            "image resolves to the OMC vocabulary the media server carries"
        );
        let video = crate::term_resolution::resolve_term("video");
        assert_eq!(
            video.concept, "schema:video",
            "video resolves to the schema.org supplement"
        );
        let restoration = crate::term_resolution::resolve_term("image restoration");
        assert_eq!(
            restoration.concept, "cso:image_restoration",
            "image restoration resolves to the CSO domain supplement"
        );
    }

    /// expect: [P5] The six goal-system anchor terms resolve as derived
    /// concepts under the 2026-11-02 resolution directive, with published
    /// authority — and the expectations_gap
    /// boundary pins survive the new singular entry.
    #[test]
    fn goal_system_anchor_terms_resolve_with_published_authority() {
        let goal = resolve_derived("goal").expect("goal is defined");
        assert_eq!(goal.term, "goal");
        assert!(goal.identity.contains("object or aim of an action"));
        assert!(goal.authority.contains("10.1037/0003-066x.57.9.705"));
        let goal_setting = resolve_derived("goal setting").expect("goal setting is defined");
        assert_eq!(goal_setting.term, "goal_setting");
        assert_eq!(
            resolve_derived("goal-setting").map(|c| c.term),
            Some("goal_setting")
        );
        assert!(goal_setting.authority.contains("mot0000127"));
        let expectation = resolve_derived("expectation").expect("expectation is defined");
        assert_eq!(expectation.term, "expectation");
        assert!(expectation.authority.contains("Yale L.J."));
        // The Rappaport-Mauboussin gap sense keeps its own entry, and the
        // audit-homonym pin survives the singular entry.
        assert_eq!(
            resolve_derived("expectations gap").map(|c| c.term),
            Some("expectations_gap")
        );
        assert!(resolve_derived("expectation gap").is_none());
        let criterion = resolve_derived("criterion").expect("criterion is defined");
        assert_eq!(criterion.term, "criterion");
        assert_eq!(
            resolve_derived("criteria").map(|c| c.term),
            Some("criterion")
        );
        assert!(criterion.authority.contains("GAO-24-106786"));
        assert!(criterion.authority.contains("29148"));
        let alignment = resolve_derived("alignment").expect("alignment is defined");
        assert_eq!(alignment.term, "alignment");
        assert_eq!(
            resolve_derived("ai alignment").map(|c| c.term),
            Some("alignment")
        );
        assert!(alignment.identity.contains("never certified"));
        assert!(alignment.authority.contains("2210.01790"));
        let reference_model =
            resolve_derived("reference model").expect("reference model is defined");
        assert_eq!(reference_model.term, "reference_model");
        assert!(
            reference_model
                .identity
                .contains("implementation-independent")
        );
        assert!(reference_model.authority.contains("X.902"));
        for concept in [
            goal,
            goal_setting,
            expectation,
            criterion,
            alignment,
            reference_model,
        ] {
            assert!(
                concept.authority.starts_with("operator ruling 2026-11-02"),
                "{} cites the 2026-11-02 resolution directive",
                concept.term
            );
        }
        // The entries' cross-references resolve through the ladder — never
        // fabricated: goal's criterion constituent is the derived criterion
        // entry, and goal_setting's goal constituent is the derived goal entry.
        assert_eq!(
            resolve_derived("criterion").map(|c| c.term),
            Some("criterion")
        );
        assert!(
            goal_setting.constituents.contains(&"goal"),
            "goal_setting's constituents name the goal entry"
        );
        assert_eq!(resolve_derived("goal").map(|c| c.term), Some("goal"));
    }

    /// expect: [P5] The 2026-11-07 LLM-editing operator ruling (the
    /// direct-model-edit audit remediation) resolves the domain term and
    /// its aliases to the derived concept citing its published authorities,
    /// never the coarse upper fallback anchor.
    #[test]
    fn llm_editing_ruling_resolves_with_authority() {
        for (term, marker) in [
            ("LLM editing", "arXiv:2305.13172"),
            ("model editing", "2026-11-07"),
            ("direct model editing", "Arditi"),
            ("weight-space editing", "operator ruling 2026-11-07"),
        ] {
            let concept =
                resolve_derived(term).expect("LLM editing ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, "llm_editing",
                "{term} resolves to llm_editing"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-11-07"),
                "{term} cites the 2026-11-07 ruling"
            );
        }
    }

    /// expect: [P5] The scenarios mcp-tool-review rulings (2026-11-13, SC-03)
    /// resolve on the derived rung with Tetlock & Gardner as authority:
    /// 'calibration curve' as an alias of forecast_calibration, and the
    /// dragonfly-eye synthesis under its own entry — never the coarse upper fallback
    /// anchor both carried before the ruling.
    #[test]
    fn scenarios_review_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("calibration curve", "forecast_calibration", "2026-11-13"),
            (
                "dragonfly-eye synthesis",
                "dragonfly_eye_synthesis",
                "Tetlock & Gardner",
            ),
            (
                "dragonfly eye",
                "dragonfly_eye_synthesis",
                "operator ruling 2026-11-13",
            ),
            (
                "dragonfly forecasting",
                "dragonfly_eye_synthesis",
                "Dragonfly Forecasting",
            ),
        ] {
            let concept = resolve_derived(term).expect("SC-03 ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
        }
        let dragonfly = resolve_derived("dragonfly_eye_synthesis").expect("entry");
        for constituent in dragonfly.constituents {
            assert!(
                resolve_derived(constituent).is_some(),
                "{constituent} must itself resolve on the derived rung"
            );
        }
    }

    /// expect: [P5] The hang-audit anchor rulings (accepted 2026-11-12)
    /// resolve to the ISO/IEC 25010 published authority with specific
    /// derived identities.
    #[test]
    fn hang_audit_rulings_resolve_with_authority() {
        for (term, expected_term, marker) in [
            ("latency", "latency", "ISO/IEC 25010:2011"),
            ("response time", "latency", "time behaviour"),
            (
                "end-to-end latency",
                "latency",
                "operator ruling 2026-11-12",
            ),
            (
                "performance regression",
                "performance_regression",
                "ISO/IEC 25010:2011",
            ),
            (
                "perf regression",
                "performance_regression",
                "Georges, Buytaert & Eeckhout",
            ),
        ] {
            let concept =
                resolve_derived(term).expect("the hang-audit ruling must resolve in derived.rs");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-11-12"),
                "{term} cites the accepted ruling"
            );
        }
    }

    /// expect: [P5] The 2026-11-16 relay-server ruling resolves the Nostr
    /// protocol-role sense on the derived rung, composed over software
    /// constituents — the bare word never returns to the electro-mechanical
    /// switch (sumo:Relay) as its anchor.
    #[test]
    fn relay_server_ruling_resolves_over_software_constituents() {
        for (term, expected_term) in [
            ("relay server", "relay_server"),
            ("relay", "relay_server"),
            ("relays", "relay_server"),
            ("nostr relay", "relay_server"),
            ("relay_server", "relay_server"),
        ] {
            let concept = resolve_derived(term).expect("the 2026-11-16 ruling must resolve");
            assert_eq!(
                concept.term, expected_term,
                "{term} resolves to {expected_term}"
            );
            assert!(
                concept.authority.contains("2026-11-16"),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.contains("NIP-01"),
                "{term} cites the protocol source"
            );
        }
        // Constituents resolve through the ladder to software senses — a
        // derived entry never fabricates a constituent anchor.
        for (constituent, concept) in [
            ("server", "sumo:Server"),
            ("web server", "cso:web_server"),
            ("store and forward", "cso:store_and_forward"),
        ] {
            let resolved = crate::term_resolution::resolve_term(constituent);
            assert_eq!(resolved.concept, concept, "{constituent}: {resolved:?}");
            assert_ne!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{constituent} resolves above the coarse upper fallback anchor"
            );
        }
    }

    /// expect: [P5, P8.3] The 2026-11-18 cybernetics ruling resolves the root
    /// discipline term and its aliases on the derived rung with Wiener, Ashby,
    /// and Beer as published authorities — never returning to the coarse
    /// upper fallback — and
    /// every constituent resolves above the coarse upper fallback anchor.
    #[test]
    fn cybernetics_ruling_resolves_with_published_authority() {
        for (term, marker) in [
            ("cybernetics", "Wiener"),
            ("cybernetic", "Ashby"),
            ("cybernetic regulation", "Beer"),
            ("organizational cybernetics", "1972"),
        ] {
            let concept =
                resolve_derived(term).expect("the 2026-11-18 cybernetics ruling must resolve");
            assert_eq!(
                concept.term, "cybernetics",
                "{term} resolves to cybernetics"
            );
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            assert!(
                concept.authority.starts_with("operator ruling 2026-11-18"),
                "{term} cites the 2026-11-18 ruling"
            );
        }
        for (constituent, expected_concept) in [
            ("cybernetic_feedback_loop", "cybernetic_feedback_loop"),
            ("communication", "prov:Communication"),
            ("requisite_variety", "requisite_variety"),
            ("viable_system_model", "viable_system_model"),
        ] {
            let resolved = crate::term_resolution::resolve_term(constituent);
            assert_eq!(
                resolved.concept, expected_concept,
                "{constituent}: {resolved:?}"
            );
            assert_ne!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{constituent} resolves above the coarse upper fallback anchor"
            );
        }
    }

    /// expect: [P5, P8.3] All 15 Phase B Kask audit §4.3 coarse-anchor
    /// promotions and their aliases resolve on the derived rung (via both
    /// `resolve_derived` and `term_resolution::resolve_term`) with the
    /// 2026-11-18 operator ruling and published primary sources, and every
    /// constituent resolves without the coarse upper fallback.
    #[test]
    fn phase_b_audit_coarse_anchor_promotions_resolve_with_authority_and_specific_constituents() {
        let cases: &[(&str, &[&str], &str)] = &[
            (
                "threat_modeling",
                &["threat model", "threat models", "stride"],
                "Shostack",
            ),
            ("server_side_request_forgery", &["ssrf"], "RFC 9110"),
            (
                "path_traversal",
                &["directory traversal", "dot-dot-slash", "symlink escape"],
                "arXiv:2502.11844",
            ),
            (
                "resource_exhaustion",
                &[
                    "unbounded consumption",
                    "denial of service",
                    "oom amplification",
                ],
                "Saltzer & Schroeder",
            ),
            (
                "information_disclosure",
                &[
                    "sensitive information disclosure",
                    "data leak",
                    "credential leak",
                ],
                "ISO/IEC 27000",
            ),
            (
                "data_exfiltration",
                &["exfiltration", "unauthorized egress"],
                "AML.TA0010",
            ),
            (
                "authentication_credential",
                &["credential", "credentials", "api key", "secret token"],
                "NIST SP 800-63B",
            ),
            (
                "race_condition",
                &["data race", "toctou", "time-of-check to time-of-use"],
                "10.1145/130616.130623",
            ),
            (
                "resource_leak",
                &["handle leak", "descriptor leak", "task leak"],
                "IEEE Std 1044-2009",
            ),
            (
                "software_defect",
                &["defect", "bug", "software bug", "fault"],
                "10.1109/TDSC.2004.2",
            ),
            (
                "coupling",
                &["module coupling", "tight coupling", "loose coupling"],
                "10.1147/sj.132.0115",
            ),
            (
                "idempotency",
                &["idempotent", "idempotent operation"],
                "10.1145/2187671.2187677",
            ),
            (
                "atomicity",
                &["atomic operation", "atomic transaction", "all-or-nothing"],
                "10.1145/289.291",
            ),
            (
                "database_migration",
                &["schema migration", "db migration"],
                "Ambler & Sadalage",
            ),
            (
                "text_chunking",
                &["passage chunking", "document chunking", "semantic chunking"],
                "arXiv:2005.11401",
            ),
        ];

        assert_eq!(cases.len(), 15, "all 15 §4.3 promotions must be covered");

        for (expected_term, aliases, source_marker) in cases {
            for candidate in std::iter::once(expected_term).chain(aliases.iter()) {
                let concept = resolve_derived(candidate).unwrap_or_else(|| {
                    panic!("{candidate} must resolve in DERIVED_CONCEPTS to {expected_term}")
                });
                assert_eq!(
                    concept.term, *expected_term,
                    "{candidate} must map to {expected_term}"
                );
                assert!(
                    concept.authority.contains(
                        "operator ruling 2026-11-18 (Phase B Kask audit coarse-anchor promotion)"
                    ),
                    "{candidate} authority missing 2026-11-18 ruling stamp: {}",
                    concept.authority
                );
                assert!(
                    concept.authority.contains(source_marker),
                    "{candidate} authority missing primary source marker {source_marker}: {}",
                    concept.authority
                );
                assert!(
                    !concept.identity.is_empty() && !concept.definition.is_empty(),
                    "{candidate} must carry non-empty identity and definition"
                );

                let resolved = crate::term_resolution::resolve_term(candidate);
                assert_eq!(
                    (
                        resolved.tier.as_str(),
                        resolved.namespace.as_str(),
                        resolved.concept.as_str()
                    ),
                    ("derived", "derived", *expected_term),
                    "{candidate} must resolve on the derived rung through resolve_term: {resolved:?}"
                );
                assert!(
                    resolved
                        .authority
                        .as_deref()
                        .is_some_and(|auth| auth.contains("operator ruling 2026-11-18")),
                    "{candidate} full-ladder resolution must carry 2026-11-18 authority: {resolved:?}"
                );
            }

            let concept = resolve_derived(expected_term).expect("canonical term resolves");
            assert!(
                !concept.constituents.is_empty(),
                "{expected_term} must declare constituents"
            );
            for constituent in concept.constituents {
                let resolved = crate::term_resolution::resolve_term(constituent);
                assert_ne!(
                    resolved.match_type,
                    crate::published::MatchType::UpperFallback,
                    "constituent {constituent:?} of {expected_term} fell to coarse upper fallback: {resolved:?}"
                );
            }
        }
    }

    fn assert_derived_cases_resolve(cases: &[(&str, &[&str])], authority: Option<&str>) {
        for (expected_term, candidates) in cases {
            for candidate in *candidates {
                let resolved = crate::term_resolution::resolve_term(candidate);
                assert_eq!(
                    (
                        resolved.tier.as_str(),
                        resolved.namespace.as_str(),
                        resolved.concept.as_str()
                    ),
                    ("derived", "derived", *expected_term),
                    "{candidate} must resolve on the derived rung: {resolved:?}"
                );
            }
            let concept = resolve_derived(expected_term).expect("canonical term resolves");
            if let Some(authority) = authority {
                assert!(
                    concept.authority.contains(authority),
                    "{expected_term} must cite the {authority}"
                );
            }
            for constituent in concept.constituents {
                let resolved = crate::term_resolution::resolve_term(constituent);
                assert_ne!(
                    resolved.match_type,
                    crate::published::MatchType::UpperFallback,
                    "constituent {constituent:?} of {expected_term} fell to core"
                );
            }
        }
    }

    #[test]
    fn co_composition_rulings_resolve_above_upper_fallback() {
        let cases: &[(&str, &[&str])] = &[
            (
                "literary_composition",
                &[
                    "literary_composition",
                    "rhetorical composition",
                    "co-composition",
                ],
            ),
            ("narratology", &["narratology", "narrative theory"]),
            ("storytelling", &["storytelling", "story craft"]),
            ("rhetoric", &["rhetoric", "rhetorical structure"]),
            ("prose", &["prose", "prose craft"]),
            ("plot", &["plot", "syuzhet"]),
        ];
        assert_derived_cases_resolve(cases, None);
    }

    #[test]
    fn fish_papers_derived_concepts_resolve_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            (
                "commitment",
                &["commitment", "agent commitment", "computational commitment"],
            ),
            (
                "conditions_of_satisfaction",
                &[
                    "conditions of satisfaction",
                    "condition of satisfaction",
                    "executable intent",
                ],
            ),
            (
                "disqualifier",
                &[
                    "disqualifier",
                    "disqualifiers",
                    "hard disqualifier",
                    "cheating term",
                ],
            ),
            (
                "adversarial_validation",
                &[
                    "adversarial validation",
                    "adversarial validator",
                    "red-team validation",
                    "pre-seal red-teaming",
                ],
            ),
            (
                "procedural_trust",
                &["procedural trust", "expert-mediated procedural trust"],
            ),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-11-25"));
    }

    #[test]
    fn git_nostr_derived_concepts_resolve_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            (
                "repository_identity",
                &[
                    "repository identity",
                    "nostr repository identity",
                    "nip-34 repository",
                ],
            ),
            (
                "repository_object_store",
                &[
                    "repository object store",
                    "git object store",
                    "backing git host",
                ],
            ),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-11-28"));
    }

    #[test]
    fn logic_ruling_2026_11_30_resolves_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            ("deductive_logic", &["deductive logic", "deduction"]),
            (
                "category_theory",
                &["category theory", "category-theoretic"],
            ),
            (
                "inductive_inference",
                &["inductive inference", "induction", "ampliative inference"],
            ),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-11-30"));
    }

    #[test]
    fn lot_ruling_2026_12_16_resolves_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            ("language_of_thought", &["language of thought", "mentalese"]),
            (
                "probabilistic_language_of_thought",
                &["probabilistic language of thought", "probabilistic LOT"],
            ),
            (
                "abductive_inference",
                &[
                    "abduction",
                    "abductive reasoning",
                    "inference to the best explanation",
                ],
            ),
            (
                "compositionality",
                &["principle of compositionality", "compositional semantics"],
            ),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-12-16"));
    }

    #[test]
    fn lot_ruling_does_not_shadow_neighboring_senses() {
        let cases: &[(&str, &str, &str)] = &[
            ("language", "domain_supplement", "crm:E56_Language"),
            ("composition", "domain_supplement", "omc:Composition"),
            ("inference", "domain_supplement", "cso:inference"),
            ("hypothesis", "domain_supplement", "SEPIO:0000432"),
            ("semantics", "derived", "semantics"),
            ("syntax", "derived", "syntax"),
            (
                "knowledge representation",
                "domain_supplement",
                "cso:knowledge_representation",
            ),
            (
                "probabilistic reasoning",
                "derived",
                "probabilistic_reasoning",
            ),
            ("explanation", "domain_supplement", "pko:Explanation"),
        ];
        for (term, expected_tier, expected_concept) in cases {
            let resolved = crate::term_resolution::resolve_term(term);
            assert_eq!(
                (resolved.tier.as_str(), resolved.concept.as_str()),
                (*expected_tier, *expected_concept),
                "{term} must keep its pre-ruling sense: {resolved:?}"
            );
        }
    }

    #[test]
    fn patterns_ruling_2026_12_01_resolves_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            (
                "phase_transition",
                &[
                    "phase transition",
                    "phase change",
                    "critical transition",
                    "critical_transition",
                    "first order transition",
                    "first_order_transition",
                ],
            ),
            ("order_parameter", &["order parameter"]),
            (
                "renormalization_group",
                &["renormalization group", "rg flow"],
            ),
            (
                "critical_exponent",
                &["critical exponent", "critical exponents"],
            ),
            ("universality_class", &["universality class"]),
            ("self_similarity", &["self-similarity", "scale invariance"]),
            (
                "self_organized_criticality",
                &["self-organized criticality", "soc"],
            ),
            ("period_doubling", &["period doubling", "feigenbaum route"]),
            ("collective_motion", &["collective motion", "flocking"]),
            (
                "reaction_diffusion_pattern",
                &[
                    "turing pattern",
                    "reaction-diffusion pattern",
                    "reaction diffusion",
                    "reaction_diffusion",
                ],
            ),
            (
                "kuramoto_synchronization",
                &["kuramoto synchronization", "kuramoto model"],
            ),
            (
                "structural_analogy",
                &[
                    "structural analogy",
                    "structure mapping",
                    "structure-mapping analogy",
                ],
            ),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-12-01"));
    }

    #[test]
    fn batch2_protocol_derived_concepts_resolve_above_upper_fallback_with_authority() {
        let cases: &[(&str, &[&str])] = &[
            (
                "cashu",
                &["cashu", "Cashu", "cashu ecash", "chaumian ecash"],
            ),
            ("nostr", &["nostr", "Nostr", "nostr protocol"]),
            ("blossom", &["blossom", "Blossom", "blossom protocol"]),
        ];
        assert_derived_cases_resolve(cases, Some("operator ruling 2026-11-28"));
    }

    /// The reference models the magic-number audit relied on resolve on the
    /// derived rung with their cited authorities. This is the Wave 5
    /// consistency review: the audit's method vocabulary is anchored, not
    /// privately defined.
    #[test]
    fn audit_reference_models_resolve_with_authority() {
        for (term, marker) in [
            ("deep module", "Ousterhout"),
            ("Fagan inspection", "Fagan"),
            ("definition of done", "Schwaber & Sutherland"),
            ("falsifiability", "Popper"),
            ("verification oracle", "Turing"),
        ] {
            let concept = resolve_derived(term)
                .unwrap_or_else(|| panic!("{term} must resolve on the derived rung"));
            assert!(
                concept.authority.contains(marker),
                "{term}: {}",
                concept.authority
            );
            let resolved = crate::term_resolution::resolve_term(term);
            assert_eq!(
                resolved.tier, "derived",
                "{term} must resolve on the derived rung: {resolved:?}"
            );
        }
    }

    /// The magic-number audit's term ruling (2026-12-04): the two concepts
    /// with a cited authority resolve on the derived rung; the generic
    /// heuristic labels stay coarse rather than being privately canonicalized.
    #[test]
    fn magic_number_audit_terms_resolve_as_ruled() {
        let magic = crate::term_resolution::resolve_term("magic number");
        assert_eq!(
            (
                magic.tier.as_str(),
                magic.namespace.as_str(),
                magic.concept.as_str()
            ),
            ("derived", "derived", "magic_number"),
            "{magic:?}"
        );
        let magic_concept = resolve_derived("magic_number").expect("magic_number resolves");
        assert!(magic_concept.authority.contains("Fowler"));
        assert!(magic_concept.authority.contains("2026-12-04"));

        let ssot = crate::term_resolution::resolve_term("single source of truth");
        assert_eq!(
            (
                ssot.tier.as_str(),
                ssot.namespace.as_str(),
                ssot.concept.as_str()
            ),
            ("derived", "derived", "single_source_of_truth"),
            "{ssot:?}"
        );

        for term in ["hard coding", "cutoff", "fixed point"] {
            let resolved = crate::term_resolution::resolve_term(term);
            assert_eq!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{term} is an audit heuristic and must stay coarse, not privately canonicalized: {resolved:?}"
            );
        }
    }

    /// expect: [P5, P8.3] The 2026-12-06 Rust-skill anchor rulings resolve on
    /// the derived rung with their published authorities, every constituent
    /// resolves without the coarse upper fallback, and the four methodological labels the
    /// operator left coarse stay coarse.
    #[test]
    fn rust_skill_anchor_rulings_resolve_as_ruled() {
        let cases: &[(&str, &[&str], &str)] = &[
            (
                "software_design_pattern",
                &[
                    "design pattern",
                    "design patterns",
                    "software design patterns",
                ],
                "Gamma",
            ),
            (
                "software_module",
                &["software modules", "program module", "program modules"],
                "Parnas",
            ),
            (
                "idiom",
                &["idioms", "programming idiom", "programming idioms"],
                "Rust Design Patterns",
            ),
            ("newtype", &["newtypes", "newtype pattern"], "C-NEWTYPE"),
            ("lint", &["lints", "linter", "linters"], "Johnson"),
            (
                "builder_pattern",
                &["builder", "builders", "builder patterns"],
                "C-BUILDER",
            ),
            (
                "differential_testing",
                &["differential test", "differential tests"],
                "McKeeman",
            ),
        ];

        for (expected_term, aliases, source_marker) in cases {
            for candidate in std::iter::once(*expected_term).chain(aliases.iter().copied()) {
                let concept = resolve_derived(candidate).unwrap_or_else(|| {
                    panic!("{candidate} must resolve in DERIVED_CONCEPTS to {expected_term}")
                });
                assert_eq!(
                    concept.term, *expected_term,
                    "{candidate} must map to {expected_term}"
                );
                assert!(
                    concept.authority.contains("operator ruling 2026-12-06"),
                    "{candidate} authority missing the 2026-12-06 ruling: {}",
                    concept.authority
                );
                assert!(
                    concept.authority.contains(source_marker),
                    "{candidate} authority missing primary source marker {source_marker}: {}",
                    concept.authority
                );
                assert!(
                    !concept.identity.is_empty() && !concept.definition.is_empty(),
                    "{candidate} must carry non-empty identity and definition"
                );

                let resolved = crate::term_resolution::resolve_term(candidate);
                assert_eq!(
                    (
                        resolved.tier.as_str(),
                        resolved.namespace.as_str(),
                        resolved.concept.as_str()
                    ),
                    ("derived", "derived", *expected_term),
                    "{candidate} must resolve on the derived rung through resolve_term: {resolved:?}"
                );
                assert!(
                    resolved
                        .authority
                        .as_deref()
                        .is_some_and(|auth| auth.contains("operator ruling 2026-12-06")),
                    "{candidate} full-ladder resolution must carry the 2026-12-06 ruling: {resolved:?}"
                );
            }

            let concept = resolve_derived(expected_term).expect("canonical term resolves");
            assert!(
                !concept.constituents.is_empty(),
                "{expected_term} must declare constituents"
            );
            for constituent in concept.constituents {
                let resolved = crate::term_resolution::resolve_term(constituent);
                assert_ne!(
                    resolved.match_type,
                    crate::published::MatchType::UpperFallback,
                    "constituent {constituent:?} of {expected_term} fell to coarse upper fallback: {resolved:?}"
                );
            }
        }

        for term in [
            "trigger-description design",
            "framework-exception annex",
            "compile-every-example harness",
            "behavioral with/without eval",
        ] {
            let resolved = crate::term_resolution::resolve_term(term);
            assert_eq!(
                resolved.match_type,
                crate::published::MatchType::UpperFallback,
                "{term} has no published anchor and stays coarse by the 2026-12-06 ruling: {resolved:?}"
            );
        }
    }

    /// expect: [P5] The 2026-12-10 operator ruling (the listen skill's anchor
    /// ruling, card 340197d4) resolves `thematic analysis` and its phase
    /// aliases to the derived entry with its published authority — never
    /// the coarse upper fallback anchor.
    #[test]
    fn thematic_analysis_ruling_resolves_with_published_authority() {
        let concept = resolve_derived("thematic analysis").expect("thematic analysis is defined");
        assert_eq!(concept.term, "thematic_analysis");
        assert!(!concept.identity.is_empty());
        assert!(!concept.authority.is_empty());
        assert!(
            concept.authority.contains("Braun & Clarke"),
            "the authority cites the published method source: {}",
            concept.authority
        );

        for alias in ["familiarization", "familiarize"] {
            let resolved = resolve_derived(alias)
                .unwrap_or_else(|| panic!("{alias} must resolve to the thematic-analysis entry"));
            assert_eq!(
                resolved.term, "thematic_analysis",
                "{alias} must resolve to the same entry as the method term"
            );
        }

        for term in ["thematic analysis", "familiarization"] {
            let resolved = crate::term_resolution::resolve_term(term);
            assert_eq!(
                resolved.tier, "derived",
                "{term} must resolve on the derived rung: {resolved:?}"
            );
        }
    }
}
