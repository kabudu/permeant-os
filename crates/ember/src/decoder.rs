use super::{
    quant::Tensor,
    weights::{Layer, Weights},
    Matrix, WIDTH,
};
use ndarray::{s, ArrayViewMut2};
use rayon::prelude::*;

const HEAD: usize = 64;

// Single-token decode streams the weight matrix once per projection.
pub fn project(x: &Matrix, weights: &Matrix) -> Matrix {
    if x.nrows() == 1 {
        weights.dot(&x.row(0)).insert_axis(ndarray::Axis(0))
    } else {
        x.dot(&weights.t())
    }
}

pub(super) fn rms(x: &Matrix, weight: &Matrix) -> Matrix {
    let mut y = x.clone();
    for mut row in y.rows_mut() {
        let mean = row.dot(&row) / row.len() as f32;
        row *= (mean + 1e-6).sqrt().recip();
        row *= &weight.row(0);
    }
    y
}

type Rotation = [(f32, f32); HEAD / 2];

fn rotations(offset: usize, count: usize) -> Vec<Rotation> {
    (offset..offset + count)
        .map(|position| {
            std::array::from_fn(|i| {
                let angle = position as f32 * 1_000_000f32.powf(-2.0 * i as f32 / HEAD as f32);
                angle.sin_cos()
            })
        })
        .collect()
}

fn rotate(x: &mut Matrix, angles: &[Rotation]) {
    assert_eq!(x.nrows(), angles.len());
    for (mut row, rotation) in x.rows_mut().into_iter().zip(angles) {
        for (i, &(sin, cos)) in rotation.iter().enumerate() {
            for j in (i..row.len()).step_by(HEAD) {
                let k = j + HEAD / 2;
                let (a, b) = (row[j], row[k]);
                row[j] = a * cos - b * sin;
                row[k] = b * cos + a * sin;
            }
        }
    }
}

fn softmax(scores: &mut Matrix, offset: usize) {
    for (i, mut row) in scores.rows_mut().into_iter().enumerate() {
        let end = offset + i + 1;
        row.slice_mut(s![end..]).fill(0.);
        let mut visible = row.slice_mut(s![..end]);
        let peak = visible.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        visible.mapv_inplace(|score| ((score - peak) * 0.125).exp());
        let total = visible.sum();
        visible /= total;
    }
}

// A tile never reads keys beyond its final query. Smaller triangular
// masks bound scratch memory and let independent query ranges run together.
fn attend(query: &Matrix, keys: &Matrix, values: &Matrix, start: usize, parallel: bool) -> Matrix {
    let mut attention = Matrix::zeros(query.dim());
    let compute = |offset: usize, mut dst: ArrayViewMut2<'_, f32>| {
        let stop = offset + dst.nrows();
        let end = start + stop;
        for h in 0..14 {
            let kv = h / 7 * HEAD;
            let q = query.slice(s![offset..stop, h * HEAD..(h + 1) * HEAD]);
            let k = keys.slice(s![..end, kv..kv + HEAD]);
            let v = values.slice(s![..end, kv..kv + HEAD]);
            let mut scores = q.dot(&k.t());
            softmax(&mut scores, start + offset);
            dst.slice_mut(s![.., h * HEAD..(h + 1) * HEAD])
                .assign(&scores.dot(&v));
        }
    };
    if parallel && query.nrows() == 1 {
        // One long decode row has no query tiles. Split by head without
        // changing the shape or accumulation order of either dot product.
        let end = start + 1;
        attention
            .as_slice_mut()
            .unwrap()
            .par_chunks_mut(HEAD)
            .enumerate()
            .for_each(|(h, dst)| {
                let kv = h / 7 * HEAD;
                let q = query.slice(s![.., h * HEAD..(h + 1) * HEAD]);
                let mut scores = q.dot(&keys.slice(s![..end, kv..kv + HEAD]).t());
                softmax(&mut scores, start);
                let result = scores.dot(&values.slice(s![..end, kv..kv + HEAD]));
                dst.copy_from_slice(result.as_slice().unwrap());
            });
    } else if parallel {
        const TILE: usize = 64;
        attention
            .as_slice_mut()
            .unwrap()
            .par_chunks_mut(TILE * WIDTH)
            .enumerate()
            .for_each(|(i, data)| {
                compute(
                    i * TILE,
                    ArrayViewMut2::from_shape((data.len() / WIDTH, WIDTH), data).unwrap(),
                );
            });
    } else {
        compute(0, attention.view_mut());
    }
    attention
}

pub struct Cache {
    layers: Vec<(Matrix, Matrix)>,
    position: usize,
}

impl Cache {
    pub fn new(weights: &Weights, length: usize) -> Self {
        Self::allocate(weights.layers.len(), length)
    }

    pub fn allocate(layers: usize, length: usize) -> Self {
        Self {
            position: 0,
            layers: (0..layers)
                .map(|_| (Matrix::zeros((length, 128)), Matrix::zeros((length, 128))))
                .collect(),
        }
    }

