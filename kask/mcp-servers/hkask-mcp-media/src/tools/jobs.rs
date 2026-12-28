//! Research jobs — source-linked transcription and trim/concat.
//!
//! File-producing jobs share staged publication and cancellation rollback;
//! transcription returns the source-linked TranscriptBundle without creating
//! media — and, when submitted against a recording (R5), stores and links
//! the finished transcript to that recording on completion.
use crate::types::{
    JOB_STATUSES, JobCancelRequest, JobListPayload, JobListRequest, JobRecord, JobStatusRequest,
    JobSubmitRequest, RESEARCH_OPS,
};
use crate::*;

pub use hkask_media::jobs_contract::{
    JOB_HISTORY_SCOPE, JOB_RESTART_BEHAVIOR, JobListParseError, parse_job_list_response,
};

/// Test seam: pauses a transcription job after its transcript row is
/// stored but before the completion/cancellation decision, so a test can
/// land a cancel in the exact window that used to orphan the transcript.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TranscriptPersistGate {
    pub(crate) entered: Arc<tokio::sync::Notify>,
    pub(crate) resume: Arc<tokio::sync::Notify>,
}

#[cfg(test)]
static TRANSCRIPT_PERSIST_GATE: std::sync::LazyLock<
    std::sync::Mutex<Option<TranscriptPersistGate>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

#[cfg(test)]
pub(crate) struct TranscriptPersistGateGuard;

#[cfg(test)]
impl Drop for TranscriptPersistGateGuard {
    fn drop(&mut self) {
        match TRANSCRIPT_PERSIST_GATE.lock() {
            Ok(mut gate) => *gate = None,
            Err(error) => tracing::warn!(
                target: "hkask.mcp.media.jobs",
                %error,
                "Failed to clear transcript persist test gate"
            ),
        }
    }
}

#[cfg(test)]
pub(crate) fn install_transcript_persist_gate(
    gate: TranscriptPersistGate,
) -> Result<TranscriptPersistGateGuard, MediaError> {
    let mut installed = TRANSCRIPT_PERSIST_GATE
        .lock()
        .map_err(|error| MediaError::Io(format!("transcript persist gate lock: {error}")))?;
    *installed = Some(gate);
    Ok(TranscriptPersistGateGuard)
}

#[cfg(test)]
async fn pause_after_transcript_persist() -> Result<(), McpToolError> {
    let gate = TRANSCRIPT_PERSIST_GATE
        .lock()
        .map_err(|error| McpToolError::internal(format!("transcript persist gate lock: {error}")))?
        .clone();
    let Some(gate) = gate else {
        return Ok(());
    };
    gate.entered.notify_one();
    gate.resume.notified().await;
    Ok(())
}

fn map_job_store_error(error: crate::jobs::JobStoreError) -> McpToolError {
    match error {
        crate::jobs::JobStoreError::Overloaded { .. } => {
            McpToolError::rate_limited(error.to_string())
        }
        crate::jobs::JobStoreError::NotFound(_) => {
            McpToolError::not_found(format!("{error}. {JOB_RESTART_BEHAVIOR}"))
        }
        // The job id is well formed and known; the job's state forbids the
        // transition.
        crate::jobs::JobStoreError::AlreadyTerminal { .. } => {
            McpToolError::failed_precondition(error.to_string())
        }
        crate::jobs::JobStoreError::CancellationTimedOut { .. } => {
            McpToolError::new(hkask_types::McpErrorKind::Timeout, error.to_string())
        }
        crate::jobs::JobStoreError::LockPoisoned { .. }
        | crate::jobs::JobStoreError::Duplicate(_)
        | crate::jobs::JobStoreError::AdmissionClosed
        | crate::jobs::JobStoreError::MissingCancellationControl(_)
        | crate::jobs::JobStoreError::CompletionSignalClosed(_)
        | crate::jobs::JobStoreError::CancellationCleanupFailed { .. }
        | crate::jobs::JobStoreError::Rollback(_) => McpToolError::internal(error.to_string()),
    }
}

/// Finish a job lease as cancelled, warning (named by job id) when the
/// record could not be updated — the shared exit of the spawned task's
/// cancellation paths.
fn finish_cancelled(lease: crate::jobs::JobLease, job_id: &str) {
    if let Err(error) = lease.finish(crate::jobs::JobOutcome::Cancelled) {
        tracing::warn!(
            target: "hkask.mcp.media.jobs",
            job_id = %job_id,
            %error,
            "Failed to record cancelled media job"
        );
    }
}

/// A closed dispatch set: creative operations cannot enter the background queue.
enum ResearchJob {
    Transcribe(TranscribeBundleRequest),
    AudioTrim(AudioTrimRequest),
    AudioConcat(AudioConcatRequest),
    VideoClip(VideoClipRequest),
    VideoConcat(VideoConcatRequest),
}

impl ResearchJob {
    fn parse(op: &str, params: &str) -> Result<Self, McpToolError> {
        fn decode<T: serde::de::DeserializeOwned>(params: &str) -> Result<T, McpToolError> {
            serde_json::from_str(params).map_err(|error| {
                McpToolError::invalid_argument(format!(
                    "params must match the research operation's request: {error}"
                ))
            })
        }
        match op {
            "transcribe" => Ok(Self::Transcribe(decode(params)?)),
            "audio_trim" => Ok(Self::AudioTrim(decode(params)?)),
            "audio_concat" => Ok(Self::AudioConcat(decode(params)?)),
            "video_clip" => Ok(Self::VideoClip(decode(params)?)),
            "video_concat" => Ok(Self::VideoConcat(decode(params)?)),
            _ => Err(McpToolError::invalid_argument(format!(
                "unsupported research op '{op}' — job_submit accepts {}",
                RESEARCH_OPS.join(", ")
            ))),
        }
    }

    fn sources(&self) -> Vec<&str> {
        match self {
            Self::Transcribe(request) => vec![&request.audio_url],
            Self::AudioTrim(request) => vec![&request.audio_url],
            Self::VideoClip(request) => vec![&request.video_url],
            Self::AudioConcat(request) => request.audio_urls.iter().map(String::as_str).collect(),
            Self::VideoConcat(request) => request.video_urls.iter().map(String::as_str).collect(),
        }
    }

    async fn validate(&self) -> Result<(), McpToolError> {
        match self {
            Self::AudioTrim(request) => validate_trim(request.start_sec, request.end_sec)?,
            Self::VideoClip(request) => validate_trim(request.start_sec, request.end_sec)?,
            Self::AudioConcat(request) => validate_item_count(
                "audio_urls",
                request.audio_urls.len(),
                1,
                hkask_media::media_limits::MAX_CONCAT_ITEMS,
            )?,
            Self::VideoConcat(request) => validate_item_count(
                "video_urls",
                request.video_urls.len(),
                2,
                hkask_media::media_limits::MAX_CONCAT_ITEMS,
            )?,
            Self::Transcribe(_) => {}
        }
        for source in self.sources() {
            crate::admit_media_source(source).await?;
        }
        Ok(())
    }

