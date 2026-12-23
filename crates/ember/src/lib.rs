//! Offline inference for authorised Agent Seed recovery.
#![deny(unsafe_code)]

#[cfg(target_os = "macos")]
use accelerate_src as _;

mod decoder;
pub mod distill;
pub mod eg04;
pub mod eg05;
pub mod eg10;
pub mod generate;
pub mod history;
mod mixed;
pub mod pocket;
mod progressive;
pub use progressive::{Progressive, PREFIX_BYTES};
mod quant;
mod weights;
pub use quant::pack;

use anyhow::{ensure, Result};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use usxf_core::{agent_seed::ReplayPair, compute_sha256};

type Matrix = ndarray::Array2<f32>;
const WIDTH: usize = 896;
const VOCAB: usize = 151936;
const LIMIT: usize = 2048;

/// Profile for the fixed Qwen2.5-0.5B-Instruct weights and greedy CPU decoder.
pub fn profile() -> String {
    Precision::F32.profile()
}

/// Precision is part of the issuer-authorised replay contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    F32,
    Int8,
    Mixed,
}

impl Precision {
    /// For newly issued, independently checked recovery requests. Never
    /// substitute this for an existing seed's signed profile.
    pub fn preferred_recovery() -> Self {
        if cfg!(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64")
        )) {
            Self::Mixed
        } else {
            Self::F32
        }
    }

    pub fn profile(self) -> String {
        let (mode, pin) = match self {
            Self::F32 => ("f32", weights::PIN),
            Self::Mixed => ("bf16-f32-v1", weights::PIN),
            Self::Int8 => ("eq8-v1", quant::PIN),
        };
        compute_sha256(
            format!("permeant-ember/v1/qwen2.5-0.5b-instruct/{mode}/greedy/2048/{pin}").as_bytes(),
        )
    }

    pub fn preflight(self, pair: &ReplayPair, now: u64, count: usize) -> Result<()> {
        verified_input(pair, now, count, self).map(|_| ())
    }
}

/// Immutable weights. Each call allocates its own bounded causal cache.
pub struct Ember(weights::Weights, Precision, Option<rayon::ThreadPool>);

/// Private, single-use mixed-precision prefill. No logits, tokens or write rights.
pub struct Prefill {
    ids: Vec<u32>,
    cache: decoder::Cache,
    state: Matrix,
    start: Instant,
}

/// Private output, not a certificate or a write capability.
pub struct Continuation {
    pub tokens: Vec<u32>,
    /// Time from start of prefill, excluding file loading and seed checks.
    pub first_token: Duration,
    /// Monotonic timestamp, including all verification before inference.
    pub first_token_at: Instant,
}

/// Authenticate before loading weights. The controller is responsible for
/// supplying independent expectations and a trustworthy Unix clock.
pub fn preflight(pair: &ReplayPair, now: u64, count: usize) -> Result<()> {
    Precision::F32.preflight(pair, now, count)
}

fn verified_input(
    pair: &ReplayPair,
    now: u64,
    count: usize,
    precision: Precision,
) -> Result<Vec<u32>> {
    let seed = pair.verify(now)?;
    ensure!(
        seed.boundary.profile == precision.profile(),
        "unsupported Ember profile"
    );
    validate(&seed.tokens, count)?;
    Ok(seed.tokens)
}

