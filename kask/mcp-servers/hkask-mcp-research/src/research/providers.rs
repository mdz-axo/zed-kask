use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;

use crate::research::types::*;
use hkask_mcp_server::server::validate_tool_url_with_dns;

mod arxiv;
mod brave;
mod crossref;
mod exa;
mod openalex;
mod raw_fetch;
mod semantic_scholar;
mod serapi;
mod tavily;

pub(crate) use arxiv::ArxivProvider;
pub(crate) use brave::BraveProvider;
pub use crossref::CrossrefCandidate;
pub(crate) use crossref::CrossrefProvider;
pub(crate) use crossref::title_matches_exactly;
pub(crate) use exa::ExaProvider;
pub(crate) use openalex::OpenAlexProvider;
pub(crate) use raw_fetch::{RawFetchProvider, extraction_is_complete, truncate_str};
pub(crate) use semantic_scholar::SemanticScholarProvider;
pub(crate) use serapi::{SerapiProvider, SerpEngine};
pub(crate) use tavily::TavilyProvider;

pub(super) const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;

/// Parse HTTP `Retry-After` integer seconds (capped at `MAX_RETRY_AFTER_SECS`)
/// or fall back to jittered linear backoff so concurrent 429 bursts do not
/// retry in lockstep.
pub(super) fn rate_limit_retry_delay(retry_after_header: Option<&str>, attempt: u32) -> Duration {
    const MAX_RETRY_AFTER_SECS: u64 = 10;
    if let Some(secs) = retry_after_header
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
    {
        return hkask_inference::jittered_backoff(Duration::from_secs(
            secs.min(MAX_RETRY_AFTER_SECS),
        ));
    }
    hkask_inference::jittered_backoff(Duration::from_secs(u64::from(attempt.max(1))))
}

/// RAII guard that releases a half-open probe slot if the probing future is
/// cancelled or dropped before `record_provider_span` runs.
struct HalfOpenProbeGuard<'a> {
    breakers: &'a std::sync::Mutex<super::breaker::ProviderBreakerRegistry>,
    kind: String,
    armed: bool,
}

impl<'a> HalfOpenProbeGuard<'a> {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for HalfOpenProbeGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut registry = match self.breakers.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                self.breakers.clear_poison();
                poisoned.into_inner()
            }
        };
        registry.cancel_probe(&self.kind);
    }
}

/// Build the shared HTTP client used by all research providers.
///
/// Applies a consistent user-agent and request timeout, eliminating the repeated
/// `reqwest::Client::builder()...build().expect(...)` boilerplate across providers.
///
/// Name twin: `hkask_inference::provider_http_client` shares the name and
/// the builder shape with different failure semantics — it panics on TLS
/// init at first use because it feeds `OnceLock::get_or_init` statics (a
/// `Result` there becomes a per-call unwrap), and carries the 120s
/// direct-embedding call-class deadline vs this 30s web-call bound. The
/// cross-family name collision was flagged as a drift risk by the 2026-11-16
/// kask audit; the divergence is intentional and per-call-class — change
/// either helper with the sibling in view.
///
/// Returns `Err` if the TLS backend fails to initialize rather than panicking,
/// so callers can propagate the failure through their `Result` return type.
pub(super) fn provider_http_client() -> Result<reqwest::Client, WebError> {
    reqwest::Client::builder()
        .user_agent(format!("hkask-mcp-web/{SERVER_VERSION}"))
        .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|e| WebError::ProviderError(format!("failed to build HTTP client: {e}")))
}

/// Read a provider response body under the server-wide read ceiling.
///
/// Provider JSON is still post-validated by the caller; this bound prevents a
/// compromised or broken provider from forcing an unbounded allocation before
/// parsing starts. The configured cap is resolved per call so tests and
/// operators keep the documented `HKASK_MCP_MAX_READ_BYTES` behavior.
pub(super) async fn read_provider_response_text(
    response: reqwest::Response,
    provider: &str,
) -> Result<String, WebError> {
    let max_bytes =
        usize::try_from(hkask_mcp_server::server::resolve_max_read_bytes()).unwrap_or(usize::MAX);
    read_provider_response_text_with_limit(response, provider, max_bytes).await
}

