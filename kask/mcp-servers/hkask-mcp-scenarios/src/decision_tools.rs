//! Decision-model scoring tools (`market_score_rationale` and `mcda_weight_score`),
//! re-homed into `hkask-mcp-scenarios` when `hkask-mcp-prediction-markets` was
//! retired (operator Option B ruling 2026-11-28).
//!
//! Both tools route bounded structured judgments through `kask.models.decision_model`
//! (env `HKASK_DECISION_MODEL`, OpenRouter Decisions API — never a chat endpoint)
//! via `InferencePort::decide`.

use hkask_mcp_server::server::{McpToolError, execute_tool};
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};

use crate::ScenariosServer;
use crate::eqm::{self, ScoreRationaleRequest};
use crate::mcda::{self, WeightScoreRequest};

#[tool_router(router = decision_tools_router, vis = "pub")]
impl ScenariosServer {
    /// Score a forecast rationale against Explanation Quality Markers (EQMs).
    ///
    /// Based on Karvetski et al. (2026), Forecasting Research Institute.
    /// Scores 12 key reasoning patterns on a 0/1/2 scale using the decision
    /// model, then computes a composite score. EQMs flag weak reasoning more
    /// reliably than they identify excellent reasoning (asymmetric signal).
    #[tool(
        description = "Score a forecast rationale against Explanation Quality Markers (EQMs). Returns composite score, per-marker scores, red flags (warning signs), and green flags (good habits). Based on Karvetski et al. (2026). One decision-model call per rationale; the response's usage block reports the tokens billed."
    )]
    pub async fn market_score_rationale(
        &self,
        Parameters(req): Parameters<ScoreRationaleRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "market_score_rationale", async {
            let result = eqm::score_rationale(self.inference_port.as_ref(), &req).await;
            result.map_err(McpToolError::from).and_then(|eqm_result| {
                serde_json::to_value(&eqm_result)
                    .map_err(|e| McpToolError::internal(format!("eqm serialization failed: {e}")))
            })
        })
        .await
    }

    /// Weight decision criteria and score alternatives via the decision
    /// model — the mcda skill's weight-and-score semantic halves (card
    /// c8a2ffaf). One typed Score question per criterion weight and per
    /// (alternative, criterion) raw score over the fixed 1-10 answer space
    /// (cost criteria pre-inverted: 1 = most costly, 10 = least costly).
    #[tool(
        description = "Weight decision criteria and score alternatives via the decision model (kask.models.decision_model, served over the Decisions API — never a chat endpoint). One typed Score question per criterion weight and per alternative×criterion raw score over the fixed 1-10 answer space (cost criteria pre-inverted: 1 = most costly/worst, 10 = least costly/best). Returns {\"weights\": [{criterion, weight}], \"raw_scores\": [{alternative, criterion, raw_score}]} — the shape the mcda skill's lisp gates consume. An unset decision model is a typed refusal naming the setting."
    )]
    pub async fn mcda_weight_score(
        &self,
        Parameters(req): Parameters<WeightScoreRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "mcda_weight_score", async {
            let result = mcda::weight_score(self.inference_port.as_ref(), &req).await;
            result.map_err(McpToolError::from).and_then(|mcda_result| {
                serde_json::to_value(&mcda_result)
                    .map_err(|e| McpToolError::internal(format!("mcda serialization failed: {e}")))
            })
        })
        .await
    }
}
