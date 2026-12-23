//! Experimental EPQ4 resident models. No exact-replay or activation API.
use crate::{
    decoder,
    quant::Tensor,
    weights::{self, Weights},
    Continuation, Matrix, VOCAB, WIDTH,
};
use anyhow::{ensure, Result};
use memmap2::Mmap;
use rayon::prelude::*;
use std::{
    io::{BufWriter, Write},
    path::Path,
    sync::Arc,
};

const GROUP: usize = 64;
const BLOCK: usize = GROUP / 2 + 4;

/// Both layouts preserve the tokenizer and tied input/output vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Retain the first and last six transformer blocks, without retraining.
    Half,
    /// Retain all transformer blocks.
    Full,
}

impl Layout {
    /// Expected deterministic conversion of the pinned Qwen safetensors file.
    pub fn pin(self) -> &'static str {
        match self {
            Self::Half => "sha256:3a921b4a596849fa1c5e5c3ada5c942c89301a10edd079e66f61b8dab0453349",
            Self::Full => "sha256:fe832e245c7f43e13bf76c71adc45b29a9943ecbc094c7106ced64fa60a5121a",
        }
    }
    fn header(self) -> &'static [u8; 6] {
        match self {
            Self::Half => b"EPQ4\x01\x0c",
            Self::Full => b"EPQ4\x01\x18",
        }
    }

    fn size(self) -> u64 {
        let depth = usize::from(self.header()[5]);
        let matrices = WIDTH * (VOCAB + depth * (2 * WIDTH + 256 + 3 * 4864));
        let vectors = WIDTH + depth * (3 * WIDTH + 256);
        (6 + matrices / GROUP * BLOCK + vectors * 4) as u64
    }

    fn build(
        self,
        mut tensor: impl FnMut(&str, usize, usize) -> Result<Tensor>,
    ) -> Result<Weights> {
        if self == Self::Full {
            return Weights::build(tensor);
        }
        let mut layers = Weights::layers(0..6, &mut tensor)?;
        layers.extend(Weights::layers(18..24, &mut tensor)?);
        Ok(Weights {
            layers,
            embedding: tensor("model.embed_tokens.weight", VOCAB, WIDTH)?,
            norm: tensor("model.norm.weight", 1, WIDTH)?.dense()?,
        })
    }
}

// Paired half-blocks allow independent low/high nibble expansion.
fn encode(group: &[f32]) -> [u8; BLOCK] {
    let peak = group.iter().fold(0f32, |p, v| p.max(v.abs()));
    let scale = if peak == 0.0 { 1.0 } else { peak / 7.0 };
    let code = |v: f32| ((v / scale).round().clamp(-7., 7.) + 8.) as u8;
    let mut out = [0; BLOCK];
    out[..4].copy_from_slice(&scale.to_le_bytes());
    for i in 0..32 {
        out[4 + i] = code(group[i]) | (code(group[i + 32]) << 4);
    }
    out
}

/// Convert only the pinned BF16 source. Never replace an existing file.
/// Record and approve the resulting SHA-256 independently before deployment.
pub fn pack(source: &Path, destination: &Path, layout: Layout) -> Result<()> {
    let map = weights::snapshot(source, weights::BYTES as u64, weights::PIN)?;
    let end = 8 + u64::from_le_bytes(map[..8].try_into()?) as usize;
    let header = serde_json::from_slice(&map[8..end])?;
    let mut tmp = tempfile::NamedTempFile::new_in(destination.parent().unwrap_or(Path::new(".")))?;
    {
        let mut out = BufWriter::new(tmp.as_file_mut());
        out.write_all(layout.header())?;
        layout.build(Weights::reader(
            &header,
            &map,
            end as isize,
            None,
            |matrix| {
                if matrix.nrows() == 1 {
                    for v in matrix {
                        out.write_all(&v.to_le_bytes())?;
                    }
                } else {
                    for group in matrix.as_slice().unwrap().as_chunks::<GROUP>().0 {
                        out.write_all(&encode(group))?;
                    }
                }
                Ok(Tensor::Dense(Matrix::zeros((0, 0))))
            },
        ))?;
        out.flush()?;
    }
    ensure!(
        tmp.as_file().metadata()?.len() == layout.size(),
        "wrong packed size"
    );
    tmp.persist_noclobber(destination)?;
    Ok(())
}

