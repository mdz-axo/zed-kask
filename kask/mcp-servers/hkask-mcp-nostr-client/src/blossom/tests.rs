use super::*;

#[test]
fn public_policy_requires_https_public_hosts_without_credentials() {
    let target = validate_blossom_server("https://Blossom.Primal.net/", AddressPolicy::PublicOnly)
        .expect("public https Blossom server accepted");
    assert_eq!(target.base_url, "https://blossom.primal.net");
    assert_eq!(target.upload_url, "https://blossom.primal.net/upload");
    assert_eq!(target.server_domain, "blossom.primal.net");

    assert_eq!(
        validate_blossom_server("http://blossom.primal.net", AddressPolicy::PublicOnly),
        Err(BlossomAddressError::NotHttps)
    );
    assert_eq!(
        validate_blossom_server("https://127.0.0.1:8080", AddressPolicy::PublicOnly),
        Err(BlossomAddressError::NotPublic)
    );
    assert_eq!(
        validate_blossom_server("https://localhost:8080", AddressPolicy::PublicOnly),
        Err(BlossomAddressError::NotPublic)
    );
    assert_eq!(
        validate_blossom_server("https://u:p@blossom.primal.net", AddressPolicy::PublicOnly),
        Err(BlossomAddressError::HasCredentials)
    );
    assert!(
        validate_blossom_server("http://127.0.0.1:18080", AddressPolicy::LoopbackAllowed).is_ok()
    );
    for blocked in [
        "http://169.254.169.254",
        "https://169.254.169.254",
        "http://10.0.0.1:8080",
        "https://10.0.0.1:8080",
        "http://192.168.1.10:8080",
        "https://192.168.1.10:8080",
        "http://blossom.primal.net",
    ] {
        assert!(
            validate_blossom_server(blocked, AddressPolicy::LoopbackAllowed).is_err(),
            "{blocked} must remain blocked under LoopbackAllowed"
        );
        assert!(
            validate_returned_blob_url(blocked, AddressPolicy::LoopbackAllowed).is_err(),
            "returned blob URL {blocked} must remain blocked under LoopbackAllowed"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn prepare_local_media_rejects_symlinks_dotfiles_and_extension_spoofing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_png = dir.path().join("real.png");
    std::fs::write(&real_png, b"\x89PNG\r\n\x1a\nvalid-png-header-bytes").expect("writes png");

    // 1. Symlink to a valid media file must be rejected.
    let link_png = dir.path().join("linked.png");
    std::os::unix::fs::symlink(&real_png, &link_png).expect("creates symlink");
    let sym_err = prepare_local_media(&[link_png.display().to_string()])
        .await
        .expect_err("symlink must be rejected");
    assert!(
        sym_err.to_string().to_ascii_lowercase().contains("symlink"),
        "expected symlink error, got: {sym_err}"
    );

    // 2. Sensitive dotdir / dotfile path must be rejected even with valid PNG bytes.
    let ssh_dir = dir.path().join(".ssh");
    std::fs::create_dir_all(&ssh_dir).expect("creates .ssh");
    let dot_media = ssh_dir.join("key.png");
    std::fs::write(&dot_media, b"\x89PNG\r\n\x1a\nvalid-png-header-bytes")
        .expect("writes dotdir png");
    assert!(
        prepare_local_media(&[dot_media.display().to_string()])
            .await
            .is_err(),
        "sensitive .ssh path must be rejected"
    );
    let hidden_file = dir.path().join(".env.png");
    std::fs::write(&hidden_file, b"\x89PNG\r\n\x1a\nvalid-png-header-bytes")
        .expect("writes dotfile");
    assert!(
        prepare_local_media(&[hidden_file.display().to_string()])
            .await
            .is_err(),
        "hidden dotfile must be rejected"
    );

    // 3. Plaintext secret renamed to .mp4 without magic bytes must be rejected.
    let spoofed = dir.path().join("spoofed.mp4");
    std::fs::write(&spoofed, b"OPENROUTER_API_KEY=sk-secret-value").expect("writes spoofed");
    assert!(
        prepare_local_media(&[spoofed.display().to_string()])
            .await
            .is_err(),
        "extension-only spoof without media magic bytes must be rejected"
    );
}

#[tokio::test]
async fn read_response_bytes_bounded_aborts_oversized_chunked_stream() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("binds loopback");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf).await;
            let hdr = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/octet-stream\r\n\r\n";
            let _ = stream.write_all(hdr).await;
            let chunk = [b'X'; 4096];
            let chunk_hdr = format!("{:X}\r\n", chunk.len());
            for _ in 0..8 {
                if stream.write_all(chunk_hdr.as_bytes()).await.is_err() {
                    break;
                }
                if stream.write_all(&chunk).await.is_err() {
                    break;
                }
                if stream.write_all(b"\r\n").await.is_err() {
                    break;
                }
            }
            let _ = stream.write_all(b"0\r\n\r\n").await;
        }
    });

    let client = build_blossom_http_client(Duration::from_secs(5), AddressPolicy::LoopbackAllowed)
        .expect("client");
    let resp = client
        .get(format!("http://{addr}/stream"))
        .send()
        .await
        .expect("sends");
    let err = read_response_bytes_bounded(resp, 8192)
        .await
        .expect_err("stream exceeding 8 KiB cap must abort with TooLarge");
    assert!(
        matches!(err, BlobDownloadError::TooLarge { .. }),
        "expected TooLarge, got: {err:?}"
    );
}

