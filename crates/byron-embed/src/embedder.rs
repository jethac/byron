//! The embedder contract and the deterministic non-semantic fallback.

use crate::prompts;
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

/// Embedding width produced by EmbeddingGemma and the fallback alike:
/// 768-d, stored f16; the coarse leg reads the first 256 (Matryoshka).
pub const SEMANTIC_DIMS: usize = byron_core::model::Embedding::DIMS;

#[derive(Debug, Error)]
pub enum EmbedError {
    /// Model files were not found at the given directory — this is the only
    /// error [`open`] swallows on the way to the fallback.
    #[error("no model weights at {0}")]
    WeightsAbsent(String),
    /// The `onnx` cargo feature was not compiled in but weights are present:
    /// falling back silently would hide a real misconfiguration.
    #[error("model weights present at {0} but this build lacks the `onnx` feature")]
    FeatureDisabled(String),
    #[error("model error: {0}")]
    Model(String),
    #[error("store error: {0}")]
    Store(#[from] byron_core::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, EmbedError>;

/// Anything that can turn text into a 768-d vector, query-side or
/// document-side. Implemented by the EmbeddingGemma ONNX runner (feature
/// `onnx`) and by [`HashedTokenEmbedder`].
pub trait ChunkEmbedder: Send + Sync {
    /// Stable identifier, e.g. `"embeddinggemma-300m-onnx"` — recorded with
    /// proposals/findings so a retrieval regression can be traced to a model.
    fn name(&self) -> &str;

    /// `true` only for a trained model. The fallback returns `false`: its
    /// vectors are a deterministic projection, useful for exercising the
    /// pipeline but carrying no learned semantics.
    fn is_semantic(&self) -> bool {
        false
    }

    /// Encode one text under the document (chunk) prompt template.
    /// `title` is the scene/chapter title when known.
    fn embed_document(&self, title: Option<&str>, text: &str) -> Result<Vec<f32>>;

    /// Encode one text under the query prompt template.
    fn embed_query(&self, query: &str) -> Result<Vec<f32>>;

    /// Batched document encoding; default loops over [`Self::embed_document`].
    fn embed_documents(&self, docs: &[(Option<String>, String)]) -> Result<Vec<Vec<f32>>> {
        docs.iter()
            .map(|(t, x)| self.embed_document(t.as_deref(), x))
            .collect()
    }
}

/// Deterministic hashed-token projection — the fallback embedder. Splits on
/// non-alphanumeric bytes, hashes unigrams and adjacent bigrams into a
/// 768-d sparse accumulator with sign, then L2-normalises. The trained
/// prompt templates are applied before hashing so the query/document
/// asymmetry the pipeline expects is preserved.
///
/// This is **not** a semantic model: identical vocabularies rank well and
/// paraphrases do not. Its contract is determinism, dimensions, and speed —
/// enough for tests, for development without weights, and for keeping the
/// queue/retrieval code paths live.
pub struct HashedTokenEmbedder {
    dims: usize,
}

impl Default for HashedTokenEmbedder {
    fn default() -> Self {
        Self {
            dims: SEMANTIC_DIMS,
        }
    }
}

impl HashedTokenEmbedder {
    pub fn new() -> Self {
        Self::default()
    }

    fn project(&self, text: &str) -> Vec<f32> {
        let mut acc = vec![0f32; self.dims];
        let tokens: Vec<String> = text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        for (i, tok) in tokens.iter().enumerate() {
            Self::accumulate(&mut acc, tok);
            if i > 0 {
                Self::accumulate(&mut acc, &(tokens[i - 1].clone() + " " + tok));
            }
        }
        let norm: f32 = acc.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut acc {
                *x /= norm;
            }
        }
        acc
    }

    /// Hash a feature to (index, sign) and accumulate. Two salted FNV-1a
    /// passes make index and sign independent.
    fn accumulate(acc: &mut [f32], feature: &str) {
        let mut h1 = 0xcbf2_9ce4_8422_2325u64;
        let mut h2 = 0x9e37_79b9_7f4a_7c15u64;
        for b in feature.as_bytes() {
            h1 = (h1 ^ *b as u64).wrapping_mul(0x1000_0000_01b3);
            h2 = (h2 ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let idx = (h1 % acc.len() as u64) as usize;
        let sign = if h2 & 1 == 1 { 1.0 } else { -1.0 };
        acc[idx] += sign;
    }
}

impl ChunkEmbedder for HashedTokenEmbedder {
    fn name(&self) -> &str {
        "hashed-token-projection"
    }

    fn embed_document(&self, title: Option<&str>, text: &str) -> Result<Vec<f32>> {
        Ok(self.project(&prompts::document_prompt(title, text)))
    }

    fn embed_query(&self, query: &str) -> Result<Vec<f32>> {
        Ok(self.project(&prompts::query_prompt(query)))
    }
}

/// Pick the embedder for this process. With the `onnx` feature compiled in,
/// weights at `model_dir` load as the in-process EmbeddingGemma runner;
/// absent weights fall back to the deterministic projection. Errors other
/// than "no weights here" (corrupt weights, missing tokenizer, feature off)
/// propagate — silently falling back would hide a real setup bug.
pub fn open(model_dir: Option<&Path>) -> Result<Arc<dyn ChunkEmbedder>> {
    #[cfg(feature = "onnx")]
    if let Some(dir) = model_dir {
        match crate::onnx::EmbeddingGemmaOnnx::load(dir) {
            Ok(m) => return Ok(Arc::new(m)),
            Err(EmbedError::WeightsAbsent(_)) => {}
            Err(e) => return Err(e),
        }
    }
    #[cfg(not(feature = "onnx"))]
    if let Some(dir) = model_dir {
        if dir.join("model.onnx").exists() || dir.join("onnx/model.onnx").exists() {
            return Err(EmbedError::FeatureDisabled(dir.display().to_string()));
        }
    }
    Ok(Arc::new(HashedTokenEmbedder::new()))
}
