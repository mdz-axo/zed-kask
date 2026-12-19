//! Source-derived asset persistence — publish processor outputs into
//! `{artifacts_dir}/media-mcp/generated/` (visible under ~/Documents/zk-data/)
//! and index them in the gallery. Generated media are user-facing outputs —
//! they belong in the open artifacts tree, not the hidden internal data dir
//! (which holds only databases/infrastructure).

use crate::GalleryStore;
use crate::error::{MediaError, map_media_error};
use hkask_mcp_server::server::McpToolError;
use std::sync::Arc;

pub(crate) fn generated_assets_dir() -> std::path::PathBuf {
    let dir = hkask_types::agent_paths::resolve_under_artifacts_dir(
        &hkask_types::agent_paths::mcp_artifacts_subdir("media", "generated"),
    );
    if let Err(error) = std::fs::create_dir_all(&dir) {
        tracing::warn!(
            target: "hkask.mcp.media",
            path = %dir.display(),
            %error,
            "Failed to create generated-assets directory — the subsequent write will surface the failure"
        );
    }
    dir
}

/// Scratch intermediates for multi-step local media pipelines: every
/// intermediate file a pipeline stages before its final publication is
/// tracked here, and cleanup removes what it can while surfacing the first
/// failure (paths that failed to delete stay tracked for the Drop-time
/// retry). The label names the pipeline in error and warn messages.
pub(crate) struct ScratchIntermediates {
    paths: Vec<std::path::PathBuf>,
    label: &'static str,
}

impl ScratchIntermediates {
    pub(crate) fn new(label: &'static str) -> Self {
        Self {
            paths: Vec::new(),
            label,
        }
    }

    pub(crate) fn track(&mut self, path: std::path::PathBuf) {
        self.paths.push(path);
    }

    pub(crate) fn cleanup(&mut self) -> Result<(), MediaError> {
        let mut first_error = None;
        let mut remaining = Vec::new();
        for path in std::mem::take(&mut self.paths) {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(MediaError::Io(format!(
                            "delete {} intermediate {}: {error}",
                            self.label,
                            path.display()
                        )));
                    }
                    remaining.push(path);
                }
            }
        }
        self.paths = remaining;
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for ScratchIntermediates {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup() {
            tracing::warn!(
                target: "hkask.mcp.media",
                %error,
                "Failed to clean up {} intermediates",
                self.label
            );
        }
    }
}

/// The gallery a file belongs to: its canonical home folder `home` is
/// registered (idempotent), then the most specific gallery containing the
/// file wins. Files are filed by where they live, never by which gallery
/// happens to be active.
pub(crate) fn owning_gallery_id(
    gallery_store: &GalleryStore,
    file: &std::path::Path,
    home: &std::path::Path,
) -> Result<String, MediaError> {
    let home = gallery_store.open(
        &home.to_string_lossy(),
        crate::gallery::GalleryMode::ReadOnly,
    )?;
    let file = file.canonicalize()?;
    Ok(gallery_store
        .containing(&file)?
        .map_or(home.id, |gallery| gallery.id))
}

/// A processor publication whose final file and gallery row remain
/// rollback-armed until provenance and the tool result are composed.
pub(crate) struct StagedJobPublication {
    assets: Vec<StagedJobAsset>,
}

struct StagedJobAsset {
    staged_path: std::path::PathBuf,
    final_path: std::path::PathBuf,
    asset_id: String,
    task_id: String,
    created_at: String,
    /// SHA-256 of the staged bytes, computed while streaming the processor
    /// output into place — the file is never held whole in memory.
    hash: String,
    /// Size from the staged file's metadata after the streaming copy.
    size_bytes: u64,
    /// Raster dimensions probed with a bounded header read (images only).
    dimensions: (u32, u32),
    ext: String,
    media_type: &'static str,
    gallery_store: Option<Arc<GalleryStore>>,
    gallery_image_id: Option<String>,
    committed: bool,
}

struct StagedPathCleanup {
    path: Option<std::path::PathBuf>,
}

impl StagedPathCleanup {
    fn armed(path: std::path::PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for StagedPathCleanup {
    fn drop(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(
                    target: "hkask.mcp.media.jobs",
                    path = %path.display(),
                    %error,
                    "Failed to clean up partially written staged asset"
                );
            }
        }
    }
}

