//! Defense-in-depth removal of `human-private` blocks.
//!
//! `co-composition` strips private blocks before extraction, but the graph
//! builder is also a write boundary: an extraction payload or a hand-assembled
//! build input must never be able to smuggle private text into
//! `graph.yaml` or `decisions.md`. These helpers sanitize AI-bound strings
//! only; existing human-authored graph content is never rewritten.

use serde_json::Value;

pub const PRIVATE_START: &str = "<!-- human-private -->";
pub const PRIVATE_END: &str = "<!-- /human-private -->";

/// Remove every `<!-- human-private --> … <!-- /human-private -->` block.
///
/// An unclosed block is treated as extending to the end of the input: failing
/// closed is safer than leaking the remainder of a malformed private region.
pub fn strip_private_blocks(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(PRIVATE_START) {
        result.push_str(&rest[..start]);
        let after_start = &rest[start + PRIVATE_START.len()..];
        match after_start.find(PRIVATE_END) {
            Some(end) => {
                rest = &after_start[end + PRIVATE_END.len()..];
            }
            None => {
                rest = "";
                break;
            }
        }
    }
    result.push_str(rest);
    result
}

/// Recursively sanitize every string in a JSON value.
pub fn strip_private_json(value: &mut Value) {
    match value {
        Value::String(text) => *text = strip_private_blocks(text),
        Value::Array(items) => {
            for item in items {
                strip_private_json(item);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                strip_private_json(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn removes_single_and_multiple_blocks() {
        assert_eq!(
            strip_private_blocks(
                "before <!-- human-private -->secret<!-- /human-private --> after"
            ),
            "before  after"
        );
        assert_eq!(
            strip_private_blocks(
                "a<!-- human-private -->one<!-- /human-private -->b<!-- human-private -->two<!-- /human-private -->c"
            ),
            "abc"
        );
    }

    #[test]
    fn unclosed_block_fails_closed() {
        assert_eq!(
            strip_private_blocks("visible <!-- human-private -->secret remainder"),
            "visible "
        );
    }

    #[test]
    fn plain_text_is_unchanged() {
        assert_eq!(strip_private_blocks("nothing private"), "nothing private");
    }

    #[test]
    fn json_strings_are_sanitized_recursively() {
        let mut value = json!({
            "summary": "ok <!-- human-private -->secret<!-- /human-private -->",
            "nested": ["<!-- human-private -->x<!-- /human-private -->y", {"k": "z"}]
        });
        strip_private_json(&mut value);
        assert_eq!(value["summary"], "ok ");
        assert_eq!(value["nested"][0], "y");
        assert_eq!(value["nested"][1]["k"], "z");
    }
}