pub(super) async fn read_provider_response_text_with_limit(
    response: reqwest::Response,
    provider: &str,
    max_bytes: usize,
) -> Result<String, WebError> {
    let bytes = hkask_mcp_server::http_guard::read_response_bytes_bounded(response, max_bytes)
        .await
        .map_err(|error| {
            WebError::ProviderUnavailable(format!("{provider} body read failed: {error}"))
        })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Render a reqwest error with its full cause chain. reqwest's `Display` shows
/// only the kind ("builder error", "error sending request") and drops the
/// cause — which made provider failures undiagnosable (a header-parse failure,
/// a bad proxy URL, and a TLS problem all read as the same bare "builder
/// error"). This walks `source()` so the surfaced error names the actual cause.
pub(crate) fn reqwest_error_detail(error: &reqwest::Error) -> String {
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

/// Map a provider response's results array into `SearchResult`s — the
/// shared `as_array → filter_map → collect → unwrap_or_default` spine with
/// the invariant title/url extraction (an entry missing either is
/// filtered). The array value and the description/source/published
/// extractions are the caller's — each provider's response shape is its
/// own contract; only the spine is shared.
pub(crate) fn search_results_from(
    array: &serde_json::Value,
    description: impl Fn(&serde_json::Value) -> Option<String>,
    source: impl Fn(&serde_json::Value) -> Option<String>,
    published: impl Fn(&serde_json::Value) -> Option<String>,
) -> Vec<SearchResult> {
    array
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(SearchResult {
                        title: item["title"].as_str()?.to_string(),
                        url: item["url"].as_str()?.to_string(),
                        description: description(item),
                        source: source(item),
                        published: published(item),
                        oa_pdf_url: None,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

#[derive(Default)]
pub struct ProviderSearchOutput {
    pub results: Vec<SearchResult>,
    pub answer_box: Option<AnswerBox>,
    pub related_questions: Vec<String>,
    pub content_previews: HashMap<String, String>,
    pub semantic_scores: HashMap<String, f64>,
}

#[async_trait]
pub(crate) trait WebSearchProvider: Send + Sync {
    fn kind(&self) -> &str;
    fn capabilities(&self) -> Vec<SearchCapability>;
    /// A provider that runs only when named explicitly (`provider=`), never in
    /// fused, `quick`, or intent-routed searches — used for paid specialty
    /// engines (Google Scholar, Google Books) the caller must choose on purpose.
    fn explicit_only(&self) -> bool {
        false
    }
    /// The compound-fusion timeout budget for this provider, in seconds.
    /// Defaults to the pool-wide `COMPOUND_PROVIDER_TIMEOUT_SECS`; a provider
    /// with known stall behavior under throttling overrides it to fail faster
    /// (arXiv slow-walks abusive clients — observed 2026-11-01: a 15.8s
    /// response carrying a 429, and 20s stalls that only hit the flat
    /// budget).
    fn compound_timeout_secs(&self) -> u64 {
        COMPOUND_PROVIDER_TIMEOUT_SECS
    }
    async fn search(&self, query: &SearchQuery) -> Result<ProviderSearchOutput, WebError>;
}

/// Validate a URL for SSRF safety before making outbound requests.
///
/// Wraps the shared `validate_tool_url_with_dns` from `hkask-mcp` and converts
/// the error to `WebError`. Used by `RawFetchProvider` for defense-in-depth URL
/// validation. This is async because it resolves the hostname via DNS to
/// defeat hostname-based SSRF bypasses (CWE-918/441) — a non-literal hostname
/// resolving to a private/loopback IP is rejected here.
pub(crate) async fn validate_provider_url(url: &str) -> Result<(), WebError> {
    validate_tool_url_with_dns(url)
        .await
        .map_err(|e| WebError::BadArgs(e.message))
}

/// The key under which search results for the same page are merged, and
/// under which a provider's preview or score is joined to its result.
///
/// Scheme and host are case-insensitive and a default port is the same as
/// none (RFC 3986 §6.2); a fragment names a place inside the page; `http`
/// and `https` on the same host and path are taken to be one page (a
/// heuristic: the usual case is a redirect from one to the other). The
/// path and query keep their case: they are case-sensitive, and the key
/// used before lowercased them, merging distinct pages. A string that is
/// not a URL is its own key.
pub(crate) fn result_key(url: &str) -> String {
    let url = url.trim();
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return url.to_string();
    };
    let scheme = match parsed.scheme() {
        "http" | "https" => "web",
        other => other,
    };
    let mut key = format!("{scheme}://{}", parsed.host_str().unwrap_or_default());
    if let Some(port) = parsed.port() {
        key.push_str(&format!(":{port}"));
    }
    key.push_str(parsed.path());
    if let Some(query) = parsed.query() {
        key.push('?');
        key.push_str(query);
    }
    key
}

/// Whether a URL's path names a PDF document — the extraction degradation
/// note's cue to name the PDF route when the captured text is thin.
pub(crate) fn url_looks_like_pdf(url: &str) -> bool {
    url.split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase()
        .ends_with(".pdf")
}

/// Outbound request pacer: enforces a provider's own published minimum
/// interval between OUR requests, across every call path (compound fan-out,
/// single-provider, intent-routed). Per-call 429 backoff cannot fix a
/// cross-call storm: parallel tool calls each fan out to every provider, so
/// N concurrent fusion calls make N concurrent requests to the same API
/// (observed 2026-11-01: nine web_search calls in 17 seconds — ~9
/// concurrent requests against Semantic Scholar's ~1 req/s free tier).
/// The pacer serializes request initiations at the provider's own floor.
pub(crate) struct ProviderPacer {
    min_interval: Duration,
    next_slot: tokio::sync::Mutex<Option<std::time::Instant>>,
}

impl ProviderPacer {
    pub(crate) fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            next_slot: tokio::sync::Mutex::new(None),
        }
    }

    /// Wait for this request's turn. Concurrent callers reserve future
    /// initiation slots under a brief lock and sleep outside the lock, so a
    /// burst sees the true cumulative queue depth rather than hiding behind
    /// earlier callers' sleeps. `max_wait` bounds the queue wait: when the
    /// required wait exceeds it the request is refused immediately with
    /// `RateLimited` (without advancing the queue) rather than sleeping past
    /// the caller's whole budget and surfacing as an opaque timeout.
    pub(crate) async fn wait_turn(&self, max_wait: Duration) -> Result<(), WebError> {
        let wait = {
            let mut next_slot = self.next_slot.lock().await;
            let now = std::time::Instant::now();
            let slot = match *next_slot {
                Some(scheduled) if scheduled > now => scheduled,
                _ => now,
            };
            let wait = slot.saturating_duration_since(now);
            if wait > max_wait {
                return Err(WebError::RateLimited(format!(
                    "outbound pacer: this request would wait {}s behind \
                     queued requests honoring the provider's {}s minimum \
                     interval — beyond the {}s budget; request not sent",
                    wait.as_secs().max(1),
                    self.min_interval.as_secs(),
                    max_wait.as_secs(),
                )));
            }
            *next_slot = Some(slot.checked_add(self.min_interval).unwrap_or(slot));
            wait
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        Ok(())
    }
}

/// Whether a provider KIND name is recognized, and what gates it.
/// Static score for a provider kind: lower cost + faster latency = lower
/// score (we sort ascending). Returns a neutral mid-score for providers
/// without a profile — the explicit-only google engines and any future
/// unprofiled kind (the free scholarly providers are profiled since C4b).
fn score_static(kind: &str) -> f64 {
    match provider_profile(kind) {
        Some(p) => {
            let latency_penalty = match p.latency_tier {
                LatencyTier::Fast => 0.0,
                LatencyTier::Medium => 0.5,
                LatencyTier::Slow => 1.0,
            };
            p.cost_per_call_usd + latency_penalty
        }
        None => 0.5,
    }
}

/// Whether a provider KIND name is recognized, and what gates it. Drives the
/// `search_single_provider` error taxonomy: a recognized name that isn't
/// registered is a configuration fact (permission_denied naming the env
/// var); an unrecognized name is a closed-set mistake — typo or quoted
/// value — (invalid_argument naming the valid values). Conflating the two
/// sent agents chasing API keys for quoting mistakes (observed live
/// 2026-10-09).
pub(crate) enum KnownProviderKind {
    /// Recognized; enabled by setting this env var.
    Credential(&'static str),
    /// Recognized; free and always registered at pool construction, so its
    /// absence from a pool is a construction anomaly, not configuration.
    Free,
    /// Not a provider kind name at all.
    Unknown,
}

pub(crate) fn known_provider_kind(kind: &str) -> KnownProviderKind {
    match kind {
        "tavily" => KnownProviderKind::Credential("HKASK_TAVILY_API_KEY"),
        "brave" => KnownProviderKind::Credential("HKASK_BRAVE_API_KEY"),
        "exa" => KnownProviderKind::Credential("HKASK_EXA_API_KEY"),
        "serpapi" | "google_scholar" => KnownProviderKind::Credential("HKASK_SERPAPI_API_KEY"),
        "openalex" | "arxiv" | "semantic_scholar" => KnownProviderKind::Free,
        _ => KnownProviderKind::Unknown,
    }
}

/// Port trait for web search operations at the application core boundary.
///
/// Tool handlers depend on this trait; `ProviderPool` implements it as the
/// adapter. This keeps provider-specific details (like `pool.exa` direct
/// access) out of the tool layer.
#[async_trait]
pub trait WebSearchPort: Send + Sync {
    async fn search(
        &self,
        query: &SearchQuery,
        strategy: SearchStrategy,
        provider: Option<&str>,
    ) -> Result<CompoundSearchResult, WebError>;
    async fn find_similar(
        &self,
        url: &str,
        num_results: u32,
    ) -> Result<ProviderSearchOutput, WebError>;
    async fn extract(&self, url: &str, opts: &ExtractOptions)
    -> Result<ExtractedContent, WebError>;
    async fn health_check(&self) -> Vec<ProviderHealthEntry>;
    fn provider_fingerprint(&self) -> String;
    /// Kinds of all configured search providers (e.g. ["brave", "exa"]).
    /// Used to surface the static profile table for metacognitive context.
    fn provider_kinds(&self) -> Vec<String>;
    /// Score each configured provider against a query + intent hint,
    /// returning ranked recommendations. See `ProviderPool::score_providers`.
    fn score_providers(&self, _query: &str, _intent: Option<&str>) -> Vec<ProviderRecommendation>;
    /// Resolve a typed paper identifier to scholarly metadata. Default:
    /// this port does not resolve papers (surfaced by the caller as a
    /// degradation note — never silent). `Ok(None)` = no record for the
    /// identifier; `Err` = the lookup itself failed.
    async fn resolve_paper_id(
        &self,
        _id: &crate::research::paper_id::PaperId,
    ) -> Result<Option<PaperMetadata>, WebError> {
        Err(WebError::NoProvider)
    }
    /// Bibliographic title resolution: Crossref's `query.bibliographic`
    /// search returns up to `rows` candidate works (DOI, title, year,
    /// venue, first author), most relevant first. Default: this port does
    /// not resolve titles (surfaced by the caller — never silent).
    /// `Ok(vec![])` = no registered work matches the title.
    async fn resolve_title(
        &self,
        _title: &str,
        _rows: u32,
    ) -> Result<Vec<CrossrefCandidate>, WebError> {
        Err(WebError::NoProvider)
    }
}

#[async_trait]
pub(crate) trait WebExtractProvider: Send + Sync {
    fn kind(&self) -> &str;
    async fn extract(&self, url: &str, opts: &ExtractOptions)
    -> Result<ExtractedContent, WebError>;
}

pub(crate) struct ProviderPool {
    pub(crate) search_providers: Vec<Box<dyn WebSearchProvider>>,
    pub(crate) extract_providers: Vec<Box<dyn WebExtractProvider>>,
    pub(crate) exa: Option<ExaProvider>,
    /// The OpenAlex provider, held typed (the `exa` pattern) for paper-id
    /// resolution — a direct lookup, not a pool search.
    pub(crate) openalex: Option<OpenAlexProvider>,
    /// The Crossref provider, held typed (the `exa`/`openalex` pattern) for
    /// bibliographic title resolution — `resolve_paper`'s title mode, not a
    /// pool search (Crossref's relevance search is a resolution instrument,
    /// not a discovery provider).
    pub(crate) crossref: Option<CrossrefProvider>,
    /// In-process rolling performance aggregator for the cybernetic feedback
    /// loop. Updated inline at each `reg.web.provider` span emission site;
    /// read by `score_providers` to apply live success-rate and p50-latency
    /// penalties on top of the static `ProviderProfile` table.
    pub(crate) performance:
        std::sync::Mutex<crate::research::performance::ProviderPerformanceAggregator>,
    /// Cross-call provider circuit breaker. Updated at the same span sites
    /// as `performance`; consulted by `search_compound` to skip providers
    /// that keep failing (see `breaker.rs` for the incident and scope).
    pub(crate) breakers: std::sync::Mutex<crate::research::breaker::ProviderBreakerRegistry>,
}

/// The error of an extract chain in which every provider failed.
///
/// One failure is returned as it is. Several are reported together, each
/// under its provider's name, with the kind of the FIRST provider that
/// actually attempted the request. Returning only the last error named the
/// wrong cause: a scraper's refusal reached the caller as RawFetch's reason
/// for not trying (measured 2026-11-12) — the fallback's reason, not the
/// reason the extraction failed.
fn chain_error(mut failures: Vec<(String, WebError)>) -> WebError {
    match failures.len() {
        0 => WebError::NoProvider,
        1 => failures.remove(0).1,
        _ => {
            let detail = failures
                .iter()
                .map(|(kind, error)| format!("{kind}: {error}"))
                .collect::<Vec<_>>()
                .join("; ");
            let message = format!("every extract provider failed — {detail}");
            match failures.remove(0).1 {
                WebError::RateLimited(_) => WebError::RateLimited(message),
                WebError::ProviderUnavailable(_) => WebError::ProviderUnavailable(message),
                WebError::BadArgs(_) => WebError::BadArgs(message),
                WebError::NoProviderConfigured(_) => WebError::NoProviderConfigured(message),
                WebError::ProviderError(_) | WebError::NoProvider => {
                    WebError::ProviderError(message)
                }
            }
        }
    }
}

/// Emit one per-provider outcome span and record the outcome into the
/// in-process aggregator — shared by the single-provider path and each
/// compound fan-out future. Same target (`reg.web.provider`) so the
/// curator's MetacognitionLoop aggregates single-provider and compound
/// calls together. Best-effort aggregation: a poisoned lock skips the live
/// path; the read side surfaces the degraded state (`live_stats_degraded` +
/// the rationale part), so the skip is never silent.
fn record_provider_span(
    performance: &std::sync::Mutex<crate::research::performance::ProviderPerformanceAggregator>,
    breakers: &std::sync::Mutex<crate::research::breaker::ProviderBreakerRegistry>,
    kind: &str,
    latency_ms: u64,
    result: &Result<ProviderSearchOutput, WebError>,
) {
    let outcome = match result {
        Ok(_) => "ok",
        Err(WebError::RateLimited(_)) => "rate_limited",
        Err(WebError::ProviderUnavailable(_)) => "unavailable",
        Err(WebError::ProviderError(_)) => "error",
        Err(_) => "error",
    };
    let error_kind = match result {
        Ok(_) => None,
        Err(e) => Some(e.kind()),
    };
    tracing::info!(
        target: "reg.web.provider",
        kind = %kind,
        outcome = outcome,
        latency_ms = latency_ms,
        error_kind = error_kind.map(|k| k.to_string()).as_deref().unwrap_or(""),
        "REG"
    );
    if let Ok(mut agg) = performance.lock() {
        agg.record_outcome(
            kind,
            crate::research::performance::ProviderOutcome {
                latency_ms,
                success: result.is_ok(),
            },
        );
    }
    // The breaker's cross-call memory, fed at the same choke point as the
    // aggregator: a success resets the provider's failure run, a failure
    // extends it (opening the breaker at BREAKER_FAILURE_THRESHOLD).
    let mut registry = match breakers.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.web",
                provider = kind,
                "provider breaker registry lock poisoned; recovering"
            );
            breakers.clear_poison();
            poisoned.into_inner()
        }
    };
    registry.note_outcome(kind, result.is_ok());
}

impl ProviderPool {
    /// Construct a new `ProviderPool` with the given providers.
    ///
    /// This is the authoritative constructor — all pool creation should go through
    /// here rather than setting fields directly, to maintain the hexagonal boundary.
    pub(crate) fn new(
        search_providers: Vec<Box<dyn WebSearchProvider>>,
        extract_providers: Vec<Box<dyn WebExtractProvider>>,
        exa: Option<ExaProvider>,
        openalex: Option<OpenAlexProvider>,
        crossref: Option<CrossrefProvider>,
    ) -> Self {
        Self {
            search_providers,
            extract_providers,
            exa,
            openalex,
            crossref,
            performance: std::sync::Mutex::new(
                crate::research::performance::ProviderPerformanceAggregator::new(),
            ),
            breakers: std::sync::Mutex::new(
                crate::research::breaker::ProviderBreakerRegistry::new(),
            ),
        }
    }
}

impl ProviderPool {
    /// Query a single named provider. Returns a `CompoundSearchResult` with
    /// that provider's results ranked (no fusion — one provider, one rank
    /// list). Used when the caller sets `provider` explicitly or when the
    /// `quick` strategy picks a single best-scored provider.
    ///
    /// A name that isn't registered errors by WHICH mistake it is
    /// (`known_provider_kind`): a recognized kind is a configuration gap
    /// (`NoProviderConfigured` → permission_denied, naming the env var);
    /// anything else is a closed-set mistake — typo or quoted value —
    /// (`BadArgs` → invalid_argument, naming the registered kinds). The
    /// caller never gets a silent fallback to another provider.
    pub async fn search_single_provider(
        &self,
        kind: &str,
        query: &SearchQuery,
    ) -> Result<CompoundSearchResult, WebError> {
        let provider = self
            .search_providers
            .iter()
            .find(|p| p.kind() == kind)
            .ok_or_else(|| {
                let registered = self.search_provider_kinds().join(", ");
                match known_provider_kind(kind) {
                    KnownProviderKind::Credential(var) => WebError::NoProviderConfigured(format!(
                        "Provider '{kind}' is recognized but not configured — set {var} \
                         to enable it. Registered providers: {registered}."
                    )),
                    KnownProviderKind::Free => WebError::NoProviderConfigured(format!(
                        "Provider '{kind}' is free and always registered at pool \
                         construction — its absence from this pool is a construction \
                         anomaly, not a configuration issue."
                    )),
                    KnownProviderKind::Unknown => WebError::BadArgs(format!(
                        "Unknown provider '{kind}'. Registered providers: {registered}. \
                         Other recognized names (each needs an API key): tavily, brave, \
                         exa, serpapi, google_scholar."
                    )),
                }
            })?;

        let start = std::time::Instant::now();
        let result = provider.search(query).await;
        let latency_ms = start.elapsed().as_millis() as u64;
        record_provider_span(&self.performance, &self.breakers, kind, latency_ms, &result);
        let providers_queried = vec![ProviderInfo {
            kind: kind.to_string(),
            capabilities: provider.capabilities(),
        }];
        match result {
            Ok(output) => {
                let total = output.results.len();
                // A page the provider returned twice is listed once, at
                // its first position.
                let mut seen = std::collections::HashSet::new();
                let ranked: Vec<RankedResult> = output
                    .results
                    .into_iter()
                    .filter(|r| seen.insert(result_key(&r.url)))
                    .enumerate()
                    .map(|(rank, r)| RankedResult {
                        rrf_score: rrf_score(RRF_K, &[rank]),
                        provider_count: 1,
                        providers: vec![kind.to_string()],
                        best_rank: Some(rank),
                        content_preview: output.content_previews.get(&result_key(&r.url)).cloned(),
                        semantic_score: output.semantic_scores.get(&result_key(&r.url)).copied(),
                        title: r.title,
                        url: r.url,
                        description: r.description,
                        source: r.source,
                        published: r.published,
                        oa_pdf_url: r.oa_pdf_url,
                    })
                    .collect();
                let kept = ranked.len();
                Ok(CompoundSearchResult {
                    query: query.query.clone(),
                    strategy: format!("provider:{kind}"),
                    results: ranked,
                    answer_box: output.answer_box,
                    related_questions: output.related_questions,
                    providers_queried,
                    providers_succeeded: vec![kind.to_string()],
                    providers_failed: Vec::new(),
                    providers_skipped: Vec::new(),
                    total_before_dedup: total,
                    duplicates_removed: total - kept,
                    extraction: None,
                })
            }
            Err(e) => Ok(CompoundSearchResult {
                query: query.query.clone(),
                strategy: format!("provider:{kind}"),
                results: Vec::new(),
                answer_box: None,
                related_questions: Vec::new(),
                providers_queried,
                providers_succeeded: Vec::new(),
                providers_failed: vec![ProviderFailureRecord {
                    kind: kind.to_string(),
                    error: e.to_string(),
                }],
                providers_skipped: Vec::new(),
                total_before_dedup: 0,
                duplicates_removed: 0,
                extraction: None,
            }),
        }
    }

    /// The live-merged scoring model for one provider kind: the static
    /// profile score plus the live success-rate/p50 penalty from the
    /// in-process `reg.web.provider` feedback loop. The single model
    /// behind both `score_providers`' ranking and the quick strategy's
    /// pick — one feedback loop, two consumers. Below
    /// `MIN_SAMPLES_FOR_LIVE` the penalty is 0 and this reduces to the
    /// static score.
    fn live_merged_score(&self, kind: &str) -> (f64, Vec<&'static str>) {
        let (live_penalty, live_rationale) =
            crate::research::performance::live_performance_penalty(&self.performance, kind);
        (score_static(kind) + live_penalty.max(0.0), live_rationale)
    }

    /// Pick the quick strategy's provider: the registered, keyword-capable,
    /// non-explicit-only candidate with the best (lowest) live-merged
    /// score. C3: the quick pick was static-only, ignoring the live
    /// feedback the server already collects — with the shared model a
    /// provider that keeps failing drops out of quick automatically.
    /// Ties break on alphabetical kind for determinism. Errors with the
    /// keyword-capability message when no candidate exists.
    pub(crate) fn pick_quick_provider(&self) -> Result<&str, WebError> {
        let candidates: Vec<&dyn WebSearchProvider> = self
            .search_providers
            .iter()
            .filter(|p| !p.explicit_only())
            .filter(|p| p.capabilities().contains(&SearchCapability::Keyword))
            .map(|p| p.as_ref())
            .collect();
        if candidates.is_empty() {
            return Err(WebError::NoProviderConfigured(
                "No keyword-capable provider configured. Set an API key \
                 (HKASK_BRAVE_API_KEY, HKASK_TAVILY_API_KEY, etc.) to use web_search."
                    .to_string(),
            ));
        }
        Ok(candidates
            .into_iter()
            .map(|p| (self.live_merged_score(p.kind()).0, p.kind()))
            .min_by(|a, b| {
                a.0.partial_cmp(&b.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(b.1))
            })
            .expect("non-empty candidates checked above")
            .1)
    }

    pub async fn search_compound(
        &self,
        query: &SearchQuery,
        strategy: SearchStrategy,
    ) -> CompoundSearchResult {
        let filtered: Vec<&dyn WebSearchProvider> = match strategy.provider_filter() {
            ProviderFilter::All => self
                .search_providers
                .iter()
                .filter(|p| !p.explicit_only())
                .map(|p| p.as_ref())
                .collect(),
            ProviderFilter::Capabilities(caps) => self
                .search_providers
                .iter()
                .filter(|p| !p.explicit_only())
                .filter(|p| {
                    let p_caps = p.capabilities();
                    caps.iter().all(|c| p_caps.contains(c))
                })
                .map(|p| p.as_ref())
                .collect(),
        };

        // Circuit breaker (2026-11-01): fusion skips providers whose breaker
        // is open — the cross-call memory of a persistently failing provider
        // (S2 429'd on every fusion call for 2+ minutes with nothing
        // remembering between calls). A skip is NOT a failure: no request
        // was made, it is surfaced as its own metadata record, and it does
        // not block response caching the way a provider failure does.
        let mut open_reasons: HashMap<String, String> = HashMap::new();
        let mut probe_kinds: std::collections::HashSet<String> = std::collections::HashSet::new();
        {
            let mut registry = match self.breakers.lock() {
                Ok(guard) => guard,
                Err(poisoned) => {
                    tracing::warn!(
                        target: "hkask.web",
                        "provider breaker registry lock poisoned during compound fan-out; recovering"
                    );
                    self.breakers.clear_poison();
                    poisoned.into_inner()
                }
            };
            for p in &filtered {
                match registry.try_admit(p.kind()) {
                    super::breaker::BreakerAdmission::Closed => {}
                    super::breaker::BreakerAdmission::HalfOpenProbe => {
                        probe_kinds.insert(p.kind().to_string());
                    }
                    super::breaker::BreakerAdmission::Skipped(reason) => {
                        open_reasons.insert(p.kind().to_string(), reason);
                    }
                }
            }
        }
        let mut skipped: Vec<ProviderSkipRecord> = Vec::new();
        let filtered: Vec<&dyn WebSearchProvider> = filtered
            .into_iter()
            .filter(|p| match open_reasons.get(p.kind()) {
                Some(reason) => {
                    skipped.push(ProviderSkipRecord {
                        kind: p.kind().to_string(),
                        reason: reason.clone(),
                    });
                    false
                }
                None => true,
            })
            .collect();

        let providers_queried: Vec<ProviderInfo> = filtered
            .iter()
            .map(|p| ProviderInfo {
                kind: p.kind().to_string(),
                capabilities: p.capabilities(),
            })
            .collect();

        let futures: Vec<_> = filtered
            .iter()
            .map(|p| {
                // Capture a reference to the in-process aggregator so each
                // provider future can record its outcome. The borrow is valid
                // for the duration of `search_compound` (which holds `&self`).
                let performance = &self.performance;
                let breakers = &self.breakers;
                let mut probe_guard = probe_kinds.contains(p.kind()).then(|| HalfOpenProbeGuard {
                    breakers,
                    kind: p.kind().to_string(),
                    armed: true,
                });
                async move {
                    let kind = p.kind().to_string();
                    let timeout_secs = p.compound_timeout_secs();
                    let start = std::time::Instant::now();
                    let (timed_out, result) = match tokio::time::timeout(
                        Duration::from_secs(timeout_secs),
                        p.search(query),
                    )
                    .await
                    {
                        Ok(result) => (false, result),
                        Err(_) => (
                            true,
                            Err(WebError::ProviderUnavailable(format!(
                                "Provider timed out after {timeout_secs}s"
                            ))),
                        ),
                    };
                    let latency_ms = start.elapsed().as_millis() as u64;
                    if let Some(guard) = probe_guard.as_mut() {
                        guard.disarm();
                    }
                    record_provider_span(performance, breakers, &kind, latency_ms, &result);
                    (kind, timeout_secs, timed_out, result)
                }
            })
            .collect();

        let results = futures::future::join_all(futures).await;

        let mut succeeded: Vec<String> = Vec::new();
        let mut failed: Vec<ProviderFailureRecord> = Vec::new();
        let mut all_results: Vec<(String, usize, SearchResult)> = Vec::new();
        let mut merged_answer_box: Option<AnswerBox> = None;
        let mut merged_related_questions: Vec<String> = Vec::new();
        let mut merged_content_previews: HashMap<String, String> = HashMap::new();
        let mut merged_semantic_scores: HashMap<String, f64> = HashMap::new();

        for (kind, timeout_secs, timed_out, result) in results {
            match result {
                Ok(output) => {
                    for (rank, item) in output.results.into_iter().enumerate() {
                        all_results.push((kind.clone(), rank, item));
                    }
                    if output.answer_box.is_some() && merged_answer_box.is_none() {
                        merged_answer_box = output.answer_box;
                    }
                    merged_related_questions.extend(output.related_questions);
                    merged_content_previews.extend(output.content_previews);
                    merged_semantic_scores.extend(output.semantic_scores);
                    succeeded.push(kind);
                }
                Err(e) => {
                    if timed_out {
                        tracing::warn!(
                            provider = %kind,
                            timeout_secs,
                            error = %e,
                            "Compound search provider timed out"
                        );
                    } else {
                        tracing::warn!(
                            provider = %kind,
                            error = %e,
                            "Compound search provider failed"
                        );
                    }
                    failed.push(ProviderFailureRecord {
                        kind,
                        error: e.to_string(),
                    });
                }
            }
        }

        let total_before_dedup = all_results.len();

        struct UrlEntry {
            url_original: String,
            title: String,
            description: Option<String>,
            source: Option<String>,
            published: Option<String>,
            oa_pdf_url: Option<String>,
            providers: Vec<String>,
            ranks: Vec<usize>,
        }

        let mut url_map: HashMap<String, UrlEntry> = HashMap::new();

        for (provider, rank, result) in all_results {
            let key = result_key(&result.url);
            match url_map.get_mut(&key) {
                Some(entry) => {
                    // Each provider counts once per page, at its best
                    // rank (results arrive in rank order). A provider that
                    // returned the page twice was counted as two providers
                    // and its two ranks were added together.
                    if !entry.providers.contains(&provider) {
                        entry.providers.push(provider);
                        entry.ranks.push(rank);
                    }
                    // Always prefer academic sources over web/search-engine sources
                    let is_academic = matches!(
                        result.source.as_deref(),
                        Some("arXiv") | Some("arxiv") | Some("semantic_scholar")
                    );
                    if is_academic && result.source.is_some() {
                        entry.source = result.source.clone();
                    }
                    // First provider to report a candidate OA copy wins; a
                    // later provider's None never clears it.
                    if entry.oa_pdf_url.is_none() {
                        entry.oa_pdf_url = result.oa_pdf_url;
                    }
                }
                None => {
                    url_map.insert(
                        key,
                        UrlEntry {
                            url_original: result.url,
                            title: result.title,
                            description: result.description,
                            source: result.source,
                            published: result.published,
                            oa_pdf_url: result.oa_pdf_url,
                            providers: vec![provider],
                            ranks: vec![rank],
                        },
                    );
                }
            }
        }

        let mut ranked: Vec<RankedResult> = url_map
            .into_iter()
            .map(|(key, entry)| {
                let provider_count = entry.providers.len();
                let best_rank = *entry.ranks.iter().min().unwrap_or(&0);
                let content_preview = merged_content_previews.get(&key).cloned();
                let semantic_score = merged_semantic_scores.get(&key).copied();
                let rrf_score = rrf_score(RRF_K, &entry.ranks);

                RankedResult {
                    title: entry.title,
                    url: entry.url_original,
                    description: entry.description,
                    source: entry.source,
                    published: entry.published,
                    oa_pdf_url: entry.oa_pdf_url,
                    rrf_score,
                    provider_count,
                    providers: entry.providers,
                    best_rank: Some(best_rank),
                    content_preview,
                    semantic_score,
                }
            })
            .collect();

        ranked.sort_by(|a, b| {
            b.rrf_score
                .partial_cmp(&a.rrf_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let duplicates_removed = total_before_dedup - ranked.len();

        CompoundSearchResult {
            query: query.query.clone(),
            strategy: strategy.to_string(),
            results: ranked,
            answer_box: merged_answer_box,
            related_questions: merged_related_questions,
            providers_queried,
            providers_succeeded: succeeded,
            providers_failed: failed,
            providers_skipped: skipped,
            total_before_dedup,
            duplicates_removed,
            extraction: None,
        }
    }

    pub async fn find_similar(
        &self,
        url: &str,
        num_results: u32,
    ) -> Result<ProviderSearchOutput, WebError> {
        match self.exa {
            Some(ref exa) => exa.find_similar(url, num_results).await,
            None => Err(WebError::NoProviderConfigured(
                "Exa provider not configured. Set HKASK_EXA_API_KEY to use web_find_similar."
                    .to_string(),
            )),
        }
    }

    pub async fn extract_with_fallback(
        &self,
        url: &str,
        opts: &ExtractOptions,
    ) -> Result<ExtractedContent, WebError> {
        // SSRF defense-in-depth: validate once at the pool boundary so each
        // provider in the fallback chain doesn't re-resolve DNS. The tool
        // layer (validate_tool_url_with_dns) is the outer gate; this is the
        // inner gate before any provider fetches the URL.
        validate_provider_url(url).await?;
        let mut failures: Vec<(String, WebError)> = Vec::new();
        let chain: Vec<&dyn WebExtractProvider> = self
            .extract_providers
            .iter()
            .map(|provider| provider.as_ref())
            .collect();
        let chain_len = chain.len();
        for (idx, provider) in chain.into_iter().enumerate() {
            match provider.extract(url, opts).await {
                Ok(extracted) => return Ok(extracted),
                Err(error) => {
                    let remaining_fallbacks = chain_len.saturating_sub(idx + 1);
                    tracing::warn!(
                        provider = provider.kind(),
                        remaining_fallbacks,
                        error = %error,
                        "Extract provider failed"
                    );
                    failures.push((provider.kind().to_string(), error));
                }
            }
        }
        Err(chain_error(failures))
    }

    /// Score each configured search provider against a query + intent hint,
    /// returning ranked recommendations. This is the metacognitive surface:
    /// `web_search` calls it on every tool-selected path — the `intent`
    /// pick queries the top configured recommendation, and every other
    /// selection path (quick, web, news, deep) surfaces the ranking in the
    /// response's `provider_recommendations` as the audit trail. The
    /// quick strategy's pick (`pick_quick_provider`) shares the same
    /// live-merged model (`live_merged_score`) — one feedback loop, two
    /// consumers.
    ///
    /// Explicit-only providers (keyless Semantic Scholar, paid Google
    /// Scholar/Books) are excluded: they run only when the caller names
    /// them via `provider=`, which bypasses this ranking entirely (F088).
    ///
    /// Scoring (lower is better):
    /// - Static: `cost_per_call_usd` + latency penalty (Fast=0, Medium=0.5, Slow=1.0)
    /// - Intent match: -0.5 bonus when the provider's `best_for` includes the intent
    /// - Capability match: -0.3 bonus when the provider has a capability matching intent
    ///
    /// Layer 3 merges live success-rate and p50-latency penalties from the
    /// in-process `ProviderPerformanceAggregator`, fed by `reg.web.provider`
    /// spans. Below `MIN_SAMPLES_FOR_LIVE` (3), the static profile alone
    /// drives selection — the live data is too thin to trust.
    pub fn score_providers(
        &self,
        _query: &str,
        intent: Option<&str>,
    ) -> Vec<ProviderRecommendation> {
        // F088: an explicit-only provider must never be auto-selected. The
        // intent path picks the top `configured` entry, so keyless Semantic
        // Scholar (explicit-only) would otherwise win academic intent on
        // cost. Explicit `provider=` calls bypass this ranking, so they
        // keep working.
        let registered_kinds: std::collections::HashSet<&str> =
            self.search_providers.iter().map(|p| p.kind()).collect();
        let configured_kinds: std::collections::HashSet<&str> = self
            .search_providers
            .iter()
            .filter(|p| !p.explicit_only())
            .map(|p| p.kind())
            .collect();

        // Pool-global: the live channel's health is one lock state shared by
        // every provider's recommendation (loop-register L23, S4).
        let live_degraded = crate::research::performance::live_channel_degraded(&self.performance);

        let mut recs: Vec<ProviderRecommendation> = PROVIDER_PROFILES
            .iter()
            .filter(|profile| {
                // A kind registered only as explicit-only is not an
                // automatic candidate; `provider=` still reaches it.
                !registered_kinds.contains(profile.kind) || configured_kinds.contains(profile.kind)
            })
            .map(|profile| {
                let configured = configured_kinds.contains(profile.kind);
                // Live-merged base (C3): the single scoring model shared
                // with the quick strategy's pick — static profile + live
                // success/p50 penalty.
                let (mut score, live_rationale) = self.live_merged_score(profile.kind);
                let mut rationale_parts: Vec<&str> = Vec::new();

                // Intent match bonus
                if let Some(intent) = intent {
                    if profile.best_for.contains(&intent) {
                        score -= 0.5;
                        rationale_parts.push("intent match");
                    }
                    // Capability match for specific intents
                    let provider = self
                        .search_providers
                        .iter()
                        .find(|p| p.kind() == profile.kind);
                    if let Some(p) = provider {
                        let caps = p.capabilities();
                        let cap_match = match intent {
                            "news" => caps.contains(&SearchCapability::News),
                            "freshness" => caps.contains(&SearchCapability::Freshness),
                            "semantic" => caps.contains(&SearchCapability::Semantic),
                            "transcript" => caps.contains(&SearchCapability::Transcript),
                            _ => false,
                        };
                        if cap_match {
                            score -= 0.3;
                            rationale_parts.push("capability match");
                        }
                    }
                }

                // Zero-penalty rationales still carry load-bearing news: the
                // poisoned-lock arm reports the degraded live channel at
                // penalty 0.0. Gating the rationale on the penalty is what
                // made that degradation silent (loop-register L23).
                rationale_parts.extend(live_rationale.iter());
                // Snapshot live stats for surfacing in the recommendation.
                // `None` below MIN_SAMPLES_FOR_LIVE — the model sees the static
                // profile alone until enough data accumulates.
                let live_stats =
                    crate::research::performance::snapshot_stats(&self.performance, profile.kind);

                // Unconfigured providers get a penalty so they rank below configured ones
                if !configured {
                    score += 10.0;
                    rationale_parts.push("not configured (no API key)");
                }

                let rationale = if rationale_parts.is_empty() {
                    format!(
                        "cost ${:.4}/call + {:?} latency",
                        profile.cost_per_call_usd, profile.latency_tier
                    )
                } else {
                    rationale_parts.join(", ")
                };

                ProviderRecommendation {
                    kind: profile.kind.to_string(),
                    score,
                    rationale,
                    configured,
                    live_success_rate: live_stats.as_ref().map(|s| s.success_rate),
                    live_p50_latency_ms: live_stats.as_ref().map(|s| s.p50_latency_ms),
                    live_sample_count: live_stats.as_ref().map(|s| s.sample_count),
                    live_stats_degraded: live_degraded,
                }
            })
            .collect();

        recs.sort_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.kind.cmp(&b.kind))
        });
        recs
    }

    pub fn search_provider_kinds(&self) -> Vec<String> {
        self.search_providers
            .iter()
            .map(|p| p.kind().to_string())
            .collect()
    }

    pub fn extract_provider_kinds(&self) -> Vec<String> {
        self.extract_providers
            .iter()
            .map(|p| p.kind().to_string())
            .collect()
    }

    pub fn provider_fingerprint(&self) -> String {
        let mut kinds: Vec<String> = self.search_provider_kinds();
        kinds.extend(self.extract_provider_kinds());
        if self.exa.is_some() {
            kinds.push("exa-similar".into());
        }
        kinds.sort();
        kinds.join(",")
    }

    /// R-13: free local health check — reports registered providers and their
    /// circuit-breaker state without firing paid search/extract requests.
    pub fn health_check_all(&self) -> Vec<ProviderHealthEntry> {
        let mut entries = Vec::new();
        // A poisoned lock still holds the registry's last state; recovering
        // it keeps the report honest (an unreadable registry is not "no
        // breaker tripped"), matching the codebase's other state locks.
        let breaker_reason = |kind: &str| {
            self.breakers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .check(kind)
        };
        for p in &self.search_providers {
            let k = p.kind().to_string();
            let err = breaker_reason(&k);
            entries.push(ProviderHealthEntry {
                kind: k,
                surface: "search".to_string(),
                healthy: err.is_none(),
                error: err,
            });
        }
        for p in &self.extract_providers {
            let k = p.kind().to_string();
            let err = breaker_reason(&k);
            entries.push(ProviderHealthEntry {
                kind: k,
                surface: "extract".to_string(),
                healthy: err.is_none(),
                error: err,
            });
        }
        if self.exa.is_some() {
            let err = breaker_reason("exa");
            entries.push(ProviderHealthEntry {
                kind: "exa-similar".to_string(),
                surface: "find_similar".to_string(),
                healthy: err.is_none(),
                error: err,
            });
        }
        entries
    }
}

// WebSearchPort implementation - ProviderPool as the adapter

#[async_trait]
impl WebSearchPort for ProviderPool {
    async fn search(
        &self,
        query: &SearchQuery,
        strategy: SearchStrategy,
        provider: Option<&str>,
    ) -> Result<CompoundSearchResult, WebError> {
        // N1: CapabilityContext removed; Tool dispatch is enforced at the
        // membrane (GovernedTool), not at the port.
        if query.query.is_empty() {
            return Err(WebError::BadArgs("query must not be empty".into()));
        }
        if query.query.len() > MAX_QUERY_LENGTH {
            return Err(WebError::BadArgs(format!(
                "query exceeds maximum length of {} characters",
                MAX_QUERY_LENGTH
            )));
        }

        let fused = provider.is_none() && strategy != SearchStrategy::Quick;
        let mut compound = if let Some(kind) = provider {
            // Explicit provider override — single provider, no fusion, no
            // fallback. The caller picked deliberately (from the intent
            // ranking surfaced in provider_recommendations, or web_ping's
            // provider list). An unrecognized name is a closed-set mistake
            // (BadArgs); a recognized-but-unconfigured one is a credential
            // gap (NoProviderConfigured) — see search_single_provider.
            self.search_single_provider(kind, query).await?
        } else if strategy == SearchStrategy::Quick {
            // Quick strategy: pick the single best-scored keyword-capable
            // provider, not blind first-Ok-wins fallback. C3: the pick uses
            // the live-merged scoring (static profile + live success/p50
            // penalties from the reg.web.provider feedback loop) — the same
            // model as score_providers' ranking — so a provider that keeps
            // failing drops out of quick automatically. Below
            // MIN_SAMPLES_FOR_LIVE this reduces to the static pick.
            let picked = self.pick_quick_provider()?;
            self.search_single_provider(picked, query).await?
        } else {
            // N4: before dispatching a compound search, verify the strategy's
            // provider filter actually matches at least one configured provider.
            // Without this, `strategy: "news"` silently returns 0 results when
            // no News-capable provider has an API key (Brave/SerpAPI absent),
            // and the user sees an empty result with no explanation.
            if let ProviderFilter::Capabilities(ref caps) = strategy.provider_filter() {
                let has_match = self.search_providers.iter().any(|p| {
                    let p_caps = p.capabilities();
                    caps.iter().all(|c| p_caps.contains(c))
                });
                if !has_match {
                    return Err(WebError::ProviderUnavailable(format!(
                        "No providers configured for strategy '{strategy}'. \
                         Required capabilities: {:?}. Set the corresponding API key.",
                        caps
                    )));
                }
            }
            // Deep strategy: request more results from each provider for a broader
            // RRF candidate pool, giving fusion more signal to dedup and rank.
            let search_query = if strategy == SearchStrategy::Deep {
                SearchQuery {
                    num_results: query.num_results.saturating_mul(2).min(50),
                    ..query.clone()
                }
            } else {
                query.clone()
            };
            self.search_compound(&search_query, strategy).await
        };

        heuristic_order(&mut compound.results, fused);

        // Deep strategy: extract content from top domain-eligible results to
        // enrich the response. This populates content_preview, giving users
        // actual page content alongside the link and snippet — the key
        // differentiation from Web. Domain filtering runs BEFORE selecting
        // top_urls so off-domain hits are never fetched, and the post-redirect
        // final URL is checked again before attaching content_preview.
        if strategy == SearchStrategy::Deep && !compound.results.is_empty() {
            let opts = ExtractOptions {
                format: "markdown".to_string(),
                main_content_only: true,
                wait_for_ms: 0,
            };
            let top_urls: Vec<String> = compound
                .results
                .iter()
                .filter(|r| {
                    crate::evidence_service::search_url_in_domains(
                        &r.url,
                        &query.include_domains,
                        &query.exclude_domains,
                    )
                })
                .take(3)
                .map(|r| r.url.clone())
                .collect();
            let extract_timeout = std::time::Duration::from_secs(COMPOUND_PROVIDER_TIMEOUT_SECS);
            let futures: Vec<_> = top_urls
                .into_iter()
                .map(|url| {
                    let opts = opts.clone();
                    let include_domains = query.include_domains.clone();
                    let exclude_domains = query.exclude_domains.clone();
                    async move {
                        match tokio::time::timeout(
                            extract_timeout,
                            self.extract_with_fallback(&url, &opts),
                        )
                        .await
                        {
                            Ok(Ok(content)) => {
                                if !crate::evidence_service::search_url_in_domains(
                                    &content.url,
                                    &include_domains,
                                    &exclude_domains,
                                ) {
                                    tracing::warn!(
                                        target: "hkask.web",
                                        requested_url = %url,
                                        final_url = %content.url,
                                        "Deep search content extraction redirected outside requested domain boundary — dropping preview"
                                    );
                                    return (
                                        url.clone(),
                                        None,
                                        Some(ExtractionFailureRecord {
                                            url,
                                            reason: format!(
                                                "final URL outside requested domain boundary: {}",
                                                content.url
                                            ),
                                        }),
                                    );
                                }
                                (url, Some(content.content), None)
                            }
                            Ok(Err(e)) => {
                                tracing::debug!(
                                    url = %url,
                                    error = %e,
                                    "Deep search content extraction failed"
                                );
                                (
                                    url.clone(),
                                    None,
                                    Some(ExtractionFailureRecord {
                                        url,
                                        reason: e.to_string(),
                                    }),
                                )
                            }
                            Err(_) => {
                                tracing::debug!(
                                    url = %url,
                                    timeout_secs = COMPOUND_PROVIDER_TIMEOUT_SECS,
                                    "Deep search content extraction timed out"
                                );
                                (
                                    url.clone(),
                                    None,
                                    Some(ExtractionFailureRecord {
                                        url,
                                        reason: format!(
                                            "extraction timed out after {COMPOUND_PROVIDER_TIMEOUT_SECS}s"
                                        ),
                                    }),
                                )
                            }
                        }
                    }
                })
                .collect();
            let extracted = futures::future::join_all(futures).await;
            let mut extraction = ExtractionMetadata {
                attempted: extracted.len(),
                succeeded: 0,
                failures: Vec::new(),
            };
            for (url, content, failure) in extracted {
                if let Some(failure) = failure {
                    extraction.failures.push(failure);
                }
                if let Some(content) = content {
                    extraction.succeeded += 1;
                    if let Some(r) = compound.results.iter_mut().find(|r| r.url == url) {
                        // R-07: keep whichever preview is longer (never shrink a
                        // longer search-engine preview down to 500 chars).
                        let extracted_preview: String = content.chars().take(500).collect();
                        let existing_len = r
                            .content_preview
                            .as_deref()
                            .map(|p| p.chars().count())
                            .unwrap_or(0);
                        if extracted_preview.chars().count() > existing_len {
                            r.content_preview = Some(extracted_preview);
                        }
                    }
                }
            }
            compound.extraction = Some(extraction);
        }

        Ok(compound)
    }

    async fn find_similar(
        &self,
        url: &str,
        num_results: u32,
    ) -> Result<ProviderSearchOutput, WebError> {
        self.find_similar(url, num_results).await
    }

    async fn extract(
        &self,
        url: &str,
        opts: &ExtractOptions,
    ) -> Result<ExtractedContent, WebError> {
        self.extract_with_fallback(url, opts).await
    }

    async fn resolve_paper_id(
        &self,
        id: &crate::research::paper_id::PaperId,
    ) -> Result<Option<PaperMetadata>, WebError> {
        match &self.openalex {
            Some(provider) => provider.resolve(id).await,
            None => Err(WebError::NoProvider),
        }
    }

    /// Bibliographic title resolution: Crossref's `query.bibliographic`
    /// search returns up to `rows` candidate works (DOI, title, year,
    /// venue, first author), most relevant first. Every candidate is
    /// surfaced — a title search can hit a different work than intended,
    /// so the caller verifies the match before trusting the resolution.
    /// `Ok(vec![])` is a legitimate outcome (no registered work matches).
    async fn resolve_title(
        &self,
        title: &str,
        rows: u32,
    ) -> Result<Vec<CrossrefCandidate>, WebError> {
        match &self.crossref {
            Some(provider) => provider.search_bibliographic(title, rows).await,
            None => Err(WebError::NoProvider),
        }
    }

    async fn health_check(&self) -> Vec<ProviderHealthEntry> {
        self.health_check_all()
    }

    fn provider_fingerprint(&self) -> String {
        ProviderPool::provider_fingerprint(self)
    }

    fn provider_kinds(&self) -> Vec<String> {
        self.search_provider_kinds()
    }

    fn score_providers(&self, query: &str, intent: Option<&str>) -> Vec<ProviderRecommendation> {
        ProviderPool::score_providers(self, query, intent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The static profile table is the live provider set: a removed
    /// provider's profile must not linger in recommendation scoring.
    #[test]
    fn provider_profiles_are_the_live_set() {
        let kinds: Vec<&str> = PROVIDER_PROFILES.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [
                "tavily",
                "brave",
                "exa",
                "serpapi",
                "openalex",
                "arxiv",
                "semantic_scholar",
            ]
        );
    }

    /// Recognized provider names are the live credential/free sets.
    #[test]
    fn known_provider_kinds_are_the_live_set() {
        for kind in ["tavily", "brave", "exa", "serpapi", "google_scholar"] {
            assert!(
                matches!(known_provider_kind(kind), KnownProviderKind::Credential(_)),
                "{kind}"
            );
        }
        for kind in ["openalex", "arxiv", "semantic_scholar"] {
            assert!(
                matches!(known_provider_kind(kind), KnownProviderKind::Free),
                "{kind}"
            );
        }
    }

    #[tokio::test]
    async fn provider_response_reader_bounds_the_body_before_parsing() {
        let body = "x".repeat(2_048);
        let raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (url, _hits) = crate::test_support::http_fixture(Arc::new(raw.into_bytes())).await;
        let response = reqwest::get(&url).await.expect("fixture response");
        let error = read_provider_response_text_with_limit(response, "fixture", 1_024)
            .await
            .expect_err("body over the explicit cap must fail");
        assert!(
            error.to_string().contains("1024-byte limit"),
            "unexpected error: {error}"
        );
    }

    /// Stub provider for testing the quick pick and pool-surface pins.
    /// Returns a fixed kind and keyword capability — enough for the scorer
    /// to exercise the static profile table.
    struct StubProvider {
        kind: &'static str,
    }

    #[async_trait]
    impl WebSearchProvider for StubProvider {
        fn kind(&self) -> &str {
            self.kind
        }
        fn capabilities(&self) -> Vec<SearchCapability> {
            vec![SearchCapability::Keyword]
        }
        async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
            Err(WebError::NoProvider)
        }
    }

    /// Extract-surface stub — same fixed kind, for the pool-surface pin.
    struct StubExtractProvider {
        kind: &'static str,
    }

    #[async_trait]
    impl WebExtractProvider for StubExtractProvider {
        fn kind(&self) -> &str {
            self.kind
        }
        async fn extract(
            &self,
            _url: &str,
            _opts: &ExtractOptions,
        ) -> Result<ExtractedContent, WebError> {
            Err(WebError::NoProvider)
        }
    }

    /// A brave+tavily stub pool — the shared fixture of the scorer and
    /// quick-pick tests.
    fn brave_tavily_pool() -> ProviderPool {
        ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "brave" }),
                Box::new(StubProvider { kind: "tavily" }),
            ],
            Vec::new(),
            None,
            None,
            None,
        )
    }

    /// A one-brave-stub pool plus a five-result test query — the shared
    /// fixture of the closed-set error tests.
    fn brave_pool_and_query() -> (ProviderPool, SearchQuery) {
        let pool = ProviderPool::new(
            vec![Box::new(StubProvider { kind: "brave" })],
            Vec::new(),
            None,
            None,
            None,
        );
        let query = SearchQuery {
            query: "test".to_string(),
            num_results: 5,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            freshness: None,
            intent: None,
        };
        (pool, query)
    }

    /// An always-fail provider that counts its calls — the breaker pins.
    struct FailingCountingProvider {
        kind: &'static str,
        calls: Arc<AtomicU32>,
    }

    #[async_trait]
    impl WebSearchProvider for FailingCountingProvider {
        fn kind(&self) -> &str {
            self.kind
        }
        fn capabilities(&self) -> Vec<SearchCapability> {
            vec![SearchCapability::Keyword]
        }
        async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(WebError::RateLimited("test throttle".to_string()))
        }
    }

    /// expect: "Fusion skips a provider whose breaker opened (3 consecutive
    /// failures) — the skip is surfaced as providers_skipped with the
    /// reason, NOT as providers_failed, and the provider is not queried
    /// again until the cooldown expires." (The 2026-11-01 incident: S2
    /// 429'd on every fusion call for 2+ minutes with nothing in the
    /// server remembering between calls.)
    #[tokio::test]
    async fn compound_skips_breaker_open_providers() {
        let calls = Arc::new(AtomicU32::new(0));
        let pool = ProviderPool::new(
            vec![Box::new(FailingCountingProvider {
                kind: "flaky",
                calls: calls.clone(),
            })],
            Vec::new(),
            None,
            None,
            None,
        );
        let (_, query) = brave_pool_and_query();
        // Three failing fusion calls open the breaker (threshold 3).
        for _ in 0..crate::research::breaker::BREAKER_FAILURE_THRESHOLD {
            let result = pool.search_compound(&query, SearchStrategy::Web).await;
            assert!(
                result.providers_failed.iter().any(|f| f.kind == "flaky"),
                "below the threshold the provider is queried and fails visibly"
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // The fourth fusion skips: not queried, surfaced as skipped — a
        // skip is not a failure, so providers_failed stays empty.
        let result = pool.search_compound(&query, SearchStrategy::Web).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "a breaker-open provider must not be queried again"
        );
        assert!(
            result.providers_failed.is_empty(),
            "a skip is not a failure"
        );
        assert_eq!(result.providers_skipped.len(), 1);
        assert_eq!(result.providers_skipped[0].kind, "flaky");
        assert!(
            result.providers_skipped[0]
                .reason
                .contains("circuit breaker open"),
            "reason names the state: {}",
            result.providers_skipped[0].reason
        );
        assert!(!result.providers_queried.iter().any(|p| p.kind == "flaky"));
    }

    /// expect: "An explicit provider call probes despite an open breaker —
    /// the breaker governs automatic fan-out only; a deliberate
    /// `provider=` pick is the caller's own choice." The probe's outcome
    /// still feeds the breaker.
    #[tokio::test]
    async fn explicit_provider_calls_probe_despite_open_breaker() {
        let calls = Arc::new(AtomicU32::new(0));
        let pool = ProviderPool::new(
            vec![Box::new(FailingCountingProvider {
                kind: "flaky",
                calls: calls.clone(),
            })],
            Vec::new(),
            None,
            None,
            None,
        );
        let (_, query) = brave_pool_and_query();
        for _ in 0..crate::research::breaker::BREAKER_FAILURE_THRESHOLD {
            pool.search_compound(&query, SearchStrategy::Web).await;
        }
        let result = pool
            .search_single_provider("flaky", &query)
            .await
            .expect("explicit call probes and returns the failure record");
        assert_eq!(calls.load(Ordering::SeqCst), 4, "the probe made a request");
        assert!(
            !result.providers_failed.is_empty(),
            "the probe's failure is surfaced"
        );
    }

    /// expect: "The pacer spaces request initiations at the provider's own
    /// minimum interval" — the 2026-11-01 storm fix.
    #[tokio::test]
    async fn pacer_spaces_request_initiations() {
        let pacer = ProviderPacer::new(Duration::from_millis(120));
        let start = std::time::Instant::now();
        pacer
            .wait_turn(Duration::from_secs(5))
            .await
            .expect("first turn");
        pacer
            .wait_turn(Duration::from_secs(5))
            .await
            .expect("second turn");
        assert!(
            start.elapsed() >= Duration::from_millis(100),
            "the second call must wait out the interval: {:?}",
            start.elapsed()
        );
    }

    /// expect: "A queued request whose wait would exceed the budget is
    /// refused fast with RateLimited naming the backlog — the request is
    /// NOT sent, and no opaque timeout burns the budget."
    #[tokio::test]
    async fn pacer_refuses_when_backlog_exceeds_budget() {
        let pacer = ProviderPacer::new(Duration::from_secs(30));
        pacer
            .wait_turn(Duration::from_secs(1))
            .await
            .expect("first turn");
        let start = std::time::Instant::now();
        let error = pacer
            .wait_turn(Duration::from_secs(1))
            .await
            .expect_err("backlog beyond budget must refuse");
        assert!(matches!(error, WebError::RateLimited(_)));
        let message = error.to_string();
        assert!(message.contains("request not sent"), "{message}");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "the refusal must be fast"
        );
    }

    /// expect: "Under a concurrent burst where min_interval <= max_wait (the
    /// real arXiv 3s/6s and Semantic Scholar 1s/20s regime), callers whose
    /// cumulative queue wait exceeds max_wait are refused immediately with
    /// RateLimited instead of blocking on the lock and burning the timeout."
    #[tokio::test]
    async fn pacer_refuses_concurrent_burst_beyond_cumulative_budget() {
        let pacer = std::sync::Arc::new(ProviderPacer::new(Duration::from_millis(60)));
        let max_wait = Duration::from_millis(130); // allows 0ms, 60ms, 120ms; refuses 180ms

        let mut handles = Vec::new();
        for _ in 0..4 {
            let p = std::sync::Arc::clone(&pacer);
            handles.push(tokio::spawn(async move {
                let started = std::time::Instant::now();
                let res = p.wait_turn(max_wait).await;
                (res, started.elapsed())
            }));
        }

        let mut ok_count = 0usize;
        let mut rejected_fast = 0usize;
        for h in handles {
            let (res, elapsed) = h.await.expect("task");
            match res {
                Ok(()) => ok_count += 1,
                Err(WebError::RateLimited(_)) => {
                    assert!(
                        elapsed < Duration::from_millis(40),
                        "refused burst caller should not sleep first: {elapsed:?}"
                    );
                    rejected_fast += 1;
                }
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        assert_eq!(ok_count, 3, "three callers fit within 130ms budget");
        assert_eq!(rejected_fast, 1, "fourth caller must be refused fast");
    }

    /// expect: "arXiv fails faster than the pool-wide flat budget — its
    /// slow-walk stalls (observed 2026-11-01) must not dominate fusion
    /// latency for the full 20s."
    #[test]
    fn arxiv_compound_budget_is_tighter_than_the_pool_default() {
        let arxiv = ArxivProvider::new().expect("arxiv provider");
        assert_eq!(arxiv.compound_timeout_secs(), 10);
        let stub = StubProvider { kind: "brave" };
        assert_eq!(stub.compound_timeout_secs(), COMPOUND_PROVIDER_TIMEOUT_SECS);
    }

    /// expect: "PDF URL detection keys on the path suffix, case-insensitive,
    /// ignoring query strings and fragments."
    #[test]
    fn url_looks_like_pdf_matches_path_not_query() {
        assert!(url_looks_like_pdf("https://example.com/paper.pdf"));
        assert!(url_looks_like_pdf("https://example.com/PAPER.PDF?x=1"));
        assert!(url_looks_like_pdf("https://example.com/a.pdf#page=2"));
        assert!(!url_looks_like_pdf("https://example.com/paper.pdfx"));
        assert!(!url_looks_like_pdf("https://example.com/paper.html"));
        assert!(!url_looks_like_pdf(
            "https://example.com/pdf?file=report.pdf"
        ));
    }

    /// expect: when every extract provider fails, the caller is told what
    /// each one said, under the kind of the first that tried — not only
    /// the last fallback's reason for declining.
    #[test]
    fn a_failed_extract_chain_reports_every_provider_under_the_first_kind() {
        let error = chain_error(vec![
            (
                "scraper".to_string(),
                WebError::ProviderError("scraper extract error 400 Bad Request".to_string()),
            ),
            (
                "rawfetch".to_string(),
                WebError::ProviderError("RawFetch request failed".to_string()),
            ),
        ]);
        let message = error.to_string();
        assert!(message.contains("scraper: "), "{message}");
        assert!(message.contains("400 Bad Request"), "{message}");
        assert!(message.contains("rawfetch: "), "{message}");

        // The first provider's kind decides the classification.
        let limited = chain_error(vec![
            (
                "scraper".to_string(),
                WebError::RateLimited("429".to_string()),
            ),
            (
                "rawfetch".to_string(),
                WebError::ProviderError("x".to_string()),
            ),
        ]);
        assert!(matches!(limited, WebError::RateLimited(_)), "{limited}");

        // One failure is returned unchanged; none is the no-provider case.
        let single = chain_error(vec![(
            "rawfetch".to_string(),
            WebError::ProviderUnavailable("RawFetch request failed".to_string()),
        )]);
        assert_eq!(
            single.to_string(),
            "Provider unavailable: RawFetch request failed"
        );
        assert!(matches!(chain_error(Vec::new()), WebError::NoProvider));
    }

    /// expect: the merge key treats scheme, host case, default port and
    /// fragment as the same page, and keeps path and query case.
    #[test]
    fn result_key_merges_one_page_and_keeps_distinct_pages_apart() {
        let key = result_key("https://en.wikipedia.org/wiki/Mean_reciprocal_rank");
        for same in [
            "http://en.wikipedia.org/wiki/Mean_reciprocal_rank",
            "https://EN.Wikipedia.org/wiki/Mean_reciprocal_rank",
            "https://en.wikipedia.org:443/wiki/Mean_reciprocal_rank",
            "http://en.wikipedia.org:80/wiki/Mean_reciprocal_rank#History",
            "  https://en.wikipedia.org/wiki/Mean_reciprocal_rank ",
        ] {
            assert_eq!(result_key(same), key, "{same}");
        }
        for different in [
            "https://en.wikipedia.org/wiki/Mean_Reciprocal_Rank",
            "https://en.wikipedia.org/wiki/Mean_reciprocal_rank?action=history",
            "https://en.wikipedia.org:8443/wiki/Mean_reciprocal_rank",
            "https://de.wikipedia.org/wiki/Mean_reciprocal_rank",
            "https://en.wikipedia.org/wiki/Mean_reciprocal_rank/",
        ] {
            assert_ne!(result_key(different), key, "{different}");
        }
        assert_ne!(
            result_key("https://example.org/a?q=A"),
            result_key("https://example.org/a?q=a")
        );
        // Not a URL: its own key, unchanged.
        assert_eq!(result_key("not a url"), "not a url");
    }

    /// Extract stub that fails with a fixed provider message.
    struct FailingExtractProvider {
        kind: &'static str,
        message: &'static str,
    }

    #[async_trait]
    impl WebExtractProvider for FailingExtractProvider {
        fn kind(&self) -> &str {
            self.kind
        }
        async fn extract(
            &self,
            _url: &str,
            _opts: &ExtractOptions,
        ) -> Result<ExtractedContent, WebError> {
            Err(WebError::ProviderError(self.message.to_string()))
        }
    }

    /// expect: the pool's extract chain hands every provider's failure to
    /// the caller, in chain order. Before, only the last provider's error
    /// survived: a scraper's 400 was reported as RawFetch's failure.
    /// The URL is a literal public address, so validation resolves nothing
    /// and the stubs fetch nothing.
    #[tokio::test]
    async fn extract_with_fallback_reports_each_provider_that_failed() {
        let pool = ProviderPool::new(
            Vec::new(),
            vec![
                Box::new(FailingExtractProvider {
                    kind: "scraper",
                    message: "scraper extract error 400 Bad Request",
                }),
                Box::new(FailingExtractProvider {
                    kind: "rawfetch",
                    message: "RawFetch request failed",
                }),
            ],
            None,
            None,
            None,
        );
        let opts = ExtractOptions {
            format: "markdown".to_string(),
            main_content_only: true,
            wait_for_ms: 0,
        };
        let error = pool
            .extract_with_fallback("https://93.184.216.34/page", &opts)
            .await
            .expect_err("both providers fail");
        let message = error.to_string();
        let scraper = message
            .find("scraper: ")
            .unwrap_or_else(|| panic!("names scraper: {message}"));
        let rawfetch = message
            .find("rawfetch: ")
            .unwrap_or_else(|| panic!("names rawfetch: {message}"));
        assert!(scraper < rawfetch, "chain order: {message}");
        assert!(message.contains("400 Bad Request"), "{message}");
        assert!(matches!(error, WebError::ProviderError(_)), "{error}");
    }

    /// R-03 pin (mcp-tool-review): health entries carry the pool surface
    /// they serve. The same provider kind registers once per surface it
    /// serves (exa: search+find_similar) — without the label, the ping's
    /// health list shows indistinguishable duplicate kinds and the caller
    /// cannot tell which registration is unhealthy.
    #[tokio::test]
    async fn health_entries_label_the_pool_surface() {
        let pool = ProviderPool::new(
            vec![Box::new(StubProvider { kind: "stub" })],
            vec![Box::new(StubExtractProvider { kind: "stub" })],
            None,
            None,
            None,
        );
        let entries = pool.health_check_all();
        assert_eq!(entries.len(), 2, "one entry per surface registration");
        let surfaces: Vec<&str> = entries.iter().map(|e| e.surface.as_str()).collect();
        assert!(surfaces.contains(&"search"), "surfaces: {surfaces:?}");
        assert!(surfaces.contains(&"extract"), "surfaces: {surfaces:?}");
        // The distinguishability contract: every (kind, surface) pair is
        // unique — two same-kind registrations are two distinct rows.
        let mut pairs: Vec<(&str, &str)> = entries
            .iter()
            .map(|e| (e.kind.as_str(), e.surface.as_str()))
            .collect();
        pairs.sort();
        pairs.dedup();
        assert_eq!(
            pairs.len(),
            entries.len(),
            "every (kind, surface) pair is unique: {pairs:?}"
        );
    }

    /// The quick pick must select the lowest-cost, fastest-latency provider
    /// from the static profile table — not blind first-Ok-wins. This pins
    /// the deliberate-selection behavior (and the static layer of the
    /// live-merged model): `quick` strategy picks Brave ($0.002, Fast) over
    /// Tavily ($0.003, Fast) over Exa ($0.01, Medium).
    #[test]
    fn pick_quick_provider_prefers_lower_cost_faster_latency() {
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "exa" }),
                Box::new(StubProvider { kind: "tavily" }),
                Box::new(StubProvider { kind: "brave" }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        assert_eq!(
            pool.pick_quick_provider().expect("quick pick"),
            "brave",
            "quick strategy must pick the lowest-cost fastest-latency provider, \
             not blind first-Ok-wins fallback"
        );
    }

    /// The free scholarly providers are profiled (C4b) at cost 0 + Medium
    /// latency — they tie at the same 0.5 static score the former neutral
    /// fallback gave them, so equal scores still tie-break alphabetically
    /// for determinism (and quick's scoring is unchanged by the profiling).
    #[test]
    fn pick_quick_provider_equal_scores_tie_break_alphabetically() {
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "arxiv" }),
                Box::new(StubProvider {
                    kind: "semantic_scholar",
                }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        assert_eq!(
            pool.pick_quick_provider().expect("quick pick"),
            "arxiv",
            "equal-score providers should tie-break alphabetically for determinism"
        );
    }

    /// C4b must not change quick's picks: the free providers' Medium
    /// latency keeps their static score at the former neutral 0.5, so a
    /// configured cheap keyword provider still wins quick.
    #[test]
    fn pick_quick_provider_still_prefers_a_configured_paid_keyword_provider() {
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "brave" }),
                Box::new(StubProvider { kind: "arxiv" }),
                Box::new(StubProvider { kind: "openalex" }),
                Box::new(StubProvider {
                    kind: "semantic_scholar",
                }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        assert_eq!(
            pool.pick_quick_provider().expect("quick pick"),
            "brave",
            "profiling the free providers must not change quick's pick"
        );
    }

    /// C3: the quick pick reads the live feedback loop. Brave wins the
    /// static layer ($0.002 < $0.003), but after enough live failures
    /// (≥ MIN_SAMPLES_FOR_LIVE, success rate < 0.5 → +2.0 penalty) the
    /// pick must flip to tavily — a persistently failing provider drops
    /// out of quick automatically, the behavior the static-only pick
    /// could not deliver.
    #[test]
    fn pick_quick_provider_drops_a_persistently_failing_provider() {
        let pool = brave_tavily_pool();
        // Static pick: brave.
        assert_eq!(pool.pick_quick_provider().expect("quick pick"), "brave");
        // Record enough failures for brave to cross MIN_SAMPLES_FOR_LIVE
        // with a success rate under 0.5.
        {
            let mut agg = pool.performance.lock().expect("performance lock");
            for _ in 0..3 {
                agg.record_outcome(
                    "brave",
                    crate::research::performance::ProviderOutcome {
                        latency_ms: 100,
                        success: false,
                    },
                );
            }
        }
        // Live-merged pick: tavily — brave's +2.0 penalty dwarfs the
        // 0.001 static gap.
        assert_eq!(
            pool.pick_quick_provider().expect("quick pick"),
            "tavily",
            "live failures must flip the quick pick — the feedback loop drives \
             selection, not just reporting"
        );
    }

    /// C4b: the free scholarly providers carry profiles, so the ranking —
    /// the audit trail for what the tool would pick — includes them. A
    /// keys-free pool (free providers only, exactly the production state
    /// without API keys) must show all three configured, and quick's pick
    /// must be a ranked entry — the audit gap this change closes.
    #[test]
    fn score_providers_ranks_the_free_scholarly_providers() {
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "openalex" }),
                Box::new(StubProvider { kind: "arxiv" }),
                Box::new(StubProvider {
                    kind: "semantic_scholar",
                }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        let recs = pool.score_providers("scholarly probe", None);
        for kind in ["openalex", "arxiv", "semantic_scholar"] {
            let rec = recs
                .iter()
                .find(|r| r.kind == kind)
                .unwrap_or_else(|| panic!("free provider {kind} missing from the ranking"));
            assert!(
                rec.configured,
                "{kind} is registered — must read as configured"
            );
        }
        // The audit closes: quick's pick is a ranked entry.
        let picked = pool.pick_quick_provider().expect("quick pick");
        assert!(
            recs.iter().any(|r| r.kind == picked),
            "quick picked {picked} but the ranking does not contain it"
        );
    }

    /// C4b's honest consequence, pinned deliberately: under an academic
    /// intent the free scholarly providers (purpose-built, cost 0) top the
    /// paid semantic engines — they win by exactly the cost gap — so the
    /// intent path routes academic queries to the free sources.
    #[test]
    fn score_providers_academic_intent_prefers_free_scholarly_sources() {
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "arxiv" }),
                Box::new(StubProvider { kind: "exa" }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        let recs = pool.score_providers("graph neural networks", Some("academic"));
        let arxiv = recs
            .iter()
            .find(|r| r.kind == "arxiv")
            .expect("arxiv ranked");
        let exa = recs.iter().find(|r| r.kind == "exa").expect("exa ranked");
        assert!(arxiv.configured && exa.configured);
        assert!(
            arxiv.score < exa.score,
            "academic intent must prefer the free scholarly source \
             (arxiv={}, exa={})",
            arxiv.score,
            exa.score
        );
        assert_eq!(recs[0].kind, "arxiv");
    }

    /// F088: keyless Semantic Scholar is explicit-only, so automatic
    /// intent routing must not recommend it — even when the other free
    /// scholarly providers are failure-penalized and it would win on static
    /// cost. The explicit `provider=` path still reaches it.
    #[tokio::test]
    async fn explicit_only_semantic_scholar_is_not_auto_recommended_but_stays_callable()
    -> Result<(), WebError> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let pool = ProviderPool::new(
            vec![
                Box::new(StubProvider { kind: "arxiv" }),
                Box::new(StubProvider { kind: "openalex" }),
                Box::new(CountingStub {
                    kind: "semantic_scholar",
                    explicit: true,
                    calls: calls.clone(),
                }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        // Push the automatic scholarly candidates down so the explicit-only
        // provider would top the ranking if it were eligible.
        {
            let mut agg = pool.performance.lock().unwrap();
            for kind in ["arxiv", "openalex"] {
                for _ in 0..4 {
                    agg.record_outcome(
                        kind,
                        crate::research::performance::ProviderOutcome {
                            latency_ms: 100,
                            success: false,
                        },
                    );
                }
            }
        }

        let recs = pool.score_providers("graph neural networks", Some("academic"));
        assert!(
            !recs.iter().any(|r| r.kind == "semantic_scholar"),
            "explicit-only provider must not be auto-recommended: {recs:?}"
        );
        assert_ne!(
            recs.iter().find(|r| r.configured).map(|r| r.kind.as_str()),
            Some("semantic_scholar"),
            "the intent pick must not be the explicit-only provider"
        );

        let query = SearchQuery {
            query: "graph neural networks".to_string(),
            num_results: 5,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            freshness: None,
            intent: Some("academic".to_string()),
        };
        pool.search(&query, SearchStrategy::Quick, Some("semantic_scholar"))
            .await?;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "explicit provider= must still reach the explicit-only provider"
        );
        Ok(())
    }

    /// `score_static` must return a lower score for cheaper + faster providers.
    #[test]
    fn score_static_lower_is_better() {
        let brave_score = score_static("brave");
        let exa_score = score_static("exa");
        assert!(
            brave_score < exa_score,
            "brave (${brave_score}) should score lower than exa (${exa_score}) — \
             cheaper + same-or-faster latency"
        );
    }

    /// `score_providers` must rank configured providers above unconfigured ones,
    /// and apply the intent-match bonus. This pins the metacognitive surface:
    /// the model reads ranked recommendations to pick deliberately.
    #[test]
    fn score_providers_ranks_configured_above_unconfigured() {
        // Build a pool with only Brave configured (no API keys for others).
        let brave = StubProvider { kind: "brave" };
        let pool = ProviderPool::new(vec![Box::new(brave)], Vec::new(), None, None, None);
        let recs = pool.score_providers("test query", None);
        // Brave (configured) should rank first; others get the +10 unconfigured penalty.
        assert_eq!(recs[0].kind, "brave");
        assert!(recs[0].configured, "top recommendation must be configured");
        for r in &recs[1..] {
            assert!(
                !r.configured,
                "lower recommendations should be unconfigured"
            );
            assert!(
                r.score > recs[0].score,
                "unconfigured must score higher (worse)"
            );
        }
    }

    /// `score_providers` must apply the intent-match bonus: a news intent
    /// should rank Brave (best_for includes "news") above Tavily (doesn't).
    #[test]
    fn score_providers_intent_match_ranks_higher() {
        let pool = brave_tavily_pool();
        let recs = pool.score_providers("latest AI news", Some("news"));
        // Brave (best_for includes "news") should rank above Tavily.
        assert_eq!(recs[0].kind, "brave");
        assert!(
            recs[0].score < recs.iter().find(|r| r.kind == "tavily").unwrap().score,
            "brave should score lower (better) than tavily for news intent"
        );
    }

    /// Live performance data (Layer 3): recording failures for a provider
    /// must push its score down via the live-penalty path. This pins the
    /// cybernetic feedback loop — the aggregator feeds back into selection.
    #[test]
    fn score_providers_live_penalty_applies_after_failures() {
        let pool = brave_tavily_pool();
        // Baseline: brave scores lower (better) than tavily (cheaper + faster).
        let baseline = pool.score_providers("test", None);
        let brave_baseline = baseline.iter().find(|r| r.kind == "brave").unwrap().score;
        let tavily_baseline = baseline.iter().find(|r| r.kind == "tavily").unwrap().score;
        assert!(brave_baseline < tavily_baseline);

        // Record 4 failures for brave (success rate 0.0 < 0.5 → +2.0 penalty).
        {
            let mut agg = pool.performance.lock().unwrap();
            for _ in 0..4 {
                agg.record_outcome(
                    "brave",
                    crate::research::performance::ProviderOutcome {
                        latency_ms: 100,
                        success: false,
                    },
                );
            }
        }

        // After failures, brave should score worse than tavily (the live
        // penalty overcomes the static cost advantage).
        let after = pool.score_providers("test", None);
        let brave_after = after.iter().find(|r| r.kind == "brave").unwrap().score;
        let tavily_after = after.iter().find(|r| r.kind == "tavily").unwrap().score;
        assert!(
            brave_after > tavily_after,
            "brave should score worse than tavily after 4 failures \
             (brave={brave_after}, tavily={tavily_after}) — live penalty must apply"
        );
        // Brave's score should have increased by the penalty.
        assert!(brave_after > brave_baseline);
        // Live stats should be surfaced.
        let brave_rec = after.iter().find(|r| r.kind == "brave").unwrap();
        assert_eq!(brave_rec.live_sample_count, Some(4));
        assert_eq!(brave_rec.live_success_rate, Some(0.0));
    }

    /// Below MIN_SAMPLES_FOR_LIVE (3), live penalties must NOT apply — the
    /// static profile alone drives selection. This pins the cold-start guard.
    #[test]
    fn score_providers_no_live_penalty_below_sample_threshold() {
        let brave = StubProvider { kind: "brave" };
        let pool = ProviderPool::new(vec![Box::new(brave)], Vec::new(), None, None, None);
        // Record 2 failures (below the 3-sample threshold).
        {
            let mut agg = pool.performance.lock().unwrap();
            for _ in 0..2 {
                agg.record_outcome(
                    "brave",
                    crate::research::performance::ProviderOutcome {
                        latency_ms: 100,
                        success: false,
                    },
                );
            }
        }
        let recs = pool.score_providers("test", None);
        let brave_rec = recs.iter().find(|r| r.kind == "brave").unwrap();
        // Live stats should be None (below threshold).
        assert!(brave_rec.live_sample_count.is_none());
        assert!(brave_rec.live_success_rate.is_none());
    }

    /// Stub that records whether it was searched, for routing tests.
    struct CountingStub {
        kind: &'static str,
        explicit: bool,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl WebSearchProvider for CountingStub {
        fn kind(&self) -> &str {
            self.kind
        }
        fn capabilities(&self) -> Vec<SearchCapability> {
            vec![SearchCapability::Keyword, SearchCapability::Semantic]
        }
        fn explicit_only(&self) -> bool {
            self.explicit
        }
        async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ProviderSearchOutput::default())
        }
    }

    /// expect: fused and quick searches never call an explicit-only provider
    /// (paid Google Scholar/Books), while `provider=` reaches it.
    #[tokio::test]
    async fn explicit_only_providers_run_only_when_named() -> Result<(), WebError> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let web_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let scholar_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let pool = ProviderPool::new(
            vec![
                Box::new(CountingStub {
                    kind: "brave",
                    explicit: false,
                    calls: web_calls.clone(),
                }),
                Box::new(CountingStub {
                    kind: "google_scholar",
                    explicit: true,
                    calls: scholar_calls.clone(),
                }),
            ],
            Vec::new(),
            None,
            None,
            None,
        );
        let query = SearchQuery {
            query: "industry economics".to_string(),
            num_results: 5,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            freshness: None,
            intent: None,
        };
        for strategy in [
            SearchStrategy::Web,
            SearchStrategy::Deep,
            SearchStrategy::Quick,
        ] {
            pool.search(&query, strategy, None).await?;
        }
        assert_eq!(
            scholar_calls.load(Ordering::SeqCst),
            0,
            "fused/quick search called an explicit-only provider"
        );
        assert!(web_calls.load(Ordering::SeqCst) >= 3);
        pool.search(&query, SearchStrategy::Quick, Some("google_scholar"))
            .await?;
        assert_eq!(
            scholar_calls.load(Ordering::SeqCst),
            1,
            "named provider was not called"
        );
        Ok(())
    }

    /// A provider name outside the closed set (typo, quoted value) is a
    /// caller mistake: BadArgs (→ invalid_argument) naming the registered
    /// kinds — NOT a credentials problem. Before the split, `"tavil"` and a
    /// quoted `"tavily"` both read as "set the API key", sending agents
    /// chasing credentials for a spelling error (observed live 2026-10-09).
    #[tokio::test]
    async fn single_provider_unknown_name_is_a_closed_set_error() {
        let (pool, query) = brave_pool_and_query();
        let err = pool
            .search_single_provider("tavil", &query)
            .await
            .expect_err("typo'd name must error");
        assert!(matches!(err, WebError::BadArgs(_)), "got {err:?}");
        let msg = err.to_string();
        assert!(msg.contains("Unknown provider 'tavil'"), "{msg}");
        assert!(
            msg.contains("brave"),
            "must name the registered kinds: {msg}"
        );
    }

    /// A recognized kind that isn't registered is a configuration gap:
    /// NoProviderConfigured (→ permission_denied) naming the env var that
    /// enables it — the agent's next move is the keychain, not a retry.
    #[tokio::test]
    async fn single_provider_known_unconfigured_names_the_credential() {
        let (pool, query) = brave_pool_and_query();
        let err = pool
            .search_single_provider("tavily", &query)
            .await
            .expect_err("unconfigured known kind must error");
        assert!(
            matches!(err, WebError::NoProviderConfigured(_)),
            "got {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains("HKASK_TAVILY_API_KEY"), "{msg}");
    }

    /// Free providers are always registered at construction — one absent
    /// from a pool is a construction anomaly, never a closed-set mistake.
    #[tokio::test]
    async fn single_provider_free_kind_absence_is_a_construction_anomaly() {
        let (pool, query) = brave_pool_and_query();
        let err = pool
            .search_single_provider("openalex", &query)
            .await
            .expect_err("absent free kind must error");
        assert!(
            matches!(err, WebError::NoProviderConfigured(_)),
            "got {err:?}"
        );
        assert!(err.to_string().contains("construction"), "{}", err);
    }

    /// S4 (loop-register L23): a degraded live-performance channel must be
    /// surfaced, never silently read as "live data says this provider is
    /// fine". Poisoning the pool's performance mutex is the degraded state;
    /// before this contract the caller dropped zero-penalty rationales, so
    /// the poisoned arm's degradation message never reached the
    /// recommendation.
    #[test]
    fn poisoned_performance_channel_surfaces_the_degradation_in_every_recommendation() {
        let pool = ProviderPool::new(vec![], vec![], None, None, None);
        // Poison the channel: a panic while holding the lock poisons the
        // std Mutex permanently — the exact degraded state under test.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = pool.performance.lock().expect("lock before poisoning");
            panic!("poison the performance channel");
        }));
        let recs = pool.score_providers("query", None);
        assert!(
            !recs.is_empty(),
            "the static profile table always yields recommendations"
        );
        for rec in &recs {
            assert!(
                rec.rationale.contains("live performance unavailable"),
                "a degraded live channel must be surfaced in the rationale — got: {}",
                rec.rationale
            );
        }
    }

    /// The machine-readable half of the S4 contract: `live_stats_degraded`
    /// distinguishes a broken channel (`true`; live fields `None`) from a
    /// healthy pool with too few samples (`false`; live fields `None`) —
    /// the two states were indistinguishable before.
    #[test]
    fn live_stats_degraded_distinguishes_poisoned_channel_from_thin_samples() {
        let pool = ProviderPool::new(vec![], vec![], None, None, None);
        // Healthy, below MIN_SAMPLES_FOR_LIVE: not degraded, live fields None.
        let healthy = pool.score_providers("query", None);
        assert!(
            healthy
                .iter()
                .all(|r| !r.live_stats_degraded && r.live_sample_count.is_none()),
            "a healthy pool with thin samples must read as not-degraded with live fields None"
        );
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = pool.performance.lock().expect("lock before poisoning");
            panic!("poison the performance channel");
        }));
        let degraded = pool.score_providers("query", None);
        assert!(
            degraded.iter().all(|r| r.live_stats_degraded),
            "a poisoned channel must set live_stats_degraded on every recommendation"
        );
    }

    /// expect: "A timed-out compound search provider emits exactly ONE WARN
    /// event (carrying timeout_secs and error) rather than two duplicate WARN
    /// lines for the same failure."
    #[tokio::test]
    async fn compound_search_timeout_emits_single_warn() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tracing::instrument::WithSubscriber;

        struct WarnCounter(std::sync::Arc<AtomicUsize>);
        impl tracing::Subscriber for WarnCounter {
            fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
                *metadata.level() <= tracing::Level::WARN
            }
            fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {
            }
            fn event(&self, event: &tracing::Event<'_>) {
                if *event.metadata().level() == tracing::Level::WARN {
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
            }
            fn enter(&self, _span: &tracing::span::Id) {}
            fn exit(&self, _span: &tracing::span::Id) {}
        }

        struct SlowStub;
        #[async_trait]
        impl WebSearchProvider for SlowStub {
            fn kind(&self) -> &str {
                "slow_stub"
            }
            fn capabilities(&self) -> Vec<SearchCapability> {
                vec![SearchCapability::Keyword]
            }
            fn compound_timeout_secs(&self) -> u64 {
                1
            }
            async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(ProviderSearchOutput::default())
            }
        }

        let warns = std::sync::Arc::new(AtomicUsize::new(0));
        let pool = ProviderPool::new(vec![Box::new(SlowStub)], vec![], None, None, None);
        let query = SearchQuery {
            query: "test".to_string(),
            num_results: 2,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            freshness: None,
            intent: None,
        };
        let resp = pool
            .search_compound(&query, SearchStrategy::Web)
            .with_subscriber(WarnCounter(std::sync::Arc::clone(&warns)))
            .await;

        assert_eq!(resp.providers_failed.len(), 1);
        assert!(
            resp.providers_failed[0]
                .error
                .contains("timed out after 1s"),
            "{:?}",
            resp.providers_failed
        );
        assert_eq!(
            warns.load(Ordering::SeqCst),
            1,
            "a timed-out compound provider must emit exactly one WARN, not two"
        );
    }

    #[tokio::test]
    async fn deep_search_filters_off_domain_urls_before_extract_and_drops_off_domain_redirects() {
        struct FixedResultsProvider {
            results: Vec<SearchResult>,
        }
        #[async_trait]
        impl WebSearchProvider for FixedResultsProvider {
            fn kind(&self) -> &str {
                "tavily"
            }
            fn capabilities(&self) -> Vec<SearchCapability> {
                vec![SearchCapability::Semantic, SearchCapability::Keyword]
            }
            async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
                Ok(ProviderSearchOutput {
                    results: self.results.clone(),
                    ..Default::default()
                })
            }
        }

        struct RecordingExtractor {
            seen: Arc<std::sync::Mutex<Vec<String>>>,
        }
        #[async_trait]
        impl WebExtractProvider for RecordingExtractor {
            fn kind(&self) -> &str {
                "rawfetch"
            }
            async fn extract(
                &self,
                url: &str,
                _opts: &ExtractOptions,
            ) -> Result<ExtractedContent, WebError> {
                self.seen.lock().unwrap().push(url.to_string());
                let final_url = if url.ends_with("/redirect") {
                    "https://1.1.1.1/escaped".to_string()
                } else {
                    url.to_string()
                };
                Ok(ExtractedContent {
                    url: final_url,
                    content: format!("extracted body for {url}"),
                    format: "markdown".to_string(),
                    metadata: None,
                })
            }
        }

        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let pool = ProviderPool::new(
            vec![Box::new(FixedResultsProvider {
                results: vec![
                    SearchResult {
                        title: "Off domain".to_string(),
                        url: "https://1.1.1.1/off-domain".to_string(),
                        description: None,
                        source: None,
                        published: None,
                        oa_pdf_url: None,
                    },
                    SearchResult {
                        title: "Allowed direct".to_string(),
                        url: "https://93.184.216.34/allowed".to_string(),
                        description: None,
                        source: None,
                        published: None,
                        oa_pdf_url: None,
                    },
                    SearchResult {
                        title: "Allowed but redirects off-domain".to_string(),
                        url: "https://93.184.216.34/redirect".to_string(),
                        description: None,
                        source: None,
                        published: None,
                        oa_pdf_url: None,
                    },
                ],
            })],
            vec![Box::new(RecordingExtractor { seen: seen.clone() })],
            None,
            None,
            None,
        );
        let query = SearchQuery {
            query: "deep domain test".to_string(),
            num_results: 5,
            include_domains: vec!["93.184.216.34".to_string()],
            exclude_domains: Vec::new(),
            freshness: None,
            intent: None,
        };
        let out = WebSearchPort::search(&pool, &query, SearchStrategy::Deep, None)
            .await
            .expect("deep search succeeds");

        let extracted_urls = seen.lock().unwrap().clone();
        assert!(
            !extracted_urls.iter().any(|u| u.contains("1.1.1.1")),
            "off-domain URL must never be extracted: {extracted_urls:?}"
        );
        assert_eq!(extracted_urls.len(), 2);

        let allowed = out
            .results
            .iter()
            .find(|r| r.url == "https://93.184.216.34/allowed")
            .expect("allowed result");
        assert!(
            allowed.content_preview.is_some(),
            "in-domain extraction must keep content_preview"
        );

        let redirected = out
            .results
            .iter()
            .find(|r| r.url == "https://93.184.216.34/redirect")
            .expect("redirected result");
        assert!(
            redirected.content_preview.is_none(),
            "post-redirect off-domain extraction must drop content_preview"
        );

        let extraction = out.extraction.expect("deep extraction metadata");
        assert_eq!(extraction.attempted, 2);
        assert_eq!(extraction.succeeded, 1);
        assert_eq!(extraction.failures.len(), 1);
        assert_eq!(extraction.failures[0].url, "https://93.184.216.34/redirect");
        assert!(
            extraction.failures[0]
                .reason
                .contains("outside requested domain")
        );
    }

    #[tokio::test]
    async fn deep_search_surfaces_provider_extraction_failures() {
        struct OneResultProvider;
        #[async_trait]
        impl WebSearchProvider for OneResultProvider {
            fn kind(&self) -> &str {
                "tavily"
            }
            fn capabilities(&self) -> Vec<SearchCapability> {
                vec![SearchCapability::Keyword]
            }
            async fn search(&self, _query: &SearchQuery) -> Result<ProviderSearchOutput, WebError> {
                Ok(ProviderSearchOutput {
                    results: vec![SearchResult {
                        title: "Failure".to_string(),
                        url: "https://93.184.216.34/failure".to_string(),
                        description: None,
                        source: None,
                        published: None,
                        oa_pdf_url: None,
                    }],
                    ..Default::default()
                })
            }
        }

        let pool = ProviderPool::new(
            vec![Box::new(OneResultProvider)],
            vec![Box::new(FailingExtractProvider {
                kind: "rawfetch",
                message: "synthetic extraction failure",
            })],
            None,
            None,
            None,
        );
        let query = SearchQuery {
            query: "deep extraction failure".to_string(),
            num_results: 1,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            freshness: None,
            intent: None,
        };
        let out = WebSearchPort::search(&pool, &query, SearchStrategy::Deep, None)
            .await
            .expect("search itself succeeds");
        let extraction = out.extraction.expect("failed extraction is visible");
        assert_eq!(extraction.attempted, 1);
        assert_eq!(extraction.succeeded, 0);
        assert_eq!(extraction.failures.len(), 1);
        assert_eq!(extraction.failures[0].url, "https://93.184.216.34/failure");
        assert!(
            extraction.failures[0]
                .reason
                .contains("synthetic extraction failure")
        );
        assert!(out.results[0].content_preview.is_none());

        let not_attempted = WebSearchPort::search(&pool, &query, SearchStrategy::Web, None)
            .await
            .expect("web search succeeds");
        assert!(not_attempted.extraction.is_none());
    }
}
