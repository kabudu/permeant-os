//! BF16 weights with F32 activations and accumulation.
use crate::{decoder, Matrix};
use memmap2::Mmap;
use rayon::prelude::*;
use std::sync::Arc;

pub struct Bf16 {
    pub map: Arc<Mmap>,
    pub start: usize,
    pub rows: usize,
    pub cols: usize,
}

#[inline]
fn widen(b: [u8; 2]) -> f32 {
    f32::from_le_bytes([0, 0, b[0], b[1]])
}

// Independent lanes keep the reduction vectorisable without fast-math.
// All supported projections have widths divisible by 16.
fn dot(w: &[u8], x: &[f32]) -> f32 {
    let (ws, tail) = w.as_chunks::<32>();
    let (xs, rest) = x.as_chunks::<16>();
    let acc = lanes(ws, xs);
    let mut sum = acc.into_iter().sum::<f32>();
    for (&b, v) in tail.as_chunks::<2>().0.iter().zip(rest) {
        sum += widen(b) * v;
    }
    sum
}

#[cfg(any(
    test,
    not(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))
))]
fn portable(ws: &[[u8; 32]], xs: &[[f32; 16]]) -> [f32; 16] {
    let mut acc = [0f32; 16];
    for (row, values) in ws.iter().zip(xs) {
        for i in 0..16 {
            acc[i] += widen([row[2 * i], row[2 * i + 1]]) * values[i];
        }
    }
    acc
}

#[cfg(not(any(
    target_arch = "x86_64",
    all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    )
)))]
use portable as lanes;

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_code)]
fn lanes(ws: &[[u8; 32]], xs: &[[f32; 16]]) -> [f32; 16] {
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: the running processor and OS support AVX2.
        unsafe { avx2_lanes(ws, xs) }
    } else {
        portable(ws, xs)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(unsafe_code)]
unsafe fn avx2_lanes(ws: &[[u8; 32]], xs: &[[f32; 16]]) -> [f32; 16] {
    use std::arch::x86_64::*;
    let mut acc = [_mm256_setzero_ps(); 2];
    let mut result = [0.; 16];
    // SAFETY: the two unaligned loads per array cover disjoint halves of
    // each fixed-size row. Stores cover exactly the 16 result elements.
    unsafe {
        for (row, x) in ws.iter().zip(xs) {
            for (i, a) in acc.iter_mut().enumerate() {
                let raw = _mm_loadu_si128(row.as_ptr().add(i * 16).cast());
                let w = _mm256_castsi256_ps(_mm256_slli_epi32::<16>(_mm256_cvtepu16_epi32(raw)));
                let v = _mm256_loadu_ps(x.as_ptr().add(i * 8));
                *a = _mm256_add_ps(*a, _mm256_mul_ps(w, v));
            }
        }
        for (i, a) in acc.into_iter().enumerate() {
            _mm256_storeu_ps(result.as_mut_ptr().add(i * 8), a);
        }
    }
    result
}

// LLVM scalarised the byte-wise BF16 loop on arm64. Preserve the portable
// lane order (including separate multiply/add) for deterministic reduction.
#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
#[allow(unsafe_code)]
fn lanes(ws: &[[u8; 32]], xs: &[[f32; 16]]) -> [f32; 16] {
    use std::arch::aarch64::*;
    let mut out = [0.; 16];
    // SAFETY: NEON is enabled at compile time. Each 32-byte row has four
    // disjoint 8-byte blocks; vld1_u8 permits unaligned input. The matching
    // input and output blocks each contain four valid aligned f32s.
    unsafe {
        let mut acc = [vdupq_n_f32(0.); 4];
        for (row, values) in ws.iter().zip(xs) {
            for (i, v) in acc.iter_mut().enumerate() {
                let bits = vreinterpret_u16_u8(vld1_u8(row.as_ptr().add(8 * i)));
                let w = vreinterpretq_f32_u32(vshlq_n_u32::<16>(vmovl_u16(bits)));
                *v = vaddq_f32(*v, vmulq_f32(w, vld1q_f32(values.as_ptr().add(4 * i))));
            }
        }
        for (i, v) in acc.into_iter().enumerate() {
            vst1q_f32(out.as_mut_ptr().add(4 * i), v);
        }
    }
    out
}

