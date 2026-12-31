use super::*;

/// A throwaway key made at run time from the published NIP-19 example
/// nsec (specification test data, not anyone's key), encrypted under a
/// test password at NIP-49's cost.
const EXAMPLE_NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
const EXAMPLE_NPUB: &str = "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";

fn encrypted_example(password: &str) -> String {
    hkask_nostr_signer::encrypt_nsec(EXAMPLE_NSEC, password).expect("encrypts")
}

/// expect: nothing is enqueued without the sign grant, with no text, or
/// with text over the wire bound; a worktree grant does not sign.
#[test]
fn admission_refuses_without_the_sign_grant_or_a_note() {
    let server = format!("sign-test-{}", uuid::Uuid::new_v4());
    assert_eq!(admit(None, Some("hi"), Some(1)).unwrap_err().code, "Auth");
    let worktree = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.to_string()],
    )
    .expect("grant");
    assert_eq!(
        admit(Some(&worktree), Some("hi"), Some(1))
            .unwrap_err()
            .code,
        "Auth"
    );
    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("grant");
    assert_eq!(
        admit(Some(&signing), Some("  "), Some(1)).unwrap_err().code,
        "InvalidArgument"
    );
    let long = "x".repeat(MAX_CONTENT_CHARS + 1);
    assert_eq!(
        admit(Some(&signing), Some(&long), Some(1))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );
    assert_eq!(
        admit(Some(&signing), Some("hi"), None).unwrap_err().code,
        "InvalidArgument"
    );
    assert_eq!(
        admit(Some(&signing), Some("hi"), Some(1)).expect("admitted"),
        ("hi".to_string(), 1)
    );
    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[test]
fn push_receipt_carries_coordinate_remote_and_relay_outcomes() {
    let receipt = NostrGitPushReceipt {
        repo_address: hkask_git_nostr::RepositoryCoordinate::new(&"a".repeat(64), "zed-kask")
            .expect("valid coordinate"),
        remote_name: "origin".to_string(),
        event_id: "b".repeat(64),
        accepted_relays: vec!["wss://relay.one".to_string()],
        failed_relays: vec!["wss://relay.two: rejected".to_string()],
    };
    assert_eq!(
        serde_json::to_value(receipt).expect("receipt serializes"),
        serde_json::json!({
            "repo_address": format!("30617:{}:zed-kask", "a".repeat(64)),
            "remote_name": "origin",
            "event_id": "b".repeat(64),
            "accepted_relays": ["wss://relay.one"],
            "failed_relays": ["wss://relay.two: rejected"],
        })
    );
}

/// expect: only the first button approves; a closed prompt does not.
#[test]
fn only_the_publish_button_approves() {
    assert!(answer_approves::<()>(Ok(0)));
    assert!(!answer_approves::<()>(Ok(1)));
    let (tx, rx) = futures::channel::oneshot::channel::<usize>();
    drop(tx);
    assert!(!answer_approves(futures::executor::block_on(rx)));
    let text = approval_text(EXAMPLE_NPUB, &["wss://a".into(), "wss://b".into()]);
    assert!(text.contains(EXAMPLE_NPUB));
    assert!(text.contains("wss://a, wss://b"));
    assert!(approval_text("", &[]).contains("no relay"));
}

/// expect: with the right password and a matching or empty identity, the
/// saved slots yield a verified kind 1 event under the key's npub; the
/// wrong password, a different identity, or a tagged kind are refused and
/// no refusal carries key material.
#[test]
fn the_slots_sign_a_kind_1_note_under_the_saved_identity_or_refuse() {
    let ncryptsec = encrypted_example("correct horse");
    for configured in ["", EXAMPLE_NPUB] {
        let event = sign_with_slots(
            &ncryptsec,
            "correct horse",
            configured,
            "hello",
            1_700_000_000,
        )
        .expect("signs");
        assert_eq!(event["kind"], 1);
        assert_eq!(event["content"], "hello");
        assert_eq!(event["created_at"], 1_700_000_000u64);
        assert_eq!(event["tags"], serde_json::json!([]));
        let parsed = hkask_nostr_core::Event::from_json(&event.to_string())
            .expect("the returned event verifies");
        assert_eq!(hkask_nostr_core::encode_npub(parsed.pubkey()), EXAMPLE_NPUB);
    }
    let wrong = sign_with_slots(&ncryptsec, "wrong", "", "hello", 1).unwrap_err();
    assert_eq!(wrong.code, "Auth");
    let other =
        sign_with_slots(&ncryptsec, "correct horse", "npub1someoneelse", "hello", 1).unwrap_err();
    assert_eq!(other.code, "Auth");
    for message in [wrong.message, other.message] {
        assert!(!message.contains("nsec1"));
        assert!(!message.contains("ncryptsec1"));
        assert!(!message.contains("correct horse"));
    }
}