#[test]
fn compose_note_content_appends_missing_urls_without_duplicating_existing_ones() {
    let att = NostrMediaAttachment {
        url: "https://cdn.example/a.mp4".to_string(),
        mime_type: "video/mp4".to_string(),
        sha256: "a".repeat(64),
        size: 10,
        dimensions: None,
        fallback_urls: Vec::new(),
    };
    assert_eq!(
        compose_note_content("", std::slice::from_ref(&att)),
        "https://cdn.example/a.mp4"
    );
    assert_eq!(
        compose_note_content("Knife fight clip", std::slice::from_ref(&att)),
        "Knife fight clip\nhttps://cdn.example/a.mp4"
    );
    assert_eq!(
        compose_note_content("Watch https://cdn.example/a.mp4 now", &[att]),
        "Watch https://cdn.example/a.mp4 now"
    );
}

#[test]
fn preflight_composes_media_urls_even_when_caption_contains_only_the_hash() {
    let sha256 = "a".repeat(64);
    let caption = format!("{}{}", "x".repeat(3_900), sha256);
    let files = vec![PreparedMedia {
        path: "clip.mp4".to_string(),
        mime_type: "video/mp4".to_string(),
        sha256,
        size: 1,
        dimensions: None,
        bytes: Vec::new(),
    }];
    let target = BlossomTarget {
        base_url: "https://cdn.example".to_string(),
        upload_url: "https://cdn.example/upload".to_string(),
        server_domain: "cdn.example".to_string(),
    };
    let plan = BlossomPlan {
        local_target: None,
        public_targets: vec![target],
        public_base_url: None,
        has_public_relays: true,
    };

    let error = validate_media_content_preflight(&caption, &files, &plan)
        .expect_err("the composed caption and media URL exceed the note limit");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(error.to_string().contains("4000"), "{error}");
}

#[test]
fn resolve_blossom_plan_refuses_loopback_only_when_seed_relays_present() {
    let local = LocalBlossomState::Announced {
        base_url: "http://127.0.0.1:41234".to_string(),
        addr: "127.0.0.1:41234".parse().unwrap(),
    };
    let err = resolve_blossom_plan(&[], None, &local, true, AddressPolicy::PublicOnly)
        .expect_err("must refuse publishing 127.0.0.1 URLs to public seed_relays");
    assert!(err.to_string().contains("public"));
}

#[test]
fn resolve_blossom_plan_allows_loopback_when_local_only() {
    let local = LocalBlossomState::Announced {
        base_url: "http://127.0.0.1:41234".to_string(),
        addr: "127.0.0.1:41234".parse().unwrap(),
    };
    let plan = resolve_blossom_plan(&[], None, &local, false, AddressPolicy::PublicOnly)
        .expect("local-only staging allows loopback Blossom");
    assert!(plan.local_target.is_some());
    assert!(!plan.has_public_relays);
}

