use serde_json::Value;

pub fn failure_detail_contains(report: &Value, needle: &str) -> bool {
    report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .any(|check| {
            check["pass"] == false
                && check["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains(needle))
        })
}