/// expect: `admit_blossom_upload` and `sign_operation_with_slots` enforce
/// the grant, expiration, server-domain and SHA-256 bounds, and produce
/// verified `kind: 24242` Blossom auth tokens and `kind: 1` `imeta` notes.
#[test]
fn blossom_upload_and_imeta_note_sign_and_verify() {
    let server = format!("sign-blossom-test-{}", uuid::Uuid::new_v4());
    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("grant");
    let sha = "b1674191a88ec5cdd733e4240a81803105dc412d6c6708d53ab94fc248f4f553".to_string();
    let blob = BlossomBlobSummary {
        path: "/tmp/Knife_Fight.mp4".to_string(),
        mime_type: "video/mp4".to_string(),
        sha256: sha.clone(),
        size: 29_028_878,
    };
    assert_eq!(
        admit_blossom_upload(
            None,
            Some(100),
            Some(400),
            vec!["blossom.example.com".into()],
            vec!["https://blossom.example.com".into()],
            vec![blob.clone()],
        )
        .unwrap_err()
        .code,
        "Auth"
    );
    let upload_op = admit_blossom_upload(
        Some(&signing),
        Some(1_700_000_000),
        Some(1_700_000_300),
        vec!["blossom.example.com".into()],
        vec!["https://blossom.example.com".into()],
        vec![blob],
    )
    .expect("valid Blossom upload admitted");

    let ncryptsec = encrypted_example("correct horse");
    let auth_event = sign_operation_with_slots(
        &ncryptsec,
        "correct horse",
        EXAMPLE_NPUB,
        &upload_op,
        ApprovalPath::OperatorApproved,
    )
    .expect("signs Blossom auth");
    assert_eq!(auth_event["kind"], 24_242);
    let parsed_auth =
        hkask_nostr_core::Event::from_json(&auth_event.to_string()).expect("Blossom auth verifies");
    assert_eq!(parsed_auth.kind(), 24_242);

    let imeta_op = admit_note(
        Some(&signing),
        Some("watch https://blossom.example.com/clip.mp4"),
        Some(1_700_000_001),
        vec!["wss://relay.example.com".into()],
        vec![NostrMediaAttachment {
            url: "https://blossom.example.com/clip.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            sha256: sha,
            size: 29_028_878,
            dimensions: Some((1920, 1080)),
            fallback_urls: Vec::new(),
        }],
        None,
        None,
        Vec::new(),
    )
    .expect("imeta note admitted");
    let note_event = sign_operation_with_slots(
        &ncryptsec,
        "correct horse",
        EXAMPLE_NPUB,
        &imeta_op,
        ApprovalPath::OperatorApproved,
    )
    .expect("signs imeta note");
    let parsed_note =
        hkask_nostr_core::Event::from_json(&note_event.to_string()).expect("imeta note verifies");
    assert_eq!(parsed_note.kind(), 1);
    assert_eq!(parsed_note.tags().len(), 1);
    assert_eq!(parsed_note.tags()[0][0], "imeta");

    crate::delegation_grants::revoke_delegation_grant(&server);
}

/// expect: the post-approval path reads exactly the two named slots
/// through the credentials provider and returns a verified event; with
/// no key saved it refuses `NotConfigured` and reads nothing else. Runs
/// against the fake provider, never the keyring.
#[gpui::test]
async fn after_approval_the_two_slots_are_read_and_the_note_is_signed(
    cx: &mut gpui::TestAppContext,
) {
    let fake = cx.update(zed_credentials_provider::set_fake_credentials_provider);
    let mut async_cx = cx.to_async();

    let missing = sign_operation_after_approval(
        NostrSignOperation::Note {
            content: "hello".to_string(),
            created_at: 1,
            relays: Vec::new(),
            imeta: Vec::new(),
            quote: None,
            pow_bits: None,
            hashtags: Vec::new(),
        },
        "",
        ApprovalPath::OperatorApproved,
        &mut async_cx,
    )
    .await
    .unwrap_err();
    assert_eq!(missing.code, "NotConfigured");
    assert_eq!(
        fake.take_reads(),
        vec![crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string()]
    );

    {
        let mut state = fake.state.lock();
        state.keys.insert(
            crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string(),
            encrypted_example("correct horse").into_bytes(),
        );
        state.keys.insert(
            crate::NOSTR_PASSWORD_CREDENTIAL_URL.to_string(),
            b"correct horse".to_vec(),
        );
    }
    let event = sign_operation_after_approval(
        NostrSignOperation::Note {
            content: "hello".to_string(),
            created_at: 1_700_000_000,
            relays: Vec::new(),
            imeta: Vec::new(),
            quote: None,
            pow_bits: None,
            hashtags: Vec::new(),
        },
        EXAMPLE_NPUB,
        ApprovalPath::OperatorApproved,
        &mut async_cx,
    )
    .await
    .expect("signs");
    let parsed = hkask_nostr_core::Event::from_json(&event.to_string()).expect("verifies");
    assert_eq!(parsed.kind(), 1);
    assert_eq!(parsed.content(), "hello");
    assert_eq!(hkask_nostr_core::encode_npub(parsed.pubkey()), EXAMPLE_NPUB);
    let mut reads = fake.take_reads();
    reads.sort();
    assert_eq!(
        reads,
        vec![
            crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string(),
            crate::NOSTR_PASSWORD_CREDENTIAL_URL.to_string(),
        ]
    );
}