pub(crate) struct Four {
    map: Arc<Mmap>,
    start: usize,
    rows: usize,
    cols: usize,
}

fn expand_block(block: &[u8; BLOCK], dst: &mut [f32; GROUP]) {
    let scale = f32::from_le_bytes(block[..4].try_into().unwrap());
    for i in 0..32 {
        let byte = block[4 + i];
        dst[i] = ((byte & 15) as f32 - 8.) * scale;
        dst[32 + i] = ((byte >> 4) as f32 - 8.) * scale;
    }
}

impl Four {
    pub(crate) fn expand(&self, row: usize, dst: &mut [f32]) {
        let stride = self.cols / GROUP * BLOCK;
        let start = self.start + row * stride;
        for (block, output) in self.map[start..start + stride]
            .as_chunks::<BLOCK>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<GROUP>().0)
        {
            expand_block(block, output);
        }
    }

    pub(crate) fn project(&self, x: &Matrix) -> Matrix {
        if x.nrows() == 1 {
            let input = x.as_slice().unwrap();
            let mut result = Matrix::zeros((1, self.rows));
            result
                .as_slice_mut()
                .unwrap()
                .par_iter_mut()
                .enumerate()
                .for_each(|(i, v)| {
                    let mut row = [0f32; 4864];
                    self.expand(i, &mut row[..self.cols]);
                    *v = ndarray::ArrayView1::from(&row[..self.cols])
                        .dot(&ndarray::ArrayView1::from(input));
                });
            return result;
        }
        let mut w = Matrix::zeros((self.rows, self.cols));
        w.as_slice_mut()
            .unwrap()
            .par_chunks_mut(self.cols)
            .enumerate()
            .for_each(|(i, row)| self.expand(i, row));
        decoder::project(x, &w)
    }
}

/// A separate model, not a substitute for a signed BF16 replay profile.
pub struct Pocket(Weights, rayon::ThreadPool, String);

impl Pocket {
    /// Verify the compiled layout-specific pin before parsing any tensor.
    pub fn load(path: &Path, layout: Layout) -> Result<Self> {
        let pin = layout.pin();
        let map = Arc::new(weights::snapshot(path, layout.size(), pin)?);
        ensure!(map.starts_with(layout.header()), "wrong EPQ4 layout");
        let mut pos = layout.header().len();
        let w = layout.build(|_, rows, cols| {
            let start = pos;
            if rows == 1 {
                pos += cols * 4;
                let vector = map[start..pos]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes)
                    .collect();
                return Ok(Tensor::Dense(Matrix::from_shape_vec((1, cols), vector)?));
            }
            pos += rows * cols / GROUP * BLOCK;
            Ok(Tensor::Four(Four {
                map: map.clone(),
                start,
                rows,
                cols,
            }))
        })?;
        ensure!(pos == map.len(), "wrong EPQ4 size");
        let profile = usxf_core::compute_sha256(
            format!("permeant-ember/epq4/v1/{}/{pin}", w.layers.len()).as_bytes(),
        );
        Ok(Self(
            w,
            rayon::ThreadPoolBuilder::new().num_threads(4).build()?,
            profile,
        ))
    }

    pub fn profile(&self) -> &str {
        &self.2
    }

    /// Offline evaluation only. Outputs are unverified proposals, never write authority.
    pub fn greedy(&self, ids: &[u32], count: usize) -> Result<Continuation> {
        crate::validate(ids, count)?;
        self.1
            .install(|| crate::Ember::decode_weights(&self.0, 512, ids, count, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_nibbles_keep_half_block_order() {
        let input = std::array::from_fn::<_, GROUP, _>(|i| (i % 15) as f32 - 7.);
        let mut output = [0.; GROUP];
        expand_block(&encode(&input), &mut output);
        assert_eq!(input, output);
        expand_block(&encode(&[0.; GROUP]), &mut output);
        assert_eq!(output, [0.; GROUP]);
    }

    #[test]
    fn layouts_are_distinct_and_reject_short_files() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert_ne!(Layout::Half.pin(), Layout::Full.pin());
        assert_eq!(Layout::Half.size(), 177_359_366);
        assert_eq!(Layout::Full.size(), 278_139_398);
        for layout in [Layout::Half, Layout::Full] {
            assert!(Pocket::load(file.path(), layout).is_err());
        }
    }
}
