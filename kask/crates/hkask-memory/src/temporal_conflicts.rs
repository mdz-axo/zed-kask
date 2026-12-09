//! Pure-Rust temporal interval overlap and sweep-line contradiction grouping.
//!
//! Grounded in Jensen & Snodgrass (1999), Allen's Interval Algebra (1983), and
//! SQL:2011 `WITHOUT OVERLAPS` (`kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md`
//! §§1–4).
//!
//! Separates **temporal succession** (two differing values for the same
//! `(entity, attribute)` over disjoint or touching half-open intervals `[a, b)`
//! and `[b, c)`, i.e. Allen's `meets`) from **simultaneous contradiction**
//! (differing canonical values whose validity spans overlap). Identical
//! canonical values (`value_hash`) over overlapping spans are corroboration,
//! never a conflict.

use std::collections::HashMap;

/// Half-open validity interval `[from, to)` in Unix seconds.
///
/// `None` denotes an unbounded endpoint (`-∞` on `from`, `+∞` on `to`), so
/// legacy uni-temporal `h_mem` rows without validity bounds map to
/// `ValiditySpan::UNBOUNDED` and remain 100% backward-compatible.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ValiditySpan {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl ValiditySpan {
    /// Unbounded interval `(-∞, +∞)` — overlaps every non-empty interval.
    pub const UNBOUNDED: Self = Self {
        from: None,
        to: None,
    };

    /// Returns `true` when `from >= to`, meaning the half-open interval is empty
    /// and never holds at any instant.
    pub fn is_empty(self) -> bool {
        matches!((self.from, self.to), (Some(f), Some(t)) if f >= t)
    }

    /// Intersection of two half-open intervals `[from, to)`.
    ///
    /// Returns `None` when either interval is empty or their intersection is
    /// empty (including Allen's `meets`: `[a, b)` and `[b, c)`).
    pub fn overlap(self, other: Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let from = match (self.from, other.from) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        let to = match (self.to, other.to) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        let span = Self { from, to };
        (!span.is_empty()).then_some(span)
    }

    /// Extract optional RFC 3339 `valid_from` / `valid_to` bounds from a JSON
    /// payload object. Omitted or unparseable fields leave that endpoint `None`
    /// (unbounded — fail-safe toward surfacing contradictions rather than
    /// silently hiding them).
    pub fn from_json_payload(value: &serde_json::Value) -> Self {
        let Some(obj) = value.as_object() else {
            return Self::UNBOUNDED;
        };
        let parse_ts = |key: &str| -> Option<i64> {
            let raw = obj.get(key)?.as_str()?.trim();
            if raw.is_empty() {
                return None;
            }
            chrono::DateTime::parse_from_rfc3339(raw)
                .ok()
                .map(|dt| dt.timestamp())
        };
        Self {
            from: parse_ts("valid_from"),
            to: parse_ts("valid_to"),
        }
    }
}

/// One fact participating in temporal contradiction detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedFact<'a> {
    pub id: &'a str,
    pub entity: &'a str,
    pub attribute: &'a str,
    /// Deterministic 32-byte BLAKE3 hash of the canonical comparable payload.
    pub value_hash: [u8; 32],
    pub span: ValiditySpan,
}

/// A connected component of mutually overlapping, conflicting facts for one
/// `(entity, attribute)` key.
///
/// Grouping connected components prevents $O(k^2)$ pairwise alert storms when
/// $k$ conflicting assertions overlap; `fact_ids` is sorted and deduplicated
/// for order-invariant output.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConflictGroup {
    pub entity: String,
    pub attribute: String,
    pub fact_ids: Vec<String>,
}

/// Compute a deterministic 32-byte BLAKE3 hash of a JSON value with sorted
/// object keys, suitable for `TimedFact::value_hash`.
pub fn canonical_json_hash(value: &serde_json::Value) -> [u8; 32] {
    let mut out = String::new();
    write_canonical_json(value, &mut out);
    *blake3::hash(out.as_bytes()).as_bytes()
}

