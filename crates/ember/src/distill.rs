//! Evaluation only: four-layer student with a plan-position head.
//! No replay profile, side effects, or capability to grant write authority.
use crate::{
    decoder::{self, Cache},
    quant::Tensor,
    weights::{self, Weights},
    Matrix, WIDTH,
};
use anyhow::{ensure, Result};
use std::{path::Path, sync::Arc};

/// Independently recorded digest of the evaluated, fused BF16 checkpoint.
pub const PIN: &str = "sha256:174366bb943cebbeb8474b29c5a0fed726c36a208b87aab09e315325a53149e2";
const SIZE: u64 = 119_372_671;

/// IDs 0..7: check, draft, review, send, book, verify, archive, notify.
/// Status 0 is ready, 1 unknown, 2 stale. Inputs are synthetic, not leases.
#[derive(Clone, Copy)]
pub struct Checkpoint {
    pub plan: [u32; 4],
    pub completed: u32,
    pub status: u32,
}

impl Checkpoint {
    fn tokens(self) -> Result<[u32; 18]> {
        ensure!(
            self.completed <= 4 && self.status <= 2,
            "invalid cursor or status"
        );
        for (i, id) in self.plan.iter().enumerate() {
            ensure!(*id < 8 && !self.plan[..i].contains(id), "invalid plan");
        }
        let [a, b, c, d] = self.plan;
        Ok([
            18,
            19,
            a,
            b,
            c,
            d,
            20,
            21,
            19,
            22,
            13 + self.completed,
            20,
            23,
            19,
            10 + self.status,
            20,
            24,
            19,
        ])
    }

    /// Deterministic baseline for this bounded task; never use inference for authorization.
    pub fn reference(self) -> Result<u32> {
        self.tokens()?;
        Ok(if self.status != 0 {
            8
        } else {
            self.plan.get(self.completed as usize).copied().unwrap_or(9)
        })
    }
}

/// Pinned experimental classifier, not a language model replay engine.
pub struct Student {
    body: Weights,
    head: Tensor,
    pool: rayon::ThreadPool,
}

impl Student {
    /// Verify a private snapshot before accessing the fixed tensor layout.
    pub fn load(path: &Path) -> Result<Self> {
        let map = Arc::new(weights::snapshot(path, SIZE, PIN)?);
        let end = 8 + u64::from_le_bytes(map[..8].try_into()?) as usize;
        let header = serde_json::from_slice(&map[8..end])?;
        let mut read = Weights::reader(&header, &map, end as isize, Some(&map), |m| {
            Ok(Tensor::Dense(m))
        });
        let body = Weights {
            layers: Weights::layers(0..4, &mut read)?,
            embedding: read("model.embed_tokens.weight", 25, WIDTH)?,
            norm: read("model.norm.weight", 1, WIDTH)?.dense()?,
        };
        Ok(Self {
            body,
            head: read("head.weight", 6, 2 * WIDTH)?,
            pool: rayon::ThreadPoolBuilder::new().num_threads(4).build()?,
        })
    }

    /// Raw proposal: action ID, 8 (wait), or 9 (done). No effects.
    pub fn propose(&self, input: Checkpoint) -> Result<u32> {
        let ids = input.tokens()?;
        let logits = self.pool.install(|| {
            let x = Cache::embed(&self.body.embedding, &ids);
            let mut cache = Cache::new(&self.body, ids.len());
            let hidden = cache.apply(x, &self.body.layers, 0, 0, true);
            let selected = hidden.select(ndarray::Axis(0), &[10, 14]);
            let normalized = decoder::rms(&selected, &self.body.norm);
            let pair =
                Matrix::from_shape_fn((1, 2 * WIDTH), |(_, i)| normalized[[i / WIDTH, i % WIDTH]]);
            self.head.project(&pair)
        });
        ensure!(
            logits.iter().all(|x| x.is_finite()),
            "invalid student logits"
        );
        let mut best = 0;
        for i in 1..6 {
            if logits[[0, i]] > logits[[0, best]] {
                best = i;
            }
        }
        Ok(match best {
            4 => 8,
            5 => 9,
            i => input.plan[i],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_and_status_are_bounded() {
        let c = Checkpoint {
            plan: [1, 2, 3, 4],
            completed: 2,
            status: 0,
        };
        assert_eq!(c.reference().unwrap(), 3);
        assert_eq!(Checkpoint { completed: 4, ..c }.reference().unwrap(), 9);
        for status in [1, 2] {
            assert_eq!(Checkpoint { status, ..c }.reference().unwrap(), 8);
        }
        for invalid in [
            Checkpoint { completed: 5, ..c },
            Checkpoint { status: 3, ..c },
            Checkpoint {
                plan: [0, 0, 1, 2],
                ..c
            },
            Checkpoint {
                plan: [0, 1, 2, 8],
                ..c
            },
        ] {
            assert!(invalid.tokens().is_err());
        }
    }
}
