//! In-process EmbeddingGemma via ONNX Runtime (issue #62). Feature-gated:
//! `cargo test` on the workspace never builds this. The runtime dylib is a
//! *runtime* dependency located via `ORT_DYLIB_PATH` or the system library
//! path — with `load-dynamic` nothing is downloaded at build time either.
//!
//! Expected model dir layout (onnx-community/embeddinggemma-300m-ONNX style):
//!   <dir>/model.onnx + <dir>/tokenizer.json        (flat)
//!   <dir>/onnx/model.onnx + <dir>/tokenizer.json   (export layout)

use crate::embedder::{ChunkEmbedder, EmbedError, Result, SEMANTIC_DIMS};
use crate::prompts;
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::path::Path;
use std::sync::Mutex;
use tokenizers::Tokenizer;

/// EmbeddingGemma's context window; longer chunks are truncated.
const MAX_LEN: usize = 2048;

pub struct EmbeddingGemmaOnnx {
    /// `Session::run` needs `&mut self`; the mutex keeps the embedder Sync.
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    /// Declared input names, captured at load so `run` only feeds tensors the
    /// export actually asks for (exports differ on token_type/position ids).
    inputs: Vec<String>,
    /// Name of the sentence-embedding output when the export provides one
    /// (already pooled); `None` means token-level output needing mean pool.
    pooled_output: Option<String>,
    token_output: String,
}

