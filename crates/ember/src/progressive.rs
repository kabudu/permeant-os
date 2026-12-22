//! Two authenticated segments of the original pinned safetensors stream.
//! No unverified header or tensor bytes enter the decoder.
use super::{
    decoder::Cache,
    quant::Tensor,
    verified_input,
    weights::{self, Layer, Weights},
    Continuation, Ember, Matrix, Precision, ReplayPair, VOCAB, WIDTH,
};
use anyhow::{ensure, Result};
use memmap2::{Mmap, MmapMut};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
    time::Instant,
};

/// Header, tied embedding, and both initial transformer blocks.
pub const PREFIX_BYTES: usize = 331_951_136;
const HEADER_END: usize = 32_288;
const PREFIX: &str = "sha256:d7ee86ae9cd32f433598c83b3955e1b8f4f9d648b332115e596df80d8146aa4c";
const TAIL: &str = "sha256:2dd2737eece547e7ec19e8db07fffaf8ff6eb99a79ed0764f6b1967dec7f508f";

fn segment(file: &mut File, len: usize, pin: &str) -> Result<Arc<Mmap>> {
    let mut bytes = MmapMut::map_anon(len)?;
    file.read_exact(&mut bytes)?;
    ensure!(weights::digest(&bytes) == pin, "untrusted Ember segment");
    Ok(Arc::new(bytes.make_read_only()?))
}

/// Private, single-use mixed-precision prefill. No tokens or leases are
/// available until the pinned suffix is authenticated and replay completes.
pub struct Progressive {
    file: File,
    header: serde_json::Value,
    embedding: Tensor,
    layers: Vec<Layer>,
    cache: Cache,
    pool: rayon::ThreadPool,
    states: Vec<Matrix>,
    count: usize,
    started: Instant,
}

impl Progressive {
    /// Call after the prefix is flushed. The file may still be growing.
    pub fn begin(path: &Path, pair: &ReplayPair, now: u64, count: usize) -> Result<Self> {
        let ids = verified_input(pair, now, count, Precision::Mixed)?;
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && (PREFIX_BYTES as u64..=weights::BYTES as u64).contains(&meta.len()),
            "invalid prefix length"
        );
        let map = segment(&mut file, PREFIX_BYTES, PREFIX)?;
        let header = serde_json::from_slice(&map[8..HEADER_END])?;
        let (embedding, layers) = {
            let mut read = Weights::reader(&header, &map, HEADER_END as isize, Some(&map), |m| {
                Ok(Tensor::Dense(m))
            });
            (
                read("model.embed_tokens.weight", VOCAB, WIDTH)?,
                Weights::layers(0..2, read)?,
            )
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build()?;
        let mut cache = Cache::allocate(24, ids.len() + count);
        let started = Instant::now();
        let states = pool.install(|| {
            ids.chunks(512)
                .enumerate()
                .map(|(i, chunk)| {
                    cache.apply(Cache::embed(&embedding, chunk), &layers, 0, i * 512, true)
                })
                .collect()
        });
        Ok(Self {
            file,
            header,
            embedding,
            layers,
            cache,
            pool,
            states,
            count,
            started,
        })
    }

    /// Start of actual prefix computation, excluding prefix authentication.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// Consume the staged prefill after the producer closes the completed file.
    /// The controller must recheck freshness and the complete continuation before use.
    pub fn finish(mut self, expected: u32) -> Result<Continuation> {
        ensure!(
            self.file.metadata()?.len() == weights::BYTES as u64,
            "incomplete Ember weights"
        );
        self.file.seek(SeekFrom::Start(PREFIX_BYTES as u64))?;
        let map = segment(&mut self.file, weights::BYTES - PREFIX_BYTES, TAIL)?;
        let mut read = Weights::reader(
            &self.header,
            &map,
            HEADER_END as isize - PREFIX_BYTES as isize,
            Some(&map),
            |m| Ok(Tensor::Dense(m)),
        );
        self.layers.extend(Weights::layers(2..24, &mut read)?);
        let norm = read("model.norm.weight", 1, WIDTH)?.dense()?;
        let engine = Ember(
            Weights {
                embedding: self.embedding,
                layers: self.layers,
                norm,
            },
            Precision::Mixed,
            None,
        );
        self.pool.install(|| {
            let mut state = Matrix::zeros((0, 0));
            for chunk in self.states {
                state = self.cache.finish(&engine.0, chunk, 2);
            }
            Ember::complete(
                &engine.0,
                self.cache,
                state,
                self.started,
                self.count,
                Some(expected),
            )
        })
    }
}

#[test]
fn segment_rejects_changed_or_truncated_bytes() {
    use std::io::Write;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"abcd").unwrap();
    file.rewind().unwrap();
    let map = segment(&mut file, 4, &weights::digest(b"abcd")).unwrap();
    file.rewind().unwrap();
    file.write_all(b"X").unwrap();
    assert_eq!(&map[..], b"abcd");
    file.rewind().unwrap();
    assert!(segment(&mut file, 4, &weights::digest(b"abcd")).is_err());
    file.rewind().unwrap();
    assert!(segment(&mut file, 5, &weights::digest(b"abcd")).is_err());
}