impl StagedJobAsset {
    fn publish(
        &mut self,
        gallery_store: &Arc<GalleryStore>,
        op: &str,
        effective_params: &serde_json::Value,
    ) -> Result<(), MediaError> {
        std::fs::rename(&self.staged_path, &self.final_path).map_err(|error| {
            MediaError::AssetPersistence(format!("publish {}: {error}", self.final_path.display()))
        })?;

        let gallery_id =
            owning_gallery_id(gallery_store, &self.final_path, &generated_assets_dir())?;
        let hash = self.hash.clone();
        let (width, height) = self.dimensions;
        let params_json = serde_json::to_string(effective_params).map_err(|error| {
            MediaError::AssetPersistence(format!("serialize {op} effective parameters: {error}"))
        })?;
        let graph = crate::omc::creation_graph(&self.asset_id, &self.task_id, &self.created_at);
        let graph_json = serde_json::to_string(&graph).map_err(|error| {
            MediaError::AssetPersistence(format!("serialize {op} OMC creation graph: {error}"))
        })?;
        let string_field = |name: &str| {
            effective_params
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let publication = crate::gallery::AssetCreationPublication {
            asset_id: self.asset_id.clone(),
            task_id: self.task_id.clone(),
            created_at: self.created_at.clone(),
            observation: crate::gallery::AssetObservation {
                absolute_path: self.final_path.to_string_lossy().into_owned(),
                hash,
                width,
                height,
                format: self.ext.clone(),
                size_bytes: self.size_bytes,
                media_type: self.media_type.to_string(),
            },
            op: op.to_string(),
            prompt: string_field("prompt"),
            model: string_field("model"),
            provider: string_field("provider"),
            seed: effective_params
                .get("seed")
                .and_then(serde_json::Value::as_i64),
            params: Some(params_json),
            workflow_id: string_field("workflow_id"),
            parent_image_id: string_field("parent_image_id"),
            graph_json,
        };
        let records = gallery_store
            .publish_asset_creation(&gallery_id, &publication)
            .map_err(|error| {
                MediaError::AssetPersistence(format!(
                    "publish staged Asset creation {}: {error}",
                    self.final_path.display()
                ))
            })?;
        self.gallery_store = Some(gallery_store.clone());
        self.gallery_image_id = Some(records.asset.id);
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), MediaError> {
        let mut first_error = None;
        if let (Some(store), Some(image_id)) =
            (self.gallery_store.as_ref(), self.gallery_image_id.clone())
        {
            match store.delete_image(&image_id) {
                Ok(()) => self.gallery_image_id = None,
                Err(error) => {
                    first_error = Some(format!("delete gallery row {image_id}: {error}"));
                }
            }
        }
        for path in [&self.final_path, &self.staged_path] {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) if first_error.is_none() => {
                    first_error = Some(format!("delete {}: {error}", path.display()));
                }
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.mcp.media.jobs",
                        path = %path.display(),
                        %error,
                        "Additional staged publication rollback failure"
                    );
                }
            }
        }
        if let Some(error) = first_error {
            return Err(MediaError::AssetPersistence(format!(
                "staged publication rollback failed: {error}"
            )));
        }
        Ok(())
    }
}

impl Drop for StagedJobAsset {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if let Err(error) = self.rollback() {
            tracing::warn!(
                target: "hkask.mcp.media.jobs",
                path = %self.final_path.display(),
                %error,
                "Failed to roll back uncommitted staged publication"
            );
        }
    }
}