impl Bf16 {
    fn bytes(&self) -> &[u8] {
        &self.map[self.start..self.start + 2 * self.rows * self.cols]
    }

    pub fn embed(&self, id: usize, out: &mut [f32]) {
        let start = id * self.cols * 2;
        let row = &self.bytes()[start..start + 2 * self.cols];
        for (v, &b) in out.iter_mut().zip(row.as_chunks::<2>().0) {
            *v = widen(b);
        }
    }

    pub fn project(&self, x: &Matrix) -> Matrix {
        let raw = self.bytes();
        if x.nrows() == 1 {
            let input = x.as_slice().unwrap();
            let mut y = Matrix::zeros((1, self.rows));
            let calc = |(i, v): (usize, &mut f32)| {
                let start = i * self.cols * 2;
                *v = dot(&raw[start..start + 2 * self.cols], input);
            };
            let out = y.as_slice_mut().unwrap();
            if raw.len() >= 1 << 20 {
                out.par_iter_mut()
                    .enumerate()
                    .with_min_len(128)
                    .for_each(calc);
            } else {
                out.iter_mut().enumerate().for_each(calc);
            }
            return y;
        }
        // Expand only the current projection for batched BLAS.
        let w = Matrix::from_shape_vec(
            (self.rows, self.cols),
            raw.as_chunks::<2>().0.iter().copied().map(widen).collect(),
        )
        .unwrap();
        #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
        if x.nrows() >= 128 && self.rows >= 512 {
            return parallel_prefill(x, &w);
        }
        decoder::project(x, &w)
    }
}

// Linux's portable matrixmultiply backend is single threaded. Partition
// the output by query row so no reduction crosses workers.
#[cfg(any(test, all(target_arch = "x86_64", target_os = "linux")))]
fn parallel_prefill(x: &Matrix, w: &Matrix) -> Matrix {
    use ndarray::{linalg::general_mat_mul, s, ArrayViewMut2};
    let mut y = Matrix::zeros((x.nrows(), w.nrows()));
    let tile = x.nrows().div_ceil(4).next_multiple_of(8);
    y.as_slice_mut()
        .unwrap()
        .par_chunks_mut(tile * w.nrows())
        .enumerate()
        .for_each(|(i, raw)| {
            let n = raw.len() / w.nrows();
            let mut dst = ArrayViewMut2::from_shape((n, w.nrows()), raw).unwrap();
            general_mat_mul(
                1.,
                &x.slice(s![i * tile..i * tile + n, ..]),
                &w.t(),
                0.,
                &mut dst,
            );
        });
    y
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_tiles_preserve_partial_rows() {
        let x = Matrix::from_shape_fn((137, 33), |(i, j)| ((i + j) % 7) as f32);
        let w = Matrix::from_shape_fn((17, 33), |(i, j)| ((i * j) % 13) as f32);
        assert_eq!(parallel_prefill(&x, &w), decoder::project(&x, &w));
    }
    #[test]
    fn unaligned_bf16_and_partial_tail_match_portable() {
        let mut bytes = vec![0xaa];
        for i in 0..35 {
            bytes.extend_from_slice(&(i as f32 - 17.).to_le_bytes()[2..]);
        }
        let weights = &bytes[1..];
        let x: Vec<_> = (0..35).map(|i| i as f32 - 3.).collect();
        let ws = weights.as_chunks::<32>().0;
        let xs = x.as_chunks::<16>().0;
        assert_eq!(lanes(ws, xs), portable(ws, xs));
        let expected: f32 = x
            .iter()
            .enumerate()
            .map(|(i, v)| (i as f32 - 17.) * v)
            .sum();
        assert_eq!(dot(weights, &x), expected);
    }
}