impl Ember {
    /// Load only the locally provisioned, pinned BF16 safetensors file.
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_as(path, Precision::F32)
    }

    /// Load the pinned file for the requested mode. No implicit fallback.
    pub fn load_as(path: &Path, precision: Precision) -> Result<Self> {
        let w = match precision {
            Precision::F32 => weights::Weights::load(path)?,
            Precision::Mixed => weights::Weights::mixed(path)?,
            Precision::Int8 => quant::load(path)?,
        };
        let pool = if precision == Precision::Mixed {
            Some(rayon::ThreadPoolBuilder::new().num_threads(4).build()?)
        } else {
            None
        };
        Ok(Self(w, precision, pool))
    }

    /// Private continuation. The caller owns the independent replay authority.
    /// No tool calls, external writes or activation occur here.
    pub fn resume(&self, pair: &ReplayPair, now: u64, count: usize) -> Result<Continuation> {
        let ids = verified_input(pair, now, count, self.1)?;
        self.greedy(&ids, count)
    }

    /// Prepare a signed history without selecting any continuation token.
    pub fn prepare(&self, pair: &ReplayPair, now: u64) -> Result<Prefill> {
        ensure!(self.1 == Precision::Mixed, "expected mixed precision");
        let ids = verified_input(pair, now, 1, self.1)?;
        let pool = self
            .2
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing mixed pool"))?;
        pool.install(|| {
            let start = Instant::now();
            let mut cache = decoder::Cache::new(&self.0, LIMIT);
            let mut state = Matrix::zeros((0, 0));
            for chunk in ids.chunks(MIXED_BATCH) {
                state = cache.forward(&self.0, chunk);
            }
            Ok(Prefill {
                ids,
                cache,
                state,
                start,
            })
        })
    }

    /// Reauthenticate after authorisation. Never reuse a different history.
    pub fn resume_prepared(
        &self,
        pair: &ReplayPair,
        now: u64,
        count: usize,
        ready: Prefill,
    ) -> Result<Continuation> {
        ensure!(self.1 == Precision::Mixed, "expected mixed precision");
        let ids = verified_input(pair, now, count, self.1)?;
        ensure!(ids == ready.ids, "prepared history changed");
        let pool = self
            .2
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing mixed pool"))?;
        pool.install(|| Self::complete(&self.0, ready.cache, ready.state, ready.start, count, None))
    }

    /// Fixed-length token inference. Does not authenticate seeds or issue leases.
    pub fn greedy(&self, ids: &[u32], count: usize) -> Result<Continuation> {
        validate(ids, count)?;
        self.infer(ids, count, None)
    }

    fn infer(&self, ids: &[u32], count: usize, expected: Option<u32>) -> Result<Continuation> {
        if let Some(pool) = &self.2 {
            pool.install(|| self.decode(ids, count, expected))
        } else {
            self.decode(ids, count, expected)
        }
    }

    /// Abort before further decoding if the first token differs from the witness.
    pub fn resume_checked(
        &self,
        pair: &ReplayPair,
        now: u64,
        count: usize,
        expected: u32,
    ) -> Result<Continuation> {
        let ids = verified_input(pair, now, count, self.1)?;
        self.infer(&ids, count, Some(expected))
    }

    fn decode(&self, ids: &[u32], count: usize, expected: Option<u32>) -> Result<Continuation> {
        let batch = if self.1 == Precision::Mixed {
            MIXED_BATCH
        } else {
            256
        };
        Self::decode_weights(&self.0, batch, ids, count, expected)
    }

    fn decode_weights(
        weights: &weights::Weights,
        batch: usize,
        ids: &[u32],
        count: usize,
        expected: Option<u32>,
    ) -> Result<Continuation> {
        Self::decode_stream(weights, batch, ids, count, expected, |_| Ok(()))
    }

    /// Emit each selected token before advancing the causal cache. A sink
    /// failure aborts decoding. This does not grant permission to write.
    pub fn stream_greedy(
        &self,
        ids: &[u32],
        count: usize,
        mut emit: impl FnMut(u32) -> Result<()> + Send,
    ) -> Result<Continuation> {
        validate(ids, count)?;
        if let Some(pool) = &self.2 {
            pool.install(|| Self::decode_stream(&self.0, MIXED_BATCH, ids, count, None, &mut emit))
        } else {
            Self::decode_stream(&self.0, 256, ids, count, None, emit)
        }
    }

    fn decode_stream(
        weights: &weights::Weights,
        batch: usize,
        ids: &[u32],
        count: usize,
        expected: Option<u32>,
        emit: impl FnMut(u32) -> Result<()>,
    ) -> Result<Continuation> {
        let start = Instant::now();
        let mut cache = decoder::Cache::new(weights, ids.len() + count);
        let mut state = Matrix::zeros((0, 0));
        for chunk in ids.chunks(batch) {
            state = cache.forward(weights, chunk);
        }
        Self::complete_stream(weights, cache, state, start, count, expected, emit)
    }

    fn complete(
        weights: &weights::Weights,
        cache: decoder::Cache,
        state: Matrix,
        start: Instant,
        count: usize,
        expected: Option<u32>,
    ) -> Result<Continuation> {
        Self::complete_stream(weights, cache, state, start, count, expected, |_| Ok(()))
    }

    fn complete_stream(
        weights: &weights::Weights,
        mut cache: decoder::Cache,
        mut state: Matrix,
        start: Instant,
        count: usize,
        expected: Option<u32>,
        mut emit: impl FnMut(u32) -> Result<()>,
    ) -> Result<Continuation> {
        let mut first_token_at = start;
        let mut output = Vec::with_capacity(count);
        for step in 0..count {
            let logits = weights.embedding.project(&state);
            let mut best = 0;
            for (i, &score) in logits.iter().enumerate() {
                ensure!(score.is_finite(), "invalid Ember logits");
                if score > logits[[0, best]] {
                    best = i;
                }
            }
            output.push(best as u32);
            if step == 0 {
                ensure!(
                    expected.is_none_or(|id| id == best as u32),
                    "first token mismatch"
                );
                first_token_at = Instant::now();
            }
            emit(best as u32)?;
            if step + 1 < count {
                state = cache.forward(weights, &[best as u32]);
            }
        }
        Ok(Continuation {
            tokens: output,
            first_token: first_token_at.duration_since(start),
            first_token_at,
        })
    }
}

// Accelerate can prefill the full bounded context in one projection per
// layer, avoiding repeated BF16 expansion. Keep portable scratch tiles small.
const MIXED_BATCH: usize = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    2048
} else {
    512
};

#[test]
fn input_limits() {
    assert!(validate(&[1; 1920], 128).is_ok());
    assert!(validate(&[1; 1921], 128).is_err());
    assert!(validate(&[1], usize::MAX).is_err());
    assert!(validate(&[], 1).is_err());
    assert!(validate(&[VOCAB as u32], 1).is_err());
    assert!(validate(&[1], 0).is_err());
}

fn validate(ids: &[u32], count: usize) -> Result<()> {
    ensure!(
        (1..=128).contains(&count)
            && !ids.is_empty()
            && ids.len() <= LIMIT - count
            && ids.iter().all(|&id| (id as usize) < VOCAB),
        "invalid Ember context"
    );
    Ok(())
}