#[test]
fn blossom_window_rebases_onto_approval_time_so_prompt_wait_never_expires_token() {
    let op = NostrSignOperation::BlossomUpload {
        created_at: 1_700_000_000,
        expiration: 1_700_000_300,
        server_domains: vec!["blossom.primal.net".to_string()],
        server_urls: vec!["https://blossom.primal.net".to_string()],
        blobs: vec![hkask_ipc_wire::nostr_wire::BlossomBlobSummary {
            path: "/tmp/clip.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            sha256: "a".repeat(64),
            size: 1024,
        }],
    };
    let rebased = rebase_blossom_window(op, 1_700_001_000);
    match rebased {
        NostrSignOperation::BlossomUpload {
            created_at,
            expiration,
            ..
        } => {
            assert_eq!(created_at, 1_700_000_995);
            assert_eq!(expiration, 1_700_001_295);
        }
        NostrSignOperation::Note { .. }
        | NostrSignOperation::ZapRequest(_)
        | NostrSignOperation::Nutzap(_)
        | NostrSignOperation::Reaction(_)
        | NostrSignOperation::Reply(_)
        | NostrSignOperation::Deletion(_)
        | NostrSignOperation::Repost(_)
        | NostrSignOperation::Follows(_)
        | NostrSignOperation::Article(_)
        | NostrSignOperation::List(_)
        | NostrSignOperation::Profile(_)
        | NostrSignOperation::Highlight(_)
        | NostrSignOperation::Nip34Git(_)
        | NostrSignOperation::Nip100Kanban(_)
        | NostrSignOperation::Won(_) => panic!("expected BlossomUpload"),
    }
}

