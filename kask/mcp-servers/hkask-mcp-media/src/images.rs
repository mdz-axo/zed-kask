//! Gallery image helpers — resolution, tagging, analysis pipeline, and EXIF.

use crate::error::MediaError;
use crate::gallery::vision;
use crate::{MediaServer, read_image_capped};
use std::path::PathBuf;

/// Encode the captured revision, refusing a path whose contents changed since observation.
fn image_record_url(record: &crate::gallery::ImageRecord) -> Result<String, MediaError> {
    use sha2::Digest;
    // A durable gallery record outlives the operator's root configuration:
    // re-admit the path on every read so a root removed from
    // HKASK_MEDIA_ALLOWED_GALLERY_ROOTS stops serving its images.
    let admitted = crate::admit_local_media_read(&record.absolute_path)
        .map_err(|error| MediaError::Io(error.message))?;
    let bytes = read_image_capped(&admitted.to_string_lossy())?;
    let hash = format!("{:x}", sha2::Sha256::digest(&bytes));
    if record.missing || hash != record.hash {
        return Err(MediaError::Io(format!(
            "Asset {} changed or is missing; rescan before analyzing",
            record.id
        )));
    }
    let format = image::guess_format(&bytes).map_err(|error| MediaError::Io(error.to_string()))?;
    let base64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
    Ok(format!("data:{};base64,{base64}", format.to_mime_type()))
}

impl MediaServer {
    /// Resolve an image index to its gallery record — the shared preamble of
    /// the index-resolution family: access the active gallery, fetch by index,
    /// surface the storage failure as ImageNotFound naming the index.
    fn resolve_image_record(
        &self,
        image_index: usize,
    ) -> Result<crate::gallery::ImageRecord, MediaError> {
        let ga = self.access_gallery()?;
        self.gallery_store
            .get_image(&ga.gallery_id, Some(image_index), None)
            .map_err(|e| {
                MediaError::ImageNotFound(format!(
                    "Image not found at index {}: {}",
                    image_index, e
                ))
            })
    }

    /// Resolve an image index once to both its stable image ID and staleness-checked
    /// base64 data URL (avoiding duplicate DB lookups and index-reordering races).
    pub(crate) fn resolve_image_id_and_url(
        &self,
        image_index: usize,
    ) -> Result<(String, String), MediaError> {
        let img = self.resolve_image_record(image_index)?;
        let url = image_record_url(&img)?;
        Ok((img.id, url))
    }

    /// Resolve an image index to a base64 data URL for vision LLM calls,
    /// enforcing the same staleness/hash check and MIME detection as `resolve_image_url_by_id`.
    pub(crate) fn resolve_image_url(&self, image_index: usize) -> Result<String, MediaError> {
        let img = self.resolve_image_record(image_index)?;
        image_record_url(&img)
    }

    /// Resolve an image index to a filesystem path.
    pub(crate) fn resolve_image_path(&self, image_index: usize) -> Result<PathBuf, MediaError> {
        let img = self.resolve_image_record(image_index)?;

        Ok(PathBuf::from(&img.absolute_path))
    }

    /// Resolve an image index to its SQLite image ID for tag persistence.
    pub(crate) fn resolve_image_id(&self, image_index: usize) -> Result<String, MediaError> {
        let img = self.resolve_image_record(image_index)?;

        Ok(img.id)
    }

    /// Resolve an image ID directly to a base64 data URL.
    ///
    /// Used by face matching where we have image IDs from tags/registry,
    /// not gallery indices.
    pub(crate) fn resolve_image_url_by_id(&self, image_id: &str) -> Result<String, MediaError> {
        let record = self.gallery_store.get_by_id(image_id)?;
        image_record_url(&record)
    }
}

