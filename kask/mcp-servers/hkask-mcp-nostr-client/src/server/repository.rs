use super::*;

const MAX_REPOSITORY_RELAY_HINTS: usize = 8;
const MAX_REPOSITORY_ANNOUNCEMENTS: usize = 32;

/// Request for `nostr_resolve_git_repository`: resolve one NIP-34 `nostr://`
/// repository URL without cloning or executing a remote helper.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveGitRepositoryRequest {
    /// `nostr://<naddr>`, `nostr://<npub>/<repo>`, or NIP-05 owner form,
    /// optionally with one relay-hint path segment.
    pub repository: String,
}

struct RepositoryPointer {
    owner: PublicKey,
    identifier: String,
    relay_hints: Vec<RelayUrl>,
    owner_resolution: Value,
}

impl RepositoryPointer {
    fn coordinate(&self) -> Result<hkask_git_nostr::RepositoryCoordinate, McpToolError> {
        hkask_git_nostr::RepositoryCoordinate::new(&self.owner.to_hex(), &self.identifier)
            .map_err(|error| McpToolError::invalid_argument(format!("repository: {error}")))
    }
}

fn invalid_repository(reason: impl Into<String>) -> McpToolError {
    McpToolError::invalid_argument(format!("repository: {}", reason.into()))
}

fn validate_hints(raw: &[RelayUrl]) -> Result<Vec<RelayUrl>, McpToolError> {
    if raw.len() > MAX_REPOSITORY_RELAY_HINTS {
        return Err(invalid_repository(format!(
            "at most {MAX_REPOSITORY_RELAY_HINTS} relay hints are allowed"
        )));
    }
    let mut hints = Vec::new();
    for hint in raw {
        let url = validate_relay_address(hint.as_str(), BUILD_ADDRESS_POLICY)
            .map_err(|error| invalid_repository(format!("relay hint: {error}")))?;
        if !hints.contains(&url) {
            hints.push(url);
        }
    }
    Ok(hints)
}

async fn resolve_pointer(raw: &str) -> Result<RepositoryPointer, McpToolError> {
    if hkask_nostr_core::is_secret_key_like(raw) {
        return Err(invalid_repository("secret key material is not accepted"));
    }
    let parsed = hkask_git_nostr::parse_nostr_remote(raw)
        .map_err(|_| invalid_repository("malformed NIP-34 nostr:// URL"))?;
    match parsed {
        hkask_git_nostr::NostrRemoteRef::Address { naddr } => {
            let decoded =
                Nip19::from_bech32(&naddr).map_err(|_| invalid_repository("malformed naddr"))?;
            let Nip19::Coordinate(pointer) = decoded else {
                return Err(invalid_repository("expected an naddr repository pointer"));
            };
            if pointer.coordinate.kind != Kind::Custom(hkask_git_nostr::KIND_REPO_ANNOUNCEMENT) {
                return Err(invalid_repository(
                    "naddr kind must be 30617 for a repository announcement",
                ));
            }
            let owner = pointer.coordinate.public_key;
            let identifier = pointer.coordinate.identifier;
            let relay_hints = validate_hints(&pointer.relays)?;
            let pointer = RepositoryPointer {
                owner,
                identifier,
                relay_hints,
                owner_resolution: json!({ "kind": "naddr", "verified": true }),
            };
            let _ = pointer.coordinate()?;
            Ok(pointer)
        }
        hkask_git_nostr::NostrRemoteRef::Named {
            owner,
            relay_hint,
            identifier,
        } => {
            let (owner, owner_resolution) = match owner {
                hkask_git_nostr::NostrRemoteOwner::Npub { npub, pubkey_hex } => {
                    let owner = PublicKey::from_hex(&pubkey_hex)
                        .map_err(|_| invalid_repository("malformed npub owner"))?;
                    (
                        owner,
                        json!({ "kind": "npub", "npub": npub, "verified": true }),
                    )
                }
                hkask_git_nostr::NostrRemoteOwner::Nip05(claimed) => {
                    let owner = resolve_nip05_public_key(&claimed).await?;
                    (
                        owner,
                        json!({ "kind": "nip05", "address": claimed, "verified": true }),
                    )
                }
            };
            let raw_hints = match relay_hint {
                Some(hint) => vec![
                    RelayUrl::parse(&hint)
                        .map_err(|_| invalid_repository("malformed relay hint"))?,
                ],
                None => Vec::new(),
            };
            let pointer = RepositoryPointer {
                owner,
                identifier,
                relay_hints: validate_hints(&raw_hints)?,
                owner_resolution,
            };
            let _ = pointer.coordinate()?;
            Ok(pointer)
        }
    }
}

fn repository_read_model(
    pointer: &RepositoryPointer,
    coordinate: &hkask_git_nostr::RepositoryCoordinate,
) -> Result<(Filter, hkask_git_nostr::Repository), McpToolError> {
    let d_tag = SingleLetterTag::from_char('d')
        .map_err(|error| McpToolError::internal(error.to_string()))?;
    let filter = Filter::new()
        .kind(Kind::Custom(hkask_git_nostr::KIND_REPO_ANNOUNCEMENT))
        .author(pointer.owner)
        .custom_tags(d_tag, [coordinate.repo_id().to_string()]);
    let repository =
        hkask_git_nostr::Repository::new(pointer.owner.to_bytes(), coordinate.repo_id())
            .map_err(|error| invalid_repository(error.to_string()))?;
    Ok((filter, repository))
}