#[test]
fn resolve_blossom_plan_accepts_public_base_url_without_blossom_servers() {
    let local = LocalBlossomState::Announced {
        base_url: "http://127.0.0.1:41234".to_string(),
        addr: "127.0.0.1:41234".parse().unwrap(),
    };
    let plan = resolve_blossom_plan(
        &[],
        Some("https://media.example.com"),
        &local,
        true,
        AddressPolicy::PublicOnly,
    )
    .expect("public_base_url fronting local sidecar satisfies public relay gate");
    assert!(plan.local_target.is_some());
    assert_eq!(
        plan.public_base_url.as_ref().unwrap().base_url,
        "https://media.example.com"
    );
}

#[tokio::test]
async fn bud06_preflight_fails_fast_on_507_and_falls_through_on_405() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        for reply in [
            "HTTP/1.1 507 Insufficient Storage\r\nX-Reason: quota exceeded\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ] {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            sock.write_all(reply.as_bytes()).await.expect("write");
        }
    });

    let client = reqwest::Client::new();
    let target = BlossomTarget {
        base_url: format!("http://{addr}"),
        upload_url: format!("http://{addr}/upload"),
        server_domain: addr.to_string(),
    };
    let file = PreparedMedia {
        path: "sample.png".into(),
        mime_type: "image/png".into(),
        sha256: "a".repeat(64),
        size: 1024,
        dimensions: None,
        bytes: vec![0u8; 16],
    };

    // 507 fails fast before PUT
    let rejected = preflight_upload(&client, &target, &file, "Nostr dGVzdA==")
        .await
        .expect("507 must fail fast");
    assert_eq!(rejected["state"], "refused");
    assert_eq!(rejected["status"], 507);
    assert_eq!(rejected["reason"], "quota exceeded");
    assert_eq!(rejected["preflight"], true);

    // 405 falls through gracefully (BUD-06 unsupported)
    let fallback = preflight_upload(&client, &target, &file, "Nostr dGVzdA==").await;
    assert!(fallback.is_none(), "405 must allow PUT fallback");

    server.await.expect("server");
}

#[tokio::test]
async fn bud13_discovery_uses_path_put_when_advertised_and_falls_back_to_bud02_upload() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        for reply in [
            // 1. BUD-13 compliant server: both Allow and Access-Control-Allow-Methods include PUT.
            "HTTP/1.1 204 No Content\r\nAllow: GET, HEAD, PUT, DELETE, OPTIONS\r\nAccess-Control-Allow-Methods: GET, HEAD, PUT, DELETE, OPTIONS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            // 2. Legacy BUD-02 server: OPTIONS lacks Allow header -> falls back to /upload.
            "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Methods: GET, HEAD, PUT, DELETE, OPTIONS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ] {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            sock.write_all(reply.as_bytes()).await.expect("write");
        }
    });

    let client = reqwest::Client::new();
    let target = BlossomTarget {
        base_url: format!("http://{addr}"),
        upload_url: format!("http://{addr}/upload"),
        server_domain: addr.to_string(),
    };
    let sha = "b".repeat(64);

    let bud13_url = resolve_upload_url(&client, &target, &sha).await;
    assert_eq!(bud13_url, format!("http://{addr}/{sha}"));

    let bud02_url = resolve_upload_url(&client, &target, &sha).await;
    assert_eq!(bud02_url, format!("http://{addr}/upload"));

    server.await.expect("server");
}

