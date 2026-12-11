//! Vision LLM wrappers for gallery image analysis.
//!
//! Uses the hKask inference router to call vision-capable LLMs
//! (Llama 3.2 Vision, Qwen2-VL, Gemma 4, etc.) for:
//! - Face detection and description
//! - Object detection
//! - Color palette analysis
//! - Composition analysis
//! - Scene captioning
//! - Face reference validation
//! - Face matching (same person?)
//!
//! All prompts are backed by Jinja2 templates embedded in templates.rs.

use base64::Engine;
use hkask_types::InferencePort;
use hkask_types::template::LLMParameters;
use minijinja::Environment;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::io::AsyncReadExt;

const MODEL_OUTPUT_EXCERPT_BYTES: usize = 200;

fn bounded_model_output_excerpt(text: &str) -> &str {
    if text.len() <= MODEL_OUTPUT_EXCERPT_BYTES {
        return text;
    }
    let mut end = MODEL_OUTPUT_EXCERPT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Load an image and return it as raw base64-encoded PNG — the exact
/// payload the inference bridge's `LanguageModelImage` contract expects
/// (`to_base64_url` prepends `data:image/png;base64,` itself). The former
/// conventions passed URLs and pre-built data URIs, which the bridge
/// wrapped into `data:image/png;base64,<garbage>` — the image never
/// reached the model.
///
/// Accepts local file paths (optional `file://` prefix), http(s) URLs, and
/// pre-built `data:<mime>;base64,<payload>` URIs (unwrapped, not passed
/// through — the bridge would double-wrap them). Images larger than 2048px
/// are downscaled to fit: a full-size photo re-encoded as PNG would exceed
/// the 16MB IPC line cap, and vision models tile internally at lower
/// resolutions anyway.
pub(crate) async fn load_image_as_png_base64(
    image_source: &str,
) -> Result<String, crate::MediaError> {
    const MAX_DIMENSION: u32 = 2048;
    let max_bytes = hkask_media::media_limits::MAX_VISION_IMAGE_BYTES;
    let max_encoded_bytes = max_bytes.div_ceil(3) * 4;

    let bytes: Vec<u8> = if let Some(payload) = image_source
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,").map(|(_, payload)| payload))
    {
        // Check the encoded length before allocating the decoded buffer.
        if payload.len() > max_encoded_bytes {
            return Err(image_budget_error(
                "base64 image payload",
                payload.len() as u64,
            ));
        }
        // Pre-built data URI: decode the payload — passing the URI whole
        // would make the bridge double-wrap into undeclarable garbage.
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .map_err(|e| {
                crate::MediaError::VisionApi(format!("Invalid base64 image payload: {e}"))
            })?;
        if decoded.len() > max_bytes {
            return Err(image_budget_error(
                "decoded image payload",
                decoded.len() as u64,
            ));
        }
        decoded
    } else if image_source.starts_with("http://") || image_source.starts_with("https://") {
        crate::assets::download_asset_with_limit(image_source, max_bytes, false)
            .await?
            .bytes
    } else {
        let path = image_source.strip_prefix("file://").unwrap_or(image_source);
        let metadata = tokio::fs::metadata(path).await.map_err(|e| {
            crate::MediaError::VisionApi(format!("Failed to inspect image file '{path}': {e}"))
        })?;
        if !metadata.is_file() {
            return Err(crate::MediaError::VisionApi(format!(
                "Image source '{path}' is not a regular file"
            )));
        }
        if metadata.len() > max_bytes as u64 {
            return Err(image_budget_error(
                &format!("image file '{path}'"),
                metadata.len(),
            ));
        }
        // Metadata is advisory; the bounded reader is authoritative if the
        // file grows between stat and read.
        let file = tokio::fs::File::open(path).await.map_err(|e| {
            crate::MediaError::VisionApi(format!("Failed to read image file '{path}': {e}"))
        })?;
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| {
                crate::MediaError::VisionApi(format!("Failed to read image file '{path}': {e}"))
            })?;
        if bytes.len() > max_bytes {
            return Err(image_budget_error(
                &format!("image file '{path}'"),
                bytes.len() as u64,
            ));
        }
        bytes
    };

    if bytes.len() > max_bytes {
        return Err(image_budget_error("image source", bytes.len() as u64));
    }

    let mut img = image::load_from_memory(&bytes)
        .map_err(|e| crate::MediaError::VisionApi(format!("Failed to decode image: {e}")))?;
    if img.width() > MAX_DIMENSION || img.height() > MAX_DIMENSION {
        img = img.thumbnail(MAX_DIMENSION, MAX_DIMENSION);
    }
    let mut png_bytes: Vec<u8> = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut png_bytes),
        image::ImageFormat::Png,
    )
    .map_err(|e| crate::MediaError::VisionApi(format!("Failed to re-encode image as PNG: {e}")))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png_bytes))
}