    async fn run(
        self,
        port: &Arc<dyn InferencePort>,
        ffmpeg: Option<&FfmpegRunner>,
        gallery_store: &Arc<GalleryStore>,
    ) -> Result<ResearchOutput, McpToolError> {
        use crate::assets::LocalMediaFormat;
        // The transcribe arm needs the raw runner (the STT precondition);
        // the closure below shadows the parameter for the editing arms.
        let ffmpeg_runner = ffmpeg;
        let ffmpeg = || {
            ffmpeg_runner
                .filter(|runner| runner.available)
                .ok_or_else(|| {
                    McpToolError::unavailable("ffmpeg is required for source-linked editing jobs")
                })
        };
        let (output, format, mut args) = match self {
            Self::Transcribe(request) => {
                let bundle = super::audio::transcribe_with_port(
                    port,
                    ffmpeg_runner,
                    &request.audio_url,
                    request.language,
                    request.model,
                )
                .await?;
                return serde_json::to_value(bundle)
                    .map(ResearchOutput::Transcript)
                    .map_err(|error| {
                        McpToolError::internal(format!("encode job transcript: {error}"))
                    });
            }
            Self::AudioTrim(request) => {
                let snapshot = super::processing::capture_remote_ffmpeg_input(
                    gallery_store,
                    &request.audio_url,
                )
                .await?;
                let input_path =
                    super::processing::ffmpeg_input_path(&request.audio_url, &snapshot);
                (
                    ffmpeg()?
                        .audio_trim(&input_path, request.start_sec, request.end_sec)
                        .await,
                    LocalMediaFormat::Wav,
                    serde_json::json!({"source": request.audio_url, "start_sec": request.start_sec, "end_sec": request.end_sec, "duration_sec": request.end_sec - request.start_sec}),
                )
            }
            Self::AudioConcat(request) => {
                let mut snapshots = Vec::with_capacity(request.audio_urls.len());
                let mut input_paths = Vec::with_capacity(request.audio_urls.len());
                for url in &request.audio_urls {
                    let snapshot =
                        super::processing::capture_remote_ffmpeg_input(gallery_store, url).await?;
                    input_paths.push(super::processing::ffmpeg_input_path(url, &snapshot));
                    snapshots.push(snapshot);
                }
                (
                    ffmpeg()?.audio_concat(&input_paths).await,
                    LocalMediaFormat::Wav,
                    serde_json::json!({"sources": request.audio_urls}),
                )
            }
            Self::VideoClip(request) => {
                // The same cut, and the same account of it, as the direct
                // video_clip tool: the end reported is the end that was cut.
                let snapshot = super::processing::capture_remote_ffmpeg_input(
                    gallery_store,
                    &request.video_url,
                )
                .await?;
                let input_path =
                    super::processing::ffmpeg_input_path(&request.video_url, &snapshot);
                let (output, end_sec) = ffmpeg()?
                    .clip_bounded(&input_path, request.start_sec, request.end_sec)
                    .await
                    .map_err(map_media_error)?;
                (
                    Ok(output),
                    LocalMediaFormat::Mp4,
                    serde_json::json!({"source": request.video_url, "start_sec": request.start_sec, "end_sec": end_sec, "duration_sec": end_sec - request.start_sec}),
                )
            }
            Self::VideoConcat(request) => {
                let mut snapshots = Vec::with_capacity(request.video_urls.len());
                let mut input_paths = Vec::with_capacity(request.video_urls.len());
                for url in &request.video_urls {
                    let snapshot =
                        super::processing::capture_remote_ffmpeg_input(gallery_store, url).await?;
                    input_paths.push(super::processing::ffmpeg_input_path(url, &snapshot));
                    snapshots.push(snapshot);
                }
                (
                    ffmpeg()?.concat(&input_paths).await,
                    LocalMediaFormat::Mp4,
                    serde_json::json!({"sources": request.video_urls}),
                )
            }
        };
        let output = output.map_err(map_media_error)?;
        // A clip's output kind follows its input (audio decodes to wav) —
        // the publication format must match the real output, not the op's
        // default container (2026-10-27).
        let format = if format == LocalMediaFormat::Mp4
            && output.extension().and_then(|ext| ext.to_str()) == Some("wav")
        {
            LocalMediaFormat::Wav
        } else {
            format
        };
        args["format"] = serde_json::Value::String(format.extension().to_string());
        let publication = crate::assets::stage_local_media_publication(&output, format)
            .map_err(map_media_error)?;
        Ok(ResearchOutput::Media {
            publication,
            args,
            kind: format.block_kind(),
        })
    }
}

/// The one range check for every trim and clip entry point, direct or queued.
/// JSON numbers beyond `f32` decode to infinity, which ffmpeg rejects only
/// after it has been spawned.
pub(crate) fn validate_trim(start_sec: f32, end_sec: f32) -> Result<(), McpToolError> {
    if !start_sec.is_finite() || !end_sec.is_finite() || start_sec < 0.0 || end_sec <= start_sec {
        return Err(McpToolError::invalid_argument(
            "start_sec must be finite and >= 0; end_sec must be finite and > start_sec",
        ));
    }
    Ok(())
}

enum ResearchOutput {
    Transcript(serde_json::Value),
    Media {
        publication: crate::assets::StagedJobPublication,
        args: serde_json::Value,
        kind: &'static str,
    },
}

