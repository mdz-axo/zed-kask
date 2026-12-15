---
title: "AI Alliance: principles, projects, and transfer to zed-kask"
audience: [developers, architects, researchers, agents]
last_updated: 2026-12-14
version: "1.0.0"
status: "Active"
domain: "Co-research"
mds_categories: [trust, lifecycle]
research_run: "f46c5f1b5c9ad8a6"
baseline_commit: "bb74e7a749ce2a7b1195bf8757c16e5d33551100"
---

# AI Alliance: principles, projects, and transfer to zed-kask

**Research date:** 2026-12-14  
**Research ledger:** `f46c5f1b5c9ad8a6`, closed `completed`  
**Method:** read-only inspection; no repositories changed, dependencies installed, tests/builds run, models executed, or software efficacy inferred from CI configuration.

**Evidence labels:** **[F]** sourced fact · **[I]** inference/assessment · **[R]** recommendation · **[U]** unknown or unresolved.

All external sources were accessed on **2026-12-14**. Local citations refer to the pinned inspection commit `bb74e7a749ce2a7b1195bf8757c16e5d33551100` unless stated otherwise.

---

## 1. Executive summary

1. **[F] The Alliance has real governance machinery, but not a demonstrated end-to-end conduct-enforcement record.** It publishes decision rights for boards, committees, project leaders, and three project classes; contributor/IP requirements; reporting channels; privacy obligations; and a four-step sanction ladder. It does **not**, in the inspected public surface, publish enforcement deadlines, appeal/recusal rules, transparency reports, or decided cases. A committee membership link and an organization-level CoC link returned 404. **Confidence: high on published provisions; low on operational effectiveness.** ([Governance](https://thealliance.ai/governance); [Code of Conduct](https://thealliance.ai/hubfs/AI_Alliance_March2026/pdf/ai-alliance-code-of-conduct.pdf?hsLang=en); [committee process](https://github.com/The-AI-Alliance/community/blob/51abbe8342eb096ac78a7fa527fb76dd54dcbe1e/CODE_OF_CONDUCT_COMMITTEE.md))

2. **[I] Milestone Zero supports “cross-sovereign coordination produced these artifacts,” not the stronger “a single organization could not have produced them.”** The evidence shows autonomous sites, local data, heterogeneous compute, and complementary contributions. It does not include a single-organization counterfactual, equivalent rented-compute baseline, or independent artifact-level replication. The defensible uniqueness is shared ownership/governance across jurisdictions—not proof that the computation was technically impossible for one organization. **Confidence: high on outputs; low on the title-level impossibility claim.** ([M0 report](https://thealliance.ai/blog/milestone-zero-the-findings-a-single-organization-could-not-have-produced); [technical write-up](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/))

3. **[F] “Open” must be assessed artifact by artifact.** The Alliance’s 2025 practical baseline requires permissive weights, inference code, and a model card; fuller training data, training pipelines, checkpoints, and evaluations are encouraged as open science rather than required. OSI OSAID 1.0 instead requires detailed **Data Information**, complete training/inference **Code**, and **Parameters**, under OSI-approved terms. OSAID does not simply demand publication of every raw dataset, but its preferred-form requirements are substantially stronger than the Alliance baseline. **Confidence: high.** ([Alliance baseline](https://thealliance.ai/blog/defining-open-source-ai-the-road-ahead); [OSAID 1.0](https://opensource.org/ai/open-source-ai-definition))

4. **[F] Tapestry’s most transferable mechanism is its contribution/maturity process, not its federated-training infrastructure.** `contrib/` explicitly separates `Speculative`, `Candidate`, and `Promoted` work, states that merging means “accepted for consideration,” and requires licensing, data-clearance, security, and reviewer guidance. The implemented consortium package is a tiny-model PoC with N+1 artifacts, contribution floors, influence caps, and merge strategies. It expressly disclaims frontier-scale training, formal privacy, and production governance. **Confidence: high.** ([contribution process](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/contrib/README.md); [consortium PoC](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/src/tapestry/training/consortium/README.md))

5. **[F] No public Tapestry-trained model was located.** The inspected repository/release surfaces did not yield released Tapestry weights, and the official `aialliance` Hugging Face organization displayed **0 models, 19 datasets, and 4 Spaces**. That organization is official: it cross-links the Alliance site and `The-AI-Alliance` GitHub. Dataset presence is not proof that every listed dataset or underlying work is openly licensed. **Confidence: high for inspected surfaces; unknown elsewhere.** ([Hugging Face organization](https://huggingface.co/aialliance))

6. **[I] zed-kask already exceeds the Alliance examples in several human-authority and fail-closed mechanisms.** Native `ActionChoice` values—not model-supplied fields—create goal-closure decisions; rubric authority distinguishes deterministic, pinned-AI, and named-human checks; delegation intersects parent grants with child narrowing and fails closed; and research verification distinguishes server-recorded from agent-declared sources. These are stronger mechanisms than a governance document alone. **Confidence: high at the pinned local commit; revalidation is needed because `HEAD` advanced during the research.** (`crates/agent/src/tools/goal_tools.rs:46-48,219-267`; `kask/crates/hkask-rubric/src/types.rs:12-20`; `kask/crates/kask_bridge/src/delegation_grants.rs:91-121`; `kask/mcp-servers/hkask-mcp-research/src/research/runs.rs:394-395,468-484`)

7. **[F] zed-kask’s own openness surface is not yet internally clean.** The README describes primarily GPL-3.0-or-later with Apache components; the workspace declares MIT for inheriting crates; sampled hKask crate directories contain `LICENSE-GPL`; no `LICENSE-MIT` was found. This is not evidence of closed source, but it prevents a simple, artifact-complete openness claim. Provider intent also diverges from implementation: closed direct gateways are removed and default/recommended models forbidden, while compatible and hosted routes remain reachable. **Confidence: high; legal interpretation remains for the operator.** (`README.md:309`; `Cargo.toml:337`; `crates/agent/LICENSE-GPL`; `crates/language_models/src/language_models.rs:322-324,630-684`; `kask/docs/architecture/core/magna-carta.md:210`)

8. **[I] LeCun is a useful but qualified exemplar.** His documented Alliance role is Chief Science Advisor; his AMI role and AMI’s open-publication/open-source statements are separate. His 2024 first-person case for open platforms rests on cultural diversity, democracy, and distributed participation. His confidence that “good AI” can outpace misuse is a personal position, not evidence of a safety mechanism, and his use of “open source” must not be treated as OSAID certification of Llama, AMI, or the Alliance. **Confidence: high on roles/statements; medium on transfer.** ([Alliance leadership](https://thealliance.ai/about/leadership); [TIME, 2024-02-13](https://time.com/6694432/yann-lecun-meta-ai-interview/); [AMI Labs](https://amilabs.xyz/))

9. **[R] The best transfer is a small governance/evidence layer, not a consortium.** Adopt staged contribution maturity, an artifact-specific openness passport, M0-style evidence bundles with negative results, and stricter external-tool pinning. Avoid importing Tapestry-scale federated training, “local data therefore private,” survey-only cultural-alignment claims, or unpinned agent toolchains. Every recommendation below is a reversible proposal; none has been implemented.

---

## 2. Evidence register and limitations

### 2.1 zed-kask baseline and tree drift

| Item | Evidence |
|---|---|
| Initial pinned baseline | `bb74e7a749ce2a7b1195bf8757c16e5d33551100`, commit date `2026-12-14T10:30:22-08:00`, branch `main` |
| Baseline sources | `.rules`, `AGENTS.md`, `DIVERGENCE.md`, `kask/docs/architecture/core/co-research-environment.md`, `kask/docs/architecture/core/magnifica-humanitas.md`, `kask/docs/architecture/core/magna-carta.md`, relevant code, manifests, licenses, CI |
| Final read-only check | `HEAD` had advanced to `3bb5a4822be44de0d54d5aa9ed2d97d2f36b4970`, dated `2026-12-14T10:59:56-08:00` |
| Concurrent worktree state | Final status showed 18 modified paths and two untracked delegation files, including `crates/agent/src/tools.rs`, delegation runtime/boundary work, skills, templates, and `kask/docs/DIAGRAMS_INDEX.md` |
| Attribution | This research made none of those changes. They are treated as concurrent/pre-existing work, not inspected as part of the pinned baseline |
| Consequence | Local conclusions are pinned to `bb74e7a`; they must be rechecked against the new `HEAD` before implementation |

The charter’s standing test is whether a change deepens the human’s “seat at the bench” or automates the human out of it (`kask/docs/architecture/core/co-research-environment.md:17,39,77,89`). The human holds question, judgment, and veto; agents hold instruments, methods, and memory.

Two local source conflicts remain visible:

- `.rules:18-20` says no agent-authored Python; `DIVERGENCE.md:160` records an operator-authorized Python eval-harness exception on 2026-12-14. Alliance Python code below is therefore **external evidence only**, not a template to copy into zed-kask without another ruling.
- `magna-carta.md:210` describes user-configured Anthropic/OpenAI/Google-style providers generally, while `crates/language_models/src/language_models.rs:630-684` specifically forbids direct Anthropic, OpenAI, Google, Vercel AI Gateway, and xAI gateway registration and default/recommended model nominations. The implementation is narrower than the older prose in some respects, but compatible/hosted routes mean “open-only inference” is not uniformly enforced.

### 2.2 Principal external evidence and versions

| Evidence | Date/version inspected | What it supports |
|---|---|---|
| [AI Alliance homepage](https://thealliance.ai/) and [Meta launch](https://ai.meta.com/blog/ai-alliance/) | Launch 2023-12-04/05; current dual-entity page | Identity, mission, IBM/Meta launch and 50+ founding organizations |
| [Code of Conduct PDF](https://thealliance.ai/hubfs/AI_Alliance_March2026/pdf/ai-alliance-code-of-conduct.pdf?hsLang=en) | March 2026 URL/document set | Pledge, standards, scope, stewards, reporting, privacy, four sanctions |
| [Program Governance](https://thealliance.ai/governance) | Current undated page | Project classes, decision rights, licensing, DCO, remedies |
| [Community governance files](https://github.com/The-AI-Alliance/community/tree/51abbe8342eb096ac78a7fa527fb76dd54dcbe1e) | `51abbe8342eb096ac78a7fa527fb76dd54dcbe1e` | CoC adoption pointer, committee reporting, contribution route |
| [M0 public report](https://thealliance.ai/blog/milestone-zero-the-findings-a-single-organization-could-not-have-produced) | Published 2026-09-10; M0 completed 2026-09-01 | Participants, PoCs, results, negative findings |
| [M0 technical report](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/) and [BharatGen–Monash PDF](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/BharatGen_Monash_M0_Report.pdf) | Reporting date 2026-09-02 | Methods, configurations, logs/evidence limitations |
| Tapestry | [`4eba030011ba3df3b5620c83a2bb115ac3780fa7`](https://github.com/The-AI-Alliance/tapestry/tree/4eba030011ba3df3b5620c83a2bb115ac3780fa7); pushed 2026-12-13; package `0.2.0-alpha`; release `V0.1.0-M0`, 2026-09-09 | Code/modules, governance, contribution, security, maturity |
| Open Agent Hub | [`5d449fbee267c8f386b7012fbf16ed480990cc04`](https://github.com/The-AI-Alliance/open-agent-hub/tree/5d449fbee267c8f386b7012fbf16ed480990cc04); pushed 2026-10-27 | Jekyll catalog architecture and site configuration |
| Academic Resources for AI | [`47f8e0252f15b3cb97e68a6065e17781c7739603`](https://github.com/The-AI-Alliance/academic-resources-for-AI/tree/47f8e0252f15b3cb97e68a6065e17781c7739603); pushed 2026-11-17 | Education/research catalog and rights warning |
| AI Application Testing | [`1699dc4f1ecd1ccbf9e2486ee5a702db13fc341f`](https://github.com/The-AI-Alliance/ai-application-testing/tree/1699dc4f1ecd1ccbf9e2486ee5a702db13fc341f); pushed 2026-11-17; `0.5.0`; latest release `V0.4.1`, 2026-04-08 | Unit benchmarks, LLM-judge caveats, CI scope |
| Deep Research Agent | [`296c5bf8f4c2f97b873c134b49608819e3ca6273`](https://github.com/The-AI-Alliance/deep-research-agent-for-applications/tree/296c5bf8f4c2f97b873c134b49608819e3ca6273); pushed 2026-06-11; `V1.1.0`, 2026-04-04 | MCP research-agent architecture and supply-chain risks |
| [OSAID 1.0](https://opensource.org/ai/open-source-ai-definition) | Version 1.0 | Preferred-form openness test |
| [Alliance practical baseline](https://thealliance.ai/blog/defining-open-source-ai-the-road-ahead) | 2025-04-24 | Institutional contrast with OSAID |
| [Official Hugging Face organization](https://huggingface.co/aialliance) | Current at access | Official identity; 0 models, 19 datasets, 4 Spaces |

### 2.3 Access failures, search boundaries, and unresolved conflicts

- **Broken/missing governance artifacts:** both checked `MAINTAINERS.md` locations returned 404. The organization `.github/CODE_OF_CONDUCT.md` URL also returned 404. The authoritative community CoC file was retrieved at its pinned raw location; it points to an older Prismic PDF. That older PDF’s extracted text matched the supplied March 2026 PDF, so this is **link/version drift**, not evidence of different CoC substance.
- **Competition-law status:** the linked PDF itself says the guidelines “will be finalized.” The governance page requires commitment to them. We therefore treat this as an **adoption/status conflict**, not proof of finalized guidance.
- **M0 evidence package:** the embedded BharatGen–Monash material contains unreconciled accounts: one retains rounds 1–7 and excludes later stale peer updates; another calls round 9 the latest valid round and reports different JSD values. Only Australian observer logs were audited in the package; remote trainer files were absent. This prevents independent artifact-level replication from the public package alone.
- **M0 round accounting:** the current public technical narrative describes a two-round OLMo 3 7B Flower run. Earlier inspection also recorded a Flower operational report with 51 rounds, 42 successes, and nine failures. The public materials do not establish whether these are separate runs or stages; they are not silently reconciled here.
- **No execution:** repository tests, demos, Jekyll sites, model training, agents, and security controls were inspected as files/configuration only. Their presence is not a claim that they pass or work in deployment.
- **Bounded exploration:** no private meetings, member-only systems, mailing-list archives, interviews, issue-by-issue history, dataset-rights audits, or independent replication were performed. No adoption/member count was independently audited beyond Alliance and founding-organization sources.
- **Additional repository bound:** only `community`, `ai-application-testing`, and `deep-research-agent-for-applications` were deep-dived beyond the three named projects. CUBE, GEO-Bench, Open Trusted Data Initiative, and others remain inventory/monitor items rather than implied deep dives.

---

## 3. Alliance principles and governance

### 3.1 Identity and disambiguation

**[F]** The subject is the international AI Alliance launched by IBM and Meta in December 2023, now operating through two linked nonprofits: a 501(c)(3) research/education community and a 501(c)(6) industry association. Its official web, GitHub, and Hugging Face identities are `thealliance.ai`, `The-AI-Alliance`, and `aialliance`, respectively. ([Homepage](https://thealliance.ai/); [Governance](https://thealliance.ai/governance); [Meta launch](https://ai.meta.com/blog/ai-alliance/); [Hugging Face](https://huggingface.co/aialliance))

It is not:

- the **United AI Alliance**, a sustainable-development/national-statistics initiative; or
- the **Open Secure AI Alliance**, a separate NVIDIA-associated/Linux Foundation working group with its own `OpenSecureAIAlliance` GitHub organization.  
  ([United AI Alliance](https://www.data4sdgs.org/initiatives/united-ai-alliance); [Open Secure AI Alliance at the Linux Foundation](https://www.linuxfoundation.org/blog/open-secure-ai-alliance-joins-the-linux-foundation-to-build-a-shared-open-defense-stack-for-the-ai-era))

### 3.2 Aspirations versus operational mechanisms

| Layer | Published position or mechanism | Assessment |
|---|---|---|
| Mission/aspiration | Accelerate open innovation, foundational capability, safety, security, trust, and broad societal benefit; treat community as both practice and effort | **[F]** Institutional aspiration, not itself an enforcement mechanism |
| Conduct aspiration | Welcoming, inclusive, healthy community; empathy, constructive feedback, responsibility, community benefit | **[F]** Norms |
| Boards | Separate 501(c)(3) and 501(c)(6) boards handle legal, finance, compliance, IP, program oversight, and delegation | **[F]** Real decision rights, but board minutes and most decisions were not inspected |
| Steering/operations/fundraising | Steering advises portfolio strategy and stays out of daily project decisions; Operations supports onboarding/membership/projects; Fundraising develops resources | **[F]** Published allocation; effectiveness unknown |
| Project leaders | Day-to-day goals, maintainership, decisions, resources | **[F]** Explicit subsidiarity, subject to project-class oversight |
| Supported Projects | Governed by a member; Alliance may support and review; support can change/end | **[F]** Review/support-withdrawal mechanism |
| Managed Projects | Governed/run by the Alliance legal entity, usually delegated to project leadership; board/delegate approves entry/exit | **[F]** Strongest Alliance control class |
| Member Projects | Managed/supported by members; must have permissive open artifacts and clear calls to action | **[F]** Lighter Alliance control |
| Project remedies | Breach remedies should be lowest-friction practical remedy, reviewed/approved by board or delegates | **[F]** Remedy path exists; no decided case inspected |
| Transparency/IP | Leadership, decision/contribution process, origin of code/data/funding, DCO or similar, clear contribution route | **[F]** Operational project-intake requirements |
| Managed-project licenses | Code Apache-2.0; data CDLA-Permissive-2.0; weights Apache-2.0; docs CC-BY-4.0; exceptions require board/delegate approval | **[F]** Much more artifact-specific than the word “open” |
| Supported foundation models | Broader licenses/safe-use terms may be accepted at intake | **[F]** Explicit exception to a uniform permissive-model rule |
| Contribution IP | DCO does not transfer contributor ownership; contributor affirms right to license contribution | **[F]** Operational legal mechanism |
| Data/confidentiality | Source provenance/rights must be considered; public availability is not a license; confidential information should not enter projects | **[F]** Strong written caution, consistent with Common Crawl’s separate-rights warning |
| Pre-release work | Alliance aspires to continuous openness but recognizes work in progress may not support incremental release | **[F]** A documented exception to “open at all times”; maturity still matters |

Sources for the table: [Program Governance](https://thealliance.ai/governance), especially “Project Governance,” “Intellectual Property,” and “Pre-release Information.”

### 3.3 Code of Conduct: adoption and application

**Published provisions [F]:**

- Applies in all community spaces and when officially representing the community.
- Community stewards clarify/enforce standards; may remove/edit/reject contributions and communicate reasons when appropriate.
- Reports go through the Alliance contact form; the committee page also supplies `contact@thealliance.ai`.
- Complaints are to be reviewed promptly and fairly; stewards must protect reporter privacy/security.
- The ladder is **Correction → Warning → Temporary Ban → Permanent Ban**, with escalating interaction restrictions.
- It is adapted from BigCode/Contributor Covenant 2.1 and Mozilla’s enforcement ladder.  
  ([Code of Conduct](https://thealliance.ai/hubfs/AI_Alliance_March2026/pdf/ai-alliance-code-of-conduct.pdf?hsLang=en))

**Adoption evidence [F]:** Governance says all participants must adhere and all project leaders must commit. Tapestry, Open Agent Hub, Academic Resources, and AI Application Testing link the Alliance contribution/CoC regime and use DCO. The pinned community `CODE_OF_CONDUCT.md` is a pointer to the PDF rather than a second maintained copy. This is meaningful documentary adoption across several projects.

**Application gap [U]:** We found no public enforcement decision, timeliness data, appeal/recusal process, independent reviewer, or transparency report. Committee membership resolves only to a broken `MAINTAINERS.md` link. Therefore, the defensible conclusion is **“a reporting and sanction process is published,” not “the process has demonstrated fair or consistent enforcement.”**

### 3.4 Milestone Zero

#### Question, participants, and artifacts

**[F]** M0 was completed **2026-09-01**; the public report followed on **2026-09-10**. Its question was whether a national AI mission, universities, companies, and independent researchers sharing no employer, jurisdiction, or hardware could build together.

- **BharatGen–Monash PoC:** BharatGen and affiliated IIIT Delhi, IIT Hyderabad, IIT Bombay, CDAC contributors, plus Monash researchers; India and Australia.
- **Flower PoC:** independent contributor Elaine Chan, Alliance/IBM’s Joe Olson, and Flower Labs’ Nic Lane, Patrick Foley, and Lorenzo Sani; Sydney and Virginia training sites with Ohio coordination.
- **Cultural-alignment study:** Christopher Nguyen as PI, William Nguyen and Aitomatic, with Alliance/IBM contributors.
- **Other M0 work:** Jesse Neumann’s validation/metrics work and six further contributions, plus draft data-governance/management requirements and development practices.  
  ([M0 technical report](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/))

The release pin is [`V0.1.0-M0`](https://github.com/The-AI-Alliance/tapestry/releases/tag/V0.1.0-M0), published 2026-09-09.

#### Consortium-training results

**BharatGen–Monash [F]:**

- OLMo 2 7B; disjoint locally relevant partitions of CultureInstruct; compressed LoRA-delta exchange; no tuning-data exchange.
- GlobalOpinionQA evaluation retained 1,106 questions. Round 3 was best on the equal two-region metric; round 1 narrowly best for India. The public blog reports best equal-region JSD around **0.3570**.
- More frequent outer merges outperformed a halved merge schedule; the public narrative describes an approximately 33% worse best Australia/New Zealand value under the less frequent schedule.
- Local training continued through disconnects; heterogeneous GPU/network capacity limited peer exchange.
- Training loss continued down while the evaluation metric worsened after round 3: **more fitting did not imply monotonic alignment improvement**, and the authors explicitly reject interpreting the result as proof that federation harmed performance.

**Flower [F]:**

- OLMo 3 7B continued pretraining on local Dolma 3 partitions; model parameters only were exchanged.
- Two AWS p5.48xlarge sites, eight H100 80GB GPUs per site; Ohio aggregation.
- Two rounds of 7,500 local steps, 3B tokens per site per round, 12B tokens across the consortium.
- Final full BF16 model transfers were 14.6GB; equal averaging; checkpoint recovery and a message lifetime extended from 12 hours to seven days.
- Reported final aggregate cross-entropy **2.28053**, perplexity **9.78186**.
- “Independently verified” in the Alliance narrative is not the same as independent third-party replication of the full artifact chain.
- Data locality does not establish secure aggregation, differential privacy, resistance to update leakage, or protection from a curious coordinator.

#### Cultural alignment: useful result and failed-transfer warning

- **[F]** The Vietnam feasibility study moved Llama-3.2-3B-Instruct’s Inglehart–Welzel distance from **2.46 to 1.35**, described as 45% closer. Full MMLU moved **63.2% → 62.4%**, with McNemar `p ≈ 0.07`, which the authors call not statistically significant. This is one model, one culture, and staging-quality code. ([M0 report](https://thealliance.ai/blog/milestone-zero-the-findings-a-single-organization-could-not-have-produced))
- **[F]** The separate Cultural-CPT validation harness asked whether change was real, attributable to cultural content, representational rather than surface mimicry, and capability/safety preserving. It found stronger survey response than open-ended behavioral change. **A survey metric must not be promoted into a general cultural-understanding claim.** ([Technical write-up, “Cultural-CPT Validation Harness”](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/#cultural-cpt-validation-harness))

#### Does the evidence prove a single organization could not have done it?

**Supports a weaker collaboration claim [F/I]:**

- autonomous institutions retained data/compute and supplied jurisdiction-specific knowledge;
- heterogeneous infrastructure and complementary research/engineering roles were actually coordinated;
- public artifacts include negative findings, not only successful demonstrations;
- the consortium’s shared ownership and absence of one employer/authority are part of the thing being constructed.

**Does not support the strong counterfactual [U]:**

- no single-organization control was run;
- public OLMo/Dolma/CultureInstruct assets and rented multi-region GPUs could reproduce parts technically;
- no cost, time, quality, or performance comparison against one organization is supplied;
- the embedded evidence conflicts and incomplete remote logs limit replication.

**Conclusion [I]:** M0 demonstrates that **this multi-sovereign collaboration produced these artifacts**. It does not establish that no single organization could have produced technically similar artifacts. The strongest defensible uniqueness is the shared institutional participation and governance, not raw training capability.

#### What transfers to zed-kask

**Reusable without consortium scale [R]:**

- small, bounded milestones with public negative findings;
- staged `contrib/`-style maturity labels;
- deterministic measurement and noise/control thinking;
- explicit hardware/network/configuration reporting;
- separate “server observed” and “agent asserted” evidence;
- an evidence layer connecting claims, datasets, evaluation matrices, and release gates;
- one shared base plus participant-owned derivatives as a **design question**, not a requirement to build federated infrastructure.

**Scale/membership-dependent [I]:** LOIs, multi-cloud H100 capacity, institutional data agreements, legal entities, sovereign-node recruitment, centralized aggregation operations, and consortium governance. These should not be imported into a single-user, human-chaired co-research editor by default.

---

## 4. Project and module deep dives

### 4.1 GitHub organization inventory

The organization API returned **57 public repositories**: **41 not archived, 16 archived, 2 forks, and 15 with no GitHub-detected license**. “None” below means `license=null` in the API, **not** proof that no license exists; Tapestry, `community`, and `ai-application-testing` are counterexamples with license files but no single API-detected license. “Active” means only “not archived.” Dates are last push dates, not quality or release evidence.

```text
repository                                      language          license        state/source      pushed
.github                                         -                 Apache-2.0     active/source     2026-11-19
GEO-Bench-2                                     Python            Apache-2.0     active/source     2026-12-04
trust-safety-user-guide                         Makefile          CC-BY-4.0      active/source     2026-11-02
community                                       -                 none           active/source     2026-11-03
open-trusted-data-initiative                    Jupyter Notebook  none           active/source     2026-12-14
ai-accelerator-software-ecosystem-guide         Makefile          CC-BY-4.0      active/source     2026-01-22
applying-ai-guide                               Shell             CC-BY-4.0      active/source     2026-08-11
ranking-safety-priorities                       Makefile          CC-BY-4.0      active/source     2026-10-28
AAAI-25-Workshop-on-Open-Source-AI-for-Mainstream-Use Makefile     none           active/source     2026-01-05
trust-safety-evals                              Makefile          none           active/source     2026-11-02
microsite-template                              Makefile          none           active/source     2026-12-04
the-ai-alliance.github.io                       Shell             none           active/source     2026-11-19
ai-application-testing                          Python            none           active/source     2026-11-17
GEO-Bench-VLM                                   Python            Apache-2.0     active/source     2026-11-14
tse-ibm-benchbench                              -                 Apache-2.0     archived/fork     2024-11-26
gofannon                                        Python            Apache-2.0     active/source     2026-11-03
proscenium                                      Python            Apache-2.0     archived/source   2026-05-26
office-hours                                    -                 none           archived/source   2025-11-21
allycat                                         Python            Apache-2.0     active/source     2026-05-21
analytics                                       Python            none           active/source     2025-08-08
llama-stack-examples                            Jupyter Notebook  Apache-2.0     archived/source   2026-05-21
lapidarist                                      Python            Apache-2.0     archived/source   2026-05-26
bartlebot                                       Python            Apache-2.0     archived/source   2025-06-06
NextGen_DataCatalog                             Shell             none           active/source     2026-05-28
japan                                           HTML              Apache-2.0     active/source     2026-03-09
deep-research-agent-for-applications            Python            Apache-2.0     active/source     2026-06-11
allycat-template                                Shell             Apache-2.0     active/source     2025-07-09
eval-ref-stack                                  Makefile          Apache-2.0     active/source     2026-10-02
semiont                                         TypeScript        Apache-2.0     archived/source   2026-11-16
AIA-NAIRR-Pilot                                 Shell             Apache-2.0     active/source     2026-01-05
enterprise-MCP                                  Makefile          Apache-2.0     active/source     2026-10-27
GEO-Bench-2-Leaderboard                         Python            Apache-2.0     active/source     2026-12-08
thailand                                        HTML              Apache-2.0     active/fork       2026-03-09
clinicamind-conversational-ai-for-healthcare    Makefile          Apache-2.0     active/source     2026-07-10
ai-agent-workshop                               Python            none           active/source     2025-11-22
retail-analytics                                Python            Apache-2.0     active/source     2026-05-21
cube-harness                                    Python            Apache-2.0     active/source     2026-11-15
glossary                                        Makefile          CC-BY-4.0      active/source     2026-07-13
open-agent-hub                                  Makefile          Apache-2.0     active/source     2026-10-27
cube-standard                                   Python            none           active/source     2026-11-15
academic-resources-for-AI                       Makefile          Apache-2.0     active/source     2026-11-17
clinicamind-healthcare-interop-agent            -                 Apache-2.0     active/source     2026-01-20
event_database                                  Shell             Apache-2.0     active/source     2026-03-10
semiont-gutenberg-kb                            TypeScript        Apache-2.0     archived/source   2026-11-16
cube-registry                                   Python            Apache-2.0     active/source     2026-06-22
semiont-template-kb                             Shell             Apache-2.0     archived/source   2026-11-16
conversational_bi                               Python            none           active/source     2026-06-19
tapestry                                        Python            none           active/source     2026-12-13
semiont-arxiv-kb                                TypeScript        Apache-2.0     archived/source   2026-11-16
semiont-legal-kb                                TypeScript        Apache-2.0     archived/source   2026-11-16
semiont-caselaw-kb                              TypeScript        Apache-2.0     archived/source   2026-11-16
semiont-clinical-evidence-kb                    TypeScript        Apache-2.0     archived/source   2026-11-16
semiont-newsroom-kb                             TypeScript        Apache-2.0     archived/source   2026-11-16
semiont-household-kb                            TypeScript        Apache-2.0     archived/source   2026-11-16
trust-policy-contrib                            Makefile          Apache-2.0     active/source     2026-10-28
semiont-connectors                              -                 Apache-2.0     active/source     2026-06-02
homebrew-semiont                                Ruby              none           archived/source   2026-11-16
```

Source: `https://api.github.com/orgs/The-AI-Alliance/repos?per_page=100&page=1`, retrieved 2026-12-14.

### 4.2 Why the three additional deep dives were selected

1. **`community`** — necessary to verify whether the website’s governance/CoC claims have an operational repository counterpart.
2. **`ai-application-testing`** — closest to zed-kask’s need for repeatable research/agent evaluation without making stochastic outputs look deterministic.
3. **`deep-research-agent-for-applications`** — directly comparable research-agent architecture and a concrete failed-transfer/supply-chain counterexample.

CUBE, GEO-Bench, and Open Trusted Data Initiative are materially relevant but were left for later rather than exceed the three-repository bound.

### 4.3 Tapestry

**Purpose [F]:** A consortium platform/design for training a shared foundation model while participants retain data/compute and can own sovereign derivatives. The current repository is both a technical design corpus and a small PoC implementation, not a released frontier-model stack. ([Pinned README](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/README.md))

**Architecture and inspected modules [F]:**

- `data/management.py` — data-management primitives.
- `evaluation/{plan,gates}.py` — evaluation planning/gates.
- `infrastructure/communication.py` — communication abstraction.
- `training/consortium/model.py` — `TinyCausalModel`.
- `node.py` — local Contributed CPT and sovereign artifact.
- `coordinator.py` — shared-base evolution from governed contributions.
- `merge.py` — weighted average, delta, and momentum-delta formulas.
- `policy.py` — quality floor and maximum node influence, quality/equal weighting.
- `messages.py`, `types.py` — artifacts, contributions, and round results.
- `contrib/` — separately matured experiments, including a contribution validator, deterministic metrics, formal specification, evaluation evidence, and cultural-alignment work.  
  ([Pinned source tree](https://github.com/The-AI-Alliance/tapestry/tree/4eba030011ba3df3b5620c83a2bb115ac3780fa7/src/tapestry); [module table](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/src/tapestry/training/consortium/README.md))

**Implemented versus claimed [F/I]:** The inspected implementation is a small next-token model/local-corpus simulation. It demonstrates N+1 artifacts, a quality floor, influence cap, and merge comparisons. Its own README says parameter-movement diagnostics do **not** measure loss, convergence, stability, model quality, or retention. The larger ADRs—including anti-capture, sovereign assets, privacy tiers, secure aggregation, DP, and TEEs—are design requirements unless separately implemented. ([Anti-capture principle](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/docs/governance/anti-capture-principle.md); [Security & Privacy work group](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/docs/work-groups/security-privacy/README.md))

**License/openness [F]:** Code Apache-2.0, documentation CC-BY-4.0, contributed data CDLA-Permissive-2.0; DCO. The repository permits sovereign/restricted data to remain local and describes public or private datasets. Thus code openness is clear, but “all training data is open” is neither true nor the project’s premise. Current data-governance requirements are `V0.2.0`, updated 2026-12-11, and still **Draft**. No public Tapestry-trained weights were located.

**Governance [F]:** Work groups, ADRs, anti-capture, contribution neutrality, data-clearance affirmations, explicit reviewer checklists, and promotion expectations. `Speculative`/`Candidate` material is not supported production code; the promotion process itself says parts are TBD.

**Security/privacy [F]:** `SECURITY.md` uses private GitHub advisories but explicitly says Tapestry is pre-release with no supported release versions. It has CI quality checks, CodeQL, dependency automation, and vendor-integrity workflows. These are positive signals, not an audit. Secure aggregation, DP, TEEs, threat models, update-leakage analysis, and safety preservation are listed work, not established guarantees.

**Maturity [F/I]:** Package `0.2.0-alpha`; one public M0 release; pushed 2026-12-13. Active documentation/code movement is visible. It remains early research infrastructure. Tests were not run.

### 4.4 Open Agent Hub

**Purpose [F]:** A static catalog of tools and domain examples for enterprise-grade agent applications—not an agent runtime. It mixes Alliance-managed and independent projects; an Alliance icon denotes Alliance projects, not independent certification. ([Published site](https://the-ai-alliance.github.io/open-agent-hub/); [pinned README](https://github.com/The-AI-Alliance/open-agent-hub/blob/5d449fbee267c8f386b7012fbf16ed480990cc04/README.md))

**Architecture/modules [F]:** Jekyll/GitHub Pages, Markdown under `docs`, `github-pages` and `jekyll-include-cache` in the Gemfile, Makefile, issue/PR templates, and metrics collection. The implementation config pins `mmistakes/minimal-mistakes@4.27.3`; the README says Just the Docs. This is a concrete documentation/implementation drift example. `docs/_config.yml` also configures `ga_tracking: G-RNHLN944B5`; actual network behavior was not tested.

**License/openness [F]:** Repository files provide Apache-2.0 code, CC-BY-4.0 docs, and CDLA-Permissive-2.0 data; DCO/Alliance CoC. These licenses cover contributions to the catalog, **not automatically the projects it lists**.

**Governance/security/maturity [F/U]:** No repository `SECURITY.md` or site-test CI was found in the pinned tree; only metrics workflow was observed. No GitHub release was found; last push 2026-10-27. Catalog inclusion, recency, or a badge is not license, security, privacy, maintenance, or OSAID proof.

### 4.5 Academic Resources for AI

**Purpose [F]:** A catalog of institutional guidelines, courseware, programs, research, organizations, and other resources for safe/effective AI in education and research. It is an educational discovery surface, not an endorsement or rights-cleared corpus. ([Published site](https://the-ai-alliance.github.io/academic-resources-for-AI/))

**Architecture/modules [F]:** Jekyll/Just the Docs, Markdown catalog pages under education, research, and organizations; search and “edit this page” contribution paths; Makefile and contribution templates. The site explicitly warns that cataloged resources may have copyright or other usage limits. `docs/_config.yml` also contains a Google Analytics ID; hosted network behavior was not tested.

**License/openness [F]:** Repository contributions split Apache-2.0 code, CC-BY-4.0 docs, and CDLA-Permissive-2.0 data, with DCO. Listed resources retain their own terms; the catalog’s license cannot relicense them.

**Governance/security/maturity [F/U]:** Alliance CoC/contribution route and correction-friendly editing are present. No `SECURITY.md` or test CI was found in the pinned tree; no release was found; last push 2026-11-17. The useful pattern is low-friction educational curation with an explicit per-resource rights warning.

### 4.6 Additional: `community`

**Purpose/governance [F]:** Hosts the Alliance’s shared contribution guidance, CoC pointer, committee reporting process, events, groups, project ideas, metrics, and community resources. It is the operational counterpart to several website claims.

**License/openness [F]:** Although the API reports no license, the tree contains Apache/CC-BY/CDLA license files and contribution guidance. This demonstrates why `license=null` is not “unlicensed.”

**Application/maturity [F/U]:** Committee reporting uses website contact or email, permits a reporter to decline further engagement, and assigns membership to Alliance maintainers—but the maintainer link is broken. Last push 2026-11-03. It documents a route, not enforcement outcomes or appeals.

### 4.7 Additional: `ai-application-testing`

**Purpose [F]:** Teaches repeatable testing of stochastic generative-AI behavior through an educational healthcare chatbot, synthetic Q&A unit benchmarks, teacher/LLM validation, simple and agent implementations, skills, MCP, and an OpenAI-compatible API. The README expressly prohibits treating the healthcare example as suitable for real healthcare. ([Pinned README](https://github.com/The-AI-Alliance/ai-application-testing/blob/1699dc4f1ecd1ccbf9e2486ee5a702db13fc341f/README.md))

**Evaluation method [F]:**

- Unit benchmarks make task classes explicit.
- Synthetic generation and validation expose label mixing and teacher-model limitations.
- The guide warns that using the same model to generate and judge is a simplification and recommends considering another teacher for real use.
- LLM judges are one evidence source, not ground truth.

**CI limitation [F]:** PR CI runs `make GITHUB_CI='true' before-pr`. The Makefile defaults `PYTEST_RUN_OPT_ARGS` to `-m 'not ai'`; therefore PR CI excludes tests marked `ai`. This is sensible cost control, but **AI behavior efficacy must not be inferred from that CI**.

**License/security/maturity [F]:** Split Apache/CC-BY/CDLA licensing and DCO. `SECURITY.md` is pre-release; main package is `0.5.0` while latest release is `V0.4.1`, so branch and release state differ. Dependencies include LiteLLM, LangChain/Deep Agents, FastAPI, FastMCP, and provider SDKs; local Ollama and hosted providers are both documented. Last push 2026-11-17; tests were not run.

### 4.8 Additional: `deep-research-agent-for-applications`

**Purpose/architecture [F]:** A reusable `dra-core` plus finance, medical, and arXiv applications. It uses `mcp-agent`’s `Agent`, `MCPApp`, token accounting, and `DeepOrchestrator`, with task/observer/prompt abstractions and domain MCP servers. It is a direct architectural exemplar for research-agent orchestration. ([Pinned README](https://github.com/The-AI-Alliance/deep-research-agent-for-applications/blob/296c5bf8f4c2f97b873c134b49608819e3ca6273/README.md))

**Lifecycle [F]:** Although the GitHub repository is not archived, the Alliance’s current project profile places it under “Legacy AI Alliance Projects” and says such projects are not currently active. This is more informative than repository archive status alone.

**License/maturity [F]:** Apache/CC-BY/CDLA files; package/release `1.1.0`, released 2026-04-04; last push 2026-06-11. No repository `SECURITY.md` or CI workflow beyond metrics was found.

**Failed-transfer counterexample [F/I]:** The finance config launches:

- `uvx mcp-server-fetch`;
- `uvx yfmcp@latest`;
- `npx -y mcp-remote https://mcp.financialdatasets.ai/mcp`;
- `npx -y @modelcontextprotocol/server-filesystem ..`;
- hosted OpenAI and Anthropic defaults/dependencies alongside an Ollama option.

The combination of unpinned package resolution, remote MCP, broad parent-directory filesystem access, and hosted defaults would weaken zed-kask’s fail-closed delegation and privacy posture if copied. “Open-source research agent” does not imply local, reproducible, least-privilege execution. ([Pinned finance config, lines 17–45](https://github.com/The-AI-Alliance/deep-research-agent-for-applications/blob/296c5bf8f4c2f97b873c134b49608819e3ca6273/dra-apps/finance/config/mcp_agent.config.yaml))

### 4.9 Hugging Face surface

**[F]** `aialliance` is official and cross-links the Alliance site and GitHub organization. At access it showed:

- **0 public models**;
- **19 datasets**, including geospatial datasets and Open Trusted Data catalog activity;
- **4 Spaces**, including Safety BAT, Safety Arena, and GEO-Bench leaderboard surfaces;
- one Open Trusted Data collection marked WIP and containing third-party datasets.

This is evidence of distribution and catalog activity, not a released Tapestry model. It also shows why “hosted on the Alliance organization” does not by itself settle dataset rights, space health, or model openness.

---

## 5. Exemplar profiles

No person or organization below is inferred to endorse zed-kask.

### 5.1 Yann LeCun

**Dated roles [F]:**

- Current Alliance **Chief Science Advisor**, as shown by Alliance leadership and Tapestry pages.
- Executive Chairman of AMI Labs from January 2026, per his own LinkedIn employment history; Alliance leadership also identifies him as AMI chairman.
- NYU professor since 2003; Meta VP/Chief AI Scientist through January 2026 per the same profile.  
  ([Alliance leadership](https://thealliance.ai/about/leadership); [LinkedIn](https://www.linkedin.com/in/yann-lecun))

**Personal positions [F]:** In a 2024-02-13 first-person interview, LeCun argued that future AI-mediated knowledge infrastructure should be an open platform because proprietary control by one commercial/cultural center is incompatible with global cultural diversity and democracy. He advocated world models, planning, and open research, and argued that openness lets beneficial actors progress faster than malicious ones. He also dismissed the strong AI-extinction scenario as “preposterous.” These are **his positions**, expressed while at Meta—not automatically Alliance, AMI, Meta, or zed-kask positions. ([TIME](https://time.com/6694432/yann-lecun-meta-ai-interview/))

**AMI institutional position [F]:** AMI describes world-model research and collaboration through “open publications and open source.” That is an AMI statement, not proof that every AMI artifact satisfies OSAID or will be released. ([AMI Labs](https://amilabs.xyz/))

**Alignment [I]:** Strong alignment with participatory model development, open research, cultural pluralism, and the claim that open weights alone do not make pretraining participatory.

**Disagreement/qualification [I/R]:**

- Do not convert “open source” rhetoric into OSAID status without Data Information, Code, and Parameters.
- “My good AI against your bad AI” is not a concrete misuse-control, accountability, or incident-response mechanism.
- World-model research is not a reason to grant agents greater unattended authority.
- AMI is a startup; its incentives and governance are not interchangeable with a nonprofit research commons.

### 5.2 Christopher Nguyen / Aitomatic

**Dated involvement [F]:** Current Aitomatic CEO/co-founder and Alliance Community board member; M0 identifies him as Tapestry lead/chief architect and PI of the cultural-alignment feasibility study. ([Alliance leadership](https://thealliance.ai/about/leadership); [M0 acknowledgements and cultural study](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/))

**Alignment [I]:** Domain/cultural adaptation, staged contributions, and making alignment measurable.

**Qualification [I]:** The reported 45% movement is one Inglehart–Welzel projection for one model/culture. It is not proof of general cultural understanding. The separate harness’s survey-versus-behavior gap is a direct warning against optimizing a convenient metric while claiming deeper alignment.

### 5.3 Flower / Flower Labs

**Dated involvement [F]:** Flower Labs personnel directly participated in the M0 Flower PoC. Flower is an Apache-2.0 federated-AI framework. ([M0 technical report](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/#consortium-training-using-the-flower-federated-framework); [Flower repository/license](https://github.com/flwrlabs/flower/blob/main/LICENSE))

**Alignment [I]:** Open framework code, local training, checkpoint-based recovery, heterogeneous deployment, and interoperable research infrastructure.

**Qualification [I]:** A federated framework does not automatically provide secure aggregation, DP, TEEs, or governance. M0 used AWS sites and equal averaging; local data and checkpoint recovery are useful engineering evidence, not a complete privacy or sovereignty guarantee.

### 5.4 Ai2 / OLMo

**Dated involvement [F]:** Ai2 appears in the Alliance member directory. OLMo 3’s model card and model-flow page expose Apache-2.0 code/model terms, weights and checkpoints, pre/mid/post-training data descriptions and links, training/inference code, evaluation tools, decontamination, logs, and technical reports. ([Alliance members](https://thealliance.ai/members?hsLang=en); [OLMo model flow](https://allenai.org/olmo); [OLMo 3 model card](https://huggingface.co/allenai/Olmo-3-1025-7B))

**Alignment [I]:** This is the strongest inspected model-flow exemplar for research inspectability and reproducibility. It goes far beyond “downloadable weights.”

**Qualification [I]:** This is not an OSAID certification by assertion. We did not audit every dataset’s underlying rights or independently reproduce training. Full model flow does not prove safety, truthfulness, or suitability; the model card itself warns of harmful/inaccurate outputs.

### 5.5 Common Crawl

**Dated involvement [F]:** Common Crawl CTO Greg Lindahl is on the Alliance Community board; M0/M1 material names Common Crawl as joining later Tapestry work. ([Alliance leadership](https://thealliance.ai/about/leadership); [M0 next steps](https://thealliance.ai/blog/milestone-zero-the-findings-a-single-organization-could-not-have-produced))

**Alignment [I]:** Long-lived shared web-data infrastructure and the value of common research inputs.

**Qualification/disagreement [F/I]:** Common Crawl’s 2024 terms grant a limited, non-transferable service license, not a CC0-style clearance of every crawled work. They say crawled content may carry separate terms, require users to respect third-party rights, and allocate significant AI-use risk/indemnity to users. “Available in Common Crawl” therefore cannot mean “cleared for any training use.” This is a direct counterexample to treating accessibility as openness. ([Terms of Use, §§1–3 and 9](https://commoncrawl.org/terms-of-use))

---

## 6. Comparative findings and recommendations

### 6.1 Comparison matrix

| Dimension | zed-kask baseline | Alliance/project evidence | Finding |
|---|---|---|---|
| **Human dignity, agency, oversight, work distribution** | Human holds question/judgment/veto; no unattended loop by default (`README.md:23`; charter:17,89). Native goal decisions come only from `ActionChoice`; correction is separate (`goal_tools.rs:46-48,219-267`). Human, deterministic, and AI authority are distinct (`hkask-rubric/src/types.rs:12-20`). | Alliance governance delegates to humans/institutions; its Collaborator definition includes AI acting under a person’s oversight. Tapestry emphasizes institutional/national sovereignty and centralized integration. | **zed-kask is stronger on individual human closure.** Alliance sovereignty is not automatically personal agency; consortium coordination could even add new organizational principals. |
| **Code, model, weight, data, documentation openness** | Mixed/ambiguous license map: README GPL/Apache, workspace MIT, sampled `LICENSE-GPL`, no `LICENSE-MIT`. Third-party model openness varies. Direct closed gateways removed, compatible/hosted routes remain (`language_models.rs:630-684`). | Alliance project licenses are artifact-specific; practical model baseline is weaker than OSAID. Tapestry splits code/docs/data licenses; OpenHub/Academic licenses do not relicense listed resources; Ai2 exposes model flow. | **Neither “open” label is sufficient.** zed-kask needs its own artifact/license map; Ai2 and OSAID are better references than names or badges. |
| **Open standards, interoperability, portability, lock-in** | MCP tools, JSON schemas, Nostr/WoN artifacts, local/provider-compatible routes, and explicit delegation boundaries. But provider and tool configuration still creates portability work. | Tapestry depends on Python/PyTorch/Flower/cloud and Hugging Face assets; catalogs use Jekyll/GitHub Pages. Open weights do not eliminate infrastructure concentration. | **Both have real interoperability plus real dependencies.** zed-kask should preserve exportable schemas and avoid importing consortium/cloud dependencies as defaults. |
| **Governance, conduct, accountability, appeal/correction** | Operator judgment/veto, native closure/correction, nonblank `dispute_path`, task review and evidence. Repository CoC and CLA are inherited from Zed (`CODE_OF_CONDUCT.md:3`; `CONTRIBUTING.md:16,65`). Local community enforcement/appeal transparency was not established. | Alliance publishes project decision rights, CoC reporting/ladder, DCO and remedies. Public appeals, recusal, enforcement cases, and current maintainer links are missing/broken. | **Alliance has a clearer community-conduct skeleton; zed-kask has stronger machine-enforced human correction.** Copy neither blindly; add transparency/appeal semantics without weakening native gates. |
| **Transparency, provenance, reproducibility, evaluation, research quality** | `.rules:22-32` requires checkable claims and actual verification. Research ledger separates server-recorded and agent-declared sources (`runs.rs:394-395,468-484`). Experiment seals and held-out references exist, but reports remain caller-asserted (`experimentation/src/server.rs:674,713`). | M0 publishes negative results and configurations; cultural harness challenges surface alignment. Yet M0 evidence conflicts and no single-org counterfactual. AI Application Testing excludes `ai` tests from PR CI. | **zed-kask has stronger provenance primitives; Alliance has useful public research narratives.** The common gap is independent replication and authenticated evidence. |
| **Security, privacy, safety, misuse controls** | Parent/child grant intersection and missing-token/narrowing fail closed (`delegation_grants.rs:91-121`). Privacy-marked routing described in `README.md:23`. IFC/provenance prototype and observe mode default false (`kask_thread_state.rs:128-145,182-187`); same-UID execution is not a complete isolation boundary. | Tapestry is pre-release and lacks formal privacy in the PoC; OpenHub/Academic have no repository security policy and configure analytics; Deep Research Agent uses unpinned tools/broad filesystem/remote MCP. | **zed-kask’s design is comparatively strong but optional/experimental controls must not be oversold.** The Deep Research Agent is the clearest failed-transfer example. |
| **Community contribution, education, accessibility, sustainability** | Single-user/domain-general rather than audience-general; skills, templates, documentation, review, and CLA. It does not need Alliance-scale membership. | Tapestry’s staging/review process, Academic/OpenHub catalogs, events/groups, DCO, and educational resources are strong discovery/contribution mechanisms. | **Adapt lightweight curation and maturity labels; do not copy membership growth or consortium operations as ends in themselves.** |

### 6.2 Prioritized recommendations

Effort estimates are planning judgments: **S** ≈ half a day or less, **M** ≈ 1–3 days, **L** ≈ more than 3 days. Impact is expected decision/risk impact, not measured efficacy.

#### 1. `adopt` — Add a small staged-contribution and maturity envelope

- **External evidence:** Tapestry’s `contrib/` distinguishes Speculative/Candidate/Promoted, says merging means consideration rather than endorsement, and requires licensing, data clearance, runnable instructions, and explicit skipped checks. M0 contributions demonstrate value from small parallel artifacts. ([`contrib/README.md`](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/contrib/README.md))
- **zed-kask baseline:** `.rules:22-32` already forbids false completion claims and distinguishes intent from verified behavior; rubric authority separates machine and human judgment (`hkask-rubric/src/types.rs:12-20`).
- **Expected benefit:** Accept exploratory research without promoting it into supported production by accident.
- **Smallest reversible step:** Add a docs-only contribution envelope for one research artifact: status, owner, purpose, provenance, license/data rights, run instructions, skipped checks, evidence, reviewer, and promotion criteria. Do not auto-promote.
- **Costs/risks:** Review overhead; status bureaucracy; low-quality work could accumulate. Cap intake and require periodic pruning.
- **Effort/impact:** **S / high**.
- **Operator judgment:** Required to approve statuses and any promotion.
- **Bench test:** **Deepens** the human seat: reviewers decide what is exploratory and what becomes supported; agents organize evidence rather than decide adoption.

#### 2. `adapt` — Create an artifact-specific openness passport, beginning with zed-kask’s own license map

- **External evidence:** OSAID 1.0 separates Data Information, Code, and Parameters; the Alliance practical baseline is weaker; Common Crawl shows access is not rights clearance; Academic Resources warns each listed resource has its own limits. ([OSAID](https://opensource.org/ai/open-source-ai-definition); [Common Crawl terms](https://commoncrawl.org/terms-of-use))
- **zed-kask baseline:** `README.md:309`, `Cargo.toml:337`, and sampled `LICENSE-GPL` files do not yet form one coherent artifact/license account. Provider registration is similarly narrower than the broad prose at `magna-carta.md:210`.
- **Expected benefit:** Prevent false “open model,” “open data,” or “open-only” claims and make reuse conditions visible.
- **Smallest reversible step:** Produce one non-normative matrix covering code, weights, training-data information, evaluation data, docs, hosted services, models/providers, license text, provenance/PII restrictions, and unknowns. Resolve the `MIT`/`GPL` presentation only after operator review; do not relicense anything unilaterally.
- **Costs/risks:** Legal/metadata burden; false precision if “unknown” is not allowed. The passport must record evidence, not confer legal clearance.
- **Effort/impact:** **M / high**.
- **Operator judgment:** **Required** for licensing and any legal/rights conclusion.
- **Bench test:** **Deepens** judgment by making restrictions and unknowns visible before a person chooses a model, dataset, or provider.

#### 3. `adapt` — Use M0-style evidence bundles with explicit counterfactuals and negative findings

- **External evidence:** M0 provides configurations, failures, negative cultural-alignment findings, and release artifacts, yet its single-organization claim and embedded evidence conflicts show why claim strength must be separated from collaboration evidence. AI Application Testing similarly separates non-AI CI from stochastic evaluation. ([M0 technical report](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/); [BharatGen–Monash PDF](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/BharatGen_Monash_M0_Report.pdf))
- **zed-kask baseline:** The research ledger already distinguishes server-recorded from agent-declared evidence (`hkask_mcp_research.rs:1003,1124`). Experiment reports remain caller-asserted, and the server does not open them (`experimentation/src/server.rs:674,713`).
- **Expected benefit:** Better reproducibility and fewer claims whose rhetoric outruns their design.
- **Smallest reversible step:** Add one report template requiring question, roles, code/data/model pins, hardware/config, failures, verification independence, negative findings, and “counterfactual tested / not tested.” Use it for one existing research run before changing any tooling.
- **Costs/risks:** Reporting overhead and possible disclosure of sensitive local paths/data. Support redacted manifests and explicit retention choices.
- **Effort/impact:** **M / high**.
- **Operator judgment:** Required for public claims and disclosure; not for private drafting.
- **Bench test:** **Deepens** the bench by showing the human what was measured, what was only asserted, and which alternative explanations remain.

#### 4. `adopt` — Tighten external research-tool supply-chain and scope policy

- **External evidence:** Deep Research Agent’s config combines `uvx`/`npx` resolution, `@latest`, remote MCP, and filesystem `..`; it has no repository `SECURITY.md` and is now legacy. Tapestry and AI Application Testing at least publish pre-release security policies. ([Finance config](https://github.com/The-AI-Alliance/deep-research-agent-for-applications/blob/296c5bf8f4c2f97b873c134b49608819e3ca6273/dra-apps/finance/config/mcp_agent.config.yaml))
- **zed-kask baseline:** Delegation already intersects parent grants with child narrowing, and missing token/narrowing fails closed (`delegation_grants.rs:91-121`). IFC/provenance hiding is optional/experimental, not universal (`kask_thread_state.rs:128-145,182-187`).
- **Expected benefit:** Reduce unreviewed network/filesystem exposure and non-reproducible tool execution.
- **Smallest reversible step:** Inventory existing external MCP/tool invocations; pin versions/digests, expose remote destinations before approval, narrow filesystem roots to explicit workspaces, and record which tools receive untrusted content. Do not claim this creates OS isolation.
- **Costs/risks:** Slower updates, more approval prompts, maintenance of pins. Pinning alone does not establish package safety.
- **Effort/impact:** **M / high**.
- **Operator judgment:** Required for new network scopes, broader filesystem access, or exceptions.
- **Bench test:** **Deepens** informed consent and oversight; it does not automate security judgment.

#### 5. `avoid` — Do not copy consortium-scale federated training or “local data = private”

- **External evidence:** Tapestry’s implemented PoC is a tiny-model simulation and explicitly disclaims formal privacy/frontier training. M0’s scale depends on multiple institutions and H100/cloud infrastructure. Secure aggregation, DP, TEEs, and leakage analysis remain work-group requirements. ([Consortium PoC](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/src/tapestry/training/consortium/README.md); [M0](https://the-ai-alliance.github.io/tapestry/announcements/milestone-zero/))
- **zed-kask baseline:** The charter is calibrated to one principal investigator, not hypothetical general users (`co-research-environment.md:22,96`). Optional IFC controls are not a distributed-training threat model.
- **Expected benefit of avoidance:** Avoid very high infrastructure cost and a misleading privacy claim.
- **Smallest reversible step:** Record this as an explicit non-goal. Revisit only if a real multi-party user requirement, governance model, compute budget, and threat model exist; begin with signed manifests and a simulation, not training infrastructure.
- **Costs/risks:** Forgoes possible future cross-institution collaboration. That is preferable to an unowned platform with false privacy.
- **Effort/impact:** **S to reject / XL to copy; high risk reduction**.
- **Operator judgment:** Required to reopen.
- **Bench test:** **Deepens** the human seat by refusing an impressive but ungrounded autonomy/infrastructure agenda.

#### 6. `adapt` — Build a rights-aware internal research/education catalog, not a badge directory

- **External evidence:** Open Agent Hub and Academic Resources make assets discoverable, but inclusion is not certification; Academic explicitly warns about third-party rights, and both site configs include analytics while lacking repository security policies. ([Academic catalog](https://the-ai-alliance.github.io/academic-resources-for-AI/); [Open Agent Hub](https://the-ai-alliance.github.io/open-agent-hub/))
- **zed-kask baseline:** Skills, templates, rubrics, and research methods already exist, but the charter rejects genericizing for hypothetical users (`co-research-environment.md:22,96`).
- **Expected benefit:** Improve discoverability and continuity without building a public community portal or importing telemetry.
- **Smallest reversible step:** Create one internal index of selected research skills/templates/model cards with owner, purpose, maturity, source, license/rights, security review, last verification, and stale-after date. Start with 10–20 entries.
- **Costs/risks:** Bit rot and curator workload. A catalog can create false trust if badges substitute for per-entry evidence.
- **Effort/impact:** **S–M / medium**.
- **Operator judgment:** Not for an internal draft; required before public federation or external inclusion claims.
- **Bench test:** **Deepens** learning and recall while leaving selection and interpretation with the researcher.

#### 7. `monitor` — Track specific Alliance/exemplar triggers instead of integrating now

- **External evidence:** Tapestry has no public model on the inspected official HF surface; its data requirements remain Draft; Alliance enforcement/appeal gaps remain; Deep Research Agent shows how quickly an agent project can become legacy. Ai2/OSAID may also evolve. ([Hugging Face](https://huggingface.co/aialliance); [Tapestry data requirements](https://github.com/The-AI-Alliance/tapestry/blob/4eba030011ba3df3b5620c83a2bb115ac3780fa7/docs/work-groups/data-governance/data-governance-requirements.md))
- **zed-kask baseline:** No current requirement justifies a dependency on Alliance infrastructure; the local charter favors the actual principal investigator over hypothetical scale.
- **Expected benefit:** Preserve option value without lock-in.
- **Smallest reversible step:** A periodic watch note with four triggers: public CoC appeal/transparency rules; independent M0 reconciliation/replication; an OSAID-complete Tapestry model/data release; and audited secure-aggregation/update-leakage controls.
- **Costs/risks:** Small monitoring cost; the Alliance may change faster than the review cadence.
- **Effort/impact:** **S / medium**.
- **Operator judgment:** Not needed to monitor; required before adoption.
- **Bench test:** **Deepens** strategic judgment by keeping future options visible without surrendering present control.

---

## 7. Open questions and falsifiers

| Current conclusion | What remains unknown | Evidence that would change it |
|---|---|---|
| Alliance CoC is documented but unproven in operation | Whether reports are handled consistently, independently, and with appeal | Published enforcement policy and annual anonymized outcomes; working committee roster; deadlines, recusal/appeal rules; evidence from actual cases |
| M0 demonstrates multi-sovereign coordination, not single-org impossibility | Whether comparable artifacts could be produced by one organization using rented compute/public assets | A pre-registered single-org comparison, complete configs/cost/time/performance, and independent artifact-level replication |
| M0’s embedded evidence is not fully reconcilable | Which round/JSD account is authoritative and whether remote logs alter conclusions | Complete trainer logs, reconciled round definitions, preserved raw metrics, hashes, and third-party reproduction |
| Tapestry is promising design/PoC, not production/open-model proof | Whether secure aggregation, leakage resistance, governance, and useful model releases will materialize | Audited controls, supported releases, public OSAID-complete weights/data information/training code, reproducible evaluations, and independent replication |
| zed-kask has stronger human-closure and delegation mechanisms | Whether they remain correct and usable after concurrent `HEAD`/worktree changes and in real end-to-end use | Rebased inspection plus native end-to-end exercises of closure, correction, denial, dispute, and least-privilege delegation |
| zed-kask’s openness claims need cleanup | Which license is intended for each artifact and which reachable models satisfy the operator’s openness policy | An approved artifact/license map, present license files, provider-by-provider model/data/license review, and enforceable regression checks |
| Ai2 is the strongest inspected model-flow exemplar | Whether every component meets OSAID and all data rights are understood | A complete artifact/license audit and independent reproduction of selected training/evaluation stages |
| LeCun’s open-platform position is useful but not a safety control | Whether AMI/Alliance releases implement his openness claims with meaningful safeguards | Actual OSAID-complete releases, documented misuse controls, independent evaluations, and governance/accountability artifacts |
| Catalogs are useful discovery mechanisms, not trust marks | Whether per-entry rights/security metadata can be maintained economically | A small pilot showing accurate entries, low stale-link rates, and actual researcher reuse without false assurance |

### Attractive lessons not to transfer now

- **Do not copy the “single organization could not” rhetoric.** Require a counterfactual or weaken the claim.
- **Do not equate federated/local data with privacy.** Demand the actual threat model and controls.
- **Do not turn Inglehart–Welzel movement into “cultural understanding.”** Preserve the open-ended-behavior falsifier.
- **Do not adopt unpinned `uvx`/`npx`, broad filesystem access, or remote MCP defaults.** They conflict with fail-closed delegation and informed consent.
- **Do not let the Alliance’s practical open-model baseline replace OSAID 1.0.** Weights plus inference code are not the full preferred form for modification.
- **Do not treat catalog inclusion, GitHub stars, recent pushes, or “not archived” as trust, openness, or maintenance proof.**
- **Do not copy consortium legal/governance scale into a single-user co-research environment without a real multi-party requirement.**
- **Do not implement these recommendations as an unattended optimization program.** Each consequential transfer remains subject to the operator’s question, judgment, and veto.

**Bottom line [I/R]:** zed-kask should learn from the Alliance’s **artifact-specific licensing, staged contributions, public negative findings, and cross-institutional coordination discipline**. It should deliberately not import the Alliance’s scale, ambiguous openness baseline, incomplete enforcement surface, or any implication that local data and open weights are sufficient for privacy and human agency. No recommendation in this report has been implemented.