/// Split a provider-prefixed model name into (prefixed_name, label) — the
/// label (everything after the first `/`) is for logs and tool results.
fn split_model_label(prefixed: String) -> (String, String) {
    let label = prefixed
        .split_once('/')
        .map(|(_, rest)| rest.to_string())
        .unwrap_or_else(|| prefixed.clone());
    (prefixed, label)
}

/// Pure core of the env-configured vision model resolution: `Some(value)`
/// resolves to (prefixed, label), `None`/blank values resolve to `None`.
fn configured_vision_model_from(env_value: Option<String>) -> Option<(String, String)> {
    env_value
        .filter(|m| !m.trim().is_empty())
        .map(split_model_label)
}

/// The env-configured vision model (`HKASK_MEDIA_VISION_MODEL`, injected
/// from the settings default or an operator override), or `None` when
/// unset.
fn configured_vision_model() -> Option<(String, String)> {
    configured_vision_model_from(crate::models::vision_model())
}

#[derive(Debug, Default)]
pub(crate) struct AnalysisRunResult {
    pub(crate) completed: u32,
    pub(crate) partial: u32,
    pub(crate) errors: Vec<String>,
}

impl AnalysisRunResult {
    pub(crate) fn durable_progress(&self) -> u32 {
        self.completed + self.partial
    }
}

impl MediaServer {
    /// Resolve the configured vision model (`HKASK_MEDIA_VISION_MODEL`),
    /// returning `None` when unset — no catalog-order fallback (all five
    /// media model settings follow the operator's no-hidden-models rule).
    pub(crate) fn resolve_vision_model(&self) -> Option<(String, String)> {
        configured_vision_model()
    }

    /// Scan the given gallery (resolved by the caller before any await).
    pub(crate) fn rescan_gallery(
        &self,
        gallery: &crate::GalleryAccess,
        recursive: bool,
    ) -> Result<(crate::gallery::GalleryScan, crate::gallery::ReconcileResult), MediaError> {
        let state = crate::GalleryState::new(gallery.root_path.clone(), gallery.mode.parse()?);
        let scan = state.scan(recursive, None);
        let result = self.gallery_store.reconcile(&gallery.gallery_id, &scan)?;
        Ok((scan, result))
    }

    #[cfg(test)]
    pub(crate) async fn run_analysis_on_indices(
        &self,
        gallery: &crate::GalleryAccess,
        indices: &[usize],
        pipelines: &[String],
    ) -> (u32, Vec<String>) {
        let result = self
            .run_analysis_on_indices_detailed(gallery, indices, pipelines)
            .await;
        (result.completed, result.errors)
    }

    pub(crate) async fn run_analysis_on_indices_detailed(
        &self,
        gallery: &crate::GalleryAccess,
        indices: &[usize],
        pipelines: &[String],
    ) -> AnalysisRunResult {
        let records = indices
            .iter()
            .map(|index| {
                self.gallery_store
                    .get_image(&gallery.gallery_id, Some(*index), None)
            })
            .collect::<Result<Vec<_>, _>>();
        match records {
            Ok(records) => {
                self.run_analysis_on_assets_detailed(&records, pipelines)
                    .await
            }
            Err(error) => AnalysisRunResult {
                errors: vec![error.to_string()],
                ..Default::default()
            },
        }
    }