fn image_budget_error(source: &str, observed: u64) -> crate::MediaError {
    crate::MediaError::VisionApi(format!(
        "{source} exceeds image byte budget of {} bytes (observed {observed})",
        hkask_media::media_limits::MAX_VISION_IMAGE_BYTES
    ))
}

/// Result of face reference validation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceValidationResult {
    /// Whether the image passes all criteria for use as a face reference.
    pub valid: bool,
    /// Number of faces detected.
    pub face_count: u32,
    /// Estimated percentage of image occupied by the face.
    pub face_coverage_pct: u32,
    /// Pose assessment.
    pub pose: String,
    /// Lighting quality.
    pub lighting: String,
    /// Occlusion assessment.
    pub occlusion: String,
    /// Image clarity / focus.
    pub clarity: String,
    /// List of failing criteria with explanations (empty if valid).
    pub issues: Vec<String>,
}

/// Result of comparing two face images.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FaceMatchResult {
    /// Whether the two faces are the same person.
    #[serde(rename = "match")]
    pub is_match: bool,
    /// Confidence score (0.0–1.0).
    pub confidence: f64,
    /// Human-readable reasoning for the decision.
    pub reasoning: String,
}

/// Detect and describe all faces in an image using a vision LLM.
///
/// Returns a list of face descriptions (JSON objects with face_index,
/// age_range, gender_presentation, features, position, size).
/// Falls back to raw text if JSON parsing fails.
///
pub async fn detect_faces(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<Vec<serde_json::Value>, crate::MediaError> {
    let mut vars = HashMap::new();
    vars.insert("detail_level", "detailed");
    let prompt = crate::templates::render(template_env, "tag_faces", &vars)?;

    let params = LLMParameters::default();

    let model_label = vision_model.unwrap_or("default");
    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "detect",
        provider = model_label,
        "Vision LLM face detection"
    );

    let result = vision_call_with_params(inference, &prompt, &[image_url], &params, vision_model)
        .await
        .inspect_err(|e| {
            tracing::warn!(
                target: "reg.mcp.media.face",
                operation = "detect",
                provider = model_label,
                error = %e,
                "Vision LLM face detection failed"
            );
        })?;

    // The template demands a JSON array — anything else is a model misbehavior
    // (refusal, prose preamble, truncation) and must error, not be fabricated
    // into a face entry that would be persisted as a 0.85-confidence tag.
    let faces: Vec<serde_json::Value> = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse face detection result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;

    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "detect",
        provider = model_label,
        face_count = faces.len(),
        "Vision LLM face detection complete"
    );

    Ok(faces)
}

/// Validate a reference image for use in facial recognition.
///
/// Sends the image to a vision LLM with the `validate_face_ref` template.
/// Returns structured pass/fail with specific reasons for rejection.
///
pub async fn validate_face_reference(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<FaceValidationResult, crate::MediaError> {
    let prompt = crate::templates::render(
        template_env,
        "validate_face_ref",
        &std::collections::HashMap::new(),
    )?;

    let params = LLMParameters {
        temperature: 0.1, // Low temperature for consistent, objective assessment
        ..Default::default()
    };

    let model_label = vision_model.unwrap_or("default");
    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "validate",
        provider = model_label,
        "Vision LLM face reference validation"
    );

    let result = vision_call_with_params(inference, &prompt, &[image_url], &params, vision_model)
        .await
        .inspect_err(|e| {
            tracing::warn!(
                target: "reg.mcp.media.face",
                operation = "validate",
                provider = model_label,
                error = %e,
                "Vision LLM face validation failed"
            );
        })?;

    let parsed: FaceValidationResult = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse validation result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;

    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "validate",
        provider = model_label,
        valid = parsed.valid,
        face_count = parsed.face_count,
        "Vision LLM face validation complete"
    );

    Ok(parsed)
}

/// Compare two face images to determine if they show the same person.
///
/// Sends both images to a vision LLM with the `match_faces` template.
/// Image 1 is the reference portrait, Image 2 is the query face.
///
pub async fn match_faces(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    reference_url: &str,
    query_url: &str,
    vision_model: Option<&str>,
) -> Result<FaceMatchResult, crate::MediaError> {
    let prompt = crate::templates::render(
        template_env,
        "match_faces",
        &std::collections::HashMap::new(),
    )?;

    let params = LLMParameters {
        temperature: 0.1,
        ..Default::default()
    };

    let model_label = vision_model.unwrap_or("default");
    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "match",
        provider = model_label,
        "Vision LLM face match"
    );

    let result = vision_call_with_params(
        inference,
        &prompt,
        &[reference_url, query_url],
        &params,
        vision_model,
    )
    .await
    .inspect_err(|e| {
        tracing::warn!(
            target: "reg.mcp.media.face",
            operation = "match",
            provider = model_label,
            error = %e,
            "Vision LLM face match failed"
        );
    })?;

    let parsed: FaceMatchResult = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse match result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;

    tracing::info!(
        target: "reg.mcp.media.face",
        operation = "match",
        provider = model_label,
        is_match = parsed.is_match,
        confidence = parsed.confidence,
        "Vision LLM face match complete"
    );

    Ok(parsed)
}

