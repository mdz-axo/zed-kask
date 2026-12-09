use serde_json::Value;

#[test]
fn verifies_client_a_scenario() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    won_interop_b::verify(dir.path()).expect("scenario verifies");
    let report: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("report-b.json")).expect("report"))
            .expect("report json");
    assert_eq!(report["pass"], true);
    assert_eq!(report["failures"], 0);
}
