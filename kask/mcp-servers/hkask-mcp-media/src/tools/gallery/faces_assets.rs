use super::*;

#[tool_router(router = gallery_faces_assets_router, vis = "pub")]
impl MediaServer {
    #[tool(
        description = "Name a face group from gallery_analyze using a registered face_id from the face registry (auto-resolves to 'First Last'). After naming, gallery_search can find photos of that person by name."
    )]
    pub async fn gallery_name_face(
        &self,
        Parameters(GalleryNameFaceRequest {
            face_group,
            image_index,
            image_id,
            face_tag_id,
            rename,
            face_id,
        }): Parameters<GalleryNameFaceRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_name_face", async {
            // MD-C7: require a registered face_id from face_registry so face
            // naming is anchored to a registry identity rather than bare text.
            let fid = face_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    McpToolError::invalid_argument(
                        "face_id from the face registry is required to name faces; register the person first with face_register",
                    )
                })?;
            let resolved_name = self
                .gallery_store
                .get_face(fid)
                .map(|face| format!("{} {}", face.first_name, face.last_name))
                .map_err(|e| {
                    McpToolError::not_found(format!("Face registry ID not found: {e}"))
                })?;

            let ga = self.access_gallery().map_err(map_media_error)?;
            let all_tags = self
                .gallery_store
                .get_all_tags(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;

            // face_index is image-local (the model's array position), not a
            // gallery-wide person group. Resolve exactly one image's face
            // tag — by stable tag id, or by image identity plus face_index —
            // and refuse the old gallery-wide group interpretation.
            let mut targets = Vec::new();
            if let Some(tag_id) = face_tag_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let Some((tag, _)) = all_tags
                    .iter()
                    .find(|(tag, _)| tag.id == tag_id && tag.tag_type == "face")
                else {
                    return Err(McpToolError::not_found(format!(
                        "face tag {tag_id} not found in the current gallery"
                    )));
                };
                if let Some(face_group) = face_group
                    && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&tag.value)
                    && let Some(index) = parsed["face_index"].as_u64()
                    && index != face_group as u64
                {
                    return Err(McpToolError::invalid_argument(format!(
                        "face_group {face_group} does not match face tag {tag_id} (face_index {index})"
                    )));
                }
                targets.push(tag);
            } else {
                let Some(face_group) = face_group else {
                    return Err(McpToolError::invalid_argument(
                        "face_group is required with image_index or image_id; omit it only when face_tag_id names the exact face tag",
                    ));
                };
                let image = if let Some(image_id) = image_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.gallery_store
                        .get_by_id(image_id)
                        .map_err(|e| {
                            McpToolError::not_found(format!(
                                "Image not found for face naming: {e}"
                            ))
                        })?
                } else if let Some(index) = image_index {
                    self.gallery_store
                        .get_image(&ga.gallery_id, Some(index), None)
                        .map_err(|e| {
                            McpToolError::not_found(format!(
                                "Image not found at index {index}: {e}"
                            ))
                        })?
                } else {
                    return Err(McpToolError::invalid_argument(
                        "gallery-wide face_group naming is not supported: face_index is image-local, not a person cluster. Provide image_index or image_id with face_group, or face_tag_id.",
                    ));
                };
                if image.gallery_id != ga.gallery_id || image.missing {
                    return Err(McpToolError::not_found(format!(
                        "image {} is not an active asset of the current gallery",
                        image.id
                    )));
                }
                let mut image_face_tags = 0u32;
                for (tag, _) in &all_tags {
                    if tag.image_id != image.id || tag.tag_type != "face" {
                        continue;
                    }
                    image_face_tags += 1;
                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&tag.value)
                        && parsed["face_index"].as_u64() == Some(face_group as u64)
                    {
                        targets.push(tag);
                    }
                }
                if targets.is_empty() {
                    return Err(McpToolError::not_found(format!(
                        "no detected face carries face_group {face_group} in image {} ({image_face_tags} face tags present); run gallery_analyze with pipelines=[\"faces\"] to detect faces",
                        image.id
                    )));
                }
            }

            let mut renamed = 0u32;
            let mut skipped_already_named = 0u32;
            for tag in targets {
                let parsed = serde_json::from_str::<serde_json::Value>(&tag.value)
                    .unwrap_or(serde_json::Value::Null);
                let already_named = parsed
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| !name.trim().is_empty())
                    || parsed
                        .get("face_id")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|face_id| !face_id.trim().is_empty());
                if already_named && !rename {
                    skipped_already_named += 1;
                    continue;
                }
                let mut new_value = serde_json::json!({
                    "face_index": parsed["face_index"]
                        .as_u64()
                        .or(face_group.map(|group| group as u64))
                        .unwrap_or_default(),
                    "face_id": fid,
                    "name": resolved_name,
                });
                if let Some(bbox) = parsed.get("bbox").cloned() {
                    new_value["bbox"] = bbox;
                }
                self.gallery_store
                    .replace_tag(
                        &tag.id,
                        &tag.image_id,
                        "face",
                        &new_value.to_string(),
                        1.0,
                        "user",
                    )
                    .map_err(map_gallery_store_error)?;
                renamed += 1;
            }

            if renamed == 0 && skipped_already_named > 0 {
                return Ok(serde_json::json!({
                    "status": "already_named",
                    "face_group": face_group,
                    "name": resolved_name,
                    "images_updated": 0,
                    "skipped_already_named": skipped_already_named,
                }));
            }
            Ok(serde_json::json!({
                "status": "named",
                "face_group": face_group,
                "name": resolved_name,
                "images_updated": renamed,
                "skipped_already_named": skipped_already_named,
            }))
        })
        .await
    }

    // ── Face registry tools ─────────────────────────────────────────────────

    #[tool(
        description = "Validate a gallery image as a face reference for facial recognition. Checks: exactly 1 face, face coverage ≥15%, frontal pose, good lighting, no occlusion, sharp focus. Returns structured pass/fail with specific reasons."
    )]
    pub async fn face_validate(
        &self,
        Parameters(FaceValidateRequest { image_index }): Parameters<FaceValidateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_validate", async {
            let _admission = self.admit_heavy_operation()?;
            let image_url = self
                .resolve_image_url(image_index)
                .map_err(map_media_error)?;

            let (vision_model, _vision_label) = self.require_vision()?;

            let validation = vision::validate_face_reference(
                &self.vision_port,
                &self.template_env,
                &image_url,
                Some(vision_model.as_str()),
            )
            .await
            .map_err(map_media_error)?;

            Ok(serde_json::json!(validation))
        })
        .await
    }

    #[tool(
        description = "Register a face reference with a person's name. Validates the image with the vision model against 6 criteria (face count, coverage, pose, lighting, occlusion, clarity); force=true skips validation and registers directly as valid. Stores in the face_registry table for matching during gallery_refresh with include_faces=true."
    )]
    pub async fn face_register(
        &self,
        Parameters(FaceRegisterRequest {
            image_index,
            first_name,
            last_name,
            force,
        }): Parameters<FaceRegisterRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_register", async {
            if first_name.trim().is_empty() || last_name.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "first_name and last_name must not be blank",
                ));
            }
            let _admission = if force {
                None
            } else {
                Some(self.admit_heavy_operation()?)
            };
            let (image_id, image_url) = self
                .resolve_image_id_and_url(image_index)
                .map_err(map_media_error)?;

            let (record, validation) = self
                .register_face_from_url(&image_id, &image_url, &first_name, &last_name, "", force)
                .await?;

            Ok(serde_json::json!({
                "face_id": record.id,
                "first_name": record.first_name,
                "last_name": record.last_name,
                "status": record.status,
                "validation": validation,
                "notes": record.notes,
            }))
        })
        .await
    }

    #[tool(
        description = "Scan a folder of reference face images (with YAML sidecars) and register each in face_registry. Default: mcp/media/faces/"
    )]
    pub async fn face_scan_folder(
        &self,
        Parameters(FaceScanFolderRequest { folder_path, force }): Parameters<FaceScanFolderRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_scan_folder", async {
            let _admission = if force {
                None
            } else {
                Some(self.admit_heavy_operation()?)
            };
            let folder = if let Some(p) = folder_path {
                std::path::PathBuf::from(p)
            } else {
                crate::default_face_folder()
            };

            hkask_mcp_server::ensure_existing_dir(&folder, "Face folder")?;
            let folder = folder.canonicalize().map_err(|e| {
                hkask_mcp_server::server::map_io_error(
                    e,
                    &format!("Cannot resolve face folder '{}'", folder.display()),
                )
            })?;

            self.run_face_scan_folder(&folder, force).await
        })
        .await
    }

    #[tool(
        description = "List all registered faces in the face registry. Optionally filter by status: 'valid' or 'rejected' (any other value is refused)."
    )]
    pub async fn face_list(
        &self,
        Parameters(FaceListRequest { status }): Parameters<FaceListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_list", async {
            if let Some(status) = status.as_deref() {
                require_one_of("status", status, &FACE_STATUSES)?;
            }
            let faces = self
                .gallery_store
                .list_faces(status.as_deref())
                .map_err(|e| map_media_error(e.into()))?;

            Ok(serde_json::json!({
                "count": faces.len(),
                "faces": faces,
            }))
        })
        .await
    }

    #[tool(
        description = "Remove a face from the registry by its ID (returned by face_register or face_list)."
    )]
    pub async fn face_remove(
        &self,
        Parameters(FaceRemoveRequest { face_id }): Parameters<FaceRemoveRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_remove", async {
            self.gallery_store
                .remove_face(&face_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "status": "removed",
                "face_id": face_id,
            }))
        })
        .await
    }

    #[tool(
        description = "Group the current gallery's images by the EXIF capture date: year, month (YYYY-MM) or decade, newest period first. Images without a readable capture date are grouped under 'undated'. count and per_period are 1 to 500."
    )]
    pub async fn gallery_timeline(
        &self,
        Parameters(GalleryTimelineRequest {
            period,
            count,
            per_period,
            search_terms,
        }): Parameters<GalleryTimelineRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_timeline", async {
            require_one_of("period", &period, &TIMELINE_PERIODS)?;
            validate_item_count("count", count, 1, MAX_TIMELINE_PERIODS)?;
            validate_item_count("per_period", per_period, 1, MAX_TIMELINE_PERIODS)?;
            let ga = self.access_gallery().map_err(map_media_error)?;

            // Asset identity travels with every timeline result so inline and
            // panel renderers resolve the same shared media player.
            let mut dated_images: Vec<(String, String, String, String)> = Vec::new();
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
                .map_err(map_gallery_store_error)?;
            for img in assets {
                if let Some(ref terms) = search_terms {
                    // A store failure must not silently drop images from the
                    // timeline — propagate so the operator sees the DB error.
                    let tags = self
                        .gallery_store
                        .get_tags(&img.id)
                        .map_err(|e| map_media_error(e.into()))?;
                    let matches = terms.iter().any(|term| {
                        tags.iter()
                            .any(|t| t.value.to_lowercase().contains(&term.to_lowercase()))
                    });
                    if !matches {
                        continue;
                    }
                }

                let exif = Self::extract_exif(&img.absolute_path);
                let period_key =
                    timeline_period_key(&period, exif.get("date_taken").and_then(|v| v.as_str()));

                dated_images.push((period_key, img.relative_path, img.absolute_path, img.id));
            }

            let mut periods: std::collections::BTreeMap<String, Vec<(String, String, String)>> =
                std::collections::BTreeMap::new();
            for (key, rel, abs, asset_id) in &dated_images {
                periods.entry(key.clone()).or_default().push((
                    rel.clone(),
                    abs.clone(),
                    asset_id.clone(),
                ));
            }

            let mut result_periods: Vec<serde_json::Value> = Vec::new();
            let mut display_hints: Vec<String> = Vec::new();
            for (key, images) in periods.iter().rev().take(count) {
                let selected: Vec<&(String, String, String)> =
                    images.iter().take(per_period).collect();
                result_periods.push(serde_json::json!({
                    "period": key,
                    "total_images": images.len(),
                    "images": selected.iter().map(|(rel, _, _)| rel.clone()).collect::<Vec<_>>(),
                }));
                // One renderable ```media block per selected image so the agent
                // can surface them inline; the D18 MediaWidget resolves the
                // filesystem path via PathMediaStorage.
                for (_, absolute_path, asset_id) in &selected {
                    display_hints.push(crate::media_block::media_block_with_gallery_asset_id(
                        "image",
                        absolute_path,
                        None,
                        None,
                        Some(asset_id),
                    ));
                }
            }

            Ok(serde_json::json!({
                "period_type": period,
                "periods": result_periods,
                "display_hints": display_hints,
            }))
        })
        .await
    }

    // Historical generation evidence remains readable.

    #[tool(
        description = "Read historical or source-derived lineage for a gallery asset, including any saved historical workflow graph. Read-only evidence inspection never replays a retired operation. Returns lineage: null if none is recorded."
    )]
    pub async fn gallery_lineage(
        &self,
        Parameters(GalleryLineageRequest { image_index }): Parameters<GalleryLineageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_lineage", async {
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            let lineage = self
                .gallery_store
                .get_generation(&image_id)
                .map_err(|e| map_media_error(e.into()))?;
            let historical_workflow = lineage
                .as_ref()
                .and_then(|record| record.workflow_id.as_deref())
                .map(|id| self.gallery_store.get_workflow(id))
                .transpose()
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "image_index": image_index,
                "lineage": lineage,
                "historical_workflow": historical_workflow,
            }))
        })
        .await
    }

    /// List gallery assets in index order — the library/panel data source.
    #[tool(
        description = "List gallery assets in index order (0-based — index `offset + i` in the result is the image_index other gallery tools accept), paginated. Returns each asset's index, path, media type, and dimensions. Requires gallery_organize first."
    )]
    pub async fn gallery_list_assets(
        &self,
        Parameters(GalleryListAssetsRequest { offset, limit }): Parameters<
            GalleryListAssetsRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_assets", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            validate_item_count("limit", limit, 1, MAX_ASSET_PAGE)?;
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, offset, limit)
                .map_err(map_gallery_store_error)?;
            let total = self
                .gallery_store
                .count_assets(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;
            let records: Vec<GalleryAssetWireRow> = assets
                .iter()
                .enumerate()
                .map(|(i, image)| GalleryAssetWireRow {
                    index: offset + i,
                    id: Some(image.id.clone()),
                    missing: image.missing,
                    metadata_stale: image.metadata_stale,
                    path: image.absolute_path.clone(),
                    media_type: image.media_type.clone(),
                    width: image.width,
                    height: image.height,
                    format: image.format.clone(),
                    added_at: image.added_at.clone(),
                })
                .collect();
            serde_json::to_value(GalleryListAssetsResponse {
                gallery_id: ga.gallery_id,
                total,
                offset,
                limit,
                assets: records,
            })
            .map_err(|error| {
                McpToolError::internal(format!(
                    "gallery_list_assets response serialization failed: {error}"
                ))
            })
        })
        .await
    }

    /// Get complete details for a gallery asset in a single call — the image
    /// record (path, dimensions, format, media_type), all user/model tags,
    /// generation lineage (if recorded), and face registry entries. This is
    /// the inspector-panel data source.
    #[tool(
        description = "Get complete details for a gallery asset — record, tags, lineage, OMC creation graph, transcript-render origin, and face associations in a single call. The inspector-panel data source."
    )]
    pub async fn gallery_asset_detail(
        &self,
        Parameters(GalleryAssetDetailRequest {
            image_index,
            image_id,
        }): Parameters<GalleryAssetDetailRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_asset_detail", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            let image = match (image_index, image_id) {
                (Some(index), None) => {
                    self.gallery_store
                        .get_image(&ga.gallery_id, Some(index), None)
                }
                (None, Some(id)) => self.gallery_store.get_by_id(&id),
                _ => {
                    return Err(McpToolError::invalid_argument(
                        "Supply exactly one of image_index or image_id",
                    ));
                }
            }
            .map_err(map_gallery_store_error)?;
            let tags = self
                .gallery_store
                .get_tags(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            let lineage = self
                .gallery_store
                .get_generation(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            let omc_creation_graph =
                self.gallery_store
                    .get_omc_creation_graph(&image.id)
                    .map_err(|e| map_media_error(e.into()))?
                    .map(|record| {
                        serde_json::from_str::<crate::omc::CreationGraph>(&record.graph_json)
                            .map_err(|error| {
                                McpToolError::internal(format!(
                                    "stored OMC creation graph for {} is invalid: {error}",
                                    image.id
                                ))
                            })
                    })
                    .transpose()?;
            let transcript_render =
                crate::transcript_store::get_render(&**self.gallery_store.driver(), &image.id)
                    .map_err(crate::tools::educt::map_store_error)?;
            let faces = self
                .gallery_store
                .get_faces_for_image(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            Ok(serde_json::json!({
                "image": &image,
                "tags": &tags,
                "lineage": &lineage,
                "omc_creation_graph": &omc_creation_graph,
                "transcript_render": &transcript_render,
                "faces": &faces,
            }))
        })
        .await
    }

    #[tool(
        description = "Delete an Asset from the gallery index. Linked transcripts are preserved and explicitly detached. By default the source file remains usable by those transcripts. delete_file=true requires destructive gallery mode and removes the source before deleting the gallery identity; a later index failure reports that the source was already deleted. Supply exactly one of image_index or image_id."
    )]
    pub async fn gallery_delete_image(
        &self,
        Parameters(GalleryDeleteImageRequest {
            image_index,
            image_id,
            delete_file,
        }): Parameters<GalleryDeleteImageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_delete_image", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            // Resolution mirrors gallery_asset_detail: exactly one of the
            // positional index (active gallery) or the stable id.
            let image = match (image_index, image_id) {
                (Some(index), None) => self
                    .gallery_store
                    .get_image(&ga.gallery_id, Some(index), None)
                    .map_err(|e| map_gallery_store_error(e))?,
                (None, Some(id)) => self
                    .gallery_store
                    .get_by_id(&id)
                    .map_err(|e| map_gallery_store_error(e))?,
                _ => {
                    return Err(McpToolError::invalid_argument(
                        "Supply exactly one of image_index or image_id",
                    ));
                }
            };
            let driver = &**self.gallery_store.driver();
            let transcripts_detached =
                crate::transcript_store::count_linked_transcripts(driver, &image.id)
                    .map_err(crate::tools::educt::map_store_error)?;
            if delete_file {
                // The permission is the mode of the gallery that owns the
                // asset. An id resolves across galleries, so the active
                // gallery's mode says nothing about this file.
                let owner = self
                    .gallery_store
                    .get(&image.gallery_id)
                    .map_err(map_gallery_store_error)?;
                if owner.mode != GalleryMode::Destructive.as_str() {
                    return Err(McpToolError::permission_denied(format!(
                        "Deleting an original file requires destructive gallery mode; the gallery at {} is {}. Use delete_file=false to remove only the index entry",
                        owner.root_path, owner.mode
                    )));
                }
                crate::admit_local_media_destructive_write(&image.absolute_path)?;
                let path = std::path::Path::new(&image.absolute_path);
                std::fs::remove_file(path).map_err(|error| {
                    map_media_error(MediaError::AssetPersistence(format!(
                        "delete source file {}: {error}",
                        path.display()
                    )))
                })?;
            }
            self.gallery_store
                .delete_image(&image.id)
                .map_err(|error| {
                    if delete_file {
                        map_media_error(MediaError::AssetPersistence(format!(
                            "source file was deleted, but gallery index deletion failed for {}: {error}; reconcile the index before retrying",
                            image.id
                        )))
                    } else {
                        map_media_error(error.into())
                    }
                })?;
            serde_json::to_value(hkask_media::wire::GalleryDeleteImageResponse {
                deleted: true,
                image_id: image.id,
                file_deleted: delete_file,
                transcripts_detached,
                gallery_changed: true,
            })
            .map_err(|error| {
                McpToolError::internal(format!(
                    "serialize gallery_delete_image response: {error}"
                ))
            })
        })
        .await
    }

    /// Import a video or audio file into the gallery index. Computes SHA-256
    /// hash for deduplication and indexes the file for gallery search (the
    /// former gallery_add_video / gallery_add_audio pair, merged).
    #[tool(
        description = "Import a video or audio file into the gallery whose folder contains it (not necessarily the active gallery); the file must be inside an organized gallery folder. Records its SHA-256 and indexes it. media_type is 'video' or 'audio' and must match the file's streams when ffprobe is available; video width/height are read from the file unless supplied."
    )]
    pub async fn gallery_add_media(
        &self,
        Parameters(GalleryAddMediaRequest {
            path,
            media_type,
            width,
            height,
        }): Parameters<GalleryAddMediaRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_add_media", async {
            // ffprobe is a heavy subprocess; it shares the same four-slot
            // authority as the other direct heavy RPCs.
            let _admission = self.admit_heavy_operation()?;
            let media_type = media_type.to_lowercase();
            require_one_of("media_type", &media_type, &IMPORT_MEDIA_TYPES)?;
            let (kind, fallback_ext) = if media_type == "video" {
                ("video", "mp4")
            } else {
                ("audio", "mp3")
            };
            hkask_mcp_server::ensure_existing_file(&path, "media file")?;
            let file_path = std::path::Path::new(&path)
                .canonicalize()
                .map_err(|error| McpToolError::invalid_argument(format!("{path}: {error}")))?;
            // The asset belongs to the gallery whose folder contains it, not
            // whichever gallery is active.
            let gallery = self
                .gallery_store
                .containing(&file_path)
                .map_err(|e| map_media_error(e.into()))?
                .ok_or_else(|| {
                    McpToolError::failed_precondition(format!(
                        "{path} is not inside any gallery folder; run gallery_organize on its folder first"
                    ))
                })?;
            // The declared kind is checked against the file's streams when
            // ffprobe is available: a wav recorded as video would render as
            // a video asset everywhere its kind is read.
            let probed = if self.ffmpeg.available {
                Some(
                    self.ffmpeg
                        .probe(&file_path.to_string_lossy())
                        .await
                        .map_err(|error| {
                            McpToolError::invalid_argument(format!(
                                "{path} is not readable as media: {error}"
                            ))
                        })?,
                )
            } else {
                None
            };
            if let Some(probe) = &probed {
                let actual = if probe.has_video_stream { "video" } else { "audio" };
                if actual != kind {
                    return Err(McpToolError::invalid_argument(format!(
                        "{path} is {actual}, not {kind}; pass media_type '{actual}'"
                    )));
                }
            }
            let (hash, size_bytes) = hash_file_streaming(&file_path).map_err(|error| {
                hkask_mcp_server::server::map_io_error(error, &format!("read {kind} file {path}"))
            })?;
            let ext = file_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or(fallback_ext)
                .to_string();
            let record = self
                .gallery_store
                .add_media(
                    &gallery.id,
                    &file_path.to_string_lossy(),
                    &hash,
                    width.or(probed.as_ref().map(|probe| probe.width)).unwrap_or(0),
                    height.or(probed.as_ref().map(|probe| probe.height)).unwrap_or(0),
                    &ext,
                    size_bytes,
                    kind,
                )
                .map_err(|e| map_media_error(e.into()))?;
            let mut value = serde_json::to_value(&record)
                .map_err(|e| McpToolError::internal(format!("encode {kind} record: {e}")))?;
            // Render the imported media inline in the media widget —
            // without a display_hint the caller has no way to view it.
            if let Some(object) = value.as_object_mut() {
                object.insert("gallery_changed".into(), serde_json::Value::Bool(true));
                object.insert(
                    "display_hint".into(),
                    serde_json::Value::String(
                        crate::media_block::media_block_with_gallery_asset_id(
                            kind,
                            &record.absolute_path,
                            crate::omc::tool_to_omc("gallery_add_media"),
                            Some(&crate::media_block::provenance_for_tool(
                                "gallery_add_media",
                                serde_json::json!({"path": path, "media_type": kind}),
                                None,
                            )),
                            Some(&record.id),
                        ),
                    ),
                );
            }
            Ok(value)
        })
        .await
    }

    /// Create a new album in the current gallery. Albums are metadata-only
    /// groupings — assets stay in place on disk. An asset can be in
    /// multiple albums.
    #[tool(
        description = "Create a new album in the current gallery, optionally nested under one of its albums (parent_id). Albums are metadata-only groupings — assets stay in place on disk. An asset can be in multiple albums."
    )]
    pub async fn gallery_create_album(
        &self,
        Parameters(GalleryCreateAlbumRequest { name, parent_id }): Parameters<
            GalleryCreateAlbumRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_create_album", async {
            if name.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "album name must not be empty",
                ));
            }
            let ga = self.access_gallery().map_err(map_media_error)?;
            let record = self
                .gallery_store
                .create_album(&ga.gallery_id, &name, parent_id.as_deref())
                .map_err(map_gallery_store_error)?;
            serde_json::to_value(&record)
                .map_err(|e| McpToolError::internal(format!("encode album record: {e}")))
        })
        .await
    }

    /// List all albums in the current gallery.
    #[tool(description = "List all albums in the current gallery.")]
    pub async fn gallery_list_albums(
        &self,
        Parameters(NoArguments {}): Parameters<NoArguments>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_albums", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            let albums = self
                .gallery_store
                .list_albums(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;
            serde_json::to_value(&albums)
                .map_err(|e| McpToolError::internal(format!("encode album list: {e}")))
        })
        .await
    }

    /// Add a gallery asset to an album.
    #[tool(
        description = "Add an asset of the current gallery to one of its albums. Idempotent — re-adding is a no-op. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_move_to_album(
        &self,
        Parameters(GalleryMoveToAlbumRequest {
            image_index,
            album_id,
        }): Parameters<GalleryMoveToAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_move_to_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            self.gallery_store
                .add_to_album(&album_id, &image_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "added": true,
                "album_id": album_id,
                "image_index": image_index,
            }))
        })
        .await
    }

    /// Remove a gallery asset from an album.
    #[tool(
        description = "Remove an asset of the current gallery from one of its albums. Idempotent — removing a non-member is a no-op. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_remove_from_album(
        &self,
        Parameters(GalleryRemoveFromAlbumRequest {
            image_index,
            album_id,
        }): Parameters<GalleryRemoveFromAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_remove_from_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            self.gallery_store
                .remove_from_album(&album_id, &image_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "removed": true,
                "album_id": album_id,
                "image_index": image_index,
            }))
        })
        .await
    }

    /// Delete an album. Assets remain in the gallery — only the album
    /// grouping and its memberships are removed.
    #[tool(
        description = "Delete an album of the current gallery, with its nested albums. Assets remain in the gallery — only the album groupings and their memberships are removed."
    )]
    pub async fn gallery_delete_album(
        &self,
        Parameters(GalleryDeleteAlbumRequest { album_id }): Parameters<GalleryDeleteAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_delete_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            self.gallery_store
                .delete_album(&album_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "deleted": true,
                "album_id": album_id,
            }))
        })
        .await
    }

    /// List all image indices in an album.
    #[tool(
        description = "List the assets in an album of the current gallery as stable ids and current indices. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_list_album_members(
        &self,
        Parameters(GalleryListAlbumMembersRequest { album_id }): Parameters<
            GalleryListAlbumMembersRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_album_members", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_ids = self
                .gallery_store
                .list_album_members(&album_id)
                .map_err(map_gallery_store_error)?;
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
                .map_err(map_gallery_store_error)?;
            let image_indices: Vec<usize> = assets
                .iter()
                .enumerate()
                .filter_map(|(index, image)| image_ids.contains(&image.id).then_some(index))
                .collect();
            let image_ids: Vec<&str> = image_indices
                .iter()
                .map(|index| assets[*index].id.as_str())
                .collect();
            Ok(serde_json::json!({
                "album_id": album_id,
                "image_ids": image_ids,
                "image_indices": image_indices,
                "count": image_indices.len(),
            }))
        })
        .await
    }
}
