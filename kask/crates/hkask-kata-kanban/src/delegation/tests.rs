use super::*;

const CO_MANAGED: &str = include_str!(
    "../../../../registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
);
const CHECKPOINT: &str = include_str!(
    "../../../../registry/evals/kanban-task-management/delegation/stage-a/base/contract.checkpoint.json"
);

#[test]
fn checkpoint_defaults_preserve_phase_2a_contracts() {
    let contract: DelegationContract =
        serde_json::from_str(CHECKPOINT).expect("checkpoint fixture deserializes");
    contract.validate().expect("checkpoint fixture is valid");
    let checkpoint = &contract.checkpoints[0];
    assert!(checkpoint.trigger.is_manual());
    assert_eq!(checkpoint.timeout_seconds, None);
    let value = serde_json::to_value(&contract).expect("checkpoint serializes");
    assert!(value["checkpoints"][0].get("trigger").is_none());
    assert!(value["checkpoints"][0].get("timeout_seconds").is_none());
    assert!(value.get("approval_ttl_seconds").is_none());
}

#[test]
fn phase_2b_validity_fields_round_trip() {
    let mut contract: DelegationContract =
        serde_json::from_str(CO_MANAGED).expect("co-managed fixture deserializes");
    contract.approval_ttl_seconds = Some(300);
    contract.checkpoints.push(DelegationCheckpoint {
        checkpoint_id: "cp1".into(),
        description: "Approve the synthesis".into(),
        consequential: true,
        required_approver: RequiredApprover::Human,
        evidence_required: vec!["ev1".into()],
        on_timeout: TimeoutDisposition::Suspend,
        trigger: CheckpointTrigger::BeforeTool {
            tool: DelegationToolIdentity::Builtin {
                name: "read_file".into(),
            },
            once: true,
        },
        timeout_seconds: Some(30),
    });
    contract.validate().expect("extended contract is valid");
    let restored: DelegationContract = serde_json::from_str(
        &serde_json::to_string(&contract).expect("extended contract serializes"),
    )
    .expect("extended contract round-trips");
    assert_eq!(restored, contract);

    let mut invalid = contract;
    invalid.approval_ttl_seconds = Some(0);
    assert!(invalid.validate().is_err());
}

#[test]
fn recovery_policy_can_skip_failed_retry_approval() {
    let mut contract: DelegationContract =
        serde_json::from_str(CO_MANAGED).expect("co-managed fixture deserializes");
    contract.recovery_policy.require_explicit_resume_approval = false;
    contract
        .validate()
        .expect("a lower-friction failed-retry policy is valid");
    let restored: DelegationContract =
        serde_json::from_str(&serde_json::to_string(&contract).expect("contract serializes"))
            .expect("contract round-trips");
    assert!(!restored.recovery_policy.require_explicit_resume_approval);
}

#[test]
fn delegation_contract_fixture_digest() {
    let contract: DelegationContract =
        serde_json::from_str(CO_MANAGED).expect("the shipped co-managed fixture deserializes");
    contract.validate().expect("the shipped fixture is valid");
    assert_eq!(
        contract.digest().expect("RFC 8785 digest"),
        "96429f94dc463c58e7611c3634e8cd19bfdaffbac35693ae310fb297477ecaf3"
    );
}

#[test]
fn contract_rejects_delegate_routes() {
    let mut value: serde_json::Value =
        serde_json::from_str(CO_MANAGED).expect("contract fixture JSON");
    value["authority"]["tools"] = serde_json::json!([
        {"kind": "builtin", "name": "spawn_agent"}
    ]);
    let contract: DelegationContract =
        serde_json::from_value(value).expect("contract with delegate route");
    assert!(
        contract
            .validate()
            .expect_err("delegate route must be refused")
            .to_string()
            .contains("delegate routes")
    );
}

#[test]
fn native_approval_binds_contract_and_interaction() {
    let contract: DelegationContract =
        serde_json::from_str(CO_MANAGED).expect("the shipped co-managed fixture deserializes");
    let approval = DelegationApproval::issue(
        &contract,
        NativeApprovalDecision {
            approval_id: "approval-envelope-1".into(),
            kind: ApprovalKind::Envelope,
            decision: ApprovalDecision::Approved,
            board_id: Some("board-1".into()),
            task_id: Some("task-t00".into()),
            checkpoint_id: None,
            request_id: None,
            approver_id: "operator".into(),
            approved_at: DateTime::parse_from_rfc3339("2026-12-13T00:00:00Z")
                .expect("fixture timestamp")
                .with_timezone(&Utc),
            expires_at: None,
            supersedes_approval_id: None,
            receipt_id: "native-approval-1".into(),
            interaction_id: "interaction-1".into(),
            session_id: "session-1".into(),
            notes: Some("Approved the synthetic envelope".into()),
        },
    )
    .expect("native approval is issued");

    assert_eq!(
        approval.contract_digest,
        contract.digest().expect("contract digest")
    );
    assert_eq!(approval.approver.kind, ActorKind::Human);
    assert_eq!(
        approval.native_receipt.issuer,
        NativeReceiptIssuer::NativeHost
    );
    assert_eq!(
        approval.native_receipt.digest,
        "18ad53cf8c2c620cf2918ce2f629e279eaaeb24b5a65ee01ed8a1531f5e33509"
    );
    let binding = NativeApprovalBinding {
        approval_id: "approval-envelope-1".into(),
        interaction_id: "interaction-1".into(),
        session_id: "session-1".into(),
    };
    approval
        .verify(&contract, &binding)
        .expect("issued approval verifies");
    let mut tampered = approval;
    tampered.board_id = Some("board-2".into());
    assert!(
        tampered
            .verify(&contract, &binding)
            .expect_err("changing the approved board must invalidate the receipt")
            .to_string()
            .contains("digest mismatch")
    );
}