impl StagedJobPublication {
    /// Publish final paths and gallery rows while retaining rollback ownership.
    pub(crate) fn publish_and_slim(
        &mut self,
        gallery_store: &Arc<GalleryStore>,
        op: &str,
        effective_params: &serde_json::Value,
    ) -> Result<serde_json::Value, MediaError> {
        for asset in &mut self.assets {
            if let Err(error) = asset.publish(gallery_store, op, effective_params) {
                let rollback_error = self.rollback().err();
                return match rollback_error {
                    Some(rollback_error) => Err(MediaError::AssetPersistence(format!(
                        "{error}; {rollback_error}"
                    ))),
                    None => Err(error),
                };
            }
        }
        let Some(output_path) = self.assets.first().map(|asset| &asset.final_path) else {
            return Err(MediaError::AssetPersistence(
                "no processor outputs staged".to_string(),
            ));
        };
        let mut slim = serde_json::Map::new();
        slim.insert(
            "output".to_string(),
            serde_json::Value::String(output_path.to_string_lossy().into_owned()),
        );
        if let Some(asset_id) = self.gallery_asset_id() {
            slim.insert(
                "gallery_asset_id".to_string(),
                serde_json::Value::String(asset_id.to_string()),
            );
            slim.insert("gallery_changed".to_string(), serde_json::Value::Bool(true));
        }
        if let Some(task_id) = self.assets.first().map(|asset| asset.task_id.as_str()) {
            slim.insert(
                "omc_task_id".to_string(),
                serde_json::Value::String(task_id.to_string()),
            );
        }
        if self.assets.len() > 1 {
            slim.insert(
                "outputs".to_string(),
                serde_json::Value::Array(
                    self.assets
                        .iter()
                        .map(|asset| {
                            serde_json::Value::String(
                                asset.final_path.to_string_lossy().into_owned(),
                            )
                        })
                        .collect(),
                ),
            );
        }
        Ok(serde_json::Value::Object(slim))
    }

    pub(crate) fn gallery_asset_id(&self) -> Option<&str> {
        self.assets
            .first()
            .and_then(|asset| asset.gallery_image_id.as_deref())
    }

    fn created_at(&self) -> Option<&str> {
        self.assets.first().map(|asset| asset.created_at.as_str())
    }

    pub(crate) fn commit(&mut self) {
        for asset in &mut self.assets {
            asset.committed = true;
        }
    }

