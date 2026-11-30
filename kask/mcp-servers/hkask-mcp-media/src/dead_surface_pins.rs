//! OMC consumer pin — the MovieLabs OMC bridge module must have a live consumer
//! (`media_block::enrich_with_omc_and_provenance` calls `omc::tool_to_omc`).
//! Per `testing-protocol.md`, this pins the runtime behavior directly rather
//! than grepping source text via `include_str!`.
#[test]
fn omc_module_present_with_consumer() {
    let expected_shot = hkask_media::omc::tool_to_omc("video_extract_frames")
        .expect("video_extract_frames must map to an OMC concept");
    assert_eq!(expected_shot, hkask_bridge_ontology::omc::SHOT);

    let enriched = hkask_media::media_block::enrich_with_omc_and_provenance(
        serde_json::json!({ "output": "/tmp/frame.png" }),
        "video_extract_frames",
        "image",
        serde_json::json!({}),
        None,
    );
    let hint = enriched["display_hint"]
        .as_str()
        .expect("enrich_with_omc_and_provenance must attach display_hint");
    let expected_tag = format!("\"ontology\":\"{expected_shot}\"");
    assert!(
        hint.contains(&expected_tag),
        "display_hint must carry the OMC ontology tag from omc::tool_to_omc, got: {hint}"
    );
}
