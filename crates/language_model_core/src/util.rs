use std::str::FromStr;

use crate::LanguageModelCompletionError;

/// Parses tool call arguments JSON, treating empty strings as empty objects.
///
/// Many LLM providers return empty strings for tool calls with no arguments.
/// This helper normalizes that behavior by converting empty strings to `{}`.
pub fn parse_tool_arguments(arguments: &str) -> Result<serde_json::Value, serde_json::Error> {
    if arguments.is_empty() {
        Ok(serde_json::Value::Object(Default::default()))
    } else {
        serde_json::Value::from_str(arguments)
    }
}

/// zed-kask: D36 — classify an accumulated tool-call argument string at a
/// drain point. An EOF-classified parse failure means the input ended
/// before the JSON was complete — a transport cut mid-tool-call — and the
/// caller must surface the returned `ToolCallTruncated` error, dispatch
/// nothing, and not end the turn cleanly. A syntax-classified failure is
/// complete-input model fault and keeps the per-call parse-error
/// recovery. Complete arguments (and empty arguments, which are
/// indistinguishable from a genuine no-argument call) return `None`.
/// Every provider mapper door (shared Chat-Completions, Anthropic, OpenAI
/// Responses, Copilot, Mistral, DeepSeek) classifies through this one
/// primitive so a cut is named identically regardless of the wire dialect.
pub fn tool_call_truncation_error(
    tool_name: &str,
    arguments: &str,
) -> Option<LanguageModelCompletionError> {
    let error = parse_tool_arguments(arguments).err()?;
    if !matches!(error.classify(), serde_json::error::Category::Eof) {
        return None;
    }
    Some(LanguageModelCompletionError::ToolCallTruncated {
        tool_name: tool_name.to_string(),
        json_parse_error: error.to_string(),
        raw_input_chars: arguments.len(),
    })
}

/// `partial_json_fixer::fix_json` converts a trailing `\` inside a string into `\\`
/// (a literal backslash). When used for incremental parsing (comparing successive
/// parses to extract deltas), this produces a spurious backslash character that
/// doesn't exist in the final text, corrupting the output.
///
/// This function strips any trailing incomplete escape sequence before fixing,
/// so each intermediate parse produces a true prefix of the final string value.
pub fn fix_streamed_json(partial_json: &str) -> String {
    let json = strip_trailing_incomplete_escape(partial_json);
    partial_json_fixer::fix_json(json)
}

fn strip_trailing_incomplete_escape(json: &str) -> &str {
    let trailing_backslashes = json
        .as_bytes()
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count();
    if trailing_backslashes % 2 == 1 {
        &json[..json.len() - 1]
    } else {
        json
    }
}

/// Parses a "prompt is too long: N tokens ..." or llama.cpp
/// "request (N tokens) exceeds the available context size ..." message and
/// extracts the prompt token count.
pub fn parse_prompt_too_long(message: &str) -> Option<u64> {
    if let Some(tokens) = message
        .strip_prefix("prompt is too long: ")
        .and_then(|rest| rest.split_once(" tokens"))
        .and_then(|(n, _)| n.parse().ok())
    {
        return Some(tokens);
    }
    if message.contains("exceed_context_size_error")
        || message.contains("exceeds the available context size")
    {
        if let Some((_, rest)) = message.split_once("request (")
            && let Some((n, _)) = rest.split_once(" tokens)")
            && let Ok(tokens) = n.trim().parse::<u64>()
        {
            return Some(tokens);
        }
    }
    None
}

/// Recognizes OpenAI-style, OpenRouter, and llama.cpp context window overflow
/// errors, which arrive either with a machine error code/type
/// (`context_length_exceeded`, `exceed_context_size_error`) or an upstream
/// prose message without a machine code.
pub fn is_context_window_exceeded_message(message: &str) -> bool {
    message.contains("context_length_exceeded")
        || message.contains("exceed_context_size_error")
        || message.contains("exceeds the context window")
        || message.contains("exceeds the available context size")
        // OpenRouter may forward only the upstream message, without its code.
        || (message.contains("maximum context length")
            && (message.contains("but the request requires")
                || message.contains("Requested token count exceeds")
                || message.contains("you requested")
                || message.contains("your messages resulted in")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fix_streamed_json_strips_incomplete_escape() {
        let fixed = fix_streamed_json(r#"{"text": "hello\"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "hello");
    }

    #[test]
    fn test_fix_streamed_json_preserves_complete_escape() {
        let fixed = fix_streamed_json(r#"{"text": "hello\\"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "hello\\");
    }

    #[test]
    fn test_fix_streamed_json_strips_escape_after_complete_escape() {
        let fixed = fix_streamed_json(r#"{"text": "hello\\\"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "hello\\");
    }

    #[test]
    fn test_fix_streamed_json_no_escape_at_end() {
        let fixed = fix_streamed_json(r#"{"text": "hello"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "hello");
    }

    #[test]
    fn test_fix_streamed_json_newline_escape_boundary() {
        let fixed = fix_streamed_json(r#"{"text": "line1\"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "line1");

        let fixed = fix_streamed_json(r#"{"text": "line1\nline2"#);
        let parsed: serde_json::Value = serde_json::from_str(&fixed).expect("valid json");
        assert_eq!(parsed["text"], "line1\nline2");
    }

    #[test]
    fn test_fix_streamed_json_incremental_delta_correctness() {
        let chunk1 = r#"{"replacement_text": "fn foo() {\"#;
        let fixed1 = fix_streamed_json(chunk1);
        let parsed1: serde_json::Value = serde_json::from_str(&fixed1).expect("valid json");
        let text1 = parsed1["replacement_text"].as_str().expect("string");
        assert_eq!(text1, "fn foo() {");

        let chunk2 = r#"{"replacement_text": "fn foo() {\n    return bar;\n}"}"#;
        let fixed2 = fix_streamed_json(chunk2);
        let parsed2: serde_json::Value = serde_json::from_str(&fixed2).expect("valid json");
        let text2 = parsed2["replacement_text"].as_str().expect("string");
        assert_eq!(text2, "fn foo() {\n    return bar;\n}");

        let delta = &text2[text1.len()..];
        assert_eq!(delta, "\n    return bar;\n}");
    }
}
