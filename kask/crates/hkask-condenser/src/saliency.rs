//! Saliency scoring — word-frequency computation, flanking ambient noise
//! gating, isolated-identifier detection, and diagnostic-line classification
//! shared across `algorithms` and `spillover`.

use std::collections::HashMap;

/// Minimum trimmed byte length for a zero-whitespace line to qualify as a dense
/// high-entropy noise candidate (base64 blobs, hex dumps, lockfile hashes).
const NOISE_MIN_LINE_BYTES: usize = 48;

/// Minimum trimmed byte length for a very-low-whitespace minified line (JS/CSS).
const NOISE_MIN_MINIFIED_BYTES: usize = 80;

/// Maximum whitespace fraction for a minified line (`>= NOISE_MIN_MINIFIED_BYTES`).
const NOISE_MAX_MINIFIED_WHITESPACE_RATIO: f64 = 0.02;

/// Minimum Shannon character entropy (bits/byte) for a dense noise candidate.
/// Covers hex dumps (~3.8–4.0 bpb), minified JS (~4.6–5.3 bpb), and base64
/// (~5.2–5.9 bpb) once paired with the length and whitespace guards.
const NOISE_MIN_ENTROPY_BPB: f64 = 3.75;

/// Half-width (in lines) of the flanking window used to distinguish sustained
/// high-entropy noise runs from isolated high-entropy tokens (UUIDs, SHAs).
const NOISE_FLANK_RADIUS: usize = 2;

/// Minimum number of dense high-entropy lines within the local flanking window
/// `[i - R ..= i + R]` required to classify line `i` as sustained ambient noise.
const NOISE_MIN_CLUSTER_LINES: usize = 3;

/// Compute normalized word frequencies for words with length > 2.
///
/// Returns a map of lowercase word → frequency (0.0–1.0). Empty map if no
/// qualifying words. This is the canonical implementation — `WordRankAlgorithm`
/// delegates here instead of maintaining a copy.
pub(crate) fn word_frequencies(words: &[&str]) -> HashMap<String, f64> {
    let mut freq: HashMap<String, usize> = HashMap::new();
    let mut total = 0usize;
    for word in words {
        let w = word.to_lowercase();
        if w.len() > 2 {
            *freq.entry(w).or_insert(0) += 1;
            total += 1;
        }
    }
    if total == 0 {
        return HashMap::new();
    }
    freq.into_iter()
        .map(|(k, v)| (k, v as f64 / total as f64))
        .collect()
}

/// Exact empirical Shannon entropy $H_0$ in bits per byte over `text`.
pub(crate) fn line_shannon_entropy_bpb(text: &str) -> f64 {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for &b in bytes {
        counts[b as usize] += 1;
    }
    let len = bytes.len() as f64;
    let mut entropy = 0.0;
    for &c in &counts {
        if c > 0 {
            let p = c as f64 / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

/// Whether a single line looks like a dense high-entropy blob (base64, hex
/// dump, minified JS/CSS) rather than normal prose or source code.
fn is_dense_high_entropy_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.len() < NOISE_MIN_LINE_BYTES {
        return false;
    }
    let ws = trimmed.bytes().filter(|b| b.is_ascii_whitespace()).count();
    let ws_ok = if ws == 0 {
        true
    } else {
        trimmed.len() >= NOISE_MIN_MINIFIED_BYTES
            && (ws as f64 / trimmed.len() as f64) < NOISE_MAX_MINIFIED_WHITESPACE_RATIO
    };
    if !ws_ok {
        return false;
    }
    line_shannon_entropy_bpb(trimmed) >= NOISE_MIN_ENTROPY_BPB
}

/// Strictly $O(L)$ prefix-sum flanking ambient noise mask over `lines`.
///
/// Marks a line as sustained ambient noise only when it is itself a dense
/// high-entropy line AND sits inside a local cluster of at least
/// `NOISE_MIN_CLUSTER_LINES` such lines within `±NOISE_FLANK_RADIUS`.
/// Isolated high-entropy lines (a standalone UUID, commit SHA, or BLAKE3
/// digest surrounded by normal text) return `false` and are preserved.
pub(crate) fn sustained_ambient_noise_mask(lines: &[&str]) -> Vec<bool> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }
    let dense: Vec<bool> = lines
        .iter()
        .map(|l| is_dense_high_entropy_line(l))
        .collect();
    let mut prefix = vec![0usize; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + usize::from(dense[i]);
    }
    let mut mask = vec![false; n];
    for i in 0..n {
        if !dense[i] {
            continue;
        }
        let lo = i.saturating_sub(NOISE_FLANK_RADIUS);
        let hi = (i + NOISE_FLANK_RADIUS + 1).min(n);
        if prefix[hi] - prefix[lo] >= NOISE_MIN_CLUSTER_LINES {
            mask[i] = true;
        }
    }
    mask
}