    pub(crate) async fn run_analysis_on_assets_detailed(
        &self,
        records: &[crate::gallery::ImageRecord],
        pipelines: &[String],
    ) -> AnalysisRunResult {
        if records.is_empty() {
            return AnalysisRunResult::default();
        }
        let (vision_model, vision_label) = match self.resolve_vision_model() {
            Some(v) => v,
            None => {
                return AnalysisRunResult {
                    errors: vec![format!(
                        "No vision model configured — set {} (injected from kask.models.media_vision_model)",
                        crate::models::VISION_ENV
                    )],
                    ..AnalysisRunResult::default()
                };
            }
        };
        // Shadow to &str so the per-pipeline call sites below (which take
        // Option<&str> / &str) work unchanged.
        let vision_model = vision_model.as_str();
        let vision_label = vision_label.as_str();
        let mut completed = 0u32;
        let mut partial = 0u32;
        let mut errors = Vec::new();

        let run_faces = pipelines.iter().any(|p| p == "faces");
        let run_objects = pipelines.iter().any(|p| p == "objects");
        let run_colors = pipelines.iter().any(|p| p == "colors");
        let run_composition = pipelines.iter().any(|p| p == "composition");
        let run_scene = pipelines.iter().any(|p| p == "scene");

        for record in records {
            let idx = &record.id;
            let image_id = &record.id;
            let before_errors = errors.len();
            let mut tags: Vec<(String, String, f64)> = Vec::new();
            let mut successful_tag_types: Vec<String> = Vec::new();
            let image_url = match image_record_url(record) {
                Ok(url) => url,
                Err(error) => {
                    errors.push(format!("image {idx}: {error}"));
                    continue;
                }
            };

            if run_faces {
                match vision::detect_faces(
                    &self.vision_port,
                    &self.template_env,
                    &image_url,
                    Some(vision_model),
                )
                .await
                {
                    Ok(faces) => {
                        let pipeline_errors = errors.len();
                        for face in &faces {
                            match serde_json::to_string(face) {
                                Ok(value) => tags.push(("face".into(), value, 0.85)),
                                Err(e) => errors
                                    .push(format!("image {} face tag serialization: {}", idx, e)),
                            }
                        }
                        if errors.len() == pipeline_errors {
                            successful_tag_types.push("face".into());
                        }
                    }
                    Err(e) => {
                        errors.push(format!("image {} face detection: {}", idx, e));
                    }
                }
            }

            if run_objects {
                match vision::detect_objects(
                    &self.vision_port,
                    &self.template_env,
                    &image_url,
                    Some(vision_model),
                )
                .await
                {
                    Ok(objects) => {
                        let pipeline_errors = errors.len();
                        for obj in &objects {
                            match serde_json::to_string(obj) {
                                Ok(value) => tags.push(("object".into(), value, 0.85)),
                                Err(e) => errors
                                    .push(format!("image {} object tag serialization: {}", idx, e)),
                            }
                        }
                        if errors.len() == pipeline_errors {
                            successful_tag_types.push("object".into());
                        }
                    }
                    Err(e) => {
                        errors.push(format!("image {} object detection: {}", idx, e));
                    }
                }
            }

            if run_colors {
                match vision::analyze_colors(
                    &self.vision_port,
                    &self.template_env,
                    &image_url,
                    Some(vision_model),
                )
                .await
                {
                    Ok(parsed) => {
                        if let Some(colors) = parsed["colors"].as_array() {
                            for color in colors {
                                match serde_json::to_string(color) {
                                    Ok(value) => tags.push(("color".into(), value, 0.85)),
                                    Err(e) => errors.push(format!(
                                        "image {} color tag serialization: {}",
                                        idx, e
                                    )),
                                }
                            }
                        }
                        for field in &["palette_style", "temperature", "saturation"] {
                            if let Some(v) = parsed.get(*field).and_then(|v| v.as_str()) {
                                tags.push(("color".into(), v.into(), 0.9));
                            }
                        }
                        successful_tag_types.push("color".into());
                    }
                    Err(e) => {
                        errors.push(format!("image {} color analysis: {}", idx, e));
                    }
                }
            }

            if run_composition {
                match vision::analyze_composition(
                    &self.vision_port,
                    &self.template_env,
                    &image_url,
                    Some(vision_model),
                )
                .await
                {
                    Ok(parsed) => {
                        for field in &[
                            "focal_point",
                            "rule_of_thirds",
                            "leading_lines",
                            "depth_of_field",
                            "perspective",
                            "framing",
                            "symmetry",
                            "negative_space",
                        ] {
                            if let Some(v) = parsed.get(*field).and_then(|v| v.as_str()) {
                                tags.push(("composition".into(), v.into(), 0.85));
                            }
                        }
                        successful_tag_types.push("composition".into());
                    }
                    Err(e) => {
                        errors.push(format!("image {} composition analysis: {}", idx, e));
                    }
                }
            }

            if run_scene {
                match vision::caption_scene(
                    &self.vision_port,
                    &self.template_env,
                    &image_url,
                    Some(vision_model),
                )
                .await
                {
                    Ok(caption) => {
                        tags.push(("caption".into(), caption, 0.9));
                        successful_tag_types.push("caption".into());
                    }
                    Err(e) => {
                        errors.push(format!("image {} scene caption: {}", idx, e));
                    }
                }
            }

            // A subset cannot certify all retained annotations. Face metadata also
            // requires the face pipeline when such annotations already exist.
            let has_faces = match self.gallery_store.get_tags(image_id) {
                Ok(tags) => tags.iter().any(|tag| tag.tag_type == "face"),
                Err(error) => {
                    errors.push(error.to_string());
                    continue;
                }
            };
            let complete = errors.len() == before_errors
                && successful_tag_types
                    .iter()
                    .any(|tag_type| tag_type == "object")
                && successful_tag_types
                    .iter()
                    .any(|tag_type| tag_type == "color")
                && successful_tag_types
                    .iter()
                    .any(|tag_type| tag_type == "composition")
                && successful_tag_types
                    .iter()
                    .any(|tag_type| tag_type == "caption")
                && (successful_tag_types
                    .iter()
                    .any(|tag_type| tag_type == "face")
                    || !has_faces);
            // Detect source edits even when no rescan has updated the durable hash yet.
            if let Err(error) = image_record_url(record) {
                errors.push(format!("image {idx} changed during analysis: {error}"));
                continue;
            }
            if successful_tag_types.is_empty() {
                continue;
            }
            match self.gallery_store.persist_analysis_for_tag_types(
                record,
                &tags,
                &successful_tag_types,
                vision_label,
                complete,
            ) {
                Ok(true) if errors.len() == before_errors => completed += 1,
                Ok(true) => partial += 1,
                Ok(false) => errors.push(format!("image {idx} revision changed during analysis")),
                Err(error) => errors.push(format!("image {idx} metadata persistence: {error}")),
            }
        }

        AnalysisRunResult {
            completed,
            partial,
            errors,
        }
    }

