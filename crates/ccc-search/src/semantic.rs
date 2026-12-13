//! Local, zero-API-key semantic retrieval (Step 7 T3, TIS §2.2 / SDD §8.7).
//!
//! Provides a `SemanticEmbedder` trait (extension point for optional ONNX /
//! `fastembed-rs` + `sqlite-vec` backends) and a deterministic offline
//! `LocalHashEmbedder` (256-dim L2-normalized identifier + char-trigram
//! feature hashing with cosine similarity) so semantic candidate retrieval
//! works locally with zero external network or model downloads.

use ccc_domain::blake3_hex;

/// Trait boundary for local embedding models (feature-hashed default; ONNX /
/// `fastembed-rs` can implement this behind an opt-in feature flag).
pub trait SemanticEmbedder: Send + Sync {
    fn model_id(&self) -> &'static str;
    fn embed(&self, text: &str) -> Vec<f32>;
}

/// Deterministic 256-dimensional feature-hashing embedder over normalized
/// identifier tokens and character trigrams (L2-normalized).
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalHashEmbedder;

pub const LOCAL_EMBED_DIM: usize = 256;

impl SemanticEmbedder for LocalHashEmbedder {
    fn model_id(&self) -> &'static str {
        "local-hash-trigram-256-v1"
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        let mut vec = vec![0.0f32; LOCAL_EMBED_DIM];
        let lower = text.to_ascii_lowercase();
        for token in lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| t.len() >= 2)
        {
            // Whole token feature (weight 2.0)
            add_hashed(&mut vec, token, 2.0);
            // Character trigrams for subword / typo / CamelCase recall (weight 1.0)
            let bytes = token.as_bytes();
            if bytes.len() >= 3 {
                for w in bytes.windows(3) {
                    if let Ok(tri) = std::str::from_utf8(w) {
                        add_hashed(&mut vec, tri, 1.0);
                    }
                }
            }
        }
        let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut vec {
                *v /= norm;
            }
        }
        vec
    }
}

fn add_hashed(vec: &mut [f32], feature: &str, weight: f32) {
    let h = blake3_hex(feature.as_bytes());
    let b = h.as_bytes();
    let bucket = ((b[0] as usize) ^ ((b[1] as usize) << 4)) % vec.len();
    let sign = if b[2].is_multiple_of(2) { 1.0 } else { -1.0 };
    vec[bucket] += sign * weight;
}

/// Cosine similarity in `[-1.0, 1.0]` between two L2-normalized vectors.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Ranks `(id, text)` items by cosine similarity to `query`, returning up to
/// `limit` `(id, score_millis)` pairs in deterministic order.
pub fn rank_semantic<'a, E: SemanticEmbedder>(
    embedder: &E,
    query: &str,
    docs: &[(&'a str, &'a str)],
    limit: usize,
) -> Vec<(&'a str, i64)> {
    let qv = embedder.embed(query);
    let mut scored: Vec<(&'a str, i64)> = docs
        .iter()
        .map(|&(id, text)| {
            let dv = embedder.embed(text);
            let sim = cosine_similarity(&qv, &dv);
            (id, (sim * 1000.0).round() as i64)
        })
        .filter(|&(_, s)| s > 0)
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    scored.truncate(limit);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_ranking_prefers_related_code_identifiers() {
        let embedder = LocalHashEmbedder;
        let docs = [
            (
                "doc_cfg",
                "read_config load_configuration parse_toml_settings",
            ),
            ("doc_net", "tcp_listener bind_socket http_router"),
            ("doc_git", "git_diff status_porcelain rev_parse_head"),
        ];
        let ranked = rank_semantic(&embedder, "configuration settings loader", &docs, 3);
        assert!(!ranked.is_empty());
        assert_eq!(ranked[0].0, "doc_cfg", "ranked: {ranked:?}");
        // Deterministic across runs.
        assert_eq!(
            ranked,
            rank_semantic(&embedder, "configuration settings loader", &docs, 3)
        );
    }
}