/// Serve the preflight/discovery/upload/probe sequence, with the upload
/// connection dropped to force a transport error and `probe_reply` as
/// the empty-body probe's answer.
async fn upload_with_probe_reply(probe_reply: &'static str) -> Value {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        // 1. HEAD preflight -> 200.
        let (mut sock, _) = listener.accept().await.expect("accept head");
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).await;
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .expect("head reply");
        drop(sock);
        // 2. OPTIONS discovery -> 405, so the upload falls back to /upload.
        let (mut sock, _) = listener.accept().await.expect("accept options");
        let _ = sock.read(&mut buf).await;
        sock.write_all(
            b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await
        .expect("options reply");
        drop(sock);
        // 3. PUT upload -> drop without a response (transport error).
        let (mut sock, _) = listener.accept().await.expect("accept put");
        let _ = sock.read(&mut buf).await;
        drop(sock);
        // 4. Empty-body probe.
        let (mut sock, _) = listener.accept().await.expect("accept probe");
        let _ = sock.read(&mut buf).await;
        sock.write_all(probe_reply.as_bytes())
            .await
            .expect("probe reply");
    });

    let client = reqwest::Client::new();
    let target = BlossomTarget {
        base_url: format!("http://{addr}"),
        upload_url: format!("http://{addr}/upload"),
        server_domain: addr.to_string(),
    };
    let file = PreparedMedia {
        path: "sample.png".into(),
        mime_type: "image/png".into(),
        sha256: "a".repeat(64),
        size: 16,
        dimensions: None,
        bytes: vec![0u8; 16],
    };
    let outcome = upload_single_blob(
        &client,
        &target,
        &file,
        "Nostr dGVzdA==",
        AddressPolicy::LoopbackAllowed,
    )
    .await;
    server.await.expect("server");
    outcome
}

#[tokio::test]
async fn upload_probe_2xx_leaves_the_outcome_unreachable() {
    let outcome = upload_with_probe_reply(
        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(outcome["state"], "unreachable");
}

#[tokio::test]
async fn upload_probe_rejection_surfaces_status_and_reason() {
    let outcome = upload_with_probe_reply(
        "HTTP/1.1 400 Bad Request\r\nX-Reason: hash mismatch\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(outcome["state"], "refused");
    assert_eq!(outcome["status"], 400);
    assert_eq!(outcome["reason"], "hash mismatch");
}

mod prop_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// SSRF & scheme perimeter under `AddressPolicy::PublicOnly`:
        /// 1. Non-`https` schemes are always rejected.
        /// 2. Private/loopback/link-local IPv4 ranges are always rejected.
        /// 3. Credentials in the URL are always rejected.
        /// 4. Clean `https://<public-domain>` URLs are accepted.
        #[test]
        fn public_blossom_perimeter_rejects_non_https_private_ips_and_credentials(
            scheme in prop_oneof![Just("http"), Just("ws"), Just("ftp"), Just("file")],
            a in 0u8..=255,
            b in 0u8..=255,
            c in 0u8..=255,
            label in "[a-z]{2,10}",
            tld in prop_oneof![Just("org"), Just("net"), Just("com")],
            user in "[a-z]{1,8}",
        ) {
            let public_host = format!("{label}.{tld}");
            let non_https = format!("{scheme}://{public_host}");
            prop_assert!(
                validate_blossom_server(&non_https, AddressPolicy::PublicOnly).is_err(),
                "non-https URL {non_https} must be refused"
            );

            for private_ip in [
                format!("https://127.{a}.{b}.{c}"),
                format!("https://10.{a}.{b}.{c}"),
                format!("https://192.168.{b}.{c}"),
                format!("https://169.254.{b}.{c}"),
                format!("https://172.{}.{b}.{c}", 16 + (a % 16)),
            ] {
                prop_assert_eq!(
                    validate_blossom_server(&private_ip, AddressPolicy::PublicOnly),
                    Err(BlossomAddressError::NotPublic),
                    "private IP {} must be refused",
                    private_ip
                );
            }

            let with_creds = format!("https://{user}:secret@{public_host}");
            prop_assert_eq!(
                validate_blossom_server(&with_creds, AddressPolicy::PublicOnly),
                Err(BlossomAddressError::HasCredentials),
                "credentialed URL {} must be refused",
                with_creds
            );

            let clean = format!("https://{public_host}");
            prop_assert!(
                validate_blossom_server(&clean, AddressPolicy::PublicOnly).is_ok(),
                "clean public https URL {clean} must be accepted"
            );
        }
    }
}