#[tool_router(router = jobs_router, vis = "pub")]
impl MediaServer {
    /// Submit an async research media job. Returns a job ID immediately;
    /// poll `job_status` for completion. The job runs in the background.
    #[tool(
        description = "Submit a research job: transcribe, audio_trim, audio_concat, video_clip, or video_concat. params is a JSON-serialized request for that operation: transcribe takes audio_url, optional language, and optional gallery_asset_id (a recording's stable asset id — when given, the finished transcript is stored and linked to that recording on completion); trim/clip takes audio_url/video_url, start_sec, end_sec; concat takes audio_urls/video_urls. Transcription returns a source-linked TranscriptBundle (or the stored transcript summary when linked to a recording); edits publish durable source-linked media. Job records carry the operation's source path. No creative operations. Returns job_id; poll job_status for completion."
    )]
    pub async fn job_submit(
        &self,
        Parameters(JobSubmitRequest { op, params }): Parameters<JobSubmitRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "job_submit", async {
            let operation = ResearchJob::parse(&op, &params)?;
            operation.validate().await?;
            // R5 (operator ruling 2026-10-28): a transcription submitted
            // against a recording fails fast when the asset id is not a live
            // gallery asset — after the operator's click is the wrong time
            // to spend STT on a stale id.
            if let ResearchJob::Transcribe(request) = &operation
                && let Some(asset_id) = request.gallery_asset_id.as_deref()
            {
                self.gallery_store
                    .get_by_id(asset_id)
                    .map_err(map_gallery_store_error)?;
            }
            if !matches!(operation, ResearchJob::Transcribe(_)) {
                self.require_ffmpeg()?;
            }
            let job_id = uuid::Uuid::new_v4().to_string();
            let now = hkask_types::time::now_rfc3339();
            // The operation's primary source — what the panel's recordings
            // rows match running jobs to their recording by.
            let source = operation.sources().first().copied().map(str::to_string);

            // Admission owns a slot before the queued record becomes visible,
            // so overload cannot grow an unbounded waiting queue.
            let lease = self
                .job_store
                .admit(JobRecord {
                    id: job_id.clone(),
                    op: op.clone(),
                    status: "queued".to_string(),
                    created_at: now,
                    completed_at: None,
                    result: None,
                    error: None,
                    source,
                })
                .map_err(map_job_store_error)?;

            // Spawn the admitted research operation.
            let vision_port = self.vision_port.clone();
            let job_store = self.job_store.clone();
            let gallery_store = self.gallery_store.clone();
            let job_id_for_task = job_id.clone();
            let op_for_task = op.clone();
            // R5: threaded into the spawned task — a transcription against a
            // recording stores and links its transcript on completion.
            let gallery_asset_id_for_task =
                if let ResearchJob::Transcribe(request) = &operation {
                    request.gallery_asset_id.clone()
                } else {
                    None
                };
            // Each worker owns its scratch directory. Cloning the server runner
            // would share a directory whose Drop cleanup can delete sibling work;
            // re-detecting would re-spawn `ffmpeg -version` on the async runtime.
            // Transcription needs the runner too: a local input above the STT
            // precondition threshold has its speech track extracted, and a
            // queued job must not fail with "install ffmpeg" when it is
            // installed. `None` only when ffmpeg is genuinely unavailable.
            let ffmpeg = self
                .ffmpeg
                .available
                .then(|| self.ffmpeg.with_fresh_temp_dir());

            tokio::spawn(async move {
                let mut lease = lease;
                let token = lease.cancellation_token();
                let running = match job_store.mark_running(&job_id_for_task) {
                    Ok(running) => running,
                    Err(error) => {
                        tracing::warn!(
                            target: "hkask.mcp.media.jobs",
                            job_id = %job_id_for_task,
                            error = %error,
                            "Failed to mark admitted media job running"
                        );
                        return;
                    }
                };
                if !running {
                    finish_cancelled(lease, &job_id_for_task);
                    return;
                }

                let result = tokio::select! {
                    biased;
                    () = token.cancelled() => None,
                    result = operation.run(&vision_port, ffmpeg.as_ref(), &gallery_store) => Some(result),
                };
                let value = match result {
                    None => {
                        finish_cancelled(lease, &job_id_for_task);
                        return;
                    }
                    Some(Err(error)) => {
                        if let Err(finish_error) =
                            lease.finish(crate::jobs::JobOutcome::Failed(error.to_string()))
                        {
                            tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, error = %finish_error, "Failed to record research operation failure");
                        }
                        return;
                    }
                    Some(Ok(value)) => value,
                };

                let (mut publication, effective_params, kind_for_task) = match value {
                    ResearchOutput::Transcript(bundle) => {
                        // R5 (operator ruling 2026-10-28): a transcription
                        // submitted against a recording stores and links
                        // the finished transcript on completion, so a
                        // panel-initiated transcription closes the loop
                        // end-to-end. Without an asset id the job returns
                        // the raw bundle — the chat flow stores it itself
                        // through educt_store_transcript.
                        let mut persisted_transcript_id = None;
                        let outcome = match gallery_asset_id_for_task.as_deref() {
                            None => crate::jobs::JobOutcome::Completed(bundle),
                            Some(asset_id) => {
                                match serde_json::from_value::<
                                    crate::transcript::TranscriptBundle,
                                >(bundle)
                                {
                                    Err(error) => crate::jobs::JobOutcome::Failed(format!(
                                        "decode job transcript for storage: {error}"
                                    )),
                                    Ok(stored) => {
                                        let driver = &**gallery_store.driver();
                                        match super::educt::store_transcript_summary_value(
                                            driver,
                                            &stored,
                                            Some(asset_id),
                                        ) {
                                            Ok(summary) => {
                                                persisted_transcript_id = summary
                                                    .get("id")
                                                    .and_then(serde_json::Value::as_str)
                                                    .map(str::to_string);
                                                crate::jobs::JobOutcome::Completed(summary)
                                            }
                                            Err(error) => crate::jobs::JobOutcome::Failed(
                                                error.to_string(),
                                            ),
                                        }
                                    }
                                }
                            }
                        };
                        if let Some(transcript_id) = persisted_transcript_id {
                            // The transcript row is durable before the
                            // completion decision. If cancellation wins,
                            // finish_persisted deletes it under the job
                            // locks instead of leaving an orphan behind a
                            // cancelled job.
                            #[cfg(test)]
                            if let Err(error) = pause_after_transcript_persist().await {
                                tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, %error, "Transcript persist test gate failed");
                            }
                            let driver = &**gallery_store.driver();
                            let rollback = || {
                                crate::transcript_store::delete_transcript(
                                    driver,
                                    &transcript_id,
                                )
                                .map(|_| ())
                                .map_err(|error| {
                                    crate::jobs::JobStoreError::Rollback(error.to_string())
                                })
                            };
                            if let Err(error) =
                                lease.finish_persisted(outcome, rollback)
                            {
                                tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, %error, "Failed to record transcript completion");
                            }
                        } else if let Err(error) = lease.finish(outcome) {
                            tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, %error, "Failed to record transcript completion");
                        }
                        return;
                    }
                    ResearchOutput::Media { publication, args, kind } => (publication, args, kind),
                };

                let slim = match publication.publish_and_slim(
                    &gallery_store,
                    &op_for_task,
                    &effective_params,
                ) {
                    Ok(slim) => slim,
                    Err(error) => {
                        let outcome = if token.is_cancelled() {
                            crate::jobs::JobOutcome::CancellationFailed(error.to_string())
                        } else {
                            crate::jobs::JobOutcome::Failed(format!(
                                "asset not persisted: {error}"
                            ))
                        };
                        if let Err(finish_error) = lease.finish(outcome) {
                            tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, error = %finish_error, "Failed to record publication failure");
                        }
                        return;
                    }
                };

                let completed = crate::media_block::enrich_with_omc_and_provenance(
                    slim,
                    &op_for_task,
                    kind_for_task,
                    effective_params,
                    None,
                );
                match lease.finish_published(completed, &mut publication) {
                    Ok(true) => {}
                    Ok(false) => {
                        let outcome = match publication.rollback() {
                            Ok(()) => crate::jobs::JobOutcome::Cancelled,
                            Err(error) => {
                                crate::jobs::JobOutcome::CancellationFailed(error.to_string())
                            }
                        };
                        if let Err(error) = lease.finish(outcome) {
                            tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, %error, "Failed to record cancellation after publication");
                        }
                    }
                    Err(error) => {
                        if let Err(rollback_error) = publication.rollback() {
                            tracing::warn!(target: "hkask.mcp.media.jobs", job_id = %job_id_for_task, error = %rollback_error, "Failed to roll back publication after terminalization error");
                        }
                        tracing::warn!(
                            target: "hkask.mcp.media.jobs",
                            job_id = %job_id_for_task,
                            %error,
                            "Failed to record media job completion"
                        );
                    }
                }
            });

            Ok(serde_json::json!({
                "job_id": job_id,
                "status": "queued",
                "op": op,
            }))
        })
        .await
    }

    /// List research media jobs with their status. Optionally filter by status.
    #[tool(
        description = "List process-local research media jobs with their status. History is ephemeral and lost when the media server restarts. Optionally filter by status (queued, running, cancelling, completed, failed, cancelled)."
    )]
    pub async fn job_list(
        &self,
        Parameters(JobListRequest { status, limit }): Parameters<JobListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "job_list", async {
            if let Some(status) = status.as_deref()
                && !JOB_STATUSES.contains(&status)
            {
                return Err(McpToolError::invalid_argument(format!(
                    "unknown status '{status}' — job_list filters by one of {}",
                    JOB_STATUSES.join(", ")
                )));
            }
            let limit = limit.unwrap_or(hkask_media::media_limits::DEFAULT_JOB_LIST_LIMIT);
            validate_item_count(
                "limit",
                limit,
                1,
                hkask_media::media_limits::MAX_JOB_LIST_LIMIT,
            )?;
            let mut matching_jobs = self
                .job_store
                .list()
                .map_err(map_job_store_error)?
                .into_iter()
                .filter(|job| status.as_ref().is_none_or(|s| job.status == *s))
                .collect::<Vec<_>>();

            // Sort by created_at descending (newest first).
            matching_jobs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            let total = matching_jobs.len();
            let jobs = matching_jobs.into_iter().take(limit).collect::<Vec<_>>();

            serde_json::to_value(JobListPayload {
                jobs,
                total,
                limit,
                has_more: total > limit,
                history_scope: JOB_HISTORY_SCOPE.to_string(),
                restart_behavior: JOB_RESTART_BEHAVIOR.to_string(),
            })
            .map_err(|error| McpToolError::internal(format!("encode job_list: {error}")))
        })
        .await
    }

    /// Get the status of a specific research media job by its ID.
    #[tool(
        description = "Get a process-local research media job by ID. History is ephemeral and lost when the media server restarts."
    )]
    pub async fn job_status(
        &self,
        Parameters(JobStatusRequest { job_id }): Parameters<JobStatusRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "job_status", async {
            let job = self
                .job_store
                .get(&job_id)
                .map_err(map_job_store_error)?
                .ok_or_else(|| {
                    McpToolError::not_found(format!(
                        "Job not found: {job_id}. {JOB_RESTART_BEHAVIOR} Persistent lineage remains available through gallery_lineage; call job_list to see known jobs."
                    ))
                })?;
            let mut value = serde_json::to_value(&job)
                .map_err(|e| McpToolError::internal(format!("encode job status: {e}")))?;
            let object = value
                .as_object_mut()
                .ok_or_else(|| McpToolError::internal("encoded job status was not an object"))?;
            object.insert(
                "history_scope".to_string(),
                serde_json::Value::String(JOB_HISTORY_SCOPE.to_string()),
            );
            object.insert(
                "restart_behavior".to_string(),
                serde_json::Value::String(JOB_RESTART_BEHAVIOR.to_string()),
            );
            Ok(value)
        })
        .await
    }

    /// Cancel a running or queued research media job.
    #[tool(
        description = "Cancel a process-local running or queued research media job and wait for teardown. History is ephemeral and lost when the media server restarts."
    )]
    pub async fn job_cancel(
        &self,
        Parameters(JobCancelRequest { job_id }): Parameters<JobCancelRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "job_cancel", async {
            self.job_store
                .cancel(&job_id)
                .await
                .map_err(map_job_store_error)?;
            Ok(serde_json::json!({
                "job_id": job_id,
                "status": "cancelled",
                "history_scope": JOB_HISTORY_SCOPE,
                "restart_behavior": JOB_RESTART_BEHAVIOR,
            }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::MAX_CONCURRENT_HEAVY_OPERATIONS;

    struct TestStt {
        barrier: Option<Arc<tokio::sync::Barrier>>,
        dropped: Arc<std::sync::atomic::AtomicBool>,
        fail: bool,
    }
    crate::test_support::media_inference_stub! {
        TestStt,
        generate(self, _prompt): { panic!("transcription must use media_generate") },
        media_generate(self, op, params): {
            assert_eq!(op, "transcribe", "creative dispatch must never reach inference");
            assert_eq!(params.language.as_deref(), Some("en"));
            let barrier = self.barrier.clone();
            let dropped = self.dropped.clone();
            let fail = self.fail;
            Box::pin(async move {
                struct DropSignal(Arc<std::sync::atomic::AtomicBool>);
                impl Drop for DropSignal {
                    fn drop(&mut self) { self.0.store(true, std::sync::atomic::Ordering::SeqCst); }
                }
                let _drop_signal = DropSignal(dropped);
                if let Some(barrier) = barrier {
                    barrier.wait().await;
                    return std::future::pending().await;
                }
                if fail {
                    return Err(hkask_types::InferenceError::Connection("provider sentinel".into()));
                }
                Ok(serde_json::json!({
                    "text": "source evidence", "duration": 1.0, "model": "test-stt",
                    "words": [{"word": " source", "start": 0.0, "end": 0.5}, {"word": " evidence", "start": 0.5, "end": 1.0}]
                }))
            })
        }
    }

    fn server_with_ffmpeg(
        port: TestStt,
        ffmpeg: FfmpegRunner,
    ) -> Result<MediaServer, Box<dyn std::error::Error>> {
        let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
        Ok(MediaServer::new(
            hkask_types::WebID::new(),
            Arc::new(port),
            Arc::new(Mutex::new(None)),
            Arc::new(GalleryStore::from_driver(driver)?),
            crate::templates::create_env()?,
            ffmpeg,
            YtDlpRunner::detect(),
            crate::jobs::new_job_store(),
            None,
            Default::default(),
        ))
    }

    fn server(port: TestStt) -> Result<MediaServer, Box<dyn std::error::Error>> {
        server_with_ffmpeg(port, FfmpegRunner::detect())
    }

    fn stt() -> TestStt {
        TestStt {
            barrier: None,
            dropped: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fail: false,
        }
    }

    fn payload(response: &str) -> serde_json::Value {
        hkask_types::tool_response::unwrap_tool_envelope(
            serde_json::from_str(response).expect("tool response JSON"),
        )
    }

    async fn submit(
        server: &MediaServer,
        source: &std::path::Path,
    ) -> Result<String, McpToolError> {
        let response = server
            .job_submit(Parameters(JobSubmitRequest {
                op: "transcribe".into(),
                params: serde_json::json!({"audio_url": source, "language": "en"}).to_string(),
            }))
            .await?;
        Ok(payload(&response)["job_id"]
            .as_str()
            .expect("submitted job ID")
            .into())
    }

    async fn wait_until(predicate: impl Fn() -> bool) {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !predicate() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("job reaches expected state");
    }

    /// expect: Creative operations cannot reach inference through jobs, while
    /// legitimate research operations keep their typed request contracts.
    #[test]
    fn dispatcher_is_closed_to_creative_operations() {
        for op in [
            "generate_image",
            "image_to_image",
            "upscale",
            "remove_background",
            "generate_video",
            "image_to_video",
            "generate_speech",
            "voice_design",
            "workflow_execute",
            "expand_prompt",
        ] {
            let error = ResearchJob::parse(op, "{}")
                .err()
                .expect("creative job rejected");
            assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
            assert!(error.message.contains(&RESEARCH_OPS.join(", ")));
        }
        for (op, params) in [
            ("transcribe", r#"{"audio_url":"recording.wav"}"#),
            (
                "audio_trim",
                r#"{"audio_url":"recording.wav","start_sec":0,"end_sec":1}"#,
            ),
            ("audio_concat", r#"{"audio_urls":["recording.wav"]}"#),
            (
                "video_clip",
                r#"{"video_url":"recording.mp4","start_sec":0,"end_sec":1}"#,
            ),
            ("video_concat", r#"{"video_urls":["recording.mp4"]}"#),
        ] {
            assert!(ResearchJob::parse(op, params).is_ok(), "{op}");
            assert!(ResearchJob::parse(op, "{}").is_err(), "{op} needs sources");
        }
        assert!(validate_trim(f32::NAN, 1.0).is_err());
        assert!(validate_trim(0.0, f32::INFINITY).is_err());
        assert!(validate_trim(1.0, 1.0).is_err());
        validate_trim(0.0, 1.0).expect("valid trim accepted");
    }

    /// expect: Running the admitted dispatcher yields source-linked timed words,
    /// never a generated media asset, and keeps the panel response parser usable.
    #[tokio::test]
    async fn transcription_job_completes_with_source_and_timings()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = server(stt())?;
        let input = crate::test_support::contained_tempfile()?;
        let id = submit(&server, input.path()).await?;
        wait_until(|| server.job_store.active_count().expect("active count") == 0).await;
        let job = server.job_store.get(&id)?.expect("completed job");
        assert_eq!(job.status, "completed");
        let bundle = job.result.expect("transcript result");
        assert_eq!(
            bundle["audio_path"],
            input.path().to_string_lossy().as_ref()
        );
        assert_eq!(bundle["words"][0]["word"], "source");
        assert_eq!(bundle["words"][1]["start_ms"], 500);
        assert_eq!(bundle["model"], "test-stt");
        let page = parse_job_list_response(
            &server
                .job_list(Parameters(JobListRequest {
                    status: None,
                    limit: Some(1),
                }))
                .await?,
        )?;
        assert_eq!(page.jobs.len(), 1);
        assert_eq!(page.total, 1);
        assert!(!page.has_more);
        assert_eq!(page.history_scope, JOB_HISTORY_SCOPE);
        assert_eq!(page.jobs[0].id, id);
        Ok(())
    }

    /// expect: A transcription submitted against a recording stores and
    /// links the finished transcript on completion, and the job record
    /// carries the operation's source — the panel's Transcribe affordance
    /// (R5) closes the recording→transcript loop end-to-end.
    /// [P1] Motivating: the operator can take a recording from import to
    /// transcript to reel entirely in the panel (operator ruling
    /// 2026-10-28).
    #[tokio::test]
    async fn transcription_job_against_a_recording_stores_the_transcript()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = server(stt())?;
        let input = crate::test_support::contained_tempfile()?;
        let root = crate::test_support::contained_tempdir()?;
        let gallery = server.gallery_store.open(
            &root.path().to_string_lossy(),
            crate::gallery::GalleryMode::ReadOnly,
        )?;
        let asset = server.gallery_store.add_media(
            &gallery.id,
            &input.path().to_string_lossy(),
            "hash-talk",
            0,
            0,
            "wav",
            1000,
            "audio",
        )?;
        let response = server
            .job_submit(Parameters(JobSubmitRequest {
                op: "transcribe".into(),
                params: serde_json::json!({
                    "audio_url": input.path().to_string_lossy(),
                    "language": "en",
                    "gallery_asset_id": asset.id,
                })
                .to_string(),
            }))
            .await?;
        let id = payload(&response)["job_id"]
            .as_str()
            .expect("submitted job ID")
            .to_string();
        wait_until(|| server.job_store.active_count().expect("active count") == 0).await;
        let job = server.job_store.get(&id)?.expect("completed job");
        assert_eq!(job.status, "completed");
        assert_eq!(
            job.source.as_deref(),
            Some(input.path().to_string_lossy().as_ref()),
            "the record carries the operation's source"
        );
        let summary = job.result.expect("stored transcript summary");
        assert_eq!(
            summary["gallery_asset_id"], asset.id,
            "the stored summary links the recording"
        );
        // The transcript is retrievable through the recordings join the
        // panel's rows use.
        let listing = server
            .educt_list_transcripts(Parameters(crate::types::EductListTranscriptsRequest {
                media_path: None,
                gallery_asset_id: Some(asset.id.clone()),
                limit: Some(10),
            }))
            .await?;
        let binding = payload(&listing);
        let rows = binding["transcripts"]
            .as_array()
            .expect("transcripts array");
        assert_eq!(rows.len(), 1, "exactly the stored transcript");
        assert_eq!(rows[0]["gallery_asset_id"], asset.id);
        Ok(())
    }

    /// expect: A queued transcription of a local input above the STT
    /// precondition threshold receives the worker's ffmpeg runner and
    /// completes, rather than failing with "install ffmpeg" when ffmpeg is
    /// installed.
    #[cfg(unix)]
    #[tokio::test]
    async fn transcription_job_preconditions_large_local_input_with_worker_ffmpeg()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;

        let root = crate::test_support::contained_tempdir()?;
        let marker = root.path().join("ffmpeg-called");
        let binary = root.path().join("fake-ffmpeg");
        std::fs::write(
            &binary,
            format!(
                "#!/bin/sh\nfor arg do output=$arg; done\nprintf audio > \"$output\"\nprintf called >> \"{}\"\n",
                marker.display()
            ),
        )?;
        let mut permissions = std::fs::metadata(&binary)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&binary, permissions)?;
        let runner = FfmpegRunner::with_binary(
            binary.to_string_lossy().into_owned(),
            root.path().join("scratch"),
        );
        let server = server_with_ffmpeg(stt(), runner)?;
        let input = root.path().join("large.wav");
        let file = std::fs::File::create(&input)?;
        file.set_len(40 * 1024 * 1024 + 1)?;
        drop(file);

        let id = submit(&server, &input).await?;
        wait_until(|| server.job_store.active_count().expect("active count") == 0).await;
        let job = server.job_store.get(&id)?.expect("completed job");
        assert_eq!(job.status, "completed", "{:?}", job.error);
        assert!(
            marker.is_file(),
            "the worker's ffmpeg runner was not invoked for the large input"
        );
        Ok(())
    }

    /// expect: A cancel landing after the transcript row is stored but
    /// before the completion decision leaves a cancelled job and no
    /// transcript row.
    #[tokio::test]
    async fn cancellation_after_transcript_store_removes_the_transcript()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = server(stt())?;
        let input = crate::test_support::contained_tempfile()?;
        let root = crate::test_support::contained_tempdir()?;
        let gallery = server.gallery_store.open(
            &root.path().to_string_lossy(),
            crate::gallery::GalleryMode::ReadOnly,
        )?;
        let asset = server.gallery_store.add_media(
            &gallery.id,
            &input.path().to_string_lossy(),
            "hash-talk",
            0,
            0,
            "wav",
            1000,
            "audio",
        )?;
        let gate = TranscriptPersistGate {
            entered: Arc::new(tokio::sync::Notify::new()),
            resume: Arc::new(tokio::sync::Notify::new()),
        };
        let _gate_guard = install_transcript_persist_gate(gate.clone())?;
        let response = server
            .job_submit(Parameters(JobSubmitRequest {
                op: "transcribe".into(),
                params: serde_json::json!({
                    "audio_url": input.path().to_string_lossy(),
                    "language": "en",
                    "gallery_asset_id": asset.id,
                })
                .to_string(),
            }))
            .await?;
        let id = payload(&response)["job_id"]
            .as_str()
            .expect("submitted job ID")
            .to_string();

        tokio::time::timeout(std::time::Duration::from_secs(2), gate.entered.notified()).await?;
        let driver = &**server.gallery_store.driver();
        let filter = crate::transcript_store::TranscriptFilter {
            gallery_asset_id: Some(asset.id.clone()),
            ..Default::default()
        };
        assert_eq!(
            crate::transcript_store::list_transcripts(driver, &filter)?.len(),
            1,
            "the transcript is stored before the completion decision"
        );

        let store = server.job_store.clone();
        let cancel_id = id.clone();
        let cancel = tokio::spawn(async move { store.cancel(&cancel_id).await });
        wait_until(|| {
            server
                .job_store
                .get(&id)
                .ok()
                .flatten()
                .is_some_and(|job| job.status == "cancelling")
        })
        .await;
        gate.resume.notify_one();
        cancel.await??;

        let job = server.job_store.get(&id)?.expect("cancelled job");
        assert_eq!(job.status, "cancelled");
        assert!(
            crate::transcript_store::list_transcripts(driver, &filter)?.is_empty(),
            "cancellation must remove the transcript stored before the decision"
        );
        assert_eq!(server.job_store.active_count()?, 0);
        Ok(())
    }

    /// expect: A transcription submitted against a stale recording id fails
    /// at submit — before any STT spend — and admits no job.
    /// [P1] Motivating: fail-fast beats spending transcription on a stale id.
    #[tokio::test]
    async fn transcription_job_against_a_missing_recording_fails_fast() {
        let server = server(stt()).expect("server");
        let error = server
            .job_submit(Parameters(JobSubmitRequest {
                op: "transcribe".into(),
                params: serde_json::json!({
                    "audio_url": "/nowhere/talk.wav",
                    "gallery_asset_id": "no-such-recording",
                })
                .to_string(),
            }))
            .await
            .expect_err("stale recording id rejected at submit");
        assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound);
        assert_eq!(
            server.job_store.active_count().expect("active count"),
            0,
            "no job admitted"
        );
    }

    /// expect: Cancellation waits for transcription teardown and releases the
    /// shared heavy-operation slot; control reads still work under saturation.
    #[tokio::test]
    async fn cancellation_and_shared_admission_remain_operational()
    -> Result<(), Box<dyn std::error::Error>> {
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let server = server(TestStt {
            barrier: Some(barrier.clone()),
            dropped: dropped.clone(),
            fail: false,
        })?;
        let input = crate::test_support::contained_tempfile()?;
        let id = submit(&server, input.path()).await?;
        barrier.wait().await;
        let permits = (1..MAX_CONCURRENT_HEAVY_OPERATIONS)
            .map(|_| server.job_store.admit_direct())
            .collect::<Result<Vec<_>, _>>()?;
        let error = submit(&server, input.path())
            .await
            .expect_err("shared capacity exhausted");
        assert_eq!(error.kind, hkask_types::McpErrorKind::RateLimited);
        assert_eq!(
            parse_job_list_response(
                &server
                    .job_list(Parameters(JobListRequest {
                        status: None,
                        limit: None
                    }))
                    .await?
            )?
            .jobs
            .len(),
            1
        );
        server
            .job_cancel(Parameters(JobCancelRequest { job_id: id.clone() }))
            .await?;
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(server.job_store.active_count()?, 0);
        assert_eq!(
            server.job_store.get(&id)?.expect("cancelled job").status,
            "cancelled"
        );
        drop(permits);
        assert!(server.job_store.admit_direct().is_ok());
        Ok(())
    }

    #[tokio::test]
    async fn layers_store_respects_heavy_operation_bulkhead()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = server(TestStt {
            barrier: None,
            dropped: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            fail: false,
        })?;
        let permits = (0..MAX_CONCURRENT_HEAVY_OPERATIONS)
            .map(|_| server.job_store.admit_direct())
            .collect::<Result<Vec<_>, _>>()?;
        let error = server
            .layers_store(Parameters(crate::types::LayersStoreRequest {
                media_path: "https://example.com/recording.mp4".to_string(),
                gallery_asset_id: None,
                kind: crate::layer_store::MediaLayerKind::Researcher,
                label: Some("bulkhead check".to_string()),
                provenance: crate::types::LayersProvenanceRequest {
                    model: "user".to_string(),
                    prompt_template: "manual".to_string(),
                },
                items: vec![crate::types::LayersStoreItemRequest {
                    start_sec: 0.0,
                    end_sec: Some(1.0),
                    searchable_text: "test".to_string(),
                    payload: hkask_types::AnyJsonValue(serde_json::json!({})),
                    frame_asset_ids: None,
                }],
            }))
            .await
            .expect_err("layers_store must refuse when all four heavy slots are held");
        assert_eq!(error.kind, hkask_types::McpErrorKind::RateLimited);
        drop(permits);
        Ok(())
    }

    /// expect: a queued clip or join does what the direct tool does: the
    /// same refusals and the same account of what was cut.
    /// [P1] The queued operations call the runner themselves. Measured on
    /// the installed server (round l2) for the direct tools; the queue ran
    /// the same code and is pinned so the two cannot part.
    #[tokio::test]
    async fn a_queued_clip_or_join_answers_as_the_direct_tool_does()
    -> Result<(), Box<dyn std::error::Error>> {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let root = crate::test_support::contained_tempdir()?;
        // The staged clip is written under the artifacts directory: this
        // test's own, restored on every exit.
        struct EnvGuard(Option<std::ffi::OsString>);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", value) },
                    None => unsafe { std::env::remove_var("HKASK_ARTIFACTS_DIR") },
                }
            }
        }
        let _env = EnvGuard(std::env::var_os("HKASK_ARTIFACTS_DIR"));
        unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", root.path()) };
        let video = root.path().join("zz.mp4");
        crate::test_support::media_fixture(&video, &[]).await?;
        let tone = root.path().join("zz.wav");
        crate::test_support::media_fixture(&tone, &[]).await?;
        let another_clock = root.path().join("another-clock.mp4");
        let remux = tokio::process::Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&video)
            .args(["-c", "copy", "-video_track_timescale", "90001"])
            .arg(&another_clock)
            .output()
            .await?;
        assert!(
            remux.status.success(),
            "{}",
            String::from_utf8_lossy(&remux.stderr)
        );
        let server = server(stt())?;
        let runner = FfmpegRunner::detect();
        for (op, params, names) in [
            (
                "video_concat",
                serde_json::json!({"video_urls": [video, another_clock]}),
                "video time base",
            ),
            (
                "video_concat",
                serde_json::json!({"video_urls": [tone, tone]}),
                "holds no video stream",
            ),
            (
                "video_concat",
                serde_json::json!({"video_urls": [video, tone]}),
                "holds no video stream",
            ),
            (
                "video_clip",
                serde_json::json!({"video_url": video, "start_sec": 50.0, "end_sec": 60.0}),
                "at or past the end",
            ),
        ] {
            let operation = ResearchJob::parse(op, &params.to_string())?;
            operation.validate().await?;
            let Err(error) = operation
                .run(&server.vision_port, Some(&runner), &server.gallery_store)
                .await
            else {
                panic!("{op} {params} was run");
            };
            assert_eq!(
                error.kind,
                hkask_types::McpErrorKind::InvalidArgument,
                "{params}"
            );
            assert!(error.message.contains(names), "{}", error.message);
        }
        let operation = ResearchJob::parse(
            "video_clip",
            &serde_json::json!({"video_url": video, "start_sec": 0.5, "end_sec": 60.0}).to_string(),
        )?;
        let ResearchOutput::Media {
            mut publication,
            args,
            ..
        } = operation
            .run(&server.vision_port, Some(&runner), &server.gallery_store)
            .await?
        else {
            panic!("a clip stages a media publication");
        };
        assert_eq!(
            args["end_sec"],
            serde_json::json!(1.0),
            "the source is 1 s long"
        );
        assert_eq!(args["duration_sec"], serde_json::json!(0.5));
        publication.rollback()?;
        Ok(())
    }

    /// expect: Source edits retain their effective sources and format through
    /// durable publication, while cancellation rolls back files and gallery rows.
    #[cfg(unix)]
    #[tokio::test]
    async fn research_edits_publish_source_lineage_and_rollback_on_cancellation()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let _env_lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let root = crate::test_support::contained_tempdir()?;
        struct EnvGuard(Option<std::ffi::OsString>);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", value) },
                    None => unsafe { std::env::remove_var("HKASK_ARTIFACTS_DIR") },
                }
            }
        }
        let _env = EnvGuard(std::env::var_os("HKASK_ARTIFACTS_DIR"));
        unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", root.path()) };
        let binary = root.path().join("fake-ffmpeg");
        std::fs::write(
            &binary,
            "#!/bin/sh\nfor arg do output=$arg; done\nprintf processed-source > \"$output\"\n",
        )?;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))?;
        let runner = FfmpegRunner::with_binary(
            binary.to_string_lossy().into_owned(),
            root.path().join("scratch"),
        );
        let server = server(stt())?;
        // Real recordings: the editing operations probe a source before
        // the (fake) ffmpeg runs, and video_concat joins video clips only.
        let input = root.path().join("source.wav");
        crate::test_support::media_fixture(&input, &[]).await?;
        let video = root.path().join("source.mp4");
        crate::test_support::media_fixture(&video, &[]).await?;
        let input_bytes = std::fs::read(&input)?;
        let video_bytes = std::fs::read(&video)?;
        for (op, params) in [
            (
                "audio_trim",
                serde_json::json!({"audio_url": input, "start_sec": 0, "end_sec": 1}),
            ),
            ("audio_concat", serde_json::json!({"audio_urls": [input]})),
            (
                "video_clip",
                serde_json::json!({"video_url": input, "start_sec": 0, "end_sec": 1}),
            ),
            (
                "video_concat",
                serde_json::json!({"video_urls": [video, video]}),
            ),
        ] {
            let input = if op == "video_concat" { &video } else { &input };
            let operation = ResearchJob::parse(op, &params.to_string())?;
            operation.validate().await?;
            // The checked video join probes its output; a fake MP4 cannot pass.
            let video_runner =
                FfmpegRunner::with_binary("ffmpeg".into(), root.path().join("scratch"));
            let runner = if op == "video_concat" {
                &video_runner
            } else {
                &runner
            };
            let ResearchOutput::Media {
                mut publication,
                args,
                kind,
            } = operation
                .run(&server.vision_port, Some(runner), &server.gallery_store)
                .await?
            else {
                panic!("source editing must stage a media publication");
            };
            // A clip's published kind follows its INPUT (2026-10-27): the
            // shared wav fixture exercises exactly that — audio_trim and
            // audio_concat stay audio/wav, video_concat hardcodes its mp4
            // container, and video_clip on the wav input now correctly
            // publishes as audio/wav (the pre-fix mp4/video label was the
            // mislabel the kind-aware clip corrects).
            let expect_kind = match op {
                "audio_trim" | "audio_concat" | "video_clip" => "audio",
                _ => "video",
            };
            let expect_format = match op {
                "audio_trim" | "audio_concat" | "video_clip" => "wav",
                _ => "mp4",
            };
            assert_eq!(kind, expect_kind);
            assert_eq!(args["format"], expect_format);
            if op.ends_with("concat") {
                assert_eq!(args["sources"][0], input.to_string_lossy().as_ref());
            } else {
                assert_eq!(args["source"], input.to_string_lossy().as_ref());
            }
            let slim = publication.publish_and_slim(&server.gallery_store, op, &args)?;
            let asset_id = slim["gallery_asset_id"]
                .as_str()
                .expect("published asset ID")
                .to_string();
            let lineage = server
                .gallery_store
                .get_generation(&asset_id)?
                .expect("source lineage");
            assert_eq!(lineage.op, op);
            let effective: serde_json::Value =
                serde_json::from_str(lineage.params.as_deref().expect("effective source params"))?;
            assert_eq!(effective, args);
            let output = std::path::PathBuf::from(slim["output"].as_str().expect("durable output"));
            assert!(output.is_file());
            // A cancelling job cannot commit an asset already published at
            // the staging boundary. Explicit rollback removes row and file.
            let job_id = uuid::Uuid::new_v4().to_string();
            let mut lease = server.job_store.admit(JobRecord {
                id: job_id,
                op: op.into(),
                status: "cancelling".into(),
                created_at: hkask_types::time::now_rfc3339(),
                completed_at: None,
                result: None,
                error: None,
                source: None,
            })?;
            assert!(!lease.finish_published(slim, &mut publication)?);
            publication.rollback()?;
            lease.finish(crate::jobs::JobOutcome::Cancelled)?;
            assert!(!output.exists());
            assert!(server.gallery_store.get_generation(&asset_id)?.is_none());
            let unchanged = if op == "video_concat" {
                &video_bytes
            } else {
                &input_bytes
            };
            assert_eq!(
                &std::fs::read(input)?,
                unchanged,
                "{op} left its source as it was"
            );
        }
        Ok(())
    }

    /// expect: Caller errors are classified before enqueue; provider failures
    /// remain visible in the failed job instead of becoming successful emptiness.
    #[tokio::test]
    async fn research_job_errors_are_visible() -> Result<(), Box<dyn std::error::Error>> {
        let mut port = stt();
        port.fail = true;
        let server = server(port)?;
        let input = crate::test_support::contained_tempfile()?;
        let singleton = ResearchJob::VideoConcat(VideoConcatRequest {
            video_urls: vec![input.path().to_string_lossy().into_owned()],
        });
        let error = singleton
            .validate()
            .await
            .expect_err("concat requires two sources before enqueue");
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        let pair = ResearchJob::VideoConcat(VideoConcatRequest {
            video_urls: vec![input.path().to_string_lossy().into_owned(); 2],
        });
        pair.validate()
            .await
            .expect("two existing sources are valid");
        let missing = input.path().with_extension("missing");
        let error = submit(&server, &missing).await.expect_err("missing source");
        assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound);
        assert!(server.job_store.list()?.is_empty());
        let id = submit(&server, input.path()).await?;
        wait_until(|| server.job_store.active_count().expect("active count") == 0).await;
        let job = server.job_store.get(&id)?.expect("failed job");
        assert_eq!(job.status, "failed");
        assert!(
            job.error
                .expect("provider error")
                .contains("provider sentinel")
        );
        for limit in [0, hkask_media::media_limits::MAX_JOB_LIST_LIMIT + 1] {
            assert_eq!(
                server
                    .job_list(Parameters(JobListRequest {
                        status: None,
                        limit: Some(limit)
                    }))
                    .await
                    .expect_err("invalid page limit")
                    .kind,
                hkask_types::McpErrorKind::InvalidArgument
            );
        }
        for response in [
            r#"{"content":[]}"#,
            r#"{"content":{"jobs":[],"total":0,"has_more":false}}"#,
        ] {
            assert!(parse_job_list_response(response).is_err());
        }
        let error = server
            .job_status(Parameters(JobStatusRequest {
                job_id: "lost-after-restart".into(),
            }))
            .await
            .expect_err("unknown job");
        assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound);
        assert!(error.message.contains(JOB_RESTART_BEHAVIOR));
        Ok(())
    }

    async fn no_inference_job_list() -> Result<(MediaServer, String), Box<dyn std::error::Error>> {
        let server = server(stt())?;
        let response = server
            .job_list(Parameters(JobListRequest {
                status: None,
                limit: None,
            }))
            .await?;
        Ok((server, response))
    }

    /// expect: The existing panel queue contract still reconciles ordering,
    /// pagination, result details, and process-local history metadata.
    #[tokio::test]
    async fn job_list_response_round_trips_through_client_decoder()
    -> Result<(), Box<dyn std::error::Error>> {
        let (server, response) = no_inference_job_list().await?;
        let empty = parse_job_list_response(&response)?;
        assert!(empty.jobs.is_empty());
        assert_eq!(empty.total, 0);
        assert_eq!(
            empty.limit,
            hkask_media::media_limits::DEFAULT_JOB_LIST_LIMIT
        );
        assert!(!empty.has_more);
        assert_eq!(empty.history_scope, JOB_HISTORY_SCOPE);
        for (id, status, created_at) in [
            ("older", "completed", "2026-09-04T00:00:00Z"),
            ("newer", "running", "2026-09-05T00:00:00Z"),
        ] {
            server.job_store.insert_record_for_test(JobRecord {
                id: id.into(),
                op: "generate_image".into(),
                status: status.into(),
                created_at: created_at.into(),
                completed_at: None,
                result: Some(serde_json::json!({"output": "/tmp/雪.png"})),
                error: None,
                source: None,
            })?;
        }
        let response = server
            .job_list(Parameters(JobListRequest {
                status: None,
                limit: None,
            }))
            .await?;
        let page = parse_job_list_response(&response)?;
        assert_eq!(page.jobs.len(), 2);
        assert_eq!(page.jobs[0].id, "newer");
        assert_eq!(page.jobs[1].id, "older");
        assert_eq!(page.total, 2);
        assert_eq!(
            page.limit,
            hkask_media::media_limits::DEFAULT_JOB_LIST_LIMIT
        );
        assert!(!page.has_more);
        assert_eq!(page.history_scope, JOB_HISTORY_SCOPE);
        assert_eq!(page.restart_behavior, JOB_RESTART_BEHAVIOR);
        assert_eq!(
            page.jobs[0].result,
            Some(serde_json::json!({"output": "/tmp/雪.png"}))
        );
        let response = server
            .job_list(Parameters(JobListRequest {
                status: None,
                limit: Some(1),
            }))
            .await?;
        let value: serde_json::Value = serde_json::from_str(&response)?;
        let payload = hkask_types::tool_response::unwrap_tool_envelope(value);
        assert_eq!(payload["total"], 2);
        assert_eq!(payload["has_more"], true);
        let page = parse_job_list_response(&response)?;
        assert_eq!(page.jobs.len(), 1);
        assert_eq!(page.jobs[0].id, "newer");
        assert_eq!(page.total, 2);
        assert_eq!(page.limit, 1);
        assert!(page.has_more);

        let response = server
            .job_status(Parameters(JobStatusRequest {
                job_id: "newer".to_string(),
            }))
            .await?;
        let value: serde_json::Value = serde_json::from_str(&response)?;
        let payload = hkask_types::tool_response::unwrap_tool_envelope(value);
        assert_eq!(payload["history_scope"], JOB_HISTORY_SCOPE);
        Ok(())
    }

    /// expect: Legacy or incomplete queue responses fail instead of looking empty.
    /// [P7] Motivating: producer and panel consume one strict current contract.
    /// pre: the response is an array or omits required scope/count fields.
    /// post: decoding reports a shape mismatch.
    #[test]
    fn job_list_decoder_rejects_legacy_and_incomplete_shapes() {
        for response in [
            r#"{"content":[]}"#,
            r#"{"content":{"jobs":[],"total":0,"has_more":false}}"#,
            r#"{"content":{"jobs":[],"total":0,"limit":20,"has_more":false,"history_scope":"wrong","restart_behavior":"unknown"}}"#,
        ] {
            assert!(
                parse_job_list_response(response).is_err(),
                "malformed current contract decoded: {response}"
            );
        }
    }

    /// expect: Invalid job page sizes are rejected rather than clamped or treated as an empty
    /// queue.
    #[tokio::test]
    async fn job_list_rejects_zero_and_over_cap_limits() -> Result<(), Box<dyn std::error::Error>> {
        let server = server(stt())?;
        for limit in [0, hkask_media::media_limits::MAX_JOB_LIST_LIMIT + 1] {
            let error = server
                .job_list(Parameters(JobListRequest {
                    status: None,
                    limit: Some(limit),
                }))
                .await
                .expect_err("invalid job limit must fail");
            assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        }
        Ok(())
    }

    /// expect: List, status, and cancel disclose process-local restart loss and bounded retention.
    #[tokio::test]
    async fn all_job_history_surfaces_disclose_ephemeral_restart_scope()
    -> Result<(), Box<dyn std::error::Error>> {
        let (server, response) = no_inference_job_list().await?;
        let value: serde_json::Value = serde_json::from_str(&response)?;
        let payload = hkask_types::tool_response::unwrap_tool_envelope(value);
        assert_eq!(payload["history_scope"], "ephemeral_process_local");
        assert!(
            payload["restart_behavior"]
                .as_str()
                .is_some_and(|message| message.contains("lost"))
        );
        assert_eq!(payload["jobs"], serde_json::json!([]));

        for error in [
            server
                .job_status(Parameters(JobStatusRequest {
                    job_id: "lost-after-restart".to_string(),
                }))
                .await
                .expect_err("unknown in-memory job status must be not found"),
            server
                .job_cancel(Parameters(JobCancelRequest {
                    job_id: "lost-after-restart".to_string(),
                }))
                .await
                .expect_err("unknown in-memory job cancellation must be not found"),
        ] {
            assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound);
            assert!(error.message.contains("ephemeral"));
            assert!(error.message.contains("restart"));
            assert!(error.message.contains("retention"));
        }
        Ok(())
    }

    /// expect: A fresh in-memory controller starts with no records.
    #[test]
    fn job_store_starts_empty() -> Result<(), Box<dyn std::error::Error>> {
        let store = crate::jobs::new_job_store();
        assert!(store.list()?.is_empty());
        Ok(())
    }

    /// expect: Tests can seed records without exposing the controller's mutable map.
    #[test]
    fn job_store_controlled_test_insert_and_cloned_get() -> Result<(), Box<dyn std::error::Error>> {
        let store = crate::jobs::new_job_store();
        let record = JobRecord {
            id: "test-job-1".to_string(),
            op: "generate_image".to_string(),
            status: "queued".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            completed_at: None,
            result: None,
            error: None,
            source: None,
        };
        store.insert_record_for_test(record)?;
        assert_eq!(store.list()?.len(), 1);
        let job = store
            .get("test-job-1")?
            .ok_or_else(|| "inserted record missing".to_string())?;
        assert_eq!(job.op, "generate_image");
        Ok(())
    }

    /// expect: A status filter I mistype is refused naming the statuses,
    /// never answered with an empty queue that reads as "no such jobs".
    /// pre: one completed job is recorded.
    /// post: the real status finds it; a near-miss status is invalid_argument;
    /// the input schema enumerates the same six statuses.
    #[tokio::test]
    async fn job_list_refuses_a_status_outside_the_closed_set()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::test_support::{live_input_schema, wire};
        let server = server(stt())?;
        server.job_store.insert_record_for_test(JobRecord {
            id: "zz-done".into(),
            op: "audio_trim".into(),
            status: "completed".into(),
            created_at: "2026-11-12T00:00:00Z".into(),
            completed_at: Some("2026-11-12T00:00:01Z".into()),
            result: None,
            error: None,
            source: None,
        })?;
        let found = payload(
            &server
                .job_list(wire(serde_json::json!({"status": "completed"}))?)
                .await?,
        );
        assert_eq!(found["total"], 1);
        let error = server
            .job_list(wire(serde_json::json!({"status": "compleeted"}))?)
            .await
            .expect_err("a status outside the set is refused");
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        for status in JOB_STATUSES {
            assert!(error.message.contains(status), "{}", error.message);
        }
        let schema = live_input_schema("job_list");
        assert_eq!(
            schema["properties"]["status"]["anyOf"][0]["enum"],
            serde_json::json!(JOB_STATUSES)
        );
        Ok(())
    }

    /// expect: A misspelled argument is refused at the boundary instead of
    /// being dropped and the call answered as if it had not been sent.
    #[test]
    fn job_tools_refuse_an_argument_they_do_not_declare() {
        use crate::test_support::{live_input_schema, wire};
        let misspelled = wire::<JobListRequest>(serde_json::json!({"statsu": "running"}))
            .err()
            .expect("an undeclared key is refused");
        assert!(misspelled.to_string().contains("statsu"), "{misspelled}");
        assert!(wire::<JobStatusRequest>(serde_json::json!({"job_id": "a", "zz": 1})).is_err());
        assert!(wire::<JobCancelRequest>(serde_json::json!({"job_id": "a", "zz": 1})).is_err());
        assert!(
            wire::<JobSubmitRequest>(
                serde_json::json!({"op": "audio_trim", "params": "{}", "zz": 1})
            )
            .is_err()
        );
        // The inner request is held to the same rule: params is the request
        // of the selected operation, not a bag.
        let inner = ResearchJob::parse(
            "audio_trim",
            r#"{"audio_url":"a.wav","start_sec":0,"end_sec":1,"zz_unknown":true}"#,
        )
        .err()
        .expect("an undeclared inner key is refused");
        assert_eq!(inner.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(inner.message.contains("zz_unknown"), "{}", inner.message);
        for tool in ["job_submit", "job_list", "job_status", "job_cancel"] {
            assert_eq!(
                live_input_schema(tool)["additionalProperties"],
                serde_json::json!(false),
                "{tool} schema must be closed"
            );
        }
        assert_eq!(
            live_input_schema("job_submit")["properties"]["op"]["enum"],
            serde_json::json!(RESEARCH_OPS)
        );
    }

    /// expect: Cancelling a job that already finished tells me its state
    /// forbids it; my job id was not malformed.
    #[tokio::test]
    async fn cancelling_a_finished_job_is_a_failed_precondition()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::test_support::wire;
        let server = server(stt())?;
        server.job_store.insert_record_for_test(JobRecord {
            id: "zz-done".into(),
            op: "audio_trim".into(),
            status: "completed".into(),
            created_at: "2026-11-12T00:00:00Z".into(),
            completed_at: Some("2026-11-12T00:00:01Z".into()),
            result: None,
            error: None,
            source: None,
        })?;
        let error = server
            .job_cancel(wire(serde_json::json!({"job_id": "zz-done"}))?)
            .await
            .expect_err("a finished job cannot be cancelled");
        assert_eq!(error.kind, hkask_types::McpErrorKind::FailedPrecondition);
        assert!(
            error.message.contains("already completed"),
            "{}",
            error.message
        );
        Ok(())
    }
}
