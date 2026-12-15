// expectation-contract: won-mutation-contract
// contract-source: kask/crates/hkask-won/src/hkask_won.rs
// contract-sha256: 8ff21cd9697be96a76cd58c0b35256669d54fcf562df3e983b6f41864f0e9bf6
// expectation: Valid WoN scenarios verify and harmful mutations fail closed with the named check.
// falsifier: A harmful mutation verifies, or a valid scenario is rejected.
// oracle: The independent verifier report and its named checks over generated scenarios.
// live-disturbance: Verification, settlement, schema, and mutation-fixture changes.
// retirement-trigger: The WoN verifier or mutation suite is retired.
// authority: Operator testing protocol in kask/docs/reference/testing-protocol.md.

#[path = "support/failure_detail.rs"]
mod failure_detail;
#[path = "support/mutations_support.rs"]
mod mutations_support;
#[path = "support/scenario_io.rs"]
mod scenario_io;

use failure_detail::*;
use mutations_support::*;
use won_interop_a::ScenarioOptions;

#[test]
fn archival_bundle_fallback_verifies_without_relay_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), true, false, false);
    std::fs::remove_file(dir.path().join("condition.json")).expect("remove condition");
    std::fs::remove_file(dir.path().join("offer.json")).expect("remove offer");
    won_interop_a::verify(dir.path()).expect("archival fallback verifies");
    let report = report(dir.path(), "report-a.json");
    assert!(check_passed(&report, "pinned_source_archival_bundle"));
}

#[test]
fn archival_bundle_hash_mismatch_fails_closed() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), true, false, false);
    let path = dir.path().join("archival-bundle.json");
    let mut bytes = std::fs::read(&path).expect("read bundle");
    bytes.push(b' ');
    std::fs::write(&path, bytes).expect("corrupt bundle");
    let error = won_interop_a::verify(dir.path()).expect_err("hash mismatch must fail");
    assert!(error.to_string().contains("hash mismatch"), "{error}");
}

#[test]
fn external_presigned_tx_set_verifies() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, true, false);
    won_interop_a::verify(dir.path()).expect("external txset verifies");
    let report = report(dir.path(), "report-a.json");
    assert!(check_passed(&report, "nip44_recipient_set"));
}

#[test]
fn external_presigned_tx_set_missing_fails_closed() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, true, false);
    std::fs::remove_file(dir.path().join("presigned-tx-set.json")).expect("remove txset");
    let error = won_interop_a::verify(dir.path()).expect_err("missing txset must fail");
    assert!(error.to_string().contains("retrieval"), "{error}");
}

#[test]
fn external_presigned_tx_set_hash_mismatch_fails_closed() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, true, false);
    let path = dir.path().join("presigned-tx-set.json");
    let mut bytes = std::fs::read(&path).expect("read txset");
    bytes.push(b' ');
    std::fs::write(&path, bytes).expect("corrupt txset");
    let error = won_interop_a::verify(dir.path()).expect_err("hash mismatch must fail");
    assert!(error.to_string().contains("hash mismatch"), "{error}");
}

#[test]
fn stale_addressable_version_does_not_change_validation() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, false, false);
    write_stale_condition(dir.path());
    won_interop_a::verify(dir.path()).expect("pinned bytes remain authoritative");
    let report = report(dir.path(), "report-a.json");
    assert!(check_passed(&report, "pinned_source_pinned_events"));
}

#[test]
fn legacy_p_tag_role_annotations_are_tolerated() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, false, true);
    won_interop_a::verify(dir.path()).expect("legacy annotations tolerated");
    let report = report(dir.path(), "report-a.json");
    assert!(check_passed(&report, "commit_roles"));
}

#[test]
fn wrong_network_address_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with_options(
        dir.path(),
        ScenarioOptions {
            wrong_network_address: true,
            ..Default::default()
        },
    );
    assert!(won_interop_a::verify(dir.path()).is_err());
    let report = report(dir.path(), "report-a.json");
    assert!(failure_detail_contains(&report, "wrong network"));
}

#[test]
fn wrong_network_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with_options(
        dir.path(),
        ScenarioOptions {
            wrong_network: true,
            ..Default::default()
        },
    );
    assert!(won_interop_a::verify(dir.path()).is_err());
    let report = report(dir.path(), "report-a.json");
    assert!(failure_detail_contains(&report, "wrong network"));
}

#[test]
fn bad_address_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with_options(
        dir.path(),
        ScenarioOptions {
            bad_address: true,
            ..Default::default()
        },
    );
    assert!(won_interop_a::verify(dir.path()).is_err());
    let report = report(dir.path(), "report-a.json");
    assert!(failure_detail_contains(&report, "invalid address"));
}

#[test]
fn dust_output_is_rejected() {
    assert_negative_check(
        won_interop_a::verify,
        "report-a.json",
        "negative_dust_output",
    );
}

#[test]
fn zero_fee_is_rejected() {
    assert_negative_check(won_interop_a::verify, "report-a.json", "negative_fee_zero");
}

#[test]
fn excessive_fee_is_rejected() {
    assert_negative_check(
        won_interop_a::verify,
        "report-a.json",
        "negative_fee_above_cap",
    );
}

#[test]
fn missing_partial_signature_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with_options(
        dir.path(),
        ScenarioOptions {
            missing_partial_signature: true,
            ..Default::default()
        },
    );
    assert!(won_interop_a::verify(dir.path()).is_err());
    let report = report(dir.path(), "report-a.json");
    assert!(!check_passed(&report, "psbt_satisfied_presigned"));
}

#[test]
fn wrong_signer_pair_is_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with_options(
        dir.path(),
        ScenarioOptions {
            wrong_signer_pair: true,
            ..Default::default()
        },
    );
    assert!(won_interop_a::verify(dir.path()).is_err());
    let report = report(dir.path(), "report-a.json");
    assert!(!check_passed(&report, "settlement_satisfied"));
}