    pub(crate) fn rollback(&mut self) -> Result<(), MediaError> {
        let mut first_error = None;
        for asset in &mut self.assets {
            if let Err(error) = asset.rollback() {
                if first_error.is_none() {
                    first_error = Some(error);
                } else {
                    tracing::warn!(
                        target: "hkask.mcp.media.jobs",
                        %error,
                        "Additional staged publication rollback failure"
                    );
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LocalMediaFormat {
    Mp4,
    Gif,
    Wav,
    Png,
    Jpg,
}

impl LocalMediaFormat {
    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
            Self::Wav => "wav",
            Self::Png => "png",
            Self::Jpg => "jpg",
        }
    }

    pub(crate) const fn media_type(self) -> &'static str {
        match self {
            Self::Mp4 => "video",
            Self::Gif => "image",
            Self::Wav => "audio",
            Self::Png | Self::Jpg => "image",
        }
    }

    pub(crate) const fn block_kind(self) -> &'static str {
        self.media_type()
    }
}

/// A `Write` sink that hashes exactly the bytes accepted by the inner
/// writer, so a streaming copy produces the digest without a second pass.
struct HashingWriter<W: std::io::Write> {
    inner: W,
    hasher: sha2::Sha256,
}

impl<W: std::io::Write> std::io::Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Stream `source_path` into `staged_path`, returning the SHA-256 of the
/// copied bytes and the staged file's size from metadata. The processor
/// output is never read into a file-sized buffer.
fn stream_source_into_staged(
    source_path: &std::path::Path,
    staged_path: &std::path::Path,
) -> std::io::Result<(String, u64)> {
    use sha2::Digest;
    use std::io::{BufReader, BufWriter, Write};

    #[cfg(test)]
    if staged_path
        .parent()
        .and_then(std::path::Path::file_name)
        .is_some_and(|name| name == std::ffi::OsStr::new(PARTIAL_WRITE_FAILURE_DIR))
    {
        let mut source = std::fs::File::open(source_path)?;
        let mut first = [0_u8; 1];
        let read = std::io::Read::read(&mut source, &mut first)?;
        std::fs::write(staged_path, &first[..read])?;
        return Err(std::io::Error::other(
            "injected partial staged write failure",
        ));
    }

    let source = std::fs::File::open(source_path)?;
    let mut reader = BufReader::new(source);
    let staged = std::fs::File::create(staged_path)?;
    let mut writer = HashingWriter {
        inner: BufWriter::new(staged),
        hasher: sha2::Sha256::new(),
    };
    std::io::copy(&mut reader, &mut writer)?;
    writer.inner.flush()?;
    let hash = format!("{:x}", writer.hasher.finalize());
    let size_bytes = std::fs::metadata(staged_path)?.len();
    Ok((hash, size_bytes))
}

struct StagedSourceAsset {
    staged_path: std::path::PathBuf,
    final_path: std::path::PathBuf,
    cleanup: StagedPathCleanup,
    hash: String,
    size_bytes: u64,
}

/// Stream a processor output into `asset_dir` under a fresh uuid with the
/// rollback-armed staged path. The caller owns the returned cleanup and
/// disarms it once the built asset owns the staged path.
fn stage_source_asset(
    asset_dir: &std::path::Path,
    ext: &str,
    source_path: &std::path::Path,
) -> Result<StagedSourceAsset, MediaError> {
    let id = uuid::Uuid::new_v4();
    let final_path = asset_dir.join(format!("{id}.{ext}"));
    let staged_path = asset_dir.join(format!(".{id}.{ext}.staged"));
    let cleanup = StagedPathCleanup::armed(staged_path.clone());
    let (hash, size_bytes) =
        stream_source_into_staged(source_path, &staged_path).map_err(|error| {
            MediaError::AssetPersistence(format!("stage {}: {error}", staged_path.display()))
        })?;
    Ok(StagedSourceAsset {
        staged_path,
        final_path,
        cleanup,
        hash,
        size_bytes,
    })
}

/// Move a completed local processor output under the rollback-armed
/// publication owner. The processor's temporary file is consumed before this
/// returns; no temp-runner lifetime is allowed to own the user-facing output.
pub(crate) fn stage_local_media_publication(
    source_path: &std::path::Path,
    format: LocalMediaFormat,
) -> Result<StagedJobPublication, MediaError> {
    let mut source_cleanup = StagedPathCleanup::armed(source_path.to_path_buf());
    let ext = format.extension().to_string();

    let asset_dir = generated_assets_dir();
    let staged = stage_source_asset(&asset_dir, &ext, source_path)?;
    std::fs::remove_file(source_path).map_err(|error| {
        MediaError::AssetPersistence(format!(
            "consume processor output {}: {error}",
            source_path.display()
        ))
    })?;
    source_cleanup.disarm();

    let dimensions = if format.media_type() == "image" {
        infer_image_dimensions_from_path(&staged.staged_path)
    } else {
        (0, 0)
    };
    let StagedSourceAsset {
        staged_path,
        final_path,
        mut cleanup,
        hash,
        size_bytes,
    } = staged;
    let asset = StagedJobAsset {
        staged_path,
        final_path,
        asset_id: uuid::Uuid::new_v4().to_string(),
        task_id: uuid::Uuid::new_v4().to_string(),
        created_at: hkask_types::time::now_rfc3339(),
        hash,
        size_bytes,
        dimensions,
        ext,
        media_type: format.media_type(),
        gallery_store: None,
        gallery_image_id: None,
        committed: false,
    };
    cleanup.disarm();
    Ok(StagedJobPublication {
        assets: vec![asset],
    })
}

fn rollback_local_publication_error(
    publication: &mut StagedJobPublication,
    original: MediaError,
) -> McpToolError {
    let error = match publication.rollback() {
        Ok(()) => original,
        Err(rollback_error) => {
            MediaError::AssetPersistence(format!("{original}; {rollback_error}"))
        }
    };
    map_media_error(error)
}

/// expect: My locally processed media is published under one durable gallery identity.
/// [P1] Motivating: user work survives processor and server teardown.
/// pre: a local processor produced a supported final format.
/// post: file, gallery row, lineage, result id, provenance, and media-block id commit or roll back together.
/// [P1] Constraining: source paths and indices never become parent identities.
pub(crate) fn publish_local_media<T: serde::Serialize + ?Sized>(
    gallery_store: &Arc<GalleryStore>,
    output: &std::path::Path,
    op: &str,
    status: &str,
    format: LocalMediaFormat,
    effective_params: &T,
) -> Result<serde_json::Value, McpToolError> {
    publish_local_media_inner(
        gallery_store,
        output,
        op,
        status,
        format,
        effective_params,
        None,
    )
}

/// Publish a rendered transcript EDL under the canonical local-media owner,
/// recording its typed transcript/layer origin before rollback ownership is
/// released.
pub(crate) fn publish_local_media_with_transcript_render<T: serde::Serialize + ?Sized>(
    gallery_store: &Arc<GalleryStore>,
    output: &std::path::Path,
    op: &str,
    status: &str,
    format: LocalMediaFormat,
    effective_params: &T,
    transcript_id: &str,
    edl_layer_id: &str,
) -> Result<serde_json::Value, McpToolError> {
    publish_local_media_inner(
        gallery_store,
        output,
        op,
        status,
        format,
        effective_params,
        Some((transcript_id, edl_layer_id)),
    )
}

fn publish_local_media_inner<T: serde::Serialize + ?Sized>(
    gallery_store: &Arc<GalleryStore>,
    output: &std::path::Path,
    op: &str,
    status: &str,
    format: LocalMediaFormat,
    effective_params: &T,
    transcript_render: Option<(&str, &str)>,
) -> Result<serde_json::Value, McpToolError> {
    let mut publication = stage_local_media_publication(output, format).map_err(map_media_error)?;
    let mut effective_value = match serde_json::to_value(effective_params) {
        Ok(value) => value,
        Err(error) => {
            return Err(rollback_local_publication_error(
                &mut publication,
                MediaError::AssetPersistence(format!(
                    "serialize {op} effective parameters: {error}"
                )),
            ));
        }
    };
    let Some(effective_fields) = effective_value.as_object_mut() else {
        return Err(rollback_local_publication_error(
            &mut publication,
            MediaError::AssetPersistence(format!(
                "serialize {op} effective parameters: expected an object"
            )),
        ));
    };
    effective_fields.insert(
        "format".to_string(),
        serde_json::Value::String(format.extension().to_string()),
    );

    let mut result = publication
        .publish_and_slim(gallery_store, op, &effective_value)
        .map_err(map_media_error)?;
    let Some(gallery_asset_id) = publication.gallery_asset_id().map(str::to_string) else {
        return Err(rollback_local_publication_error(
            &mut publication,
            MediaError::AssetPersistence(format!(
                "{op} publication produced no gallery asset identity"
            )),
        ));
    };

    let Some(created_at) = publication.created_at().map(str::to_string) else {
        return Err(rollback_local_publication_error(
            &mut publication,
            MediaError::AssetPersistence(format!(
                "{op} publication produced no creation timestamp"
            )),
        ));
    };
    if let Some((transcript_id, edl_layer_id)) = transcript_render {
        if let Err(error) = crate::transcript_store::record_render(
            &**gallery_store.driver(),
            &gallery_asset_id,
            transcript_id,
            edl_layer_id,
            &created_at,
        ) {
            return Err(rollback_local_publication_error(
                &mut publication,
                MediaError::AssetPersistence(format!(
                    "record {op} transcript render relationship: {error}"
                )),
            ));
        }
    }

    let Some(effective_fields) = effective_value.as_object() else {
        return Err(rollback_local_publication_error(
            &mut publication,
            MediaError::AssetPersistence(format!(
                "compose {op} result: effective parameters must be an object"
            )),
        ));
    };
    let Some(result_object) = result.as_object_mut() else {
        return Err(rollback_local_publication_error(
            &mut publication,
            MediaError::AssetPersistence(format!(
                "compose {op} result: publication result must be an object"
            )),
        ));
    };
    result_object.extend(effective_fields.clone());
    result_object.insert(
        "status".to_string(),
        serde_json::Value::String(status.to_string()),
    );
    result_object.insert("effective_params".to_string(), effective_value.clone());
    result_object.insert(
        "gallery_asset_id".to_string(),
        serde_json::Value::String(gallery_asset_id),
    );

    let result = crate::media_block::enrich_with_omc_and_provenance(
        result,
        op,
        format.block_kind(),
        effective_value,
        None,
    );
    publication.commit();
    Ok(result)
}

#[cfg(test)]
const PARTIAL_WRITE_FAILURE_DIR: &str = "inject-partial-staged-write-failure";

/// Maximum size for a downloaded source asset (128 MiB — matches the
/// server's upload ceiling; bounds staging against runaway or malicious URLs).
const MAX_DOWNLOAD_ASSET_BYTES: usize = 128 * 1024 * 1024;
pub(crate) const DOWNLOAD_ASSET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// One downloaded source asset: its bytes, and the content type the server
/// declared for them — lowercase, parameters stripped (`image/jpeg; charset=`
/// is `image/jpeg`), so a consumer can gate on the media type alone.
#[derive(Debug)]
pub(crate) struct DownloadedAsset {
    pub(crate) bytes: Vec<u8>,
    pub(crate) content_type: Option<String>,
}

pub(crate) async fn validate_download_url(
    url: &str,
    allow_loopback_fixture: bool,
) -> Result<(), MediaError> {
    if allow_loopback_fixture
        && let Ok(parsed) = reqwest::Url::parse(url)
        && matches!(parsed.scheme(), "http" | "https")
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && matches!(parsed.host_str(), Some("127.0.0.1" | "::1" | "[::1]"))
    {
        return Ok(());
    }
    hkask_mcp_server::server::validate_tool_url_with_dns(url)
        .await
        .map_err(|e| {
            MediaError::AssetPersistence(format!("invalid asset URL {url}: {}", e.message))
        })
}

pub(crate) async fn download_asset_with_limit(
    url: &str,
    max_bytes: usize,
    allow_loopback_fixture: bool,
) -> Result<DownloadedAsset, MediaError> {
    validate_download_url(url, allow_loopback_fixture).await?;
    let client = hkask_mcp_server::http_guard::build_ssrf_safe_client(
        DOWNLOAD_ASSET_TIMEOUT,
        allow_loopback_fixture,
    )
    .map_err(|e| MediaError::AssetPersistence(format!("build download client: {e}")))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| MediaError::AssetPersistence(format!("download {url}: {e}")))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err(MediaError::AssetPersistence(format!(
            "download {url}: refusing HTTP {status} redirect"
        )));
    }
    if !status.is_success() {
        return Err(MediaError::AssetPersistence(format!(
            "download {url}: HTTP {status}"
        )));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or(value)
                .trim()
                .to_ascii_lowercase()
        });
    let bytes = hkask_mcp_server::http_guard::read_response_bytes_bounded(resp, max_bytes)
        .await
        .map_err(|error| match error {
            hkask_mcp_server::http_guard::BoundedReadError::ContentLengthExceeded {
                content_length,
                ..
            } => MediaError::DownloadTooLarge(format!(
                "download {url}: content-length {content_length} exceeds {max_bytes}-byte limit"
            )),
            hkask_mcp_server::http_guard::BoundedReadError::BodyExceeded { .. } => {
                MediaError::DownloadTooLarge(format!(
                    "download {url}: response exceeds {max_bytes}-byte limit"
                ))
            }
            hkask_mcp_server::http_guard::BoundedReadError::ReadFailed(error) => {
                MediaError::AssetPersistence(format!("read bytes from {url}: {error}"))
            }
        })?;
    Ok(DownloadedAsset {
        bytes,
        content_type,
    })
}