    pub fn embed(embedding: &Tensor, ids: &[u32]) -> Matrix {
        let mut x = Matrix::zeros((ids.len(), WIDTH));
        for (row, &id) in x.rows_mut().into_iter().zip(ids) {
            embedding.embed(id as usize, row);
        }
        x
    }

    pub fn apply(
        &mut self,
        mut x: Matrix,
        layers: &[Layer],
        first: usize,
        start: usize,
        mixed: bool,
    ) -> Matrix {
        let end = start + x.nrows();
        let parallel = x.nrows() >= 128 && mixed;
        let split_heads = mixed && x.nrows() == 1 && start >= 512;
        let angles = rotations(start, x.nrows());
        for (layer, (keys, values)) in layers
            .iter()
            .zip(&mut self.layers[first..first + layers.len()])
        {
            let z = rms(&x, &layer.input);
            let mut query = layer.q.project(&z) + &layer.qb;
            let mut key = layer.k.project(&z) + &layer.kb;
            rotate(&mut query, &angles);
            rotate(&mut key, &angles);
            keys.slice_mut(s![start..end, ..]).assign(&key);
            values
                .slice_mut(s![start..end, ..])
                .assign(&(layer.v.project(&z) + &layer.vb));
            let attention = attend(&query, keys, values, start, parallel || split_heads);
            x += &layer.out.project(&attention);
            let z = rms(&x, &layer.post);
            let mut gate = layer.gate.project(&z);
            let silu = |v: f32| v / (1. + (-v).exp());
            if parallel {
                gate.as_slice_mut()
                    .unwrap()
                    .par_chunks_mut(16384)
                    .for_each(|chunk| {
                        for v in chunk {
                            *v = silu(*v);
                        }
                    });
            } else {
                gate.mapv_inplace(silu);
            }
            gate *= &layer.up.project(&z);
            x += &layer.down.project(&gate);
        }
        x
    }

    pub fn forward(&mut self, weights: &Weights, ids: &[u32]) -> Matrix {
        self.finish(weights, Self::embed(&weights.embedding, ids), 0)
    }

    pub fn finish(&mut self, weights: &Weights, x: Matrix, first: usize) -> Matrix {
        let x = self.apply(
            x,
            &weights.layers[first..],
            first,
            self.position,
            matches!(weights.embedding, Tensor::Mixed(_) | Tensor::Four(_)),
        );
        self.position += x.nrows();
        rms(&x.slice(s![-1.., ..]).to_owned(), &weights.norm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ndarray::array;

    #[test]
    fn single_token_projection_matches_batch() {
        let x = array![[1., 2., 3.], [4., 5., 6.]];
        let weights = array![[2., 0., -1.], [1., 1., 1.]];
        let single = project(&x.slice(s![1.., ..]).to_owned(), &weights);
        assert_eq!(single, project(&x, &weights).slice(s![1.., ..]));
    }

    #[test]
    fn tiles_preserve_causality_with_prefix_and_partial_tail() {
        let matrix =
            |r, c| Matrix::from_shape_fn((r, c), |(i, j)| ((i * 19 + j * 13) % 31) as f32 / 31.);
        let q = matrix(131, WIDTH);
        let k = matrix(148, 128);
        let v = matrix(148, 128);
        let reference = attend(&q, &k, &v, 17, false);
        let tiled = attend(&q, &k, &v, 17, true);
        assert!((&reference - &tiled).iter().all(|e| e.abs() < 1e-5));
    }

    #[test]
    fn decode_heads_match_serial_exactly() {
        let q = Matrix::from_shape_fn((1, WIDTH), |(_, j)| (j % 11) as f32 / 11.);
        let k = Matrix::from_shape_fn((2048, 128), |(i, j)| ((i + j) % 17) as f32 / 17.);
        let v = &k + 0.25;
        for start in [512, 1936, 2047] {
            assert_eq!(
                attend(&q, &k, &v, start, false),
                attend(&q, &k, &v, start, true)
            );
        }
    }

    #[test]
    fn causal_mask_respects_cached_prefix() {
        let mut scores = array![[0., 0., 1000.], [0., 0., 0.]];
        softmax(&mut scores, 1);
        assert_eq!(scores.row(0).to_vec(), [0.5, 0.5, 0.]);
        assert_eq!(scores.row(1).to_vec(), [1. / 3.; 3]);
    }

    #[test]
    fn rotations_are_position_dependent_and_chunk_invariant() {
        let mut x = Matrix::ones((3, 128));
        let mut tail = x.slice(s![1.., ..]).to_owned();
        rotate(&mut x, &rotations(0, 3));
        rotate(&mut tail, &rotations(1, 2));
        assert_eq!(tail, x.slice(s![1.., ..]));
        assert!((x[[1, 0]] - (1f32.cos() - 1f32.sin())).abs() < 1e-6);
    }
}
