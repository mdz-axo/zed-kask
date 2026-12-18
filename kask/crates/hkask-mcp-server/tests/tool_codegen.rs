//! P2.9 / CG-10: the shared build-script scanner must not over-capture or
//! under-capture tool names. The live `tool_surface_pin!` in every server
//! checks the generated set against the router; these tests pin the scanner's
//! parsing rules independently of any one server's source.

// The module is shared with the build script, which uses every helper;
// this test target exercises the scanner and entries only, so the
// build-script-only helpers are dead in this target.
#[allow(dead_code)]
#[path = "../build_support/tool_names.rs"]
mod tool_names;

use std::collections::BTreeSet;

#[test]
fn scan_ignores_router_attributes_and_handles_long_doc_blocks() {
    let source = r#"
#[tool_router(router = demo_router, vis = "pub")]
pub async fn not_a_tool() {}

#[tool(description = "a tool with a long description")]
/// Contract docs may be long and must not disarm the collector.
/// More docs.
pub async fn actual_tool(param: String) -> Result<String, Error> {
    Ok(param)
}
"#;
    let mut names = BTreeSet::new();
    tool_names::scan_tool_fns(source, &mut names);
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        vec!["actual_tool".to_string()]
    );
}

#[test]
fn scan_disarms_when_a_block_closes_before_the_function() {
    let source = r#"
#[tool(description = "orphaned attribute")]
fn helper() {
}
pub async fn not_a_tool() {}
"#;
    let mut names = BTreeSet::new();
    tool_names::scan_tool_fns(source, &mut names);
    assert!(names.is_empty(), "captured {names:?}");
}

#[test]
fn generated_entries_are_sorted_and_stable() {
    let names = BTreeSet::from([
        "zeta".to_string(),
        "alpha".to_string(),
        "middle".to_string(),
    ]);
    let entries = tool_names::entries(&names);
    assert_eq!(entries, "    \"alpha\",\n    \"middle\",\n    \"zeta\",\n");
}
