//! Triage for derived-concept constituents that do not resolve on a
//! published or derived rung.
//!
//! The registry's `constituents` field mixes two different things: terms
//! that must resolve through the ladder, and intentionally descriptive
//! prose that explains a concept without being an ontology term. This
//! module is the explicit boundary between them. Every coarse constituent
//! must appear here as `Descriptive`; a phrase that later gains a published
//! or derived anchor must be removed from the descriptive set rather than
//! silently remaining exempt.
//!
//! The non-descriptive entries are an audit trail for the 2026-12-04
//! constituent-integrity triage: published synonyms, derived aliases, and
//! newly added derived concepts. The gate in `derived.rs` verifies that
//! their targets resolve above the coarse upper fallback.

/// The disposition of one constituent phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Triage {
    /// Replaced by an existing published concept.
    PublishedSynonym(&'static str),
    /// Added as an alias of an existing derived concept.
    DerivedAlias(&'static str),
    /// Added as a new derived concept.
    NewDerivedConcept(&'static str),
    /// Intentionally descriptive prose, with the reason it is not an anchor.
    Descriptive(&'static str),
}

/// One triaged constituent phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriageEntry {
    pub phrase: &'static str,
    pub triage: Triage,
}

/// The complete 2026-12-04 triage of the 309 unique coarse constituents,
/// plus post-triage additions.
pub const CONSTITUENT_TRIAGE: &[TriageEntry] = &[
    TriageEntry {
        phrase: "ablated component",
        triage: Triage::Descriptive(
            "The single component removed or disabled in an ablated variant; a role in the ablation design, not a standalone concept.",
        ),
    },
    TriageEntry {
        phrase: "acceptance",
        triage: Triage::Descriptive(
            "The improv act of taking an offer as given; a constituent of yes_and, distinct from an acceptance criterion.",
        ),
    },
    TriageEntry {
        phrase: "accruals",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "adaptability",
        triage: Triage::Descriptive("No verified loaded target; left descriptive."),
    },
    TriageEntry {
        phrase: "adaptive escalation",
        triage: Triage::Descriptive(
            "Raising difficulty as mastery increases within the ZPD; a local instructional mechanism.",
        ),
    },
    TriageEntry {
        phrase: "agent card",
        triage: Triage::Descriptive("No verified loaded target; left descriptive."),
    },
    TriageEntry {
        phrase: "aim",
        triage: Triage::Descriptive("No verified loaded target; left descriptive."),
    },
    TriageEntry {
        phrase: "analysis plan",
        triage: Triage::Descriptive(
            "The prespecified analysis component of a preregistration; local to preregistration.",
        ),
    },
    TriageEntry {
        phrase: "antecedent",
        triage: Triage::Descriptive(
            "The earlier referring expression an anaphoric mention resolves to; a standard coreference role.",
        ),
    },
    TriageEntry {
        phrase: "assumption probing",
        triage: Triage::Descriptive(
            "The Socratic move of surfacing hidden assumptions; local to socratic_method.",
        ),
    },
    TriageEntry {
        phrase: "author corpus",
        triage: Triage::Descriptive(
            "The reference texts of a candidate author used for stylistic comparison; local to stylometry.",
        ),
    },
    TriageEntry {
        phrase: "base rate",
        triage: Triage::NewDerivedConcept("base_rate"),
    },
    TriageEntry {
        phrase: "behavior preservation",
        triage: Triage::Descriptive(
            "The requirement that a weight edit leave non-target behavior unchanged; a property named in llm_editing.",
        ),
    },
    TriageEntry {
        phrase: "benefit of the bargain",
        triage: Triage::Descriptive("No verified loaded target; left descriptive."),
    },
    TriageEntry {
        phrase: "book value per share",
        triage: Triage::Descriptive(
            "Book equity divided by shares outstanding; the denominator of price_to_book, fixed by the parent identity.",
        ),
    },
    TriageEntry {
        phrase: "bound",
        triage: Triage::Descriptive(
            "A stated limit (unwinding depth, input size, display length); ordinary vocabulary shared by bounded_model_checking and truncation.",
        ),
    },
    TriageEntry {
        phrase: "business franchise",
        triage: Triage::Descriptive(
            "The MAIA thesis's first pillar: how the company makes money and why it is profitable and growing; defined in investment_thesis.",
        ),
    },
    TriageEntry {
        phrase: "byte-pair encoding",
        triage: Triage::NewDerivedConcept("byte_pair_encoding"),
    },
    TriageEntry {
        phrase: "candidate answer",
        triage: Triage::Descriptive(
            "A proposed answer awaiting settlement by a verification oracle; local to verification_oracle.",
        ),
    },
    TriageEntry {
        phrase: "causal attribution",
        triage: Triage::Descriptive(
            "Assigning an observed change to a cause; the inference observed_recovery explicitly leaves unverified.",
        ),
    },
    TriageEntry {
        phrase: "centroid",
        triage: Triage::Descriptive(
            "The mean vector of an embedding set; a standard geometric primitive used in its ordinary sense.",
        ),
    },
    TriageEntry {
        phrase: "challenge",
        triage: Triage::Descriptive(
            "The directional goal that opens an improvement kata; local to improvement_kata.",
        ),
    },
    TriageEntry {
        phrase: "change",
        triage: Triage::Descriptive(
            "The proposed process modification tested in a PDCA cycle; ordinary vocabulary.",
        ),
    },
    TriageEntry {
        phrase: "choice",
        triage: Triage::Descriptive(
            "A response alternative in the Hick-Hyman decision set; local to hicks_law.",
        ),
    },
    TriageEntry {
        phrase: "chunking",
        triage: Triage::Descriptive(
            "Grouping items into meaningful units to fit working-memory capacity (Miller); distinct from text_chunking.",
        ),
    },
    TriageEntry {
        phrase: "circuit breaker",
        triage: Triage::NewDerivedConcept("circuit_breaker"),
    },
    TriageEntry {
        phrase: "cognitive complexity",
        triage: Triage::Descriptive(
            "The ordered difficulty dimension of Bloom's hierarchy; defined by the parent identity.",
        ),
    },
    TriageEntry {
        phrase: "combinatorial innovation",
        triage: Triage::Descriptive(
            "Novelty from recombining existing configurations; local to adjacent_possible.",
        ),
    },
    TriageEntry {
        phrase: "comparison",
        triage: Triage::Descriptive(
            "The PICO element naming the alternative intervention or control; not pairwise comparison.",
        ),
    },
    TriageEntry {
        phrase: "compilation",
        triage: Triage::Descriptive(
            "The compile-time translation stage; ordinary CS vocabulary shared by type_erasure and zero_cost_abstraction.",
        ),
    },
    TriageEntry {
        phrase: "component dependency",
        triage: Triage::Descriptive(
            "A directed dependency edge between value-chain components; local to value_chain.",
        ),
    },
    TriageEntry {
        phrase: "component estimate",
        triage: Triage::Descriptive(
            "One factor's estimate within a Fermi decomposition; local to fermi_decomposition.",
        ),
    },
    TriageEntry {
        phrase: "composite score",
        triage: Triage::Descriptive(
            "The aggregate of marker scores at forecast or forecaster level; local to explanation_quality_marker.",
        ),
    },
    TriageEntry {
        phrase: "composite state",
        triage: Triage::Descriptive(
            "A state containing nested substates in a Harel statechart; defined by the parent.",
        ),
    },
    TriageEntry {
        phrase: "concurrency bound",
        triage: Triage::Descriptive(
            "The explicit cap on concurrent work items; local to work_in_progress_limit.",
        ),
    },
    TriageEntry {
        phrase: "confidence",
        triage: Triage::Descriptive(
            "Stated subjective probability in forecast_calibration and memory weight in cognitive_dissonance; two local senses, no single anchor.",
        ),
    },
    TriageEntry {
        phrase: "conformational ensemble",
        triage: Triage::Descriptive(
            "The population of protein conformational states whose distribution shifts on effector binding; local to allosteric_regulation.",
        ),
    },
    TriageEntry {
        phrase: "confounder",
        triage: Triage::NewDerivedConcept("confounder"),
    },
    TriageEntry {
        phrase: "consequences",
        triage: Triage::Descriptive(
            "The ADR section recording the effects of the decision; local to architecture_decision_record.",
        ),
    },
    TriageEntry {
        phrase: "constant",
        triage: Triage::Descriptive(
            "generic programming term; candidate matches are specific constants, not the magic-number sense",
        ),
    },
    TriageEntry {
        phrase: "constraint hierarchy",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "constructive witness",
        triage: Triage::Descriptive(
            "local type-theory prose for the term inhabiting a Sigma type; SUMO witness is too general",
        ),
    },
    TriageEntry {
        phrase: "content preservation",
        triage: Triage::Descriptive(
            "local prose for holding propositional content invariant during style transfer",
        ),
    },
    TriageEntry {
        phrase: "context binding",
        triage: Triage::Descriptive("local prose for binding template variables to a context map"),
    },
    TriageEntry {
        phrase: "contingent strategy",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "contradiction",
        triage: Triage::Descriptive("general logic term; no exact published match"),
    },
    TriageEntry {
        phrase: "corrigibility",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "corroboration",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "cost bound",
        triage: Triage::Descriptive("local prose for the bounded cost of oracle verification"),
    },
    TriageEntry {
        phrase: "cost of capital",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "cost of equity",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "cost of revenue",
        triage: Triage::Descriptive(
            "accounting line item in the gross-margin identity; no exact published match",
        ),
    },
    TriageEntry {
        phrase: "counterexample",
        triage: Triage::NewDerivedConcept("counterexample"),
    },
    TriageEntry {
        phrase: "current condition",
        triage: Triage::NewDerivedConcept("current_condition"),
    },
    TriageEntry {
        phrase: "customer closeness",
        triage: Triage::Descriptive(
            "Simon's descriptive phrase for close customer relationships; candidate customer senses are generic",
        ),
    },
    TriageEntry {
        phrase: "days inventory outstanding",
        triage: Triage::Descriptive(
            "standard working-capital metric; local component of the cash-conversion-cycle identity",
        ),
    },
    TriageEntry {
        phrase: "days payables outstanding",
        triage: Triage::Descriptive(
            "standard working-capital metric; local component of the cash-conversion-cycle identity",
        ),
    },
    TriageEntry {
        phrase: "days sales outstanding",
        triage: Triage::Descriptive(
            "standard working-capital metric; local component of the cash-conversion-cycle identity",
        ),
    },
    TriageEntry {
        phrase: "de facto standard",
        triage: Triage::Descriptive(
            "local prose for a market-established standard; published Standard is the generic ratified-standard sense",
        ),
    },
    TriageEntry {
        phrase: "decision relevance",
        triage: Triage::Descriptive(
            "local audit prose for the capacity to influence user decisions",
        ),
    },
    TriageEntry {
        phrase: "decision time",
        triage: Triage::Descriptive(
            "generic psychophysical variable in Hick's law; candidate time senses are unrelated",
        ),
    },
    TriageEntry {
        phrase: "declarative fact",
        triage: Triage::Descriptive(
            "local prose for an unqualified factual assertion in epistemic-modality classification",
        ),
    },
    TriageEntry {
        phrase: "defect category",
        triage: Triage::Descriptive("local prose for a class of defects in Beizer's taxonomy"),
    },
    TriageEntry {
        phrase: "defect detection",
        triage: Triage::Descriptive("local prose for the inspection phase that finds defects"),
    },
    TriageEntry {
        phrase: "degradation",
        triage: Triage::Descriptive(
            "general term; candidates are domain-specific (image, coastal, forest, soil), not the maintenance sense",
        ),
    },
    TriageEntry {
        phrase: "demonstrated capability",
        triage: Triage::Descriptive(
            "local prose for fundamentals-demonstrated capability in the expectations gap",
        ),
    },
    TriageEntry {
        phrase: "denotation",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "descriptive assertion",
        triage: Triage::Descriptive("local prose for an IS statement in the is-ought distinction"),
    },
    TriageEntry {
        phrase: "design authority",
        triage: Triage::Descriptive("local prose for the role a cited reference model plays"),
    },
    TriageEntry {
        phrase: "deviation signal",
        triage: Triage::Descriptive(
            "local prose for a signal that measured state departs from expected condition",
        ),
    },
    TriageEntry {
        phrase: "difficulty",
        triage: Triage::Descriptive(
            "general goal-setting variable; SUMO matches are specific medical difficulties",
        ),
    },
    TriageEntry {
        phrase: "discriminating test",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "dispersion",
        triage: Triage::Descriptive(
            "general statistical term; CSO matches are physics-specific dispersion",
        ),
    },
    TriageEntry {
        phrase: "distal site",
        triage: Triage::Descriptive(
            "local allostery prose for a site remote from the active site; candidate site senses are unrelated",
        ),
    },
    TriageEntry {
        phrase: "disturbance",
        triage: Triage::Descriptive(
            "general cybernetics term; CSO matches are control-engineering techniques, not the Ashbyan disturbance class",
        ),
    },
    TriageEntry {
        phrase: "dividends paid",
        triage: Triage::Descriptive(
            "accounting line item in the retention identity; SUMO paid-amenity senses are unrelated",
        ),
    },
    TriageEntry {
        phrase: "driving force",
        triage: Triage::NewDerivedConcept("driving_force"),
    },
    TriageEntry {
        phrase: "driving forces",
        triage: Triage::NewDerivedConcept("driving_force"),
    },
    TriageEntry {
        phrase: "early-warning indicator",
        triage: Triage::DerivedAlias("early_warning_indicators"),
    },
    TriageEntry {
        phrase: "economic niche",
        triage: Triage::Descriptive(
            "Defined within adjacent_possible (Kauffman's niche metaphor); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "effect size",
        triage: Triage::NewDerivedConcept("effect_size"),
    },
    TriageEntry {
        phrase: "effective procedure",
        triage: Triage::Descriptive(
            "Defined within computation's identity (Turing's effective calculability); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "embedding vector",
        triage: Triage::DerivedAlias("embedding"),
    },
    TriageEntry {
        phrase: "end-to-end behavior",
        triage: Triage::Descriptive(
            "Local phrase in vertical_slice; the observable behavior a slice delivers.",
        ),
    },
    TriageEntry {
        phrase: "energy barrier",
        triage: Triage::Descriptive(
            "Defined within spin_glass's identity; single-parent physics constituent.",
        ),
    },
    TriageEntry {
        phrase: "entity cluster",
        triage: Triage::Descriptive(
            "Defined within coreference_resolution's identity (equivalence clusters); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "equity",
        triage: Triage::NewDerivedConcept("equity"),
    },
    TriageEntry {
        phrase: "ethical",
        triage: Triage::Descriptive(
            "One of FINER's five criteria; ordinary adjective, no separate anchor.",
        ),
    },
    TriageEntry {
        phrase: "event identifier",
        triage: Triage::Descriptive(
            "Generic compound in intervention_receipt; resolves via event + identifier.",
        ),
    },
    TriageEntry {
        phrase: "evolution axis",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "exemplar retrieval",
        triage: Triage::Descriptive(
            "Defined within style_transfer (retrieval-augmented in-context exemplar prompting); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "exhaustive pattern matching",
        triage: Triage::Descriptive(
            "Defined within algebraic_data_type's identity; property of sum types.",
        ),
    },
    TriageEntry {
        phrase: "expectations investing",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "expected condition",
        triage: Triage::Descriptive(
            "Local phrase in system_health_monitoring; the set-point leg of the loop.",
        ),
    },
    TriageEntry {
        phrase: "experimental unit",
        triage: Triage::Descriptive(
            "Defined within randomized_experiment's identity; single-parent DOE constituent.",
        ),
    },
    TriageEntry {
        phrase: "expertise",
        triage: Triage::Descriptive(
            "Ordinary noun in metacognition; Dunning's sense carried by the parent.",
        ),
    },
    TriageEntry {
        phrase: "external feedback",
        triage: Triage::Descriptive(
            "Local phrase in metacognition; the corrective to self-assessment.",
        ),
    },
    TriageEntry {
        phrase: "failure mode",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "falsifier",
        triage: Triage::NewDerivedConcept("falsifier"),
    },
    TriageEntry {
        phrase: "feasible",
        triage: Triage::Descriptive(
            "One of FINER's five criteria; ordinary adjective, no separate anchor.",
        ),
    },
    TriageEntry {
        phrase: "finite steps",
        triage: Triage::Descriptive(
            "Local phrase in computation; the finiteness condition on procedures.",
        ),
    },
    TriageEntry {
        phrase: "fixed scaffold",
        triage: Triage::Descriptive(
            "Local phrase in template; the fixed portion of a parameterized form.",
        ),
    },
    TriageEntry {
        phrase: "focal question",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "forecast",
        triage: Triage::NewDerivedConcept("forecast"),
    },
    TriageEntry {
        phrase: "forecast rationale",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "formation rule",
        triage: Triage::Descriptive(
            "Defined within syntax's identity (rules determining well-formedness); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "free cash flow",
        triage: Triage::NewDerivedConcept("free_cash_flow"),
    },
    TriageEntry {
        phrase: "free_cash_flow",
        triage: Triage::NewDerivedConcept("free_cash_flow"),
    },
    TriageEntry {
        phrase: "frozen specification",
        triage: Triage::Descriptive(
            "Project phrase in expectation; the spec_digest discipline carried by goal/criterion.",
        ),
    },
    TriageEntry {
        phrase: "frustration",
        triage: Triage::Descriptive(
            "Defined within spin_glass (competing constraints prevent simultaneous satisfaction); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "future requests",
        triage: Triage::Descriptive("Local prose in cache's identity."),
    },
    TriageEntry {
        phrase: "generated input",
        triage: Triage::Descriptive(
            "Local prose in property_based_testing; QuickCheck-generated cases.",
        ),
    },
    TriageEntry {
        phrase: "global market share",
        triage: Triage::Descriptive(
            "Local prose in hidden_champion; Simon's world-market leadership criterion.",
        ),
    },
    TriageEntry {
        phrase: "goal misgeneralization",
        triage: Triage::NewDerivedConcept("goal_misgeneralization"),
    },
    TriageEntry {
        phrase: "guard condition",
        triage: Triage::Descriptive(
            "Defined within state_diagram (Harel's guarded transitions); single-parent constituent.",
        ),
    },
    TriageEntry {
        phrase: "headroom",
        triage: Triage::NewDerivedConcept("headroom"),
    },
    TriageEntry {
        phrase: "heuristic",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "highlight",
        triage: Triage::Descriptive(
            "local constituent of transcript_linked_media; generic Reduct UI action, no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "horizon",
        triage: Triage::Descriptive(
            "local constituent of finite_game; generic temporal boundary, no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "horizon model",
        triage: Triage::Descriptive(
            "MAIA-specific listening-template component; candidate model topics are token overlap only",
        ),
    },
    TriageEntry {
        phrase: "how-to guide",
        triage: Triage::Descriptive(
            "Diataxis quadrant named by parent diataxis; no exact ontology label (Guide is broader)",
        ),
    },
    TriageEntry {
        phrase: "human closure",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "human review",
        triage: Triage::Descriptive(
            "generic lifecycle step in hypothesis_testing; Review/Human candidates are not the compound concept",
        ),
    },
    TriageEntry {
        phrase: "hypergrowth",
        triage: Triage::Descriptive(
            "Gorilla Game market-phase constituent; covered by parent gorilla_game authority",
        ),
    },
    TriageEntry {
        phrase: "idea",
        triage: Triage::Descriptive(
            "generic constituent of plussing; OMC hasIdea/isIdeaFor are properties, not an Idea concept",
        ),
    },
    TriageEntry {
        phrase: "identification",
        triage: Triage::Descriptive(
            "experimental-design sense is causal identification; DPV Deidentification and CSO compounds are different senses",
        ),
    },
    TriageEntry {
        phrase: "implementation complexity",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "implementation rubric",
        triage: Triage::Descriptive(
            "local rubric-kind constituent; derived rubric is the container, not a synonym",
        ),
    },
    TriageEntry {
        phrase: "implied expectation",
        triage: Triage::Descriptive(
            "price-implied constituent of expectations_gap; distinct from contract-law derived expectation",
        ),
    },
    TriageEntry {
        phrase: "increment",
        triage: Triage::Descriptive(
            "Scrum Guide constituent of definition_of_done; no exact ontology anchor",
        ),
    },
    TriageEntry {
        phrase: "incremental migration",
        triage: Triage::Descriptive(
            "local strangler_fig_pattern constituent; database_migration is unrelated",
        ),
    },
    TriageEntry {
        phrase: "independence",
        triage: Triage::Descriptive(
            "INVEST criterion constituent; SUMO Independence places/dates are unrelated",
        ),
    },
    TriageEntry {
        phrase: "inflow",
        triage: Triage::Descriptive(
            "local conservation_of_energy flow constituent; no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "information",
        triage: Triage::Descriptive(
            "generic experimental_design constituent; E73 Information Object and CSO compounds are narrower",
        ),
    },
    TriageEntry {
        phrase: "inlining",
        triage: Triage::Descriptive(
            "compiler-technique constituent of zero_cost_abstraction; no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "inner product",
        triage: Triage::Descriptive(
            "mathematical constituent of cosine_distance; SUMO Product is unrelated",
        ),
    },
    TriageEntry {
        phrase: "input",
        triage: Triage::Descriptive(
            "generic deterministic_computation constituent; CSO input compounds are narrower",
        ),
    },
    TriageEntry {
        phrase: "input-output relation",
        triage: Triage::Descriptive(
            "local computation constituent; CSO multi-input/output topics are different senses",
        ),
    },
    TriageEntry {
        phrase: "inside view",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "intended goal",
        triage: Triage::Descriptive(
            "alignment constituent distinguishing human intent from the frozen specification; not derived goal",
        ),
    },
    TriageEntry {
        phrase: "interesting",
        triage: Triage::Descriptive(
            "FINER criterion adjective; CSO interesting rules is unrelated",
        ),
    },
    TriageEntry {
        phrase: "interface",
        triage: Triage::Descriptive(
            "generic deep_module/deletion_test constituent; CSO interface compounds are narrower senses",
        ),
    },
    TriageEntry {
        phrase: "interface simplicity",
        triage: Triage::Descriptive("local cognitive_load constituent; no exact published anchor"),
    },
    TriageEntry {
        phrase: "intervention",
        triage: Triage::Descriptive(
            "polysemous constituent across do_calculus, intervention_receipt and pico; no single anchor",
        ),
    },
    TriageEntry {
        phrase: "invariant",
        triage: Triage::Descriptive(
            "generic property_based_testing constituent; CSO invariant compounds are narrower",
        ),
    },
    TriageEntry {
        phrase: "knowledge",
        triage: Triage::Descriptive(
            "generic single_source_of_truth constituent; CSO knowledge compounds are narrower",
        ),
    },
    TriageEntry {
        phrase: "knowledge preservation",
        triage: Triage::Descriptive(
            "local catastrophic_forgetting constituent; no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "knowledge state",
        triage: Triage::Descriptive(
            "local entropy constituent; OMC/schema State are generic, not the compound",
        ),
    },
    TriageEntry {
        phrase: "law of one price",
        triage: Triage::Descriptive(
            "named principle already carried by arbitrage definition and authority; no independent reuse",
        ),
    },
    TriageEntry {
        phrase: "lead time",
        triage: Triage::Descriptive(
            "Little's Law constituent of work_in_progress_limit; other repo uses are forecast lead time",
        ),
    },
    TriageEntry {
        phrase: "learned model",
        triage: Triage::Descriptive(
            "local probabilistic_computation constituent; CSO model topics are token overlap",
        ),
    },
    TriageEntry {
        phrase: "learner",
        triage: Triage::Descriptive(
            "coaching_kata role constituent; CSO weak learner is a different sense",
        ),
    },
    TriageEntry {
        phrase: "lexicographic dominance",
        triage: Triage::Descriptive(
            "optimality_theory constituent defined by parent; CSO dominance topics are different senses",
        ),
    },
    TriageEntry {
        phrase: "linear ordering",
        triage: Triage::Descriptive(
            "mathematical constituent of topological_sort; SUMO Ordering is broader",
        ),
    },
    TriageEntry {
        phrase: "llm application",
        triage: Triage::Descriptive(
            "local owasp_llm_top_10 constituent; SUMO/schema Application are generic",
        ),
    },
    TriageEntry {
        phrase: "load-bearing assertion",
        triage: Triage::Descriptive(
            "local materiality constituent; SEPIO assertion lacks the load-bearing qualifier",
        ),
    },
    TriageEntry {
        phrase: "locality",
        triage: Triage::Descriptive(
            "General design desideratum in Ousterhout's change-amplification context; DPV/CSO candidates are geographic or projection senses.",
        ),
    },
    TriageEntry {
        phrase: "low-rank subspace",
        triage: Triage::Descriptive(
            "Mathematical descriptor of the adapter/subspace mechanism in catastrophic forgetting; no distinct published anchor.",
        ),
    },
    TriageEntry {
        phrase: "management quality",
        triage: Triage::Descriptive(
            "MAIA thesis-pillar phrase local to investment_thesis; not a published concept.",
        ),
    },
    TriageEntry {
        phrase: "market niche",
        triage: Triage::Descriptive(
            "Local phrase for the narrow market a hidden champion leads; no exact published concept.",
        ),
    },
    TriageEntry {
        phrase: "measurand",
        triage: Triage::NewDerivedConcept("measurand"),
    },
    TriageEntry {
        phrase: "metastable state",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "metric rubric",
        triage: Triage::Descriptive(
            "Rubric-kind label defined within the rubric entry; local bundle vocabulary.",
        ),
    },
    TriageEntry {
        phrase: "minimal reproduction",
        triage: Triage::Descriptive(
            "Local diagnose-loop artifact; delta_debugging already anchors the minimization concept.",
        ),
    },
    TriageEntry {
        phrase: "mitigation",
        triage: Triage::Descriptive(
            "Generic risk-treatment noun in the premortem context; no exact published concept.",
        ),
    },
    TriageEntry {
        phrase: "monomorphization",
        triage: Triage::NewDerivedConcept("monomorphization"),
    },
    TriageEntry {
        phrase: "move semantics",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "movement time",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "multiplicity 1",
        triage: Triage::Descriptive(
            "Local quantitative notation in the determinism identity; not a standalone anchor.",
        ),
    },
    TriageEntry {
        phrase: "mutant",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "mutation",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "narrative event",
        triage: Triage::PublishedSynonym("gc:G5_Narrative_Event"),
    },
    TriageEntry {
        phrase: "net income",
        triage: Triage::NewDerivedConcept("net_income"),
    },
    TriageEntry {
        phrase: "node",
        triage: Triage::Descriptive(
            "Generic graph/flow junction in the Sankey context; no exact published concept.",
        ),
    },
    TriageEntry {
        phrase: "non-destructive editing",
        triage: Triage::Descriptive(
            "Property of the EDL/transcript-linked-media model; local media-production prose.",
        ),
    },
    TriageEntry {
        phrase: "non-ergodicity",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "normative prescription",
        triage: Triage::Descriptive(
            "Humean phrase for an OUGHT statement; local to is_ought_problem.",
        ),
    },
    TriageEntry {
        phrase: "objective evidence",
        triage: Triage::NewDerivedConcept("objective_evidence"),
    },
    TriageEntry {
        phrase: "observable condition",
        triage: Triage::Descriptive("Criterion-language phrase (GAO/ISO); local to criterion."),
    },
    TriageEntry {
        phrase: "observable signal",
        triage: Triage::Descriptive(
            "Scenario-planning phrase for a leading indicator; local to early_warning_indicators.",
        ),
    },
    TriageEntry {
        phrase: "open weights",
        triage: Triage::NewDerivedConcept("open_weights"),
    },
    TriageEntry {
        phrase: "operating cash flow",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "operating income",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "operator ruling",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "optimal candidate",
        triage: Triage::Descriptive(
            "Local OT output role; optimality_theory defines the evaluation.",
        ),
    },
    TriageEntry {
        phrase: "outcome",
        triage: Triage::Descriptive(
            "General result noun; each parent (Brier/PICO/forecasting) defines its local sense.",
        ),
    },
    TriageEntry {
        phrase: "outflow",
        triage: Triage::Descriptive(
            "Generic flow-network noun in the conservation identity; local prose.",
        ),
    },
    TriageEntry {
        phrase: "parameter localization",
        triage: Triage::Descriptive(
            "Local model-editing phrase for the locate step; llm_editing defines it.",
        ),
    },
    TriageEntry {
        phrase: "parsimony",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "pattern signature",
        triage: Triage::Descriptive(
            "Local bug-taxonomy phrase for a defect's recognizable form; no published anchor.",
        ),
    },
    TriageEntry {
        phrase: "performance efficiency",
        triage: Triage::NewDerivedConcept("performance_efficiency"),
    },
    TriageEntry {
        phrase: "physical condition assessment",
        triage: Triage::Descriptive(
            "Nominalization of the IEC condition-based-maintenance definition; local to that entry.",
        ),
    },
    TriageEntry {
        phrase: "players",
        triage: Triage::Descriptive(
            "Generic game-participant noun in Carse's finite game; local prose.",
        ),
    },
    TriageEntry {
        phrase: "posterior approximation",
        triage: Triage::Descriptive(
            "Local phrase for the learned posterior in probabilistic_computation.",
        ),
    },
    TriageEntry {
        phrase: "practical significance",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "pragmatic_semantics",
        triage: Triage::Descriptive(
            "Project skill name, not a published semiotics concept; Morris/Carnap pragmatics is the published notion.",
        ),
    },
    TriageEntry {
        phrase: "precedence constraint",
        triage: Triage::Descriptive(
            "Local constituent of topological_sort; the ordering relation, not a separately anchored concept.",
        ),
    },
    TriageEntry {
        phrase: "precision",
        triage: Triage::Descriptive(
            "Statistical precision of an interval estimate in equivalence_testing; candidates are unrelated senses.",
        ),
    },
    TriageEntry {
        phrase: "present value",
        triage: Triage::NewDerivedConcept("present_value"),
    },
    TriageEntry {
        phrase: "price divergence",
        triage: Triage::Descriptive(
            "Local constituent of arbitrage; the inter-claim price gap, already defined by the parent.",
        ),
    },
    TriageEntry {
        phrase: "prior probability",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "proactive guidance",
        triage: Triage::Descriptive(
            "Local constituent of reification; describes what reified artifacts do.",
        ),
    },
    TriageEntry {
        phrase: "probabilistic estimate",
        triage: Triage::Descriptive(
            "Local constituent of epistemic_modality; a probability-qualified statement, not an estimation technique.",
        ),
    },
    TriageEntry {
        phrase: "probability assignment",
        triage: Triage::Descriptive(
            "Local constituent of calibrated_forecast; the parent already defines it.",
        ),
    },
    TriageEntry {
        phrase: "probability of failure",
        triage: Triage::Descriptive(
            "IEC 60050-192 wording inside preventive_maintenance; no bridged ontology label.",
        ),
    },
    TriageEntry {
        phrase: "production workflow",
        triage: Triage::Descriptive(
            "Local constituent of media_creation_ontology; generic OMC prose.",
        ),
    },
    TriageEntry {
        phrase: "prompt",
        triage: Triage::NewDerivedConcept("prompt"),
    },
    TriageEntry {
        phrase: "proof",
        triage: Triage::Descriptive(
            "Generic logic term; the project's load-bearing proof concepts are already anchored.",
        ),
    },
    TriageEntry {
        phrase: "proof term",
        triage: Triage::NewDerivedConcept("proof_term"),
    },
    TriageEntry {
        phrase: "prospective commitment",
        triage: Triage::Descriptive(
            "Local constituent of expectation; distinct from the bilateral derived commitment.",
        ),
    },
    TriageEntry {
        phrase: "published model",
        triage: Triage::Descriptive(
            "Local constituent of reference_model; the parent already defines it.",
        ),
    },
    TriageEntry {
        phrase: "pull signal",
        triage: Triage::Descriptive(
            "Local constituent of kanban; the downstream pull is defined by the parent.",
        ),
    },
    TriageEntry {
        phrase: "quality criterion",
        triage: Triage::DerivedAlias("criterion"),
    },
    TriageEntry {
        phrase: "quality measure",
        triage: Triage::Descriptive(
            "Local constituent of definition_of_done; Scrum wording, no independent reuse.",
        ),
    },
    TriageEntry {
        phrase: "reconciliation",
        triage: Triage::Descriptive(
            "Local constituent of cognitive_dissonance; dissonance-reduction prose.",
        ),
    },
    TriageEntry {
        phrase: "recovery",
        triage: Triage::Descriptive(
            "Local constituent of observed_recovery; the parent already anchors the concept.",
        ),
    },
    TriageEntry {
        phrase: "recursion",
        triage: Triage::Descriptive(
            "Local constituent of viable_system_model; generic term, no project-wide reuse.",
        ),
    },
    TriageEntry {
        phrase: "referring expression",
        triage: Triage::Descriptive(
            "Technical term inside coreference_resolution; no independent reuse beyond that entry.",
        ),
    },
    TriageEntry {
        phrase: "reflection",
        triage: Triage::Descriptive(
            "GEPA's trajectory reflection inside reflective_prompt_evolution; local to that entry.",
        ),
    },
    TriageEntry {
        phrase: "regression test",
        triage: Triage::NewDerivedConcept("regression_test"),
    },
    TriageEntry {
        phrase: "regulator",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "relationship",
        triage: Triage::Descriptive(
            "Local constituent of entity_relationship_diagram; generic ER prose.",
        ),
    },
    TriageEntry {
        phrase: "relevant",
        triage: Triage::Descriptive(
            "FINER criterion adjective; local constituent of finer_criteria.",
        ),
    },
    TriageEntry {
        phrase: "repetition",
        triage: Triage::Descriptive(
            "Local constituent of run_length_encoding; generic compression prose.",
        ),
    },
    TriageEntry {
        phrase: "replaceability",
        triage: Triage::Descriptive(
            "ISO/IEC 25010 sub-characteristic inside portability; no independent reuse.",
        ),
    },
    TriageEntry {
        phrase: "reporting",
        triage: Triage::Descriptive("Local constituent of test_harness; generic harness prose."),
    },
    TriageEntry {
        phrase: "representation",
        triage: Triage::Descriptive(
            "Local constituent of single_source_of_truth; generic DRY prose.",
        ),
    },
    TriageEntry {
        phrase: "reproducibility",
        triage: Triage::Descriptive(
            "Local constituent of experimental_design; no exact published anchor among candidates.",
        ),
    },
    TriageEntry {
        phrase: "reputation",
        triage: Triage::Descriptive(
            "Local constituent of repeated_game; no independent reuse beyond that entry.",
        ),
    },
    TriageEntry {
        phrase: "requirement coverage",
        triage: Triage::Descriptive(
            "Local constituent of test_suite_reduction; no independent reuse beyond that entry.",
        ),
    },
    TriageEntry {
        phrase: "research hypothesis",
        triage: Triage::Descriptive(
            "Local constituent of null_hypothesis; H1 wording, no independent reuse.",
        ),
    },
    TriageEntry {
        phrase: "resolved outcome",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "responsiveness",
        triage: Triage::Descriptive("Local constituent of frame_budget; generic systems prose."),
    },
    TriageEntry {
        phrase: "retired instructions",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "revenue recognition",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "rework",
        triage: Triage::Descriptive("local Fagan inspection phase; generic lifecycle constituent"),
    },
    TriageEntry {
        phrase: "risk free rate",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "rules",
        triage: Triage::Descriptive("generic finite_game component; no independent anchor"),
    },
    TriageEntry {
        phrase: "running variable",
        triage: Triage::NewDerivedConcept("running_variable"),
    },
    TriageEntry {
        phrase: "sealed evaluation",
        triage: Triage::Descriptive(
            "local nominalization of evaluation under sealed_eval_contract",
        ),
    },
    TriageEntry {
        phrase: "security risk",
        triage: Triage::Descriptive("generic OWASP head noun; no exact published concept"),
    },
    TriageEntry {
        phrase: "self-assessment",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "self-improvement",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "sensitivity analysis",
        triage: Triage::NewDerivedConcept("sensitivity_analysis"),
    },
    TriageEntry {
        phrase: "set point",
        triage: Triage::NewDerivedConcept("set_point"),
    },
    TriageEntry {
        phrase: "setting",
        triage: Triage::PublishedSynonym("gc:G12_Setting"),
    },
    TriageEntry {
        phrase: "source passage",
        triage: Triage::Descriptive("compositional RAG constituent; not a named concept"),
    },
    TriageEntry {
        phrase: "specification gaming",
        triage: Triage::NewDerivedConcept("specification_gaming"),
    },
    TriageEntry {
        phrase: "specificity",
        triage: Triage::Descriptive(
            "generic goal-setting dimension; bare word is not a standalone anchor",
        ),
    },
    TriageEntry {
        phrase: "stage game",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "stands in for",
        triage: Triage::Descriptive("local provenance relation in reference_model/zk-ref-open"),
    },
    TriageEntry {
        phrase: "state acquisition",
        triage: Triage::Descriptive("compositional system_health_monitoring constituent"),
    },
    TriageEntry {
        phrase: "stopping rule",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "stored data",
        triage: Triage::Descriptive(
            "generic cache constituent; SUMO dataStored is a binary relation, not an exact noun match",
        ),
    },
    TriageEntry {
        phrase: "strategic checkpoint",
        triage: Triage::Descriptive(
            "local MAIA listening constituent; template retired 2026-10-18",
        ),
    },
    TriageEntry {
        phrase: "strategy",
        triage: Triage::Descriptive(
            "polysemous game-theory constituent; bare word not safely anchorable",
        ),
    },
    TriageEntry {
        phrase: "stylistic distance",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "sub-question",
        triage: Triage::Descriptive("compositional fermi_decomposition constituent"),
    },
    TriageEntry {
        phrase: "subjunctive hypothesis",
        triage: Triage::Descriptive(
            "local epistemic_modality category label; not hypothesis_testing or null_hypothesis",
        ),
    },
    TriageEntry {
        phrase: "substitution slot",
        triage: Triage::Descriptive("local template constituent"),
    },
    TriageEntry {
        phrase: "substring verification",
        triage: Triage::Descriptive("local RAG verification phrase; not a named concept"),
    },
    TriageEntry {
        phrase: "subword tokenization",
        triage: Triage::NewDerivedConcept("subword_tokenization"),
    },
    TriageEntry {
        phrase: "sum type",
        triage: Triage::NewDerivedConcept("sum_type"),
    },
    TriageEntry {
        phrase: "supersedes",
        triage: Triage::Descriptive("local goal-system succession field; not a published relation"),
    },
    TriageEntry {
        phrase: "surface predicate",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "surgical change",
        triage: Triage::Descriptive(
            "local coding-guidelines principle; not a domain ontology concept",
        ),
    },
    TriageEntry {
        phrase: "synthesis",
        triage: Triage::Descriptive("generic noun across bloom_taxonomy and socratic_method"),
    },
    TriageEntry {
        phrase: "system boundary",
        triage: Triage::Descriptive("generic test_double constituent"),
    },
    TriageEntry {
        phrase: "system model",
        triage: Triage::Descriptive(
            "generic good_regulator_theorem constituent; not viable_system_model",
        ),
    },
    TriageEntry {
        phrase: "tangent suppression",
        triage: Triage::Descriptive("local adhd-mode/executive_function rule"),
    },
    TriageEntry {
        phrase: "target condition",
        triage: Triage::NewDerivedConcept("target_condition"),
    },
    TriageEntry {
        phrase: "target width",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "terminal value",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "test",
        triage: Triage::Descriptive(
            "Generic test_harness constituent for an automated check; candidates are specific test types, not the bare concept.",
        ),
    },
    TriageEntry {
        phrase: "theme",
        triage: Triage::Descriptive(
            "A phase constituent of thematic_analysis; the common word stays coarse deliberately — the method and its phase vocabulary are carried by the derived entry, not by the bare word.",
        ),
    },
    TriageEntry {
        phrase: "threshold",
        triage: Triage::Descriptive(
            "Generic cutoff with distinct local senses in algedonic_signal and regression_discontinuity_design.",
        ),
    },
    TriageEntry {
        phrase: "throughput",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "time behaviour",
        triage: Triage::NewDerivedConcept("time_behaviour"),
    },
    TriageEntry {
        phrase: "time limit",
        triage: Triage::Descriptive(
            "Ordinary goal-setting phrase from the Locke & Latham definition; candidate time senses are unrelated.",
        ),
    },
    TriageEntry {
        phrase: "token",
        triage: Triage::Descriptive(
            "Polysemous bare noun; in context_window it is the NLP text unit defined by tokenization, not authentication_credential's secret token.",
        ),
    },
    TriageEntry {
        phrase: "total assets",
        triage: Triage::NewDerivedConcept("total_assets"),
    },
    TriageEntry {
        phrase: "training distribution",
        triage: Triage::Descriptive(
            "Local probabilistic_computation constituent; candidates are generic distribution topics or derived training, not the compound concept.",
        ),
    },
    TriageEntry {
        phrase: "trajectory",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "transaction cost",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "transcript correction",
        triage: Triage::Descriptive(
            "Local Reduct operation in transcript_linked_media; the correction layer over an immutable word-aligned transcript.",
        ),
    },
    TriageEntry {
        phrase: "transition function",
        triage: Triage::Descriptive(
            "Defined within determinism's identity as the successor-state function; single-parent formal constituent.",
        ),
    },
    TriageEntry {
        phrase: "treatment",
        triage: Triage::Descriptive(
            "Defined within randomized_experiment's identity; single-parent DOE constituent.",
        ),
    },
    TriageEntry {
        phrase: "treatment effect",
        triage: Triage::NewDerivedConcept("treatment_effect"),
    },
    TriageEntry {
        phrase: "trigger span",
        triage: Triage::Descriptive(
            "Local structured-extraction field for the relation-trigger offsets; not a published concept.",
        ),
    },
    TriageEntry {
        phrase: "truth conditions",
        triage: Triage::NewDerivedConcept("truth_conditions"),
    },
    TriageEntry {
        phrase: "tutorial",
        triage: Triage::Descriptive(
            "Diataxis quadrant named by parent diataxis; SUMO TutorialCategory is not the learning-oriented Diataxis sense.",
        ),
    },
    TriageEntry {
        phrase: "uncertainty",
        triage: Triage::Descriptive(
            "Generic scenario-planning dimension; candidates are specific uncertainty types, not the bare concept.",
        ),
    },
    TriageEntry {
        phrase: "universal quantification",
        triage: Triage::Descriptive(
            "standard logic concept; no exact published anchor in configured sources, local dependent_type constituent prose",
        ),
    },
    TriageEntry {
        phrase: "user need",
        triage: Triage::NewDerivedConcept("user_need"),
    },
    TriageEntry {
        phrase: "value model",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "verbatim evidence",
        triage: Triage::Descriptive(
            "local MAIA/code-review prose for a source-exact quotation, not a published term",
        ),
    },
    TriageEntry {
        phrase: "verification seam",
        triage: Triage::Descriptive(
            "local vertical-slice prose for where end-to-end behavior is checked, not a published term",
        ),
    },
    TriageEntry {
        phrase: "verification-cost frontier",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "veto threshold",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "voice signature",
        triage: Triage::Descriptive(
            "local style_transfer prose for an exemplar voice's stylistic signature, not a published term",
        ),
    },
    TriageEntry {
        phrase: "wall-clock time",
        triage: Triage::Descriptive(
            "standard elapsed-real-time measurement term; local performance prose, no project anchor needed",
        ),
    },
    TriageEntry {
        phrase: "weight perturbation",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "weighted sum",
        triage: Triage::Descriptive(
            "Single-use domain phrase; left descriptive pending evidence of reuse.",
        ),
    },
    TriageEntry {
        phrase: "well-formedness",
        triage: Triage::Descriptive(
            "standard formal-language property; local syntax constituent prose, no exact published anchor",
        ),
    },
    TriageEntry {
        phrase: "winning",
        triage: Triage::Descriptive("local finite_game prose for the purpose of play, not a term"),
    },
    TriageEntry {
        phrase: "word tokenization",
        triage: Triage::NewDerivedConcept("word_tokenization"),
    },
    TriageEntry {
        phrase: "word-aligned transcript",
        triage: Triage::NewDerivedConcept("word_aligned_transcript"),
    },
    TriageEntry {
        phrase: "word-range selection",
        triage: Triage::Descriptive(
            "local edit_decision_list prose for selecting transcript word ranges, not a published term",
        ),
    },
    TriageEntry {
        phrase: "workflow state",
        triage: Triage::NewDerivedConcept("workflow_state"),
    },
    TriageEntry {
        phrase: "zero runtime overhead",
        triage: Triage::NewDerivedConcept("zero_runtime_overhead"),
    },
];

/// Look up a constituent phrase in the triage.
pub fn lookup(phrase: &str) -> Option<&'static TriageEntry> {
    CONSTITUENT_TRIAGE
        .iter()
        .find(|entry| entry.phrase == phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::derived::{self, DERIVED_CONCEPTS};
    use crate::published;
    use crate::term_resolution::resolve_term;

    /// The global constituent-integrity gate: a constituent may be coarse
    /// only when it is explicitly classified as descriptive prose. A phrase
    /// classified as a synonym, alias, or new derived concept must actually
    /// resolve above the upper fallback; an unclassified coarse constituent fails.
    #[test]
    fn every_coarse_constituent_is_explicitly_descriptive() {
        let mut failures = Vec::new();
        for concept in DERIVED_CONCEPTS {
            for constituent in concept.constituents {
                if resolve_term(constituent).match_type != crate::published::MatchType::UpperFallback {
                    continue;
                }
                match lookup(constituent) {
                    Some(TriageEntry {
                        triage: Triage::Descriptive(_),
                        ..
                    }) => {}
                    Some(entry) => failures.push(format!(
                        "{} constituent {constituent:?} is triaged as {:?} but still resolves to core",
                        concept.term, entry.triage
                    )),
                    None => failures.push(format!(
                        "{} constituent {constituent:?} is coarse and has no triage entry",
                        concept.term
                    )),
                }
            }
        }
        assert!(
            failures.is_empty(),
            "constituent-integrity gate failed:\n{}",
            failures.join("\n")
        );
    }

    /// The descriptive allowlist is not a dumping ground: every entry must
    /// still be used by a derived concept and must still be coarse. A phrase
    /// that gains an anchor must be removed from the descriptive set.
    #[test]
    fn descriptive_entries_are_used_and_still_coarse() {
        let mut failures = Vec::new();
        for entry in CONSTITUENT_TRIAGE {
            let Triage::Descriptive(rationale) = entry.triage else {
                continue;
            };
            assert!(!rationale.is_empty(), "{} has no rationale", entry.phrase);
            if !DERIVED_CONCEPTS
                .iter()
                .any(|concept| concept.constituents.contains(&entry.phrase))
            {
                failures.push(format!(
                    "{} is no longer used as a constituent",
                    entry.phrase
                ));
            }
            if resolve_term(entry.phrase).match_type != crate::published::MatchType::UpperFallback {
                failures.push(format!(
                    "{} is descriptive but now resolves above the upper fallback; remove its triage entry",
                    entry.phrase
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "stale descriptive triage entries:\n{}",
            failures.join("\n")
        );
    }

    /// Every non-descriptive triage target must resolve above the upper fallback, and the
    /// triage table must not contain duplicate phrases.
    #[test]
    fn triage_targets_resolve_and_phrases_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for entry in CONSTITUENT_TRIAGE {
            assert!(
                seen.insert(entry.phrase),
                "duplicate triage phrase: {}",
                entry.phrase
            );
            match entry.triage {
                Triage::Descriptive(_) => {}
                Triage::PublishedSynonym(target) => {
                    assert!(
                        published::get(target).is_some(),
                        "{} names unpublished concept {target}",
                        entry.phrase
                    );
                }
                Triage::DerivedAlias(target) => {
                    assert!(
                        derived::resolve_derived(target).is_some(),
                        "{} names unknown derived alias target {target}",
                        entry.phrase
                    );
                }
                Triage::NewDerivedConcept(target) => {
                    assert!(
                        derived::resolve_derived(target).is_some(),
                        "{} names missing derived concept {target}",
                        entry.phrase
                    );
                }
            }
        }
        assert_eq!(CONSTITUENT_TRIAGE.len(), 310);
    }
}
