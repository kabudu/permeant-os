use super::*;
pub const SCHEME: &str = "qatq-native-v1";
pub const TOKEN_SCHEME: &str = "qatq-native-v2";

pub fn is_native(header: &UsxfHeader) -> bool {
    header
        .transfer_quantization
        .as_ref()
        .is_some_and(|q| matches!(q.scheme.as_str(), SCHEME | TOKEN_SCHEME))
}

pub fn format(dtype: &ExchangeDtype) -> (&'static str, qatq::TensorDType, usize) {
    match dtype {
        ExchangeDtype::Bfloat16 => ("bfloat16", qatq::TensorDType::BF16, 2),
        ExchangeDtype::Float16 => ("float16", qatq::TensorDType::F16, 2),
        ExchangeDtype::Float32 => ("float32", qatq::TensorDType::F32, 4),
    }
}

pub struct Cache {
    pub token_ids: Option<Vec<u32>>,
    pub dtype: ExchangeDtype,
    pub chunks: Vec<Vec<u8>>,
    pub digest: String,
}

type Pair = (EncodedPayload, EncodedPayload);
type EncodeJob = tokio::task::JoinHandle<Result<(Pair, StreamingCompressionDetail)>>;

/// CPU-only lookahead. A task never sees the socket, credentials or a write lease.
pub struct Encoder {
    cache: std::sync::Arc<Cache>,
    pending: VecDeque<EncodeJob>,
}

impl Encoder {
    pub fn new(cache: Cache) -> Self {
        Self {
            cache: std::sync::Arc::new(cache),
            pending: VecDeque::new(),
        }
    }

    pub async fn pair(
        &mut self,
        index: usize,
        stats: &mut TransferCompressionBaselineStats,
        profile: &mut StreamingProfile,
    ) -> Result<Pair> {
        let chunks = &self.cache.chunks;
        let detail = &mut profile.compression_detail;
        // At most four 1 MiB input pairs. Oversized pairs use the serial path.
        let parallel = chunks[index].len() <= 512 * 1024;
        if parallel {
            while self.pending.len() < 4 {
                let i = index + self.pending.len() * 2;
                if i >= chunks.len() {
                    break;
                }
                let cache = self.cache.clone();
                self.pending.push_back(tokio::task::spawn_blocking(move || {
                    let mut timing = StreamingCompressionDetail::default();
                    let k = encode(&cache.chunks[i], &cache.dtype, &mut timing)?;
                    let v = encode(&cache.chunks[i + 1], &cache.dtype, &mut timing)?;
                    Ok(((k, v), timing))
                }));
            }
        }
        let start = std::time::Instant::now();
        stats.record_bytes(&chunks[index], detail)?;
        stats.record_bytes(&chunks[index + 1], detail)?;
        profile.baseline_codec_ms += elapsed_ms(start);
        let start = std::time::Instant::now();
        let pair = if let Some(job) = self.pending.pop_front() {
            let (pair, timing) = job.await.context("native encoder stopped")??;
            detail.qatq_library_ms += timing.qatq_library_ms;
            detail.qatq_chunks += timing.qatq_chunks;
            pair
        } else {
            (
                encode(&chunks[index], &self.cache.dtype, detail)?,
                encode(&chunks[index + 1], &self.cache.dtype, detail)?,
            )
        };
        // Wall time blocked on encoding, distinct from summed worker time.
        profile.payload_codec_ms += elapsed_ms(start);
        Ok(pair)
    }
}

pub fn size(dims: &[usize]) -> Result<usize> {
    dims.iter().try_fold(1usize, |n, d| {
        n.checked_mul(*d)
            .filter(|v| (1..=512 * 1024 * 1024).contains(v))
            .context("invalid native tensor size")
    })
}