/// Run one vision-LLM call with explicit parameters and one or more image URLs.
async fn vision_call_with_params(
    inference: &Arc<dyn InferencePort>,
    prompt: &str,
    image_urls: &[&str],
    params: &LLMParameters,
    vision_model: Option<&str>,
) -> Result<hkask_types::InferenceResult, crate::MediaError> {
    let mut images_b64 = Vec::with_capacity(image_urls.len());
    for url in image_urls {
        images_b64.push(load_image_as_png_base64(url).await?);
    }
    inference
        .generate_vision(prompt, &images_b64, params, vision_model)
        .await
        .map_err(|e| crate::MediaError::VisionApi(format!("Vision LLM call failed: {}", e)))
}

/// Run one plain vision-LLM call with default parameters and a single image.
async fn vision_call(
    inference: &Arc<dyn InferencePort>,
    prompt: &str,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<hkask_types::InferenceResult, crate::MediaError> {
    vision_call_with_params(
        inference,
        prompt,
        &[image_url],
        &LLMParameters::default(),
        vision_model,
    )
    .await
}

/// Detect and label all prominent objects in an image.
///
/// Returns a list of object descriptions (JSON objects with name,
/// location, confidence, description). Unparseable model output is an
/// error — it is never fabricated into an object entry.
///
pub async fn detect_objects(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<Vec<serde_json::Value>, crate::MediaError> {
    let mut vars: HashMap<&str, &str> = HashMap::new();
    vars.insert("detail_level", "detailed");
    vars.insert("max_objects", "20");
    let prompt = crate::templates::render(template_env, "tag_objects", &vars)?;

    let result = vision_call(inference, &prompt, image_url, vision_model).await?;

    let objects: Vec<serde_json::Value> = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse object detection result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;
    Ok(objects)
}

/// Analyze the dominant color palette of an image.
///
/// Returns a JSON object with colors array, palette_style, temperature,
/// and saturation. Unparseable model output is an error — a `raw` wrapper
/// would silently yield zero color tags while reporting success.
///
pub async fn analyze_colors(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<serde_json::Value, crate::MediaError> {
    let mut vars: HashMap<&str, &str> = HashMap::new();
    vars.insert("max_colors", "8");
    let prompt = crate::templates::render(template_env, "tag_colors", &vars)?;

    let result = vision_call(inference, &prompt, image_url, vision_model).await?;

    let parsed: serde_json::Value = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse color analysis result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;
    // A parsed-but-empty object is not a usable palette: without this check a
    // `{}` response certifies freshness while replacing retained annotations
    // with nothing. The colors array is the one required field.
    if !parsed.get("colors").is_some_and(|colors| colors.is_array()) {
        return Err(crate::MediaError::VisionParse(format!(
            "Color analysis result has no colors array — raw: {}",
            bounded_model_output_excerpt(&result.text)
        )));
    }
    Ok(parsed)
}

/// Analyze the photographic composition of an image.
///
/// Returns a JSON object with focal_point, rule_of_thirds, leading_lines,
/// depth_of_field, perspective, framing, symmetry, negative_space.
/// Unparseable model output is an error.
///
pub async fn analyze_composition(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<serde_json::Value, crate::MediaError> {
    let prompt = crate::templates::render(template_env, "tag_composition", &HashMap::new())?;

    let result = vision_call(inference, &prompt, image_url, vision_model).await?;

    let parsed: serde_json::Value = serde_json::from_str(&result.text).map_err(|e| {
        crate::MediaError::VisionParse(format!(
            "Failed to parse composition analysis result: {} — raw: {}",
            e,
            bounded_model_output_excerpt(&result.text)
        ))
    })?;
    // An object with none of the recognized fields carries no composition
    // information — certifying freshness on it would replace retained
    // annotations with nothing. At least one field must be present.
    const COMPOSITION_FIELDS: &[&str] = &[
        "focal_point",
        "rule_of_thirds",
        "leading_lines",
        "depth_of_field",
        "perspective",
        "framing",
        "symmetry",
        "negative_space",
    ];
    if !COMPOSITION_FIELDS.iter().any(|field| {
        parsed
            .get(*field)
            .is_some_and(|value| value.as_str().is_some())
    }) {
        return Err(crate::MediaError::VisionParse(format!(
            "Composition analysis result has none of the recognized fields ({}) — raw: {}",
            COMPOSITION_FIELDS.join(", "),
            bounded_model_output_excerpt(&result.text)
        )));
    }
    Ok(parsed)
}

/// Generate a descriptive caption for an image.
///
/// Returns plain text describing the scene (subject, setting, lighting,
/// colors, composition, mood).
///
pub async fn caption_scene(
    inference: &Arc<dyn InferencePort>,
    template_env: &Environment<'static>,
    image_url: &str,
    vision_model: Option<&str>,
) -> Result<String, crate::MediaError> {
    let mut vars = HashMap::new();
    vars.insert("style", "descriptive");
    let prompt = crate::templates::render(template_env, "caption", &vars)?;

    let result = vision_call(inference, &prompt, image_url, vision_model).await?;

    let caption = result.text.trim().to_string();
    if caption.is_empty() {
        // A blank caption is a failed caption — reporting success here would
        // clear metadata staleness without meaningful replacement metadata.
        return Err(crate::MediaError::VisionParse(
            "Scene caption was blank — no replacement metadata".into(),
        ));
    }
    Ok(caption)
}

#[cfg(test)]
mod tests {
    use super::{bounded_model_output_excerpt, load_image_as_png_base64};

    /// A 1×1 PNG fixture (the same byte pattern the corpus server's OCR
    /// guard tests use).
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    /// The payload must be RAW base64 PNG — no data: prefix (the bridge adds
    /// it) and decodable to a PNG (the bridge declares the MIME).
    fn assert_raw_png_base64(b64: &str) {
        assert!(!b64.starts_with("data:"), "raw base64, not a data URI");
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .expect("valid base64");
        assert_eq!(
            &bytes[..8],
            &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A],
            "the payload must decode to a PNG"
        );
    }

    #[tokio::test]
    async fn loads_local_file_as_raw_png_base64() {
        let path = std::env::temp_dir().join(format!(
            "vision-load-test-{}-{}.png",
            std::process::id(),
            line!()
        ));
        std::fs::write(&path, TINY_PNG).expect("fixture write");
        let path_string = path.to_string_lossy();
        let b64 = load_image_as_png_base64(&path_string)
            .await
            .expect("local file loads");
        assert_raw_png_base64(&b64);
        std::fs::remove_file(&path).expect("fixture cleanup");
    }

    #[tokio::test]
    async fn oversized_local_file_is_refused_by_byte_budget() {
        let path = std::env::temp_dir().join(format!(
            "vision-oversize-test-{}-{}.png",
            std::process::id(),
            line!()
        ));
        let file = std::fs::File::create(&path).expect("fixture create");
        file.set_len(hkask_media::media_limits::MAX_VISION_IMAGE_BYTES as u64 + 1)
            .expect("sparse fixture length");
        let error = load_image_as_png_base64(&path.to_string_lossy())
            .await
            .expect_err("over-budget file must fail before decode");
        assert!(error.to_string().contains("image byte budget"), "{error}");
        std::fs::remove_file(&path).expect("fixture cleanup");
    }

    #[tokio::test]
    async fn oversized_data_uri_is_refused_before_base64_decode() {
        let max_encoded = hkask_media::media_limits::MAX_VISION_IMAGE_BYTES.div_ceil(3) * 4;
        let data_uri = format!(
            "data:image/png;base64,{}",
            "A".repeat(max_encoded.saturating_add(1))
        );
        let error = load_image_as_png_base64(&data_uri)
            .await
            .expect_err("over-budget data URI must fail before decode");
        assert!(error.to_string().contains("image byte budget"), "{error}");
    }

    /// Pre-built data URIs must be UNWRAPPED — passing them whole would make
    /// the bridge double-wrap into `data:image/png;base64,data:...` garbage
    /// (the video_caption path's former fate).
    #[tokio::test]
    async fn prebuilt_data_uri_is_unwrapped_not_double_wrapped() {
        use base64::Engine;
        let data_uri = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(TINY_PNG)
        );
        let b64 = load_image_as_png_base64(&data_uri)
            .await
            .expect("data URI loads");
        assert_raw_png_base64(&b64);
    }

    /// expect: Diagnostic excerpts never split a UTF-8 code point and remain byte-bounded. [P1]
    #[test]
    fn model_output_excerpt_is_utf8_safe_and_bounded() {
        let input = format!("{}é-tail", "a".repeat(199));
        let excerpt = bounded_model_output_excerpt(&input);
        assert_eq!(excerpt, "a".repeat(199));
        assert!(excerpt.len() <= 200);
        assert_eq!(bounded_model_output_excerpt("short"), "short");
    }

    #[tokio::test]
    async fn missing_file_errors_not_silently_empty() {
        let result = load_image_as_png_base64("/nonexistent/no-such-image.png").await;
        assert!(
            result.is_err(),
            "a missing image must error — never silently pass an empty payload"
        );
    }
}
