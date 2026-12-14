//! Tokenization for source-code diff and deduplication utilities.

/// Classify a character into one of three token classes:
/// - 0: identifier (alphanumeric or `_`)
/// - 1: whitespace
/// - 2: punctuation (everything else, each character becomes its own token)
fn char_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

/// Tokenize text into identifier words, whitespace runs, and individual punctuation characters.
///
/// This splitting aligns with the syntactic atoms of source code so that the
/// LCS-based diff can produce fine-grained, meaningful change regions.
pub(crate) fn tokenize(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();

    while let Some((start, ch)) = chars.next() {
        let class = char_class(ch);
        if class == 2 {
            // Punctuation: each character is a separate token
            tokens.push(&text[start..start + ch.len_utf8()]);
        } else {
            // Identifier or whitespace: collect contiguous run of same class
            let mut end = start + ch.len_utf8();
            while let Some(&(_, next_ch)) = chars.peek() {
                if char_class(next_ch) == class {
                    end += next_ch.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(&text[start..end]);
        }
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tokenize() {
        let tokens = tokenize("hello world");
        assert_eq!(tokens, vec!["hello", " ", "world"]);

        let tokens = tokenize("  multiple   spaces  ");
        assert_eq!(tokens, vec!["  ", "multiple", "   ", "spaces", "  "]);

        let tokens = tokenize("self.name");
        assert_eq!(tokens, vec!["self", ".", "name"]);

        let tokens = tokenize("foo(bar, baz)");
        assert_eq!(tokens, vec!["foo", "(", "bar", ",", " ", "baz", ")"]);

        let tokens = tokenize("hello_world");
        assert_eq!(tokens, vec!["hello_world"]);

        let tokens = tokenize("fn();");
        assert_eq!(tokens, vec!["fn", "(", ")", ";"]);

        let tokens = tokenize("foo_bar123 + baz");
        assert_eq!(tokens, vec!["foo_bar123", " ", "+", " ", "baz"]);

        let tokens = tokenize("print(\"hello\")");
        assert_eq!(tokens, vec!["print", "(", "\"", "hello", "\"", ")"]);
    }
}