/// Download asset bytes from a validated HTTP(S) URL with redirect refusal,
/// timeout, and a 128 MiB size cap.
pub(crate) async fn download_asset(url: &str) -> Result<Vec<u8>, MediaError> {
    Ok(
        download_asset_with_limit(url, MAX_DOWNLOAD_ASSET_BYTES, cfg!(test))
            .await?
            .bytes,
    )
}

/// Read raster dimensions without fully decoding the image.
pub(crate) fn infer_image_dimensions(bytes: &[u8]) -> (u32, u32) {
    match image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => match reader.into_dimensions() {
            Ok((w, h)) => (w, h),
            Err(_) => (0, 0),
        },
        Err(_) => (0, 0),
    }
}

/// Upper bound for the header read used to probe image dimensions. The
/// formats the gallery accepts carry their dimensions in the first few
/// KiB; 1 MiB is generous while keeping a large image from being read
/// whole just to learn its size.
const IMAGE_DIMENSION_PROBE_BYTES: u64 = 1024 * 1024;

/// Probe raster dimensions from a file with a bounded read.
fn infer_image_dimensions_from_path(path: &std::path::Path) -> (u32, u32) {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return (0, 0);
    };
    let mut bytes = Vec::new();
    if file
        .take(IMAGE_DIMENSION_PROBE_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return (0, 0);
    }
    infer_image_dimensions(&bytes)
}

