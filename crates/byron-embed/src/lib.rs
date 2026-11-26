//! byron-embed: EmbeddingGemma embeddings for Byron (issue #62).
//!
//! The ONNX model is a *runtime* dependency, never a build or test one.
//! Model loading is gated behind the `onnx` cargo feature, and when it is
//! enabled the ONNX Runtime dylib is located at runtime (`ORT_DYLIB_PATH` or
//! the system library path) — nothing is downloaded to build or test.
//!
//! When weights are absent (or the feature is off), [`HashedTokenEmbedder`]
//! stands in: a deterministic hashed-token projection that is explicitly
//! *non-semantic* ([`ChunkEmbedder::is_semantic`] returns `false`) so callers
//! can never mistake it for a trained model.

mod embedder;
mod prompts;
pub mod queue;

#[cfg(feature = "onnx")]
pub mod onnx;

pub use embedder::{open, ChunkEmbedder, EmbedError, HashedTokenEmbedder, Result, SEMANTIC_DIMS};
pub use prompts::{document_prompt, query_prompt, DOCUMENT_PROMPT_TEMPLATE, QUERY_PROMPT_PREFIX};
pub use queue::{drain_pending, EmbedWorker};
