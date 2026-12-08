use serde_json::Value;

#[test]
fn generate_and_verify_round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    won_interop_a::verify(dir.path()).expect("scenario verifies");
    let report: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("report-a.json")).expect("report"))
            .expect("report json");
    assert_eq!(report["pass"], true);
    assert_eq!(report["failures"], 0);
}