fn write_canonical_json(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => out.push_str(&n.to_string()),
        serde_json::Value::String(s) => {
            // JSON-escape strings so `"1"` and `1` never collide.
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| s.clone()));
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| (*k).clone()));
                out.push(':');
                write_canonical_json(&map[*k], out);
            }
            out.push('}');
        }
    }
}

/// Detect all temporal contradiction groups across `facts` in $O(n \log n)$
/// time on non-overlapping timelines using sweep-line + path-compressed
/// Union-Find.
///
/// Rules:
/// - Empty intervals (`from >= to`) never clash with anything.
/// - Same `(entity, attribute)` with identical `value_hash` is corroboration,
///   not a contradiction.
/// - Touching half-open boundaries `[a, b)` and `[b, c)` are succession, not a
///   contradiction.
/// - Output is sorted deterministically and invariant to input ordering.
pub fn detect_temporal_clashes(facts: &[TimedFact<'_>]) -> Vec<ConflictGroup> {
    let mut by_key: HashMap<(&str, &str), Vec<&TimedFact<'_>>> = HashMap::new();
    for fact in facts {
        if fact.span.is_empty() {
            continue;
        }
        by_key
            .entry((fact.entity, fact.attribute))
            .or_default()
            .push(fact);
    }

    let mut out = Vec::new();
    for ((entity, attribute), mut group) in by_key {
        if group.len() < 2 {
            continue;
        }
        group.sort_unstable_by_key(|f| (f.span.from.unwrap_or(i64::MIN), f.id));

        let mut parent: Vec<usize> = (0..group.len()).collect();
        let mut clashed = vec![false; group.len()];
        let mut open: Vec<usize> = Vec::new();

        for i in 0..group.len() {
            let start = group[i].span.from.unwrap_or(i64::MIN);
            // Half-open [from, to): any open interval with to <= start has ended.
            open.retain(|&j| group[j].span.to.is_none_or(|to| to > start));
            for &j in &open {
                if group[i].value_hash != group[j].value_hash {
                    clashed[i] = true;
                    clashed[j] = true;
                    let (a, b) = (dsu_find(&mut parent, i), dsu_find(&mut parent, j));
                    parent[a] = b;
                }
            }
            open.push(i);
        }

        let mut blocks: HashMap<usize, Vec<String>> = HashMap::new();
        for i in 0..group.len() {
            if clashed[i] {
                let root = dsu_find(&mut parent, i);
                blocks
                    .entry(root)
                    .or_default()
                    .push(group[i].id.to_string());
            }
        }
        for mut fact_ids in blocks.into_values() {
            fact_ids.sort_unstable();
            fact_ids.dedup();
            out.push(ConflictGroup {
                entity: entity.to_string(),
                attribute: attribute.to_string(),
                fact_ids,
            });
        }
    }

    out.sort();
    out
}

fn dsu_find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    fn hash_val(v: &str) -> [u8; 32] {
        canonical_json_hash(&json!(v))
    }

    fn fact<'a>(
        id: &'a str,
        entity: &'a str,
        attr: &'a str,
        val: &str,
        from: Option<i64>,
        to: Option<i64>,
    ) -> TimedFact<'a> {
        TimedFact {
            id,
            entity,
            attribute: attr,
            value_hash: hash_val(val),
            span: ValiditySpan { from, to },
        }
    }

    #[test]
    fn allen_interval_overlap_semantics() {
        let a = ValiditySpan {
            from: Some(10),
            to: Some(20),
        };
        // before / after
        assert_eq!(
            a.overlap(ValiditySpan {
                from: Some(30),
                to: Some(40)
            }),
            None
        );
        // meets: [10, 20) and [20, 30) -> succession, not overlap
        assert_eq!(
            a.overlap(ValiditySpan {
                from: Some(20),
                to: Some(30)
            }),
            None
        );
        // overlaps: [10, 20) and [15, 25) -> [15, 20)
        assert_eq!(
            a.overlap(ValiditySpan {
                from: Some(15),
                to: Some(25)
            }),
            Some(ValiditySpan {
                from: Some(15),
                to: Some(20)
            })
        );
        // during / contains with unbounded ends
        assert_eq!(a.overlap(ValiditySpan::UNBOUNDED), Some(a));
        // empty / inverted intervals never overlap anything
        let empty = ValiditySpan {
            from: Some(15),
            to: Some(15),
        };
        let inverted = ValiditySpan {
            from: Some(20),
            to: Some(10),
        };
        assert_eq!(a.overlap(empty), None);
        assert_eq!(a.overlap(inverted), None);
        assert_eq!(ValiditySpan::UNBOUNDED.overlap(empty), None);
    }

    #[test]
    fn succession_is_not_a_contradiction_and_corroboration_is_silent() {
        let succession = [
            fact("f1", "org:acme", "ceo", "Alice", Some(100), Some(200)),
            fact("f2", "org:acme", "ceo", "Bob", Some(200), None),
        ];
        assert!(detect_temporal_clashes(&succession).is_empty());

        let corroboration = [
            fact("f1", "org:acme", "ceo", "Alice", Some(100), Some(250)),
            fact("f2", "org:acme", "ceo", "Alice", Some(150), Some(300)),
        ];
        assert!(detect_temporal_clashes(&corroboration).is_empty());
    }

    #[test]
    fn chained_overlap_groups_into_one_connected_component() {
        let facts = [
            fact("f1", "org:acme", "ceo", "Alice", Some(0), Some(100)),
            fact("f2", "org:acme", "ceo", "Bob", Some(50), Some(150)),
            fact("f3", "org:acme", "ceo", "Carol", Some(100), Some(200)),
            // Separate later clash
            fact("f4", "org:acme", "ceo", "Dave", Some(500), Some(600)),
            fact("f5", "org:acme", "ceo", "Eve", Some(550), Some(650)),
            // Non-overlapping middle fact
            fact("f6", "org:acme", "ceo", "Frank", Some(300), Some(400)),
        ];
        let groups = detect_temporal_clashes(&facts);
        assert_eq!(
            groups,
            vec![
                ConflictGroup {
                    entity: "org:acme".into(),
                    attribute: "ceo".into(),
                    fact_ids: vec!["f1".into(), "f2".into(), "f3".into()],
                },
                ConflictGroup {
                    entity: "org:acme".into(),
                    attribute: "ceo".into(),
                    fact_ids: vec!["f4".into(), "f5".into()],
                },
            ]
        );
    }

    #[test]
    fn from_json_payload_parses_rfc3339_and_defaults_to_unbounded() {
        let payload = json!({
            "value": "Alice",
            "valid_from": "2026-01-01T00:00:00Z",
            "valid_to": "2026-06-01T00:00:00Z"
        });
        let span = ValiditySpan::from_json_payload(&payload);
        assert_eq!(span.from, Some(1_767_225_600));
        assert_eq!(span.to, Some(1_780_272_000));
        assert_eq!(
            ValiditySpan::from_json_payload(&json!({"value": "Alice"})),
            ValiditySpan::UNBOUNDED
        );
    }

    /// Deterministic PRNG (xorshift64*) for reproducible differential testing.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn brute_force_clashes(facts: &[TimedFact<'_>]) -> Vec<ConflictGroup> {
        let mut by_key: HashMap<(&str, &str), Vec<&TimedFact<'_>>> = HashMap::new();
        for f in facts {
            if !f.span.is_empty() {
                by_key.entry((f.entity, f.attribute)).or_default().push(f);
            }
        }
        let mut out = Vec::new();
        for ((entity, attribute), group) in by_key {
            let n = group.len();
            let mut parent: Vec<usize> = (0..n).collect();
            let mut clashed = vec![false; n];
            for i in 0..n {
                for j in (i + 1)..n {
                    if group[i].value_hash != group[j].value_hash
                        && group[i].span.overlap(group[j].span).is_some()
                    {
                        clashed[i] = true;
                        clashed[j] = true;
                        let (a, b) = (dsu_find(&mut parent, i), dsu_find(&mut parent, j));
                        parent[a] = b;
                    }
                }
            }
            let mut blocks: HashMap<usize, Vec<String>> = HashMap::new();
            for i in 0..n {
                if clashed[i] {
                    let r = dsu_find(&mut parent, i);
                    blocks.entry(r).or_default().push(group[i].id.to_string());
                }
            }
            for mut fact_ids in blocks.into_values() {
                fact_ids.sort_unstable();
                fact_ids.dedup();
                out.push(ConflictGroup {
                    entity: entity.to_string(),
                    attribute: attribute.to_string(),
                    fact_ids,
                });
            }
        }
        out.sort();
        out
    }

    #[test]
    fn differential_agrees_with_brute_force_on_2000_random_graphs_and_shuffles() {
        let ids: Vec<String> = (0..16).map(|i| format!("f{i:02}")).collect();
        let vals: Vec<[u8; 32]> = (0..4).map(|i| hash_val(&format!("v{i}"))).collect();
        let mut rng = Rng(0x2026_1129_DEAD_BEEF);
        let mut total_groups = 0usize;

        for _ in 0..2000 {
            let n = rng.below(15) as usize;
            let mut facts = Vec::with_capacity(n);
            for i in 0..n {
                let bound = |rng: &mut Rng| {
                    if rng.below(4) == 0 {
                        None
                    } else {
                        Some(rng.below(7) as i64 * 10)
                    }
                };
                facts.push(TimedFact {
                    id: &ids[i],
                    entity: if rng.below(2) == 0 { "e1" } else { "e2" },
                    attribute: "attr",
                    value_hash: vals[rng.below(4) as usize],
                    span: ValiditySpan {
                        from: bound(&mut rng),
                        to: bound(&mut rng),
                    },
                });
            }
            let got = detect_temporal_clashes(&facts);
            let expected = brute_force_clashes(&facts);
            assert_eq!(got, expected, "mismatch on {facts:?}");
            total_groups += got.len();

            // Verify order invariance under random shuffle.
            let mut shuffled = facts.clone();
            for i in (1..shuffled.len()).rev() {
                let j = rng.below((i + 1) as u64) as usize;
                shuffled.swap(i, j);
            }
            assert_eq!(got, detect_temporal_clashes(&shuffled));
            let unique: HashSet<_> = got.iter().collect();
            assert_eq!(unique.len(), got.len());
        }
        assert!(
            total_groups > 500,
            "too few clashes sampled: {total_groups}"
        );
    }

    #[test]
    fn sweep_line_scales_linearithmically_on_10k_succession_timeline() {
        let n = 10_000usize;
        let ids: Vec<String> = (0..n).map(|i| format!("f{i:05}")).collect();
        let h0 = hash_val("a");
        let h1 = hash_val("b");
        let facts: Vec<TimedFact<'_>> = (0..n)
            .map(|i| TimedFact {
                id: &ids[i],
                entity: "entity:timeline",
                attribute: "status",
                value_hash: if i % 2 == 0 { h0 } else { h1 },
                span: ValiditySpan {
                    from: Some((i as i64) * 10),
                    to: Some(((i + 1) as i64) * 10),
                },
            })
            .collect();
        let start = std::time::Instant::now();
        let groups = detect_temporal_clashes(&facts);
        let elapsed = start.elapsed();
        assert!(groups.is_empty());
        // Generous debug-mode ceiling: even unoptimized, 10k succession facts
        // should complete well under 250ms (vs. 100M pairwise comparisons).
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "10k succession timeline took {elapsed:?}"
        );
    }
}
