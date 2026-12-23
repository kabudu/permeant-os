use super::{quant::Tensor, Matrix, VOCAB, WIDTH};
use anyhow::{ensure, Context, Result};
use memmap2::Mmap;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io;
use std::sync::Arc;
use std::{fs::File, io::Read, path::Path};

// Use the hardware-dispatched backend for large model files in every mode.
pub(super) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut pin = String::from("sha256:");
    for byte in Sha256::digest(bytes) {
        write!(pin, "{byte:02x}").unwrap();
    }
    pin
}

pub const PIN: &str = "sha256:fdf756fa7fcbe7404d5c60e26bff1a0c8b8aa1f72ced49e7dd0210fe288fb7fe";
pub(super) const BYTES: usize = 988_097_824;

#[allow(unsafe_code)]
pub fn snapshot(path: &Path, size: u64, pin: &str) -> Result<Mmap> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() == size,
        "unexpected weight file"
    );
    let mut private = tempfile::tempfile()?;
    ensure!(
        io::copy(&mut file.take(size), &mut private)? == size,
        "short weight file"
    );

    // SAFETY: only this function owns the unnamed backing file, no handles
    // escape and we never write or resize it after mapping. The supplied
    // path can be replaced or truncated without changing the mapped bytes.
    let map = unsafe { Mmap::map(&private)? };
    ensure!(digest(&map) == pin, "untrusted model weights");
    Ok(map)
}

pub struct Layer {
    pub input: Matrix,
    pub post: Matrix,
    pub q: Tensor,
    pub k: Tensor,
    pub v: Tensor,
    pub qb: Matrix,
    pub kb: Matrix,
    pub vb: Matrix,
    pub out: Tensor,
    pub gate: Tensor,
    pub up: Tensor,
    pub down: Tensor,
}

pub struct Weights {
    pub embedding: Tensor,
    pub norm: Matrix,
    pub layers: Vec<Layer>,
}

impl Weights {
    pub fn load(path: &Path) -> Result<Self> {
        Self::read(path, |m| Ok(Tensor::Dense(m)))
    }

    pub fn read(path: &Path, visit: impl FnMut(Matrix) -> Result<Tensor>) -> Result<Self> {
        let file = File::open(path).context("open Ember weights")?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() == BYTES as u64,
            "unexpected weight file"
        );
        let mut bytes = vec![0; BYTES];
        file.take(BYTES as u64).read_exact(&mut bytes)?;
        // Parse the same bytes we checked. No remote code, mmap race or dynamic config.
        ensure!(digest(&bytes) == PIN, "untrusted Ember weights");
        Self::parse(&bytes, visit, None)
    }

    pub fn mixed(path: &Path) -> Result<Self> {
        let map = Arc::new(snapshot(path, BYTES as u64, PIN)?);
        Self::parse(&map, |m| Ok(Tensor::Dense(m)), Some(&map))
    }

    fn parse(
        bytes: &[u8],
        mut visit: impl FnMut(Matrix) -> Result<Tensor>,
        mapped: Option<&Arc<Mmap>>,
    ) -> Result<Self> {
        let end = 8 + u64::from_le_bytes(bytes[..8].try_into()?) as usize;
        let header: Value = serde_json::from_slice(&bytes[8..end])?;
        Self::build(Self::reader(
            &header,
            bytes,
            end as isize,
            mapped,
            &mut visit,
        ))
    }

    pub fn reader<'a>(
        header: &'a Value,
        data: &'a [u8],
        base: isize,
        mapped: Option<&'a Arc<Mmap>>,
        mut visit: impl FnMut(Matrix) -> Result<Tensor> + 'a,
    ) -> impl FnMut(&str, usize, usize) -> Result<Tensor> + 'a {
        move |name: &str, rows, cols| {
            let t = &header[name];
            let [lo, hi]: [usize; 2] = serde_json::from_value(t["data_offsets"].clone())?;
            let shape = if rows == 1 {
                vec![cols]
            } else {
                vec![rows, cols]
            };
            ensure!(
                t["dtype"] == "BF16" && t["shape"] == serde_json::json!(shape),
                "wrong tensor geometry"
            );
            let start = lo.checked_add_signed(base).context("invalid start")?;
            let end = hi.checked_add_signed(base).context("invalid end")?;
            let raw = data.get(start..end).context("invalid tensor offsets")?;
            ensure!(raw.len() == rows * cols * 2, "wrong tensor length");
            if let Some(map) = mapped.filter(|_| rows > 1) {
                return Ok(Tensor::Mixed(super::mixed::Bf16 {
                    map: map.clone(),
                    start,
                    rows,
                    cols,
                }));
            }
            let values = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| f32::from_le_bytes([0, 0, p[0], p[1]]))
                .collect();
            visit(Matrix::from_shape_vec((rows, cols), values)?)
        }
    }

    pub fn build(mut tensor: impl FnMut(&str, usize, usize) -> Result<Tensor>) -> Result<Self> {
        let layers = Self::layers(0..24, &mut tensor)?;
        Ok(Self {
            embedding: tensor("model.embed_tokens.weight", VOCAB, WIDTH)?,
            norm: tensor("model.norm.weight", 1, WIDTH)?.dense()?,
            layers,
        })
    }

    pub fn layers(
        indices: std::ops::Range<usize>,
        mut tensor: impl FnMut(&str, usize, usize) -> Result<Tensor>,
    ) -> Result<Vec<Layer>> {
        let mut layers = Vec::with_capacity(indices.len());
        for index in indices {
            let mut get = |name: &str, r, c| tensor(&format!("model.layers.{index}.{name}"), r, c);
            layers.push(Layer {
                input: get("input_layernorm.weight", 1, WIDTH)?.dense()?,
                post: get("post_attention_layernorm.weight", 1, WIDTH)?.dense()?,
                q: get("self_attn.q_proj.weight", WIDTH, WIDTH)?,
                k: get("self_attn.k_proj.weight", 128, WIDTH)?,
                v: get("self_attn.v_proj.weight", 128, WIDTH)?,
                qb: get("self_attn.q_proj.bias", 1, WIDTH)?.dense()?,
                kb: get("self_attn.k_proj.bias", 1, 128)?.dense()?,
                vb: get("self_attn.v_proj.bias", 1, 128)?.dense()?,
                out: get("self_attn.o_proj.weight", WIDTH, WIDTH)?,
                gate: get("mlp.gate_proj.weight", 4864, WIDTH)?,
                up: get("mlp.up_proj.weight", 4864, WIDTH)?,
                down: get("mlp.down_proj.weight", WIDTH, 4864)?,
            });
        }
        Ok(layers)
    }
}
