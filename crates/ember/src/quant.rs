//! EQ8 v1: fixed model order, dense F32 vectors, then for each matrix
//! one LE f32 scale per row followed by contiguous signed byte rows.
use super::{weights::Weights, Matrix};
use anyhow::{ensure, Result};
use memmap2::Mmap;
use std::{
    io::{self, Write},
    path::Path,
    sync::Arc,
};

pub const PIN: &str = "sha256:3dad36a3f9f2f171c5fdfe0efc32d0925f49fe081e19e164d4ff2c77ffd1e2ef";
const SIZE: u64 = 496_071_685;
const MAGIC: &[u8] = b"EQ8v1";

pub enum Tensor {
    Four(super::pocket::Four),
    Dense(Matrix),
    Mixed(super::mixed::Bf16),
    Packed {
        map: Arc<Mmap>,
        start: usize,
        cols: usize,
        scales: Vec<f32>,
    },
}

fn quantize(row: &[f32], dst: &mut [u8]) -> f32 {
    let peak = row.iter().fold(0f32, |p, v| p.max(v.abs()));
    let scale = if peak == 0. { 1. } else { peak / 127. };
    for (d, x) in dst.iter_mut().zip(row) {
        *d = (x / scale).round() as i8 as u8;
    }
    scale
}

fn encode(m: &Matrix, out: &mut impl Write) -> Result<()> {
    if m.nrows() == 1 {
        for v in m {
            out.write_all(&v.to_le_bytes())?;
        }
    } else {
        let mut bytes = vec![0; m.len()];
        for (row, dst) in m.rows().into_iter().zip(bytes.chunks_exact_mut(m.ncols())) {
            out.write_all(&quantize(row.as_slice().unwrap(), dst).to_le_bytes())?;
        }
        out.write_all(&bytes)?;
    }
    Ok(())
}

/// Prepare a pinned INT8 file offline. Refuses to replace an existing file.
pub fn pack(source: &Path, destination: &Path) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(destination.parent().unwrap_or(Path::new(".")))?;
    {
        let mut out = io::BufWriter::new(tmp.as_file_mut());
        out.write_all(MAGIC)?;
        Weights::read(source, |m| {
            encode(&m, &mut out)?;
            // Skip retaining projection storage during conversion.
            Ok(Tensor::Dense(Matrix::zeros((0, 0))))
        })?;
        out.flush()?;
    }
    tmp.persist_noclobber(destination)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Weights> {
    let map = Arc::new(super::weights::snapshot(path, SIZE, PIN)?);
    ensure!(map.starts_with(MAGIC), "invalid EQ8 header");
    let mut pos = MAGIC.len();
    let weights = Weights::build(|_, rows, cols| {
        let n = if rows == 1 { cols } else { rows };
        let values = map[pos..pos + 4 * n]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        pos += 4 * n;
        if rows == 1 {
            return Ok(Tensor::Dense(Matrix::from_shape_vec((1, cols), values)?));
        }
        let start = pos;
        pos += rows * cols;
        Ok(Tensor::Packed {
            map: map.clone(),
            start,
            cols,
            scales: values,
        })
    })?;
    ensure!(pos == map.len(), "wrong EQ8 layout");
    Ok(weights)
}

impl Tensor {
    pub fn dense(self) -> Result<Matrix> {
        match self {
            Self::Dense(m) => Ok(m),
            _ => anyhow::bail!("expected vector"),
        }
    }

    pub fn embed(&self, id: usize, mut dst: ndarray::ArrayViewMut1<'_, f32>) {
        match self {
            Self::Four(w) => w.expand(id, dst.as_slice_mut().unwrap()),
            Self::Mixed(w) => w.embed(id, dst.as_slice_mut().unwrap()),
            Self::Dense(m) => dst.assign(&m.row(id)),
            Self::Packed {
                map,
                start,
                cols,
                scales,
            } => {
                let offset = start + id * cols;
                expand(
                    &map[offset..offset + cols],
                    scales[id],
                    dst.as_slice_mut().unwrap(),
                );
            }
        }
    }