/// Whether `token` (after stripping common surrounding punctuation) is an
/// isolated UUID (`8-4-4-4-12` hex) or a 32–64 char hex digest (commit SHA,
/// BLAKE3 hash, MD5/SHA-256).
fn is_identifier_digest_token(raw: &str) -> bool {
    let tok = raw.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '`'
        )
    });
    // Strip optional `0x` or `sha256:` / `kask://spillover/` prefix.
    let tok = tok
        .strip_prefix("0x")
        .or_else(|| tok.strip_prefix("0X"))
        .or_else(|| tok.strip_prefix("sha256:"))
        .or_else(|| tok.strip_prefix("kask://spillover/"))
        .unwrap_or(tok);

    // UUID: 8-4-4-4-12 ASCII hex digits (36 chars)
    if tok.len() == 36 {
        let bytes = tok.as_bytes();
        let dashes_ok =
            bytes[8] == b'-' && bytes[13] == b'-' && bytes[18] == b'-' && bytes[23] == b'-';
        if dashes_ok
            && bytes
                .iter()
                .enumerate()
                .all(|(i, b)| matches!(i, 8 | 13 | 18 | 23) || b.is_ascii_hexdigit())
        {
            return true;
        }
    }

    // Hex digest: 32..=64 ASCII hex chars with at least one digit and one letter
    // (avoids matching plain repeated zeros or ordinary words).
    if (32..=64).contains(&tok.len()) && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
        let has_alpha = tok.bytes().any(|b| b.is_ascii_alphabetic());
        return has_digit && has_alpha;
    }

    false
}

/// Whether a non-noise line carries an isolated UUID or 32–64 char hex digest.
pub(crate) fn has_isolated_identifier_token(line: &str) -> bool {
    line.split_whitespace().any(is_identifier_digest_token)
}

/// Whether a line carries a high-severity diagnostic signal (`error`, `FAILED`,
/// `panicked`, `fatal`) that should be protected from silent elision.
pub(crate) fn is_diagnostic_signal_line(line: &str) -> bool {
    line.contains("error")
        || line.contains("Error")
        || line.contains("ERROR")
        || line.contains("FAILED")
        || line.contains("panicked at")
        || line.contains("PANIC")
        || line.contains("fatal:")
        || line.contains("FATAL")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_frequencies_filters_short_words() {
        let freq = word_frequencies(&["hello", "world", "ok", "a", "test"]);
        // "ok" (len 2) and "a" (len 1) should be filtered out
        assert_eq!(freq.len(), 3);
        assert!(freq.contains_key("hello"));
        assert!(freq.contains_key("world"));
        assert!(freq.contains_key("test"));
        assert!(!freq.contains_key("ok"));
    }

    #[test]
    fn word_frequencies_normalizes() {
        let freq = word_frequencies(&["hello", "hello", "world"]);
        assert_eq!(freq["hello"], 2.0 / 3.0);
        assert_eq!(freq["world"], 1.0 / 3.0);
    }

    #[test]
    fn word_frequencies_empty_returns_empty() {
        let freq = word_frequencies(&["a", "b", "ok"]);
        assert!(freq.is_empty());
    }

    #[test]
    fn flanking_noise_mask_sheds_sustained_base64_and_preserves_isolated_uuid() {
        let lines = vec![
            "Starting build verification for release artifact",
            "Artifact UUID: 550e8400-e29b-41d4-a716-446655440000",
            "9a7e4c1b8f20d635e1a4b9c7d2f083519a7e4c1b8f20d635e1a4b9c7d2f08351",
            "Normal log line explaining next stage",
            "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAABmJLR0QA/wD/AP+gvaeT",
            "AAAACXBIWXMAAAsTAAALEwEAmpwYAAAAB3RJTUUH5gMWEw0z4qG3ZQAAAB1pVFh0Q29t",
            "bWVudAAAAAAAQ3JlYXRlZCB3aXRoIEdJTVBkLmUHAAAD1ElEQVR42u2abWwbVRjH/8+5",
            "8+589855d2f2e2d2c2b2a292827262524232221202z1y1x1w1v1u1t1s1r1q1p1o1n1",
            "Build verification finished cleanly.",
        ];
        let mask = sustained_ambient_noise_mask(&lines);
        assert!(!mask[0], "normal text must not be masked");
        assert!(!mask[1], "isolated UUID line must not be masked");
        assert!(
            !mask[2],
            "isolated bare 64-char hex digest must not be masked"
        );
        assert!(!mask[3], "normal text must not be masked");
        assert!(mask[4], "sustained base64 block line 0 must be masked");
        assert!(mask[5], "sustained base64 block line 1 must be masked");
        assert!(mask[6], "sustained base64 block line 2 must be masked");
        assert!(mask[7], "sustained base64 block line 3 must be masked");
        assert!(!mask[8], "trailing normal text must not be masked");

        assert!(has_isolated_identifier_token(lines[1]));
        assert!(has_isolated_identifier_token(lines[2]));
        assert!(!has_isolated_identifier_token(lines[0]));
    }
}