impl Cache {
    pub fn parse(
        frame: &[u8],
        layers: usize,
        tokens: usize,
        heads: usize,
        dim: usize,
        block: usize,
    ) -> Result<Self> {
        if !(24..=512 * 1024 * 1024).contains(&frame.len())
            || !matches!(&frame[..4], b"PKC1" | b"PKC2")
        {
            bail!("invalid native header");
        }
        let with_tokens = frame.starts_with(b"PKC2");
        let offset = 24 + if with_tokens { size(&[tokens, 4])? } else { 0 };
        let mut fields = frame[4..24]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| u32::from_le_bytes(*v) as usize);
        let dtype = match fields.next() {
            Some(1) => ExchangeDtype::Bfloat16,
            Some(2) => ExchangeDtype::Float16,
            Some(3) => ExchangeDtype::Float32,
            _ => bail!("unknown PKC1 dtype"),
        };
        let width = format(&dtype).2;
        if !fields.eq([layers, tokens, heads, dim])
            || size(&[layers, 2, tokens, heads, dim, width])? + offset != frame.len()
            || block == 0
        {
            bail!("native checkpoint shape or length mismatch");
        }
        let blocks = tokens.div_ceil(block);
        validate_geometry(layers, blocks, heads, dim, block, width)?;
        let mut chunks = Vec::with_capacity(layers * blocks * 2);
        // Preserve IEEE words including NaN payloads and signed zero through both permutations.
        for layer in frame[offset..].chunks_exact(2 * tokens * heads * dim * width) {
            let (keys, values) = layer.split_at(layer.len() / 2);
            for b in 0..blocks {
                let mut k = vec![0; heads * dim * block * width];
                let mut v = vec![0; k.len()];
                for t in 0..block.min(tokens - b * block) {
                    for h in 0..heads {
                        let src = ((b * block + t) * heads + h) * dim * width;
                        let dst = (h * block + t) * dim * width;
                        v[dst..dst + dim * width].copy_from_slice(&values[src..src + dim * width]);
                        for d in 0..dim {
                            let from = src + d * width;
                            let to = ((h * dim + d) * block + t) * width;
                            copy_word(&mut k, to, keys, from, width);
                        }
                    }
                }
                chunks.extend([k, v]);
            }
        }
        Ok(Self {
            token_ids: with_tokens.then(|| {
                frame[24..offset]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(u32::from_le_bytes)
                    .collect()
            }),
            dtype,
            chunks,
            digest: compute_sha256(frame),
        })
    }
}

// Constant-sized copies avoid a dynamic memcpy for every transposed scalar.
#[inline]
fn copy_word(dst: &mut [u8], to: usize, src: &[u8], from: usize, width: usize) {
    match width {
        2 => dst[to..to + 2].copy_from_slice(&src[from..from + 2]),
        4 => dst[to..to + 4].copy_from_slice(&src[from..from + 4]),
        _ => unreachable!("unsupported native dtype width"),
    }
}

pub type Block = Vec<(String, Vec<usize>, Vec<u8>)>;

/// Rebuild the canonical native hash independently, before any target writes.
/// Only one unpadded tensor block of scratch is needed.
pub fn verify(header: &UsxfHeader, blocks: &[Block]) -> Result<()> {
    use sha2::{Digest, Sha256};
    let spec = &header.model_cache_spec;
    let (layers, tokens, h, d, b) = (
        spec.n_layers,
        header.seq_len,
        spec.n_kv_heads,
        spec.head_dim,
        header.block_size,
    );
    let w = format(&header.dtype).2;
    let tag = match header.dtype {
        ExchangeDtype::Bfloat16 => 1,
        ExchangeDtype::Float16 => 2,
        ExchangeDtype::Float32 => 3,
    };
    let mut hash = Sha256::new();
    let with_tokens = header
        .transfer_quantization
        .as_ref()
        .is_some_and(|q| q.scheme == TOKEN_SCHEME);
    hash.update(if with_tokens { b"PKC2" } else { b"PKC1" });
    for n in [tag, layers, tokens, h, d] {
        hash.update(u32::try_from(n)?.to_le_bytes());
    }
    if with_tokens {
        anyhow::ensure!(
            header.token_ids.len() == tokens,
            "runtime history length mismatch"
        );
        for id in &header.token_ids {
            hash.update(id.to_le_bytes());
        }
    }
    let mut scratch = vec![0; size(&[b, h, d, w])?];
    for i in 0..layers * 2 {
        for (idx, block) in blocks.iter().enumerate() {
            let raw = &block.get(i).context("incomplete native block")?.2;
            let rows = b.min(tokens - idx * b);
            for head in 0..h {
                for t in 0..b {
                    let dst = (t * h + head) * d * w;
                    if i % 2 == 0 {
                        for dim in 0..d {
                            let from = ((head * d + dim) * b + t) * w;
                            let to = dst + dim * w;
                            copy_word(&mut scratch, to, raw, from, w);
                        }
                    } else {
                        let from = (head * b + t) * d * w;
                        scratch[dst..dst + d * w].copy_from_slice(&raw[from..from + d * w]);
                    }
                }
            }
            let (valid, pad) = scratch.split_at(rows * h * d * w);
            if pad.iter().any(|x| *x != 0) {
                bail!("nonzero native padding");
            }
            hash.update(valid);
        }
    }
    if format!("sha256:{:x}", hash.finalize()) != header.checksum {
        bail!("native checkpoint tensor checksum mismatch");
    }
    Ok(())
}