/// Render an ordered time plan `(start_sec, end_sec)` from `media_path` into a
/// single temporary media file: video uses one source-timeline filter graph;
/// audio-only sources use trimmed PCM clips and a sample-accurate concat.
/// Tracks every intermediate clip for cleanup.
pub(crate) async fn render_time_plan(
    ffmpeg: &crate::video::FfmpegRunner,
    media_path: &str,
    plan_secs: &[(f64, f64)],
    audio_only: bool,
    label: &'static str,
) -> Result<(std::path::PathBuf, LocalMediaFormat, ScratchIntermediates), McpToolError> {
    let mut intermediates = ScratchIntermediates::new(label);
    // Independent clip encodes plus stream-copy concat let AAC priming and
    // per-stream duration rounding accumulate into audible/visible join
    // offsets, so video stays on the single-pass path.
    if !audio_only {
        let probe = ffmpeg.probe(media_path).await.map_err(map_media_error)?;
        let output = ffmpeg
            .render_time_plan_single_pass(media_path, plan_secs, &probe)
            .await
            .map_err(map_media_error)?;
        return Ok((output, LocalMediaFormat::Mp4, intermediates));
    }
    let mut clip_paths: Vec<std::path::PathBuf> = Vec::with_capacity(plan_secs.len());
    for &(start_sec, end_sec) in plan_secs {
        let clipped = ffmpeg
            .audio_trim(media_path, start_sec as f32, end_sec as f32)
            .await
            .map_err(map_media_error)?;
        intermediates.track(clipped.clone());
        clip_paths.push(clipped);
    }
    let output = if clip_paths.len() == 1 {
        clip_paths.first().cloned().ok_or_else(|| {
            McpToolError::internal("EDL render produced no clip after a non-empty plan")
        })?
    } else {
        let clip_sources = clip_paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        ffmpeg
            .audio_concat(&clip_sources)
            .await
            .map_err(map_media_error)?
    };
    Ok((output, LocalMediaFormat::Wav, intermediates))
}