fn verified_repository_event(event: &Event) -> Result<hkask_nostr_core::Event, McpToolError> {
    let json = serde_json::to_string(event)
        .map_err(|error| McpToolError::internal(format!("relay event serialization: {error}")))?;
    hkask_nostr_core::Event::from_json(&json).map_err(|error| {
        McpToolError::unavailable(format!(
            "relay returned an announcement that failed verification: {error}"
        ))
    })
}

impl NostrClientServer {
    pub async fn resolve_git_repository_value(
        &self,
        request: ResolveGitRepositoryRequest,
    ) -> Result<Value, McpToolError> {
        if request.repository.chars().count() > MAX_IDENTIFIER_CHARS {
            return Err(invalid_repository(format!(
                "longer than {MAX_IDENTIFIER_CHARS} characters"
            )));
        }
        let pointer = resolve_pointer(request.repository.trim()).await?;
        let coordinate = pointer.coordinate()?;
        let has_hints = !pointer.relay_hints.is_empty();
        let session = if has_hints {
            Session::open_scoped(&pointer.relay_hints).await
        } else {
            self.open_session().await?
        };
        let (filter, mut repository) = repository_read_model(&pointer, &coordinate)?;
        let reading = session.read(&[filter], MAX_REPOSITORY_ANNOUNCEMENTS).await;
        require_an_answer(&reading)?;
        for (event, _) in &reading.events {
            let verified = verified_repository_event(event)?;
            repository.apply(&verified).map_err(|error| {
                McpToolError::unavailable(format!(
                    "repository announcement reduction failed: {error}"
                ))
            })?;
        }
        let announcement = repository.announcement().ok_or_else(|| {
            McpToolError::not_found(format!(
                "no verified kind 30617 announcement found for {coordinate}"
            ))
        })?;
        let served_by = reading
            .events
            .iter()
            .find(|(event, _)| event.id.as_bytes() == &announcement.event_id)
            .map(|(_, sources)| sources.clone())
            .unwrap_or_default();
        let body = json!({
                "coordinate": coordinate.as_str(),
                "owner_pubkey": pointer.owner.to_hex(),
                "owner_resolution": pointer.owner_resolution,
                "relay_hints": {
                    "addresses": pointer.relay_hints.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "contacted": has_hints,
                },
                "announcement": {
                    "event_id": hex::encode(announcement.event_id),
                    "created_at": announcement.created_at,
                    "identifier": announcement.identifier,
                    "name": announcement.name,
                    "description": announcement.description,
                    "clone_urls": announcement.clone_urls,
                    "web_urls": announcement.web_urls,
                    "relays": announcement.relays,
                    "maintainers": announcement.maintainers.iter().map(hex::encode).collect::<Vec<_>>(),
                    "earliest_unique_commit": announcement.earliest_unique_commit,
                    "upstream": announcement.upstream,
                    "served_by": served_by,
                },
            "clone_executed": false,
        });
        Ok(with_sources(body, &session, &reading))
    }
}

#[tool_router(router = repository_router, vis = "pub(super)")]
impl NostrClientServer {
    #[tool(
        description = "Resolve a NIP-34 nostr:// repository URL (naddr, npub, or NIP-05 owner, with optional relay hint) to one full 30617 coordinate and its newest verified owner announcement. Contacts the network: NIP-05 uses the existing SSRF-checked HTTPS nostr.json path; up to 8 relay hints are validated and queried as scoped relays, or the local and seed relays are read when no hint is present. Every announcement's id and signature are verified before reduction. Returns clone URLs, advertised relays, maintainers, earliest unique commit, upstream, event provenance, and relay outcomes as untrusted text and metadata. Malformed, unavailable, missing, and mismatched identities fail by name. Changes nothing and never runs clone or a remote helper."
    )]
    pub async fn nostr_resolve_git_repository(
        &self,
        Parameters(request): Parameters<ResolveGitRepositoryRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(
            self,
            "nostr_resolve_git_repository",
            self.resolve_git_repository_value(request),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_model_canonicalizes_naddr_and_named_url_identifiers() {
        let owner = Keys::generate();
        let naddr = Nip19::Coordinate(Nip19Coordinate::new(
            Coordinate::new(
                Kind::Custom(hkask_git_nostr::KIND_REPO_ANNOUNCEMENT),
                owner.public_key(),
            )
            .identifier(" zed-kask "),
            Vec::new(),
        ))
        .to_bech32()
        .expect("naddr encodes");
        let named = format!(
            "nostr://{}/%20zed-kask%20",
            hkask_nostr_core::encode_npub(&owner.public_key().to_bytes())
        );

        for raw in [format!("nostr://{naddr}"), named] {
            let pointer = resolve_pointer(&raw)
                .await
                .expect("pointer resolves offline");
            let coordinate = pointer.coordinate().expect("coordinate validates");
            assert_eq!(coordinate.repo_id(), "zed-kask");
            let (filter, mut repository) =
                repository_read_model(&pointer, &coordinate).expect("read model builds");
            let filter = serde_json::to_value(&filter).expect("filter serializes");
            assert_eq!(filter["#d"], json!(["zed-kask"]), "input: {raw}");

            let announcement =
                EventBuilder::new(Kind::Custom(hkask_git_nostr::KIND_REPO_ANNOUNCEMENT), "")
                    .tags([Tag::parse(["d", "zed-kask"]).expect("repository tag")])
                    .finalize(&owner)
                    .expect("announcement signs");
            let verified = verified_repository_event(&announcement).expect("event verifies");
            repository.apply(&verified).expect("announcement applies");
            assert_eq!(
                repository
                    .announcement()
                    .map(|announcement| announcement.identifier),
                Some("zed-kask".to_string()),
                "input: {raw}"
            );
        }
    }
}