pub fn validate_geometry(
    layers: usize,
    blocks: usize,
    heads: usize,
    dim: usize,
    block: usize,
    width: usize,
) -> Result<()> {
    let bytes = size(&[layers, 2, heads, dim, block, width])?;
    if bytes > 64 * 1024 * 1024 - 65544
        || layers > 256
        || blocks > 65536
        || layers * blocks > 131072
    {
        bail!("native block outside framing limits");
    }
    size(&[bytes, blocks])?;
    Ok(())
}

pub fn encode(
    raw: &[u8],
    dtype: &ExchangeDtype,
    detail: &mut StreamingCompressionDetail,
) -> Result<EncodedPayload> {
    let started = std::time::Instant::now();
    let data = qatq::try_encode_qatq_exact_tensor_le(raw, format(dtype).1)?;
    detail.qatq_library_ms += elapsed_ms(started);
    detail.qatq_chunks += 1;
    Ok(EncodedPayload {
        data,
        codec: Some(PayloadCodecMetadata {
            transfer_codec: SCHEME.into(),
            storage: SCHEME.into(),
            strategy: Some(format(dtype).0.into()),
            raw_f32le_len: 0,
        }),
    })
}

pub fn decode(
    data: &[u8],
    codec: Option<&PayloadCodecMetadata>,
    dtype: &ExchangeDtype,
    count: usize,
) -> Result<Vec<u8>> {
    let meta = codec.context("missing native codec")?;
    let (name, kind, width) = format(dtype);
    if meta.transfer_codec != SCHEME
        || meta.storage != SCHEME
        || meta.strategy.as_deref() != Some(name)
        || meta.raw_f32le_len != 0
    {
        bail!("native codec mismatch");
    }
    let decoded = qatq::decode_qatq_exact_tensor_le_sized(data, kind, size(&[count, width])?)?;
    if decoded.dtype != kind || decoded.bytes_le.len() != size(&[count, width])? {
        bail!("native payload dtype or length mismatch");
    }
    Ok(decoded.bytes_le)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_typed_blocks_and_malformed_inputs() -> Result<()> {
        for (tag, dtype) in [
            (1u32, ExchangeDtype::Bfloat16),
            (2, ExchangeDtype::Float16),
            (3, ExchangeDtype::Float32),
        ] {
            let width = format(&dtype).2;
            let mut frame = b"PKC1".to_vec();
            frame.extend([tag, 1, 3, 1, 2].into_iter().flat_map(u32::to_le_bytes));
            let words = [0x8000u32, 0x7fc1, 0xffff, 1, 2, 3, 4, 5, 6, 7, 8, 9];
            let pack = |x: u32| {
                if width == 2 {
                    (x as u16).to_le_bytes().to_vec()
                } else {
                    (x << 16).to_le_bytes().to_vec()
                }
            };
            frame.extend(words.into_iter().flat_map(pack));
            let cache = Cache::parse(&frame, 1, 3, 1, 2, 2)?;
            assert_eq!(cache.dtype, dtype);
            for (raw, expected) in cache.chunks.iter().zip([
                [0x8000, 0xffff, 0x7fc1, 1],
                [4, 5, 6, 7],
                [2, 0, 3, 0],
                [8, 9, 0, 0],
            ]) {
                assert_eq!(
                    *raw,
                    expected.into_iter().flat_map(pack).collect::<Vec<_>>()
                );
                let p = encode(raw, &dtype, &mut StreamingCompressionDetail::default())?;
                assert_eq!(*raw, decode(&p.data, p.codec.as_ref(), &dtype, 4)?);
                assert!(decode(&p.data, p.codec.as_ref(), &dtype, 5).is_err());
                assert!(decode(&p.data, None, &dtype, 4).is_err());
                assert!(decode(&p.data[..2], p.codec.as_ref(), &dtype, 4).is_err());
                let other = if tag == 1 {
                    ExchangeDtype::Float16
                } else {
                    ExchangeDtype::Bfloat16
                };
                assert!(decode(&p.data, p.codec.as_ref(), &other, 4).is_err());
            }
            assert!(Cache::parse(&frame, 1, 2, 1, 2, 2).is_err());
            frame.pop();
            assert!(Cache::parse(&frame, 1, 3, 1, 2, 2).is_err());
        }
        assert!(validate_geometry(usize::MAX, 1, 1, 1, 1, 2).is_err());
        Ok(())
    }
}
