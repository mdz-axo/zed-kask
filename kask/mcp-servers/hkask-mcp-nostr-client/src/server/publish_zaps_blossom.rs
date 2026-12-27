use super::publish::sign_prepared_blossom_upload;
use super::*;

#[tool_router(router = publish_zaps_blossom_router, vis = "pub(super)")]
impl NostrClientServer {
    #[tool(
        description = "Archive NIP-92 imeta media blobs referenced by verified Nostr events into the local Blossom sidecar. Contacts the network: reads matching events from the local relay and seed relays (event content and imeta tags are untrusted text), downloads each public https:// imeta URL (up to 100 MiB, SSRF public-host and connect-time DNS check), verifies the SHA-256 digest against the event's imeta x tag, and uploads verified blobs to the local Blossom sidecar using editor-signed kind 24242 auth after the operator's approval (unless autopublish is enabled)."
    )]
    pub async fn nostr_blossom_archive(
        &self,
        Parameters(request): Parameters<ArchiveBlossomRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_blossom_archive", async {
            let limit = limit_of(request.limit)?;
            let authors = public_keys("authors", request.authors.as_deref().unwrap_or_default())?;
            let ids = Self::parse_event_ids("ids", request.ids.as_deref().unwrap_or_default())?;
            if authors.is_empty() && ids.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "name at least one author or one event id",
                ));
            }

            let local_blossom =
                read_local_blossom(self.config.local_blossom_announcement.as_deref());
            let LocalBlossomState::Announced { base_url, .. } = local_blossom else {
                return Err(McpToolError::failed_precondition(
                    "local Blossom sidecar is not announced; enable nostr-blossom first",
                ));
            };
            let local_target =
                crate::blossom::validate_blossom_server(&base_url, AddressPolicy::LoopbackAllowed)
                    .map_err(|e| McpToolError::failed_precondition(e.to_string()))?;

            let session = self.open_session().await?;
            let mut filter = Filter::new().limit(limit);
            if !authors.is_empty() {
                filter = filter.authors(authors);
            }
            if !ids.is_empty() {
                filter = filter.ids(ids);
            }
            let reading = session.read(&[filter], limit).await;
            require_an_answer(&reading)?;

            let mut candidates = Vec::new();
            let mut seen_sha = std::collections::BTreeSet::new();
            for (event, _) in reading.events.iter().take(limit) {
                for cand in extract_imeta_candidates(event) {
                    if seen_sha.insert(cand.sha256.clone()) {
                        candidates.push(cand);
                    }
                }
            }
            if candidates.is_empty() {
                return Ok(with_sources(
                    json!({
                        "archived": 0,
                        "results": [],
                    }),
                    &session,
                    &reading,
                ));
            }

            let ipc = self.editor_signing_client().await?;
            let remote_http = build_blossom_http_client(
                crate::blossom::PUBLIC_FETCH_TIMEOUT,
                BUILD_ADDRESS_POLICY,
            )?;
            let local_http = build_blossom_http_client(
                crate::blossom::LOCAL_SIDECAR_TIMEOUT,
                AddressPolicy::LoopbackAllowed,
            )?;

            let mut archived = 0usize;
            let mut results = Vec::new();
            for cand_chunk in candidates.chunks(hkask_ipc_wire::nostr_wire::MAX_MEDIA_ATTACHMENTS) {
                let mut prepared = Vec::with_capacity(cand_chunk.len());
                for cand in cand_chunk {
                    match download_and_verify_blob(
                        &remote_http,
                        &cand.url,
                        &cand.sha256,
                        BUILD_ADDRESS_POLICY,
                    )
                    .await
                    {
                        Ok((bytes, detected_mime)) => {
                            let mime = if cand.mime_type != "application/octet-stream" {
                                cand.mime_type.clone()
                            } else {
                                detected_mime
                            };
                            prepared.push(PreparedMedia {
                                path: cand.url.clone(),
                                mime_type: mime,
                                sha256: cand.sha256.clone(),
                                size: bytes.len() as u64,
                                dimensions: None,
                                bytes,
                            });
                        }
                        Err(err) => {
                            results.push(json!({
                                "event_id": cand.event_id,
                                "sha256": cand.sha256,
                                "url": cand.url,
                                "state": "refused",
                                "reason": err.to_string(),
                            }));
                        }
                    }
                }
                if prepared.is_empty() {
                    continue;
                }
                let auth_header = sign_prepared_blossom_upload(
                    &ipc,
                    std::slice::from_ref(&local_target.server_domain),
                    std::slice::from_ref(&local_target.base_url),
                    &prepared,
                )
                .await?;
                for file in &prepared {
                    let outcome = upload_single_blob(
                        &local_http,
                        &local_target,
                        file,
                        &auth_header,
                        AddressPolicy::LoopbackAllowed,
                    )
                    .await;
                    if outcome["state"] == "uploaded" {
                        archived += 1;
                    }
                    results.push(json!({
                        "sha256": file.sha256,
                        "source_url": file.path,
                        "size": file.size,
                        "upload": outcome,
                    }));
                }
            }

            if archived == 0 {
                return Err(McpToolError::unavailable(format!(
                    "nostr_blossom_archive archived 0 of {} candidate blob(s): {}",
                    candidates.len(),
                    serde_json::to_string(&results).unwrap_or_default()
                )));
            }

            Ok(with_sources(
                json!({
                    "archived": archived,
                    "results": results,
                }),
                &session,
                &reading,
            ))
        })
        .await
    }

    #[tool(
        description = "Mirror blobs from the local Blossom sidecar out to configured public kask.nostr.blossom_servers via BUD-02 PUT /upload. Contacts the network and third-party servers (whose responses are untrusted) using editor-signed kind 24242 auth after the operator's approval (unless autopublish is enabled)."
    )]
    pub async fn nostr_blossom_mirror(
        &self,
        Parameters(request): Parameters<MirrorBlossomRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_blossom_mirror", async {
            let targets =
                resolve_blossom_targets(&self.config.blossom_servers, BUILD_ADDRESS_POLICY)?;
            let local_blossom =
                read_local_blossom(self.config.local_blossom_announcement.as_deref());
            let LocalBlossomState::Announced { base_url, .. } = local_blossom else {
                return Err(McpToolError::failed_precondition(
                    "local Blossom sidecar is not announced; enable nostr-blossom first",
                ));
            };
            let local_http = build_blossom_http_client(
                crate::blossom::LOCAL_SIDECAR_TIMEOUT,
                AddressPolicy::LoopbackAllowed,
            )?;
            let public_http = build_blossom_http_client(
                crate::blossom::PUBLIC_MIRROR_FETCH_TIMEOUT,
                BUILD_ADDRESS_POLICY,
            )?;

            let hashes: Vec<(String, String)> = match request.sha256s {
                Some(list) => {
                    if list.is_empty() || list.len() > 50 {
                        return Err(McpToolError::invalid_argument(
                            "sha256s must name between 1 and 50 digests",
                        ));
                    }
                    let mut out = Vec::with_capacity(list.len());
                    let mut seen = std::collections::BTreeSet::new();
                    for raw in list {
                        let lower = raw.trim().to_ascii_lowercase();
                        if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Err(McpToolError::invalid_argument(
                                "each sha256 must be 64 hex characters",
                            ));
                        }
                        if seen.insert(lower.clone()) {
                            out.push((lower, "application/octet-stream".to_string()));
                        }
                    }
                    out
                }
                None => {
                    let me = self.configured_identity()?;
                    let limit = match request.limit {
                        None => 10usize,
                        Some(0) => {
                            return Err(McpToolError::invalid_argument("limit must be at least 1"));
                        }
                        Some(n) if n > 50 => {
                            return Err(McpToolError::invalid_argument(
                                "limit is over the maximum of 50",
                            ));
                        }
                        Some(n) => n as usize,
                    };
                    list_local_blobs(&local_http, &base_url, &me.to_hex())
                        .await?
                        .into_iter()
                        .take(limit)
                        .map(|e| (e.sha256, e.mime_type))
                        .collect()
                }
            };

            if hashes.is_empty() {
                return Ok(json!({
                    "mirrored": 0,
                    "results": [],
                }));
            }

            let ipc = self.editor_signing_client().await?;

            let server_domains: Vec<String> =
                targets.iter().map(|t| t.server_domain.clone()).collect();
            let server_urls: Vec<String> = targets.iter().map(|t| t.base_url.clone()).collect();

            let mut mirrored = 0usize;
            let mut results = Vec::new();
            for hash_chunk in hashes.chunks(hkask_ipc_wire::nostr_wire::MAX_MEDIA_ATTACHMENTS) {
                let mut prepared = Vec::with_capacity(hash_chunk.len());
                for (sha, hint_mime) in hash_chunk {
                    let url = format!("{base_url}/{sha}");
                    match download_and_verify_blob(
                        &local_http,
                        &url,
                        sha,
                        AddressPolicy::LoopbackAllowed,
                    )
                    .await
                    {
                        Ok((bytes, detected_mime)) => {
                            let mime = if hint_mime != "application/octet-stream" {
                                hint_mime.clone()
                            } else {
                                detected_mime
                            };
                            prepared.push(PreparedMedia {
                                path: url,
                                mime_type: mime,
                                sha256: sha.clone(),
                                size: bytes.len() as u64,
                                dimensions: None,
                                bytes,
                            });
                        }
                        Err(err) => {
                            results.push(json!({
                                "sha256": sha,
                                "state": "local_fetch_failed",
                                "reason": err.to_string(),
                            }));
                        }
                    }
                }
                if prepared.is_empty() {
                    continue;
                }
                let auth_header =
                    sign_prepared_blossom_upload(&ipc, &server_domains, &server_urls, &prepared)
                        .await?;
                for file in &prepared {
                    let mut server_outcomes = Vec::new();
                    let mut any_ok = false;
                    for target in &targets {
                        let outcome = upload_single_blob(
                            &public_http,
                            target,
                            file,
                            &auth_header,
                            BUILD_ADDRESS_POLICY,
                        )
                        .await;
                        if outcome["state"] == "uploaded" {
                            any_ok = true;
                        }
                        server_outcomes.push(outcome);
                    }
                    if any_ok {
                        mirrored += 1;
                    }
                    results.push(json!({
                        "sha256": file.sha256,
                        "size": file.size,
                        "servers": server_outcomes,
                    }));
                }
            }

            if mirrored == 0 {
                return Err(McpToolError::unavailable(format!(
                    "nostr_blossom_mirror mirrored 0 of {} blob(s): {}",
                    hashes.len(),
                    serde_json::to_string(&results).unwrap_or_default()
                )));
            }

            Ok(json!({
                "mirrored": mirrored,
                "results": results,
            }))
        })
        .await
    }

    #[tool(
        description = "Prepare a NIP-57 Lightning zap: resolve recipient LNURL-pay under SSRF checks, obtain an editor-signed kind 9734 zap request (never autopublish), fetch the BOLT11 invoice, and strictly verify description_hash and amount_msat before returning the verified invoice for wallet_pay_invoice."
    )]
    pub async fn nostr_prepare_zap(
        &self,
        Parameters(request): Parameters<PrepareZapRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_prepare_zap", async {
            if request.amount_sats == 0 {
                return Err(McpToolError::invalid_argument(
                    "amount_sats must be greater than zero",
                ));
            }
            let amount_msat = request.amount_sats.checked_mul(1_000).ok_or_else(|| {
                McpToolError::invalid_argument("amount_sats overflowed millisatoshis")
            })?;
            let recipient_hex = identifiers::parse_public_key(&request.recipient)
                .map_err(|error| refused("recipient", error))?
                .to_hex();
            let event_id_hex =
                Self::parse_optional_event_id_hex("event_id", request.event_id.as_deref())?;

            let allow_loopback = cfg!(feature = "test-fixture");
            let endpoint = crate::zaps::lud16_to_lnurlp_url(&request.lud16, allow_loopback)
                .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;
            let http = crate::zaps::build_no_redirect_http_client_with_loopback(allow_loopback)
                .map_err(|e| McpToolError::unavailable(e.to_string()))?;
            let meta =
                crate::zaps::fetch_lnurl_pay_metadata(&http, &endpoint, amount_msat, allow_loopback)
                    .await
                    .map_err(|e| McpToolError::unavailable(e.to_string()))?;

            let relays: Vec<String> = self
                .config
                .seed_relays
                .iter()
                .filter(|r| !r.trim().is_empty())
                .cloned()
                .collect();
            if relays.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "at least one relay in kask.nostr.seed_relays is required for a NIP-57 zap request",
                ));
            }

            let ipc = self.editor_signing_client().await?;

            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let zap_wire = hkask_ipc_wire::nostr_wire::NostrZapRequestWire {
                created_at: now_secs,
                recipient_pubkey_hex: recipient_hex.clone(),
                amount_msat,
                relays,
                lnurl: Some(endpoint.to_string()),
                event_id_hex,
                content: request.comment.unwrap_or_default(),
            };
            let signed_zap = ipc
                .sign_nostr_zap_request(zap_wire)
                .await
                .map_err(|e| McpToolError::unavailable(format!("editor refused zap sign: {e}")))?;
            let zap_json = serde_json::to_string(&signed_zap)
                .map_err(|e| McpToolError::internal(e.to_string()))?;

            let verified = crate::zaps::fetch_and_verify_zap_invoice(
                &http,
                &meta.callback,
                amount_msat,
                &zap_json,
                meta.nostr_pubkey,
                allow_loopback,
            )
            .await
            .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;

            Ok(json!({
                "bolt11": verified.bolt11,
                "amount_sats": request.amount_sats,
                "amount_msat": verified.amount_msat,
                "description_hash": verified.description_hash,
                "recipient_pubkey": recipient_hex,
                "recipient_nostr_pubkey": verified.recipient_nostr_pubkey,
                "zap_request_event": signed_zap,
                "next_step": "Pass this verified bolt11 invoice to wallet_pay_invoice for mandatory native spend approval.",
            }))
        })
        .await
    }

    #[tool(
        description = "Publish an editor-signed NIP-61 kind 9321 nutzap carrying P2PK-locked Cashu proofs already created by wallet_send_ecash. Enforces 02-prefixed P2PK pubkey validation and refuses any mint not on the operator's HKASK_WALLET_ALLOWED_MINTS allowlist; an unset allowlist refuses every mint."
    )]
    pub async fn nostr_publish_nutzap(
        &self,
        Parameters(request): Parameters<PublishNutzapRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_nutzap", async {
            let recipient_hex = identifiers::parse_public_key(&request.recipient)
                .map_err(|error| refused("recipient", error))?
                .to_hex();
            let event_id_hex =
                Self::parse_optional_event_id_hex("event_id", request.event_id.as_deref())?;

            // R5: the operator allowlist is the only authority. A missing
            // HKASK_WALLET_ALLOWED_MINTS is an empty allowlist (refuse every
            // mint).
            let authoritative_mints: &[String] =
                self.config.wallet_allowed_mints.as_deref().unwrap_or(&[]);
            let (p2pk, mint_url) = crate::zaps::validate_nutzap_publish_inputs(
                &request.recipient_p2pk_pubkey,
                &request.mint_url,
                authoritative_mints,
                &request.proofs_json,
            )
            .map_err(|e| McpToolError::invalid_argument(e.to_string()))?;

            let ipc = self.editor_signing_client().await?;

            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let amount_sats =
                hkask_ipc_wire::nostr_wire::sum_nutzap_proof_amounts(&request.proofs_json)
                    .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
            let nutzap_wire = hkask_ipc_wire::nostr_wire::NostrNutzapWire {
                created_at: now_secs,
                recipient_pubkey_hex: recipient_hex.clone(),
                mint_url: mint_url.clone(),
                p2pk_pubkey_hex: p2pk.clone(),
                amount_sats,
                proofs_json: request.proofs_json,
                event_id_hex,
                content: request.comment.unwrap_or_default(),
            };
            let signed = ipc.sign_nostr_nutzap(nutzap_wire).await.map_err(|e| {
                McpToolError::unavailable(format!("editor refused nutzap sign: {e}"))
            })?;

            let event: Event = serde_json::from_value(signed.clone()).map_err(|e| {
                McpToolError::unavailable(format!("signed nutzap did not parse: {e}"))
            })?;
            event.verify().map_err(|e| {
                McpToolError::unavailable(format!("signed nutzap did not verify: {e}"))
            })?;

            let session = self.open_session().await?;
            let relays = session.send(&event).await;
            Ok(json!({
                "event_id": event.id.to_hex(),
                "recipient_pubkey": recipient_hex,
                "recipient_p2pk_pubkey": p2pk,
                "mint_url": mint_url,
                "amount_sats": amount_sats,
                "relays": relays,
            }))
        })
        .await
    }
}