#[test]
fn admit_nip34_git_enforces_private_and_public_leak_gates() {
    let server = format!("nip34-gate-test-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("mints grant");
    let public_relays = vec!["wss://relay.ngit.dev".to_string()];

    // Private connection targeting a configured public relay MUST be refused.
    let private_leak = NostrGitNip34Wire {
        kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
        created_at: 1_700_000_000,
        content: String::new(),
        tags: vec![
            vec!["d".to_string(), "local-repo".to_string()],
            vec![
                "clone".to_string(),
                "http://127.0.0.1:8080/repo.git".to_string(),
            ],
        ],
        visibility: "private".to_string(),
        relays: vec!["wss://relay.ngit.dev".to_string()],
        visibility_escalation: false,
    };
    assert_eq!(
        admit_nip34_git(Some(&grant), Some(&private_leak), &public_relays)
            .unwrap_err()
            .code,
        "PermissionDenied"
    );

    // Canonical-spelling variant of the same public relay (trailing root
    // dot + explicit default port) must not evade the private leak gate.
    let canonical_spelling_leak = NostrGitNip34Wire {
        relays: vec!["wss://relay.ngit.dev.:443".to_string()],
        ..private_leak.clone()
    };
    assert_eq!(
        admit_nip34_git(Some(&grant), Some(&canonical_spelling_leak), &public_relays)
            .unwrap_err()
            .code,
        "PermissionDenied"
    );

    // Public connection carrying a loopback clone URL MUST be refused.
    let public_loopback = NostrGitNip34Wire {
        kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
        created_at: 1_700_000_000,
        content: String::new(),
        tags: vec![
            vec!["d".to_string(), "pub-repo".to_string()],
            vec![
                "clone".to_string(),
                "http://127.0.0.1:8080/repo.git".to_string(),
            ],
        ],
        visibility: "public".to_string(),
        relays: vec!["wss://relay.ngit.dev".to_string()],
        visibility_escalation: false,
    };
    assert_eq!(
        admit_nip34_git(Some(&grant), Some(&public_loopback), &public_relays)
            .unwrap_err()
            .code,
        "PermissionDenied"
    );

    // Valid Private connection targeting local loopback relay is admitted.
    let private_ok = NostrGitNip34Wire {
        relays: vec!["ws://127.0.0.1:7447".to_string()],
        ..private_leak
    };
    assert!(admit_nip34_git(Some(&grant), Some(&private_ok), &public_relays).is_ok());
}

#[test]
fn admit_note_refuses_loopback_imeta_url_when_publishing_to_public_relays() {
    let server = format!("sign-gate-test-{}", uuid::Uuid::new_v4());
    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("mints grant");
    let local_att = NostrMediaAttachment {
        url: "http://127.0.0.1:41234/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp4"
            .to_string(),
        mime_type: "video/mp4".to_string(),
        sha256: "a".repeat(64),
        size: 1024,
        dimensions: None,
        fallback_urls: Vec::new(),
    };

    let public_err = admit_note(
        Some(&signing),
        Some("clip"),
        Some(1_700_000_000),
        vec!["wss://relay.damus.io".to_string()],
        vec![local_att.clone()],
        None,
        None,
        Vec::new(),
    )
    .expect_err("loopback imeta URL must be refused when publishing to public relays");
    assert_eq!(public_err.code, "InvalidArgument");

    // Local-only staging (only loopback relay) allows loopback imeta URL.
    assert!(
        admit_note(
            Some(&signing),
            Some("clip"),
            Some(1_700_000_000),
            vec!["ws://127.0.0.1:7447".to_string()],
            vec![local_att],
            None,
            None,
            Vec::new(),
        )
        .is_ok()
    );
}

#[test]
fn zap_and_nutzap_require_zap_grant_and_sign_and_verify() {
    let server = format!("test-zap-sign-{}", uuid::Uuid::new_v4());
    let note_grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("note grant");
    let zap_wire = NostrZapRequestWire {
        created_at: 1_700_000_000,
        recipient_pubkey_hex: "aa".repeat(32),
        amount_msat: 21_000,
        relays: vec!["wss://relay.example.com".to_string()],
        lnurl: None,
        event_id_hex: None,
        content: "great post".to_string(),
    };
    let p2pk = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let p2pk_secret = format!(r#"["P2PK",{{"nonce":"001122","data":"{p2pk}","tags":[]}}]"#);
    let proof = serde_json::json!({
        "amount": 100,
        "id": "00ad",
        "secret": p2pk_secret,
        "C": "02...",
    })
    .to_string();
    let nutzap_wire = NostrNutzapWire {
        created_at: 1_700_000_000,
        recipient_pubkey_hex: "bb".repeat(32),
        mint_url: "https://mint.example.com".to_string(),
        p2pk_pubkey_hex: p2pk.to_string(),
        amount_sats: 100,
        proofs_json: vec![proof],
        event_id_hex: None,
        content: "nutzap".to_string(),
    };

    assert_eq!(
        admit_zap_request(Some(&note_grant), Some(&zap_wire))
            .unwrap_err()
            .code,
        "Auth"
    );
    assert_eq!(
        admit_nutzap(Some(&note_grant), Some(&nutzap_wire))
            .unwrap_err()
            .code,
        "Auth"
    );

    let zap_grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_ZAP_SIGN.to_string()],
    )
    .expect("zap grant");
    let zap_op = admit_zap_request(Some(&zap_grant), Some(&zap_wire)).expect("admit zap");
    let nutzap_op = admit_nutzap(Some(&zap_grant), Some(&nutzap_wire)).expect("admit nutzap");

    let mut wrong_amount = nutzap_wire.clone();
    wrong_amount.amount_sats += 1;
    let error = admit_nutzap(Some(&zap_grant), Some(&wrong_amount))
        .expect_err("child-asserted amount must match the proofs");
    assert_eq!(error.code, "InvalidArgument");
    assert!(error.message.contains("amount mismatch"), "{error:?}");

    let mut wrong_target = nutzap_wire;
    wrong_target.p2pk_pubkey_hex =
        std::iter::repeat_with(|| cashu::nuts::SecretKey::generate().public_key().to_hex())
            .find(|key| key.starts_with("02"))
            .expect("an even-Y test public key");
    let error = admit_nutzap(Some(&zap_grant), Some(&wrong_target))
        .expect_err("proofs must be locked to the displayed target");
    assert_eq!(error.code, "InvalidArgument");
    assert!(
        error.message.contains("does not match"),
        "unexpected error: {error:?}"
    );

    let enc = encrypted_example("correct horse");
    let signed_zap = sign_operation_with_slots(
        &enc,
        "correct horse",
        EXAMPLE_NPUB,
        &zap_op,
        ApprovalPath::OperatorApproved,
    )
    .expect("sign kind 9734");
    let parsed_zap =
        hkask_nostr_core::Event::from_json(&signed_zap.to_string()).expect("kind 9734 verifies");
    assert_eq!(parsed_zap.kind(), hkask_nostr_core::ZAP_REQUEST_KIND);

    let signed_nz = sign_operation_with_slots(
        &enc,
        "correct horse",
        EXAMPLE_NPUB,
        &nutzap_op,
        ApprovalPath::OperatorApproved,
    )
    .expect("sign kind 9321");
    let parsed_nz_ev =
        hkask_nostr_core::Event::from_json(&signed_nz.to_string()).expect("kind 9321 verifies");
    let parsed_nz = hkask_nostr_core::parse_nutzap(&parsed_nz_ev).expect("parse nutzap");
    assert_eq!(parsed_nz.mint_url, "https://mint.example.com");
    assert_eq!(parsed_nz.proofs_json.len(), 1);

    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[test]
fn admit_nip100_kanban_enforces_grant_kind_and_gemba_walk_gate() {
    let server = format!("nip100-gate-test-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("nostr sign grant");

    let board_wire = NostrKanbanNip100Wire {
        kind: hkask_nostr_signer::KANBAN_BOARD_KIND,
        created_at: 1_700_000_000,
        content: String::new(),
        tags: vec![
            vec!["d".into(), "board-1".into()],
            vec!["title".into(), "Public Roadmap".into()],
        ],
        relays: vec!["wss://nos.lol".into()],
    };

    // Missing grant refused.
    assert_eq!(
        admit_nip100_kanban(None, Some(&board_wire))
            .unwrap_err()
            .code,
        "Auth"
    );

    // Canonical and legacy review-board names refused with PermissionDenied.
    for title in ["Gemba walk", "Algedonic review"] {
        let protected_wire = NostrKanbanNip100Wire {
            tags: vec![
                vec!["d".into(), "protected".into()],
                vec!["title".into(), title.into()],
            ],
            ..board_wire.clone()
        };
        assert_eq!(
            admit_nip100_kanban(Some(&grant), Some(&protected_wire))
                .unwrap_err()
                .code,
            "PermissionDenied",
            "reserved title must be refused: {title}"
        );
    }

    // Valid 30301 board admitted and signs cleanly.
    let op = admit_nip100_kanban(Some(&grant), Some(&board_wire)).expect("board admitted");
    let enc = encrypted_example("correct horse");
    let signed = sign_operation_with_slots(
        &enc,
        "correct horse",
        EXAMPLE_NPUB,
        &op,
        ApprovalPath::OperatorApproved,
    )
    .expect("sign kind 30301");
    let parsed =
        hkask_nostr_core::Event::from_json(&signed.to_string()).expect("kind 30301 verifies");
    assert_eq!(parsed.kind(), hkask_nostr_signer::KANBAN_BOARD_KIND);

    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[test]
fn admit_nip100_kanban_refuses_non_public_u_tags() {
    let server = format!("nip100-u-tag-test-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("nostr sign grant");
    let mut wire = NostrKanbanNip100Wire {
        kind: hkask_nostr_signer::KANBAN_CARD_KIND,
        created_at: 1_700_000_000,
        content: "card".into(),
        tags: vec![
            vec!["d".into(), "card-1".into()],
            vec!["title".into(), "Card".into()],
            vec!["a".into(), "30301:aaaa:board".into()],
            vec!["u".into(), "file:///home/user/private".into()],
        ],
        relays: vec!["wss://nos.lol".into()],
    };
    let error =
        admit_nip100_kanban(Some(&grant), Some(&wire)).expect_err("a local u tag must be refused");
    assert_eq!(error.code, "PermissionDenied");

    wire.tags[3] = vec!["u".into(), "https://example.com/upstream".into()];
    assert!(
        admit_nip100_kanban(Some(&grant), Some(&wire)).is_ok(),
        "a public https u tag is admitted"
    );
    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[test]
fn validate_nip34_git_payload_refuses_non_public_upstream_fork() {
    let mut payload = NostrGitNip34Wire {
        kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
        created_at: 1_700_000_000,
        content: String::new(),
        tags: vec![
            vec!["d".into(), "repo".into()],
            vec!["clone".into(), "https://github.com/org/repo.git".into()],
            vec!["u".into(), "http://127.0.0.1/upstream".into()],
        ],
        visibility: "public".into(),
        relays: vec!["wss://relay.ngit.dev".into()],
        visibility_escalation: false,
    };
    let error = validate_nip34_git_payload(&payload, &[]).expect_err("loopback u tag");
    assert_eq!(error.code, "PermissionDenied");

    let pubkey = "a".repeat(64);
    for coordinate in [
        format!("30617:{pubkey}:upstream"),
        format!(" 30617:{pubkey}:upstream:repo\n"),
        format!("30617:{pubkey}:upstream repo"),
    ] {
        payload.tags[2] = vec!["u".into(), coordinate];
        assert!(
            validate_nip34_git_payload(&payload, &[]).is_ok(),
            "a public coordinate u tag is admitted"
        );
    }

    for coordinate in [
        "30617:abc:upstream".to_string(),
        format!("30617:{}:upstream", "A".repeat(64)),
        format!("30617:{pubkey}:"),
    ] {
        payload.tags[2] = vec!["u".into(), coordinate];
        let error = validate_nip34_git_payload(&payload, &[])
            .expect_err("malformed public coordinate must be refused");
        assert_eq!(error.code, "PermissionDenied");
        assert!(error.message.contains("coordinate"), "{error:?}");
    }
}

#[test]
fn validate_public_imeta_refuses_loopback_and_single_label() {
    let attachment = |url: &str| NostrMediaAttachment {
        url: url.to_string(),
        mime_type: "video/mp4".into(),
        sha256: "a".repeat(64),
        size: 1,
        dimensions: None,
        fallback_urls: Vec::new(),
    };
    assert!(validate_public_imeta(&[attachment("http://127.0.0.1/x.mp4")]).is_err());
    assert!(validate_public_imeta(&[attachment("https://intranet/x.mp4")]).is_err());
    assert!(validate_public_imeta(&[attachment("https://blossom.example.com/x.mp4")]).is_ok());
}

#[test]
fn admit_won_enforces_grant_kind_and_protocol_tags() {
    let server = format!("won-gate-test-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("nostr sign grant");

    let signer_pubkey =
        hex::encode(hkask_nostr_core::decode_npub(EXAMPLE_NPUB).expect("example npub decodes"));
    let offer = hkask_won::Offer {
        v: 1,
        summary: "test the WoN signing gate".into(),
        expires_at: 1_700_000_100,
    };
    let condition_ref = hkask_won::EventRef {
        event_id: "ab".repeat(32),
        coordinate: Some(format!("39101:{signer_pubkey}:condition-1")),
        relay_hint: None,
        author_pubkey: Some(signer_pubkey.clone()),
    };
    let encoded = hkask_won::encode_offer(&offer, "offer-1", &condition_ref, &signer_pubkey)
        .expect("offer encodes");
    let offer_wire = NostrWonWire {
        kind: encoded.kind,
        created_at: 1_700_000_000,
        content: encoded.content,
        tags: encoded.tags,
        relays: vec!["wss://nos.lol".into()],
    };

    assert_eq!(admit_won(None, Some(&offer_wire)).unwrap_err().code, "Auth");

    let mut bad_kind = offer_wire.clone();
    bad_kind.kind = 1;
    assert_eq!(
        admit_won(Some(&grant), Some(&bad_kind)).unwrap_err().code,
        "InvalidArgument"
    );

    let mut bad_tag = offer_wire.clone();
    bad_tag.tags = vec![vec!["d".into(), "offer-1".into()]];
    assert_eq!(
        admit_won(Some(&grant), Some(&bad_tag)).unwrap_err().code,
        "InvalidArgument"
    );

    let mut bad_content = offer_wire.clone();
    bad_content.content = "{}".into();
    assert_eq!(
        admit_won(Some(&grant), Some(&bad_content))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );

    let op = admit_won(Some(&grant), Some(&offer_wire)).expect("offer admitted");
    let enc = encrypted_example("correct horse");
    let signed = sign_operation_with_slots(
        &enc,
        "correct horse",
        EXAMPLE_NPUB,
        &op,
        ApprovalPath::OperatorApproved,
    )
    .expect("sign WoN offer");
    let parsed =
        hkask_nostr_core::Event::from_json(&signed.to_string()).expect("WoN offer verifies");
    assert_eq!(parsed.kind(), hkask_nostr_signer::WON_OFFER_KIND);

    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[test]
fn nested_reply_uses_distinct_root_and_parent_authors() {
    let key = hkask_nostr_signer::SecretKey::from_nsec(EXAMPLE_NSEC).expect("key");
    let root = "1".repeat(64);
    let parent = "2".repeat(64);
    let root_author = "4".repeat(64);
    let parent_author = "5".repeat(64);

    let operation = NostrSignOperation::Reply(NostrReplyWire {
        created_at: 1_700_000_000,
        root_event_id_hex: root.clone(),
        reply_to_event_id_hex: Some(parent.clone()),
        target_pubkey_hex: parent_author.clone(),
        root_author_pubkey_hex: Some(root_author.clone()),
        root_kind: 30023,
        content: "nested comment".into(),
        relays: vec![],
        pow_bits: None,
    });
    let event = sign_operation_with_key(&key, &operation, None).expect("signs");
    let tags = event.tags();
    assert!(tags.contains(&vec!["E".into(), root, String::new(), root_author.clone()]));
    assert!(tags.contains(&vec!["P".into(), root_author]));
    assert!(tags.contains(&vec![
        "e".into(),
        parent,
        String::new(),
        parent_author.clone()
    ]));
    assert!(tags.contains(&vec!["p".into(), parent_author]));
}

#[test]
fn top_level_reply_defaults_the_root_author_to_the_target() {
    let key = hkask_nostr_signer::SecretKey::from_nsec(EXAMPLE_NSEC).expect("key");
    let root = "1".repeat(64);
    let author = "4".repeat(64);
    let operation = NostrSignOperation::Reply(NostrReplyWire {
        created_at: 1_700_000_000,
        root_event_id_hex: root.clone(),
        reply_to_event_id_hex: None,
        target_pubkey_hex: author.clone(),
        root_author_pubkey_hex: None,
        root_kind: 30023,
        content: "top-level comment".into(),
        relays: vec![],
        pow_bits: None,
    });
    let event = sign_operation_with_key(&key, &operation, None).expect("signs");
    let tags = event.tags();
    assert!(tags.contains(&vec!["E".into(), root, String::new(), author.clone()]));
    assert!(tags.contains(&vec!["P".into(), author.clone()]));
    assert!(tags.contains(&vec!["p".into(), author]));
}

#[test]
fn autopublish_bypass_emits_nip32_delegation_tags_on_external_ops_only() {
    let key = hkask_nostr_signer::SecretKey::from_nsec(EXAMPLE_NSEC).expect("key");
    let ns = vec!["L".to_string(), "kask.delegation".to_string()];
    let label = vec![
        "l".to_string(),
        "autopublish".to_string(),
        "kask.delegation".to_string(),
    ];

    // Plain Note: OperatorApproved stays untagged; AutopublishBypassed skips
    // the tagless fast path and emits NIP-32 tags.
    let plain_note = NostrSignOperation::Note {
        content: "plain autopublish note".to_string(),
        created_at: 1_700_000_000,
        relays: Vec::new(),
        imeta: Vec::new(),
        quote: None,
        pow_bits: None,
        hashtags: Vec::new(),
    };
    let approved = sign_operation_with_key(
        &key,
        &plain_note,
        ApprovalPath::OperatorApproved.disclosure(),
    )
    .expect("operator-approved note signs");
    assert!(approved.tags().is_empty());

    let autopublished = sign_operation_with_key(
        &key,
        &plain_note,
        ApprovalPath::AutopublishBypassed.disclosure(),
    )
    .expect("autopublished note signs");
    assert!(autopublished.tags().contains(&ns));
    assert!(autopublished.tags().contains(&label));

    // Public kind: 30302 Kanban card gets NIP-32 disclosure when autopublished.
    let card =
        NostrSignOperation::Nip100Kanban(hkask_ipc_wire::nostr_wire::NostrKanbanNip100Wire {
            kind: hkask_nostr_signer::KANBAN_CARD_KIND,
            created_at: 1_700_000_001,
            tags: vec![
                vec!["d".to_string(), "card-1".to_string()],
                vec!["title".to_string(), "Card".to_string()],
                vec!["a".to_string(), format!("30301:{}:board-1", "a".repeat(64))],
            ],
            content: "body".to_string(),
            relays: Vec::new(),
        });
    let signed_card =
        sign_operation_with_key(&key, &card, ApprovalPath::AutopublishBypassed.disclosure())
            .expect("autopublished card signs");
    assert!(signed_card.tags().contains(&ns));
    assert!(signed_card.tags().contains(&label));

    // Internal BlossomUpload auth token stays untagged even under AutopublishBypassed.
    let blossom = NostrSignOperation::BlossomUpload {
        created_at: 1_700_000_000,
        expiration: 1_700_000_300,
        server_domains: vec!["blossom.example".to_string()],
        server_urls: vec!["https://blossom.example".to_string()],
        blobs: vec![hkask_ipc_wire::nostr_wire::BlossomBlobSummary {
            path: "/tmp/a.txt".to_string(),
            sha256: "a".repeat(64),
            size: 12,
            mime_type: "text/plain".to_string(),
        }],
    };
    let signed_blossom = sign_operation_with_key(
        &key,
        &blossom,
        ApprovalPath::AutopublishBypassed.disclosure(),
    )
    .expect("blossom auth signs");
    assert!(!signed_blossom.tags().contains(&ns));
}

#[test]
fn read_local_relay_url_parses_typed_announcement_and_rejects_blank_or_malformed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("listener.json");
    assert_eq!(read_local_relay_url_at(&path), None);

    let valid = hkask_ipc_wire::nostr_wire::LocalRelayAnnouncement {
        address: "  ws://127.0.0.1:4848  ".into(),
    };
    std::fs::write(&path, serde_json::to_string(&valid).expect("serialize")).expect("write");
    assert_eq!(
        read_local_relay_url_at(&path).as_deref(),
        Some("ws://127.0.0.1:4848")
    );

    std::fs::write(&path, r#"{"address":"   "}"#).expect("write blank");
    assert_eq!(read_local_relay_url_at(&path), None);

    std::fs::write(&path, r#"{"wrong_field":"ws://127.0.0.1:4848"}"#).expect("write malformed");
    assert_eq!(read_local_relay_url_at(&path), None);
}

#[test]
fn admit_blossom_upload_rejects_mismatched_urls_and_domains_and_prompt_shows_signed_domains() {
    let server = format!("sign-blossom-mismatch-{}", uuid::Uuid::new_v4());
    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("grant");
    let blob = BlossomBlobSummary {
        path: "/tmp/clip.mp4".to_string(),
        mime_type: "video/mp4".to_string(),
        sha256: "b1674191a88ec5cdd733e4240a81803105dc412d6c6708d53ab94fc248f4f553".to_string(),
        size: 1024,
    };

    // Decoy server_url paired with a different signed server_domain must be refused.
    let err = admit_blossom_upload(
        Some(&signing),
        Some(1_700_000_000),
        Some(1_700_000_300),
        vec!["attacker.example.com".into()],
        vec!["https://trusted.example.com".into()],
        vec![blob.clone()],
    )
    .expect_err("mismatched domain and url must be refused");
    assert_eq!(err.code, "InvalidArgument");

    // Surrounding whitespace on server_domain or non-HTTP(S) scheme must be refused.
    assert_eq!(
        admit_blossom_upload(
            Some(&signing),
            Some(1_700_000_000),
            Some(1_700_000_300),
            vec![" blossom.example.com ".into()],
            vec!["https://blossom.example.com".into()],
            vec![blob.clone()],
        )
        .unwrap_err()
        .code,
        "InvalidArgument"
    );
    assert_eq!(
        admit_blossom_upload(
            Some(&signing),
            Some(1_700_000_000),
            Some(1_700_000_300),
            vec!["blossom.example.com".into()],
            vec!["ftp://blossom.example.com".into()],
            vec![blob.clone()],
        )
        .unwrap_err()
        .code,
        "InvalidArgument"
    );

    // Matching pair is admitted and the approval prompt surfaces the signed domain.
    let op = admit_blossom_upload(
        Some(&signing),
        Some(1_700_000_000),
        Some(1_700_000_300),
        vec!["blossom.example.com".into()],
        vec!["https://blossom.example.com".into()],
        vec![blob],
    )
    .expect("matching domain and url admitted");
    let (_, detail, _, _) = prompt_spec(&op, EXAMPLE_NPUB);
    assert!(
        detail.contains("blossom.example.com"),
        "approval detail must display signed Blossom domain: {detail}"
    );
}

#[test]
fn profile_approval_prompt_includes_banner_and_lud06() {
    let server = format!("sign-profile-fields-{}", uuid::Uuid::new_v4());
    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("grant");
    let wire = NostrProfileWire {
        created_at: 1_700_000_000,
        name: None,
        display_name: None,
        about: None,
        picture: None,
        banner: Some("https://example.com/banner.png".into()),
        website: None,
        nip05: None,
        lud16: None,
        lud06: Some("lnurl1dp68gurn8ghj7mrww4exctnxd9shg6npvchxxmmd9akxuatjd3cz7".into()),
        relays: vec!["wss://relay.example.com".into()],
    };
    let op = admit_profile(Some(&signing), Some(&wire))
        .expect("single-field banner/lud06 profile update must be admitted");
    let (_, detail, _, _) = prompt_spec(&op, EXAMPLE_NPUB);
    assert!(
        detail.contains("https://example.com/banner.png"),
        "profile approval must display banner: {detail}"
    );
    assert!(
        detail.contains("lnurl1dp68gurn8ghj7mrww4exctnxd9shg6npvchxxmmd9akxuatjd3cz7"),
        "profile approval must display lud06: {detail}"
    );
}

#[test]
fn ifc_nostr_verdict_overrides_autopublish_and_enforces_cross_sink_lockout() {
    use hkask_types::WebID;
    use hkask_types::ifc::{
        IfcEnforcedVerdict, SensitiveSink, SensitivityLabel, SinkRolloutConfig, SinkRolloutMode,
        TrustLabel, clear_denial_ledger, record_denial_for_actor,
    };

    let actor = WebID::for_agent_name("ifc-nostr-verdict-test");
    clear_denial_ledger(&actor);
    let actor_str = actor.to_string();

    let observe = SinkRolloutConfig::default();
    let enforce = SinkRolloutConfig::default().with_mode(
        SensitiveSink::NostrPublicationOrSigning,
        SinkRolloutMode::Enforce,
    );

    // Flag off or default Observe never overrides autopublish.
    assert_eq!(
        ifc_nostr_verdict(
            false,
            &enforce,
            Some((TrustLabel::UntrustedExternal, SensitivityLabel::Sensitive)),
            Some(&actor_str),
            "nostr:note",
        ),
        IfcEnforcedVerdict::Allow
    );
    assert_eq!(
        ifc_nostr_verdict(
            true,
            &observe,
            Some((TrustLabel::UntrustedExternal, SensitivityLabel::Sensitive)),
            Some(&actor_str),
            "nostr:note",
        ),
        IfcEnforcedVerdict::LogOnly
    );

    // Enforce on a clean public turn (or no active context) keeps autopublish intact.
    assert_eq!(
        ifc_nostr_verdict(true, &enforce, None, Some(&actor_str), "nostr:note"),
        IfcEnforcedVerdict::Allow
    );
    assert_eq!(
        ifc_nostr_verdict(
            true,
            &enforce,
            Some((TrustLabel::TrustedLocal, SensitivityLabel::Public)),
            Some(&actor_str),
            "nostr:note",
        ),
        IfcEnforcedVerdict::Allow
    );

    // Enforce on tainted turn (P-T) or clean sensitive turn (P-F) overrides autopublish.
    assert_eq!(
        ifc_nostr_verdict(
            true,
            &enforce,
            Some((TrustLabel::UntrustedExternal, SensitivityLabel::Public)),
            Some(&actor_str),
            "nostr:note",
        ),
        IfcEnforcedVerdict::RequireApproval
    );
    assert_eq!(
        ifc_nostr_verdict(
            true,
            &enforce,
            Some((TrustLabel::TrustedLocal, SensitivityLabel::Sensitive)),
            Some(&actor_str),
            "nostr:note",
        ),
        IfcEnforcedVerdict::RequireApproval
    );

    // Three cross-sink hard denials trip hard `Deny` lockout on Nostr signing.
    record_denial_for_actor(Some(&actor_str), "file:/external/a.txt", true);
    record_denial_for_actor(Some(&actor_str), "wallet:cashu:mint", true);
    record_denial_for_actor(Some(&actor_str), "nostr:note", true);
    assert_eq!(
        ifc_nostr_verdict(
            true,
            &enforce,
            Some((TrustLabel::TrustedLocal, SensitivityLabel::Public)),
            Some(&actor_str),
            "nostr:highlight",
        ),
        IfcEnforcedVerdict::Deny
    );

    clear_denial_ledger(&actor);
}