#[cfg(test)]
mod tests {
    use super::{
        LocalMediaFormat, PARTIAL_WRITE_FAILURE_DIR, download_asset_with_limit,
        stage_local_media_publication, stage_source_asset, validate_download_url,
    };
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    /// Counts allocations on the test thread only, so the large-file
    /// staging pin can prove no file-sized buffer is created without
    /// being perturbed by parallel tests.
    struct CountingAllocator;

    thread_local! {
        static COUNT_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };
        static MAX_ALLOCATION: Cell<usize> = const { Cell::new(0) };
    }

    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            COUNT_ALLOCATIONS.with(|enabled| {
                if enabled.get() {
                    MAX_ALLOCATION.with(|max| max.set(max.get().max(layout.size())));
                }
            });
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    #[tokio::test]
    async fn download_asset_enforces_url_validation_redirect_refusal_and_size_cap() {
        use std::io::{Read, Write};

        // 1. Production URL validation rejects loopback/private IPs and non-http schemes.
        for bad_url in [
            "http://127.0.0.1:8080/asset.png",
            "http://169.254.169.254/latest/meta-data",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_download_url(bad_url, false).await.is_err(),
                "expected {bad_url} to fail production SSRF preflight"
            );
        }

        // 2. Redirects are refused rather than followed.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind redirect fixture");
        let addr = listener.local_addr().expect("redirect addr");
        let peer = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept redirect request");
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            stream
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .expect("write redirect response");
        });
        let redirect_err = download_asset_with_limit(&format!("http://{addr}/redirect"), 64, true)
            .await
            .expect_err("redirect must be refused");
        peer.join().expect("redirect fixture thread");
        assert!(
            redirect_err.to_string().contains("refusing HTTP 302"),
            "unexpected redirect error: {redirect_err}"
        );

        // 3. Responses exceeding max_bytes fail closed.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind size fixture");
        let addr = listener.local_addr().expect("size addr");
        let peer = std::thread::spawn(move || {
            for (body, content_type) in [
                (&b"0123456789"[..], "image/png"),
                (&b"0123"[..], "Image/CSV; charset=utf-8"),
            ] {
                let (mut stream, _) = listener.accept().expect("accept size request");
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).expect("write header");
                stream.write_all(body).expect("write body");
            }
        });
        let over_cap = download_asset_with_limit(&format!("http://{addr}/big"), 8, true)
            .await
            .expect_err("oversized payload must fail");
        assert!(
            over_cap.to_string().contains("exceeds 8-byte limit"),
            "unexpected size-cap error: {over_cap}"
        );
        let within_cap = download_asset_with_limit(&format!("http://{addr}/small"), 8, true)
            .await
            .expect("payload within limit succeeds");
        peer.join().expect("size fixture thread");
        assert_eq!(within_cap.bytes, b"0123");
        // The declared type rides with the bytes — lowercased, parameters
        // stripped — so a consumer can gate on the media type alone.
        assert_eq!(within_cap.content_type.as_deref(), Some("image/csv"));
    }

    #[test]
    fn partial_staged_write_failure_leaves_no_asset_and_preserves_error() {
        let temp_dir = tempfile::tempdir().expect("create temporary assets directory");
        let asset_dir = temp_dir.path().join(PARTIAL_WRITE_FAILURE_DIR);
        std::fs::create_dir(&asset_dir).expect("create injected-failure assets directory");
        let source_dir = temp_dir.path().join("source");
        std::fs::create_dir(&source_dir).expect("create source directory");
        let source = source_dir.join("input.jpg");
        std::fs::write(&source, b"partial processor output").expect("write source");
        let error = match stage_source_asset(&asset_dir, "jpg", &source) {
            Ok(_) => panic!("partial staged write unexpectedly succeeded"),
            Err(error) => error,
        };

        let crate::error::MediaError::AssetPersistence(message) = error else {
            panic!("unexpected error variant");
        };
        assert!(
            message.ends_with(": injected partial staged write failure"),
            "original write error was not preserved: {message}"
        );
        assert_eq!(
            std::fs::read_dir(&asset_dir)
                .expect("read injected-failure assets directory")
                .count(),
            0,
            "partial write left a staged or final asset behind"
        );
    }

    /// expect: A processor output far larger than any staging buffer is
    /// published without a file-sized allocation.
    /// pre: a 64 MiB sparse processor output.
    /// post: the staged size comes from metadata, the digest matches a
    /// streaming read, and the largest allocation on this thread stays
    /// far below the file size.
    #[tokio::test]
    async fn large_processor_output_is_streamed_not_buffered()
    -> Result<(), Box<dyn std::error::Error>> {
        use sha2::Digest;
        use std::io::Read;

        let _env_lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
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
        let artifacts = tempfile::tempdir()?;
        unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", artifacts.path()) };

        let source_dir = tempfile::tempdir()?;
        let source = source_dir.path().join("large.mp4");
        let file = std::fs::File::create(&source)?;
        let size_bytes = 64 * 1024 * 1024;
        file.set_len(size_bytes)?;
        drop(file);

        COUNT_ALLOCATIONS.with(|enabled| enabled.set(true));
        MAX_ALLOCATION.with(|max| max.set(0));
        let mut publication = stage_local_media_publication(&source, LocalMediaFormat::Mp4)?;
        COUNT_ALLOCATIONS.with(|enabled| enabled.set(false));
        let max_allocation = MAX_ALLOCATION.with(|max| max.get());

        assert!(
            max_allocation < 4 * 1024 * 1024,
            "staging a {size_bytes}-byte output allocated {max_allocation} bytes at once"
        );
        let asset = publication
            .assets
            .first()
            .ok_or("staged publication has no asset")?;
        assert_eq!(asset.size_bytes, size_bytes);
        assert!(
            !source.exists(),
            "the processor output is consumed by staging"
        );

        let mut hasher = sha2::Sha256::new();
        let mut staged = std::fs::File::open(&asset.staged_path)?;
        let mut buffer = [0_u8; 65536];
        loop {
            let read = staged.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        assert_eq!(asset.hash, format!("{:x}", hasher.finalize()));
        publication.rollback()?;
        Ok(())
    }
}

// ── Combined tool router (P5 Essentialism — modular tool groups) ──────────