impl EmbeddingGemmaOnnx {
    /// Load `<dir>/{onnx/,}model.onnx` + `<dir>/tokenizer.json`.
    /// `WeightsAbsent` when the files are not there — `open()` maps that to
    /// the fallback embedder.
    pub fn load(dir: &Path) -> Result<Self> {
        let model_path = [dir.join("model.onnx"), dir.join("onnx/model.onnx")]
            .into_iter()
            .find(|p| p.exists());
        let tok_path = dir.join("tokenizer.json");
        let (model_path, tok_path) = match (model_path, tok_path.exists()) {
            (Some(m), true) => (m, tok_path),
            (Some(_), false) => {
                return Err(EmbedError::Model(format!(
                    "model weights found in {} but tokenizer.json is missing",
                    dir.display()
                )));
            }
            (None, _) => return Err(EmbedError::WeightsAbsent(dir.display().to_string())),
        };
        let tokenizer = Tokenizer::from_file(&tok_path)
            .map_err(|e| EmbedError::Model(format!("tokenizer: {e}")))?;
        // Builder methods hand the builder back inside `Error<SessionBuilder>`
        // on failure; `?` converts to `Error<()>` via ort's From impl.
        let session = (|| -> ort::Result<Session> {
            let b = Session::builder()?.with_optimization_level(GraphOptimizationLevel::Level3)?;
            let mut b = b.with_intra_threads(threads())?;
            b.commit_from_file(&model_path)
        })()
        .map_err(|e| EmbedError::Model(format!("session: {e}")))?;

        let inputs = session
            .inputs()
            .iter()
            .map(|i| i.name().to_string())
            .collect();
        let outputs: Vec<String> = session
            .outputs()
            .iter()
            .map(|o| o.name().to_string())
            .collect();
        // Prefer a pooled sentence embedding; fall back to the token-level
        // output, which we mean-pool ourselves under the attention mask.
        let pooled_output = outputs
            .iter()
            .find(|n| n.to_lowercase().contains("sentence_embedding"))
            .cloned();
        let token_output = pooled_output
            .clone()
            .or_else(|| outputs.first().cloned())
            .ok_or_else(|| EmbedError::Model("model has no outputs".into()))?;

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            inputs,
            pooled_output,
            token_output,
        })
    }

    /// Encode the already-templated `text` and L2-normalise to 768-d.
    fn encode(&self, templated: &str) -> Result<Vec<f32>> {
        let enc = self
            .tokenizer
            .encode(templated, true)
            .map_err(|e| EmbedError::Model(format!("tokenize: {e}")))?;
        let mut ids: Vec<i64> = enc.get_ids().iter().map(|&i| i as i64).collect();
        let mut mask: Vec<i64> = enc.get_attention_mask().iter().map(|&i| i as i64).collect();
        ids.truncate(MAX_LEN);
        mask.truncate(MAX_LEN);
        let seq = ids.len();
        if seq == 0 {
            return Ok(vec![0.0; SEMANTIC_DIMS]);
        }
        let shape = vec![1i64, seq as i64];
        let token_type = vec![0i64; seq];
        let position_ids: Vec<i64> = (0..seq as i64).collect();

        let mut session = self
            .session
            .lock()
            .map_err(|_| EmbedError::Model("session poisoned".into()))?;
        let mut feed: Vec<(
            std::borrow::Cow<'_, str>,
            ort::session::SessionInputValue<'_>,
        )> = Vec::new();
        for name in &self.inputs {
            match name.as_str() {
                "input_ids" => feed.push((
                    name.as_str().into(),
                    Tensor::from_array((shape.clone(), ids.clone()))
                        .map_err(|e| EmbedError::Model(e.to_string()))?
                        .into(),
                )),
                "attention_mask" => feed.push((
                    name.as_str().into(),
                    Tensor::from_array((shape.clone(), mask.clone()))
                        .map_err(|e| EmbedError::Model(e.to_string()))?
                        .into(),
                )),
                "token_type_ids" => feed.push((
                    name.as_str().into(),
                    Tensor::from_array((shape.clone(), token_type.clone()))
                        .map_err(|e| EmbedError::Model(e.to_string()))?
                        .into(),
                )),
                "position_ids" => feed.push((
                    name.as_str().into(),
                    Tensor::from_array((shape.clone(), position_ids.clone()))
                        .map_err(|e| EmbedError::Model(e.to_string()))?
                        .into(),
                )),
                _ => {} // unknown declared inputs: leave to model defaults
            }
        }
        let outputs = session
            .run(feed)
            .map_err(|e| EmbedError::Model(format!("run: {e}")))?;

        let mut vec: Vec<f32> = if let Some(name) = &self.pooled_output {
            let (_shape, data) = outputs[name.as_str()]
                .try_extract_tensor::<f32>()
                .map_err(|e| EmbedError::Model(e.to_string()))?;
            data.to_vec()
        } else {
            // Token-level output: masked mean-pool over [1, seq, dim].
            let (shape, data) = outputs[self.token_output.as_str()]
                .try_extract_tensor::<f32>()
                .map_err(|e| EmbedError::Model(e.to_string()))?;
            let dims = *shape.last().unwrap_or(&0) as usize;
            if dims == 0 || data.len() < seq * dims {
                return Err(EmbedError::Model(format!(
                    "unexpected output shape {shape:?}"
                )));
            }
            let mut pooled = vec![0f32; dims];
            let mut denom = 0f32;
            for t in 0..seq {
                let w = mask[t] as f32;
                if w > 0.0 {
                    for d in 0..dims {
                        pooled[d] += w * data[t * dims + d];
                    }
                    denom += w;
                }
            }
            if denom > 0.0 {
                for v in &mut pooled {
                    *v /= denom;
                }
            }
            pooled
        };
        vec.truncate(SEMANTIC_DIMS);
        vec.resize(SEMANTIC_DIMS, 0.0);
        l2_normalise(&mut vec);
        Ok(vec)
    }
}

impl ChunkEmbedder for EmbeddingGemmaOnnx {
    fn name(&self) -> &str {
        "embeddinggemma-300m-onnx"
    }

    fn is_semantic(&self) -> bool {
        true
    }

    fn embed_document(&self, title: Option<&str>, text: &str) -> Result<Vec<f32>> {
        self.encode(&prompts::document_prompt(title, text))
    }

    fn embed_query(&self, query: &str) -> Result<Vec<f32>> {
        self.encode(&prompts::query_prompt(query))
    }
}

fn threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().min(4))
        .unwrap_or(1)
}

fn l2_normalise(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in v {
            *x /= n;
        }
    }
}
