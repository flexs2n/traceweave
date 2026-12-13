//! Pluggable deterministic tokenizers for context compilation (Step 7 T2, TIS §9.5).
//!
//! Default remains `ApproximateCharsDiv4` (`approximate_chars_div4`) so existing
//! bundles and hashes stay byte-identical; callers can opt into code-aware
//! subword estimators (`cl100k`, `o200k`) that model modern LLM code tokenization
//! deterministically and offline.

use ccc_domain::CccError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenizerKind {
    #[default]
    ApproximateCharsDiv4,
    Cl100kCode,
    O200kCode,
}

impl TokenizerKind {
    pub fn parse(spec: &str) -> Result<Self, CccError> {
        match spec.trim().to_ascii_lowercase().as_str() {
            "approximate" | "approximate_chars_div4" | "chars_div4" => {
                Ok(Self::ApproximateCharsDiv4)
            }
            "cl100k" | "cl100k_base" | "cl100k_code_subword" => Ok(Self::Cl100kCode),
            "o200k" | "o200k_base" | "o200k_code_subword" => Ok(Self::O200kCode),
            other => Err(CccError::invalid_request(format!(
                "unknown tokenizer {other:?}; expected approximate|cl100k|o200k"
            ))),
        }
    }

    pub fn basis_label(self) -> &'static str {
        match self {
            Self::ApproximateCharsDiv4 => "approximate_chars_div4",
            Self::Cl100kCode => "cl100k_code_subword",
            Self::O200kCode => "o200k_code_subword",
        }
    }

    pub fn count_tokens(self, text: &str) -> u64 {
        match self {
            Self::ApproximateCharsDiv4 => {
                if text.is_empty() {
                    0
                } else {
                    ((text.len() as u64) / 4).max(1)
                }
            }
            Self::Cl100kCode => count_code_subwords(text, 4),
            Self::O200kCode => count_code_subwords(text, 5),
        }
    }
}

/// Deterministic offline code-aware subword estimator: splits alphanumeric runs,
/// punctuation/operator tokens, and newlines, chunking long identifiers.
fn count_code_subwords(text: &str, max_word_chunk: usize) -> u64 {
    if text.is_empty() {
        return 0;
    }
    let mut tokens: u64 = 0;
    let mut cur_word_len: usize = 0;
    let mut prev_punct = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            if prev_punct {
                prev_punct = false;
            }
            cur_word_len += 1;
        } else {
            if cur_word_len > 0 {
                tokens += cur_word_len.div_ceil(max_word_chunk) as u64;
                cur_word_len = 0;
            }
            if ch == '\n' {
                tokens += 1;
                prev_punct = false;
            } else if !ch.is_whitespace() {
                if !prev_punct {
                    tokens += 1;
                    prev_punct = true;
                }
            } else {
                prev_punct = false;
            }
        }
    }
    if cur_word_len > 0 {
        tokens += cur_word_len.div_ceil(max_word_chunk) as u64;
    }
    tokens.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approximate_matches_legacy_chars_div4() {
        assert_eq!(TokenizerKind::ApproximateCharsDiv4.count_tokens(""), 0);
        assert_eq!(TokenizerKind::ApproximateCharsDiv4.count_tokens("hi"), 1);
        assert_eq!(
            TokenizerKind::ApproximateCharsDiv4.count_tokens("12345678"),
            2
        );
    }

    #[test]
    fn code_subword_tokenizers_are_deterministic_and_o200k_more_compact() {
        let code = "pub fn select_within_budget(candidates: &[Candidate], budget_tokens: u64) -> Vec<Candidate> {\n    Vec::new()\n}\n";
        let c1 = TokenizerKind::Cl100kCode.count_tokens(code);
        let c2 = TokenizerKind::Cl100kCode.count_tokens(code);
        let o1 = TokenizerKind::O200kCode.count_tokens(code);
        assert_eq!(c1, c2);
        assert!(c1 >= o1 && o1 > 5);
    }
}