    pub fn project(&self, x: &Matrix) -> Matrix {
        let (map, start, cols, scales) = match self {
            Self::Four(w) => return w.project(x),
            Self::Mixed(w) => return w.project(x),
            Self::Dense(w) => return super::decoder::project(x, w),
            Self::Packed {
                map,
                start,
                cols,
                scales,
            } => (map, start, cols, scales),
        };
        let data = &map[*start..start + cols * scales.len()];
        if x.nrows() == 1 {
            let mut input = vec![0; *cols];
            let factor = quantize(x.as_slice().unwrap(), &mut input);
            let mut y = Matrix::zeros((1, scales.len()));
            for ((v, row), scale) in y.iter_mut().zip(data.chunks_exact(*cols)).zip(scales) {
                *v = dot(row, &input) as f32 * factor * scale;
            }
            return y;
        }
        // Batched prefill uses BLAS with one temporary projection at a time.
        let mut w = Matrix::zeros((scales.len(), *cols));
        for ((row, dst), scale) in data
            .chunks_exact(*cols)
            .zip(w.as_slice_mut().unwrap().chunks_exact_mut(*cols))
            .zip(scales)
        {
            expand(row, *scale, dst);
        }
        super::decoder::project(x, &w)
    }
}

fn expand(src: &[u8], scale: f32, dst: &mut [f32]) {
    for (d, b) in dst.iter_mut().zip(src) {
        *d = *b as i8 as f32 * scale;
    }
}

#[allow(unsafe_code)]
fn dot(a: &[u8], b: &[u8]) -> i32 {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("dotprod") {
        // SAFETY: runtime feature detection guards the specialised kernel.
        return unsafe { neon_dot(a, b) };
    }
    scalar_dot(a, b)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "dotprod")]
fn neon_dot(a: &[u8], b: &[u8]) -> i32 {
    scalar_dot(a, b)
}
#[inline(always)]
fn scalar_dot(a: &[u8], b: &[u8]) -> i32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| x as i8 as i32 * y as i8 as i32)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_dot_handles_misalignment_tail_and_maximum_width() {
        let a: Vec<_> = (0..4865).map(|n| n as u8).collect();
        for n in [0, 1, 15, 16, 17, 127, 896, 4864] {
            let x = &a[1..1 + n];
            let y = &a[..n];
            assert_eq!(dot(x, y), scalar_dot(x, y));
        }
        assert_eq!(dot(&[129; 4864], &[127; 4864]), -127 * 127 * 4864);
    }

    #[test]
    fn packed_rows_round_trip_and_project() {
        let w = ndarray::array![[-127., 0., 127.], [0., 0., 0.], [1., 2., 3.]];
        let mut buf = Vec::new();
        encode(&w, &mut buf).unwrap();
        let mut map = memmap2::MmapMut::map_anon(buf.len()).unwrap();
        map.copy_from_slice(&buf);
        let scales = buf[..12]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        let packed = Tensor::Packed {
            map: Arc::new(map.make_read_only().unwrap()),
            start: 12,
            cols: 3,
            scales,
        };
        let mut batch = Matrix::zeros((3, 3));
        for i in 0..3 {
            packed.embed(i, batch.row_mut(i));
        }
        assert!((&batch - &w).iter().all(|e| e.abs() <= 1.5 / 127.));
        let y = packed.project(&batch);
        let z = packed.project(&ndarray::array![[-127., 0., 127.]]);
        assert!((&z.row(0) - &y.row(0)).iter().all(|e| e.abs() < 0.001));
        assert_eq!(z[[0, 0]], 32258.);
        assert_eq!(z[[0, 1]], 0.);
    }

    #[test]
    fn invalid_files_fail_without_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid");
        std::fs::File::create(&path).unwrap();
        let dst = dir.path().join("invalid.eq8");
        assert!(pack(&path, &dst).is_err());
        assert!(!dst.exists());
        assert!(load(&path).is_err());
        assert_ne!(crate::profile(), crate::Precision::Int8.profile());
    }
}