    /// Extract EXIF metadata from an image file.
    /// Returns key fields as a JSON object, or null if EXIF is unavailable.
    pub(crate) fn extract_exif(path: &str) -> serde_json::Value {
        let exif = match nom_exif::read_exif(path) {
            Ok(e) => e,
            Err(_) => return serde_json::Value::Null,
        };

        let mut fields = serde_json::Map::new();

        // Map common EXIF tag codes to human-readable names
        let tag_map: &[(u16, &str)] = &[
            (0x010F, "camera_make"),   // Make
            (0x0110, "camera_model"),  // Model
            (0x9003, "date_taken"),    // DateTimeOriginal
            (0x829A, "exposure_time"), // ExposureTime
            (0x829D, "f_number"),      // FNumber
            (0x8827, "iso"),           // ISOSpeedRatings
            (0x920A, "focal_length"),  // FocalLength
            (0x9209, "flash"),         // Flash
            (0x010E, "description"),   // ImageDescription
            (0x013B, "artist"),        // Artist
            (0x8298, "copyright"),     // Copyright
            (0x0131, "software"),      // Software
        ];

        for (code, name) in tag_map {
            let Some(entry) = exif.get_by_code(nom_exif::IfdIndex::MAIN, *code) else {
                continue;
            };
            // The reader parses the date tags into datetime values and the
            // exposure tags into numbers; only free text arrives as text.
            // Reading every tag as text dropped the capture date, so the
            // timeline never dated an image.
            let value = if let Some(text) = entry.as_str() {
                text.to_string()
            } else if let Some(datetime) = entry.as_datetime() {
                match datetime {
                    nom_exif::ExifDateTime::Aware(value) => {
                        value.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
                    }
                    nom_exif::ExifDateTime::Naive(value) => {
                        value.format("%Y-%m-%dT%H:%M:%S").to_string()
                    }
                }
            } else {
                entry.to_string()
            };
            fields.insert(name.to_string(), serde_json::Value::String(value));
        }

        // GPS info
        if let Some(gps) = exif.gps_info() {
            fields.insert(
                "gps".to_string(),
                serde_json::Value::String(gps.to_iso6709()),
            );
        }

        if fields.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::Object(fields)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A durable gallery record outlives the operator's root
    /// configuration: the read path must re-admit the file, not trust the
    /// stored absolute path.
    #[test]
    fn image_record_url_refuses_a_path_outside_allowed_roots() {
        use sha2::Digest;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pixel.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]))
            .save(&path)
            .expect("png");
        let bytes = std::fs::read(&path).expect("read");
        let record = crate::gallery::ImageRecord {
            id: "img".to_string(),
            gallery_id: "g".to_string(),
            relative_path: "pixel.png".to_string(),
            absolute_path: path.to_string_lossy().into_owned(),
            hash: format!("{:x}", sha2::Sha256::digest(&bytes)),
            width: 2,
            height: 2,
            format: "png".to_string(),
            size_bytes: bytes.len() as u64,
            added_at: "now".to_string(),
            media_type: "image".to_string(),
            missing: false,
            metadata_stale: false,
        };
        let error = image_record_url(&record).expect_err("outside roots");
        assert!(
            error.to_string().contains("outside allowed roots"),
            "{error}"
        );
    }

    /// The configured model wins over the registry heuristic and splits
    /// into (prefixed, label) — the label feeds logs and tool results.
    /// Pins the deterministic-resolution fix: before it, the registry
    /// heuristic picked the catalog's first vision model, which was
    /// reasoning-mandatory and rejected every tagging call.
    #[test]
    fn configured_vision_model_splits_prefix_and_label() {
        let (name, label) =
            configured_vision_model_from(Some("OpenRouter/openai/gpt-4o-mini".to_string()))
                .expect("configured model resolves");
        assert_eq!(name, "OpenRouter/openai/gpt-4o-mini");
        assert_eq!(label, "openai/gpt-4o-mini");
    }

    /// expect: A photograph's capture date is read. The EXIF reader parses
    /// DateTimeOriginal into a datetime value, not text; reading it as text
    /// returned nothing, so no image was ever dated.
    #[test]
    fn the_capture_date_is_read_from_exif() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("zz-dated.jpg");
        crate::test_support::jpeg_with_capture_date(&path, "2019:07:04 10:00:00");
        // The fixture itself: the reader must accept the file and find the
        // tag, or a failure below would say nothing about extract_exif.
        let parsed = nom_exif::read_exif(&path).expect("the fixture is a readable EXIF file");
        let entry = parsed
            .get_by_code(nom_exif::IfdIndex::MAIN, 0x9003)
            .expect("the fixture carries DateTimeOriginal");
        assert!(
            entry.as_str().is_none() && entry.as_datetime().is_some(),
            "the reader hands the capture date over as a datetime, not text: {entry:?}"
        );
        let exif = MediaServer::extract_exif(&path.to_string_lossy());
        assert_eq!(
            exif.get("date_taken").and_then(|value| value.as_str()),
            Some("2019-07-04T10:00:00"),
            "exif: {exif}"
        );
    }

    #[test]
    fn configured_vision_model_none_when_unset_or_blank() {
        assert!(configured_vision_model_from(None).is_none());
        assert!(configured_vision_model_from(Some(String::new())).is_none());
        assert!(configured_vision_model_from(Some("  ".to_string())).is_none());
    }
}
