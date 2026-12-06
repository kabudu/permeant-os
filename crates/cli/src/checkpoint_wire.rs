use super::{block_float_count, normalize_canonical_kv_tensor, target_block_shape};
use anyhow::{bail, ensure, Context, Result};
use permeant_transpiler::{canonical_to_vllm_block_key, canonical_to_vllm_block_value, Tensor};
use permeant_transport::{
    recv_binary_frame, recv_message_bounded, send_binary_frame, send_message, BinaryFrame,
    MigrationMessage,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};
use tokio::net::TcpStream;
use usxf_core::{compute_sha256, UsxfHeader};

const MAX_OBJECT: u32 = 1024 * 1024 + 1;
const MAX_MANIFEST: u32 = 16 * 1024 * 1024;
const MAX_STATE: usize = 512 * 1024 * 1024;
const MAX_SPANS: usize = 65_536;
const MAX_CONTROL: usize = 512;
const MAX_WANT: usize = 2 * MAX_SPANS * 138 + MAX_CONTROL;
const MANIFEST: u8 = 7;
const OBJECT: u8 = 8;

pub(crate) const V1: &str = "qatq-checkpoint-v1";
pub(crate) const V2: &str = "qatq-checkpoint-v2";

pub(crate) struct Spec {
    pub layers: usize,
    pub heads: usize,
    pub width: usize,
    pub sequence: usize,
    pub block: usize,
}

impl Spec {
    fn from_header(header: &UsxfHeader) -> Self {
        Self {
            layers: header.model_cache_spec.n_layers,
            heads: header.model_cache_spec.n_kv_heads,
            width: header.model_cache_spec.head_dim,
            sequence: header.seq_len,
            block: header.block_size,
        }
    }

    fn identity(&self) -> Result<serde_json::Value> {
        let model = std::env::var("PERMEANT_CHECKPOINT_MODEL_SHA256")
            .context("PERMEANT_CHECKPOINT_MODEL_SHA256 is required")?;
        ensure!(is_digest(&model), "invalid checkpoint model SHA-256");
        self.size()?;
        Ok(json!({
            "model_sha256": model,
            "runtime": "permeantos-canonical-kv-v1",
            "position_semantics": "contiguous-zero-based",
            "kv_layout": format!("vllm-f32le-khdt-vhtd-{}-{}-{}-{}", self.layers,self.heads,self.width,self.block),
        }))
    }

    fn size(&self) -> Result<usize> {
        ensure!(
            self.sequence > 0 && self.block > 0,
            "invalid checkpoint geometry"
        );
        let span = x_product([self.heads, self.width, self.block, 4])?;
        let spans = x_product([self.layers, self.sequence.div_ceil(self.block), 2])?;
        let bytes = x_product([span, spans])?;
        ensure!(
            span > 0
                && span < MAX_OBJECT as usize
                && spans > 0
                && spans <= MAX_SPANS
                && bytes <= MAX_STATE,
            "checkpoint geometry exceeds runner bounds"
        );
        Ok(bytes)
    }
}

fn x_product<const N: usize>(values: [usize; N]) -> Result<usize> {
    values.into_iter().try_fold(1usize, |acc, n| {
        acc.checked_mul(n).context("checkpoint size overflow")
    })
}

fn is_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_object(name: &str) -> bool {
    if is_digest(name) {
        return true;
    }
    let Some((target, base)) = name.strip_suffix(".delta").and_then(|n| n.split_once('.')) else {
        return false;
    };
    is_digest(target) && is_digest(base)
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "permeant-checkpoint-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        private_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .with_context(|| format!("create private directory {}", path.display()))
}

fn qatq(command: &str, paths: &[&Path]) -> Result<String> {
    let executable = std::env::var_os("PERMEANT_QATQ_CHECKPOINT_BIN")
        .context("PERMEANT_QATQ_CHECKPOINT_BIN is required")?;
    let result = Command::new(executable)
        .arg("checkpoint")
        .arg(command)
        .args(paths)
        .output()?;
    ensure!(
        result.status.success(),
        "QATQ checkpoint {command} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn snapshot(spec: &Spec, cache: &HashMap<String, Tensor>, dir: &Path) -> Result<()> {
    spec.size()?;
    let identity = spec.identity()?;
    let count = spec.sequence.div_ceil(spec.block);
    let block_values = x_product([spec.heads, spec.width, spec.block])?;
    let mut spans = Vec::new();
    let mut output = BufWriter::new(File::create(dir.join("snapshot"))?);
    let mut bytes = Vec::with_capacity(block_values * 4);
    for layer in 0..spec.layers {
        let key = format!("layer.{layer}.key");
        let value = format!("layer.{layer}.value");
        let k = normalize_canonical_kv_tensor(
            &key,
            cache.get(&key).context("missing checkpoint key tensor")?,
        )?;
        let v = normalize_canonical_kv_tensor(
            &value,
            cache
                .get(&value)
                .context("missing checkpoint value tensor")?,
        )?;
        for tensor in [&k, &v] {
            ensure!(
                tensor.shape == [spec.sequence, spec.heads, spec.width]
                    && tensor.data.len() == spec.sequence * spec.heads * spec.width,
                "checkpoint tensor shape differs from negotiated geometry"
            );
        }
        let k = canonical_to_vllm_block_key(&k, spec.block)?;
        let v = canonical_to_vllm_block_value(&v, spec.block)?;
        for chunk in 0..count {
            let first = chunk * spec.block;
            let offset = chunk * block_values;
            for (name, tensor) in [(&key, &k), (&value, &v)] {
                bytes.clear();
                for f in &tensor.data[offset..offset + block_values] {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
                output.write_all(&bytes)?;
                spans.push(json!({"name":name,"first_token":first,"token_count":spec.block.min(spec.sequence-first),
                    "len":bytes.len(),"dtype":"f32"}));
            }
        }
    }
    output.flush()?;
    fs::write(dir.join("identity.json"), serde_json::to_vec(&identity)?)?;
    fs::write(
        dir.join("layout.json"),
        serde_json::to_vec(&json!({"version":1,"identity":identity,"spans":spans}))?,
    )?;
    Ok(())
}

pub(crate) fn seed(spec: &Spec, cache: &HashMap<String, Tensor>, dir: &Path) -> Result<()> {
    private_dir(dir)?;
    let scratch = Scratch::new()?;
    snapshot(spec, cache, &scratch.0)?;
    let digest = qatq(
        "pack",
        &[
            &scratch.0.join("layout.json"),
            &scratch.0.join("snapshot"),
            &dir.join("objects"),
            &dir.join("manifest"),
        ],
    )?;
    ensure!(
        is_digest(&digest),
        "checkpoint seed returned an invalid digest"
    );
    fs::write(dir.join("digest"), digest)?;
    Ok(())
}

fn copy_seed(destination: &Path) -> Result<()> {
    let seed = std::env::var_os("PERMEANT_CHECKPOINT_SEED")
        .context("PERMEANT_CHECKPOINT_SEED is required")?;
    let objects = Path::new(&seed).join("objects");
    private_dir(destination)?;
    for entry in fs::read_dir(objects)? {
        let entry = entry?;
        let name = entry.file_name();
        ensure!(
            entry.file_type()?.is_file() && name.to_str().is_some_and(is_digest),
            "invalid checkpoint seed object"
        );
        let target = destination.join(&name);
        if fs::hard_link(entry.path(), &target).is_err() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn missing(manifest: &Path, digest: &str, identity: &Path, store: &Path) -> Result<Vec<String>> {
    let output = qatq("missing", &[manifest, Path::new(digest), identity, store])?;
    let names: Vec<_> = output.lines().map(str::to_owned).collect();
    validate_names(&names)?;
    Ok(names)
}

fn validate_names(names: &[String]) -> Result<()> {
    ensure!(names.len() <= MAX_SPANS * 2, "too many checkpoint objects");
    let mut seen = HashSet::new();
    ensure!(
        names
            .iter()
            .all(|name| valid_object(name) && seen.insert(name)),
        "invalid or repeated checkpoint object"
    );
    Ok(())
}

fn file_bytes(path: &Path, limit: u32) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(u64::from(limit) + 1).read_to_end(&mut bytes)?;
    ensure!(
        !bytes.is_empty() && bytes.len() <= limit as usize,
        "checkpoint frame exceeds bounds"
    );
    Ok(bytes)
}

pub(crate) async fn send(
    socket: &mut TcpStream,
    header: &UsxfHeader,
    cache: &HashMap<String, Tensor>,
    mode: &str,
) -> Result<(u64, u64)> {
    let pack_start = Instant::now();
    let dir = Scratch::new()?;
    let spec = Spec::from_header(header);
    snapshot(&spec, cache, &dir.0)?;
    let seed = std::env::var_os("PERMEANT_CHECKPOINT_SEED")
        .context("PERMEANT_CHECKPOINT_SEED is required")?;
    let source = dir.0.join("source");
    copy_seed(&source)?;
    let manifest = dir.0.join("manifest");
    let seed = Path::new(&seed);
    let basis_digest = fs::read_to_string(seed.join("digest"))?;
    let mut args = vec![
        dir.0.join("layout.json"),
        dir.0.join("snapshot"),
        source.clone(),
        manifest.clone(),
    ];
    let command = if mode == V2 {
        ensure!(
            is_digest(basis_digest.trim()),
            "invalid checkpoint seed digest"
        );
        args.extend([seed.join("manifest"), PathBuf::from(basis_digest.trim())]);
        "pack-delta"
    } else {
        "pack"
    };
    let digest = qatq(
        command,
        &args.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
    )?;
    let manifest_bytes = file_bytes(&manifest, MAX_MANIFEST)?;
    let doc: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
    ensure!(
        doc["version"] == if mode == V2 { 2 } else { 1 },
        "checkpoint arm did not produce its requested manifest version"
    );
    let identity = dir.0.join("identity.json");
    let permitted: HashSet<_> = missing(&manifest, &digest, &identity, &dir.0.join("empty"))?
        .into_iter()
        .collect();
    let raw_sha = compute_sha256(&file_bytes(&dir.0.join("snapshot"), MAX_STATE as u32)?);
    let pack_ns = pack_start.elapsed().as_nanos();
    let wire_start = Instant::now();
    send_message(
        socket,
        &MigrationMessage::CheckpointBegin {
            manifest_sha256: digest,
            raw_sha256: raw_sha.clone(),
        },
    )
    .await?;
    let mut wire = manifest_bytes.len() as u64 + 28;
    send_binary_frame(
        socket,
        &BinaryFrame::new(MANIFEST, 0, 0, manifest_bytes),
        MAX_MANIFEST,
    )
    .await?;
    let MigrationMessage::CheckpointWant { objects } =
        recv_message_bounded(socket, MAX_WANT).await?
    else {
        bail!("expected a checkpoint object request");
    };
    validate_names(&objects)?;
    ensure!(
        objects.iter().all(|name| permitted.contains(name)),
        "receiver requested an unrelated checkpoint object"
    );
    for (index, name) in objects.iter().enumerate() {
        let bytes = file_bytes(&source.join(name), MAX_OBJECT)?;
        wire += bytes.len() as u64 + 28;
        send_binary_frame(
            socket,
            &BinaryFrame::new(OBJECT, 0, index as u64 + 1, bytes),
            MAX_OBJECT,
        )
        .await?;
    }
    let MigrationMessage::CheckpointReady {
        raw_sha256,
        recover_ns,
    } = recv_message_bounded(socket, MAX_CONTROL).await?
    else {
        bail!("expected checkpoint verification acknowledgement");
    };
    ensure!(
        raw_sha256 == raw_sha,
        "receiver acknowledged a different checkpoint"
    );
    println!(
        "Checkpoint proof: {}",
        json!({
            "mode":mode,"raw_sha256":raw_sha,"frame_bytes":wire,"objects":objects.len(),
            "delta_objects":objects.iter().filter(|name|name.ends_with(".delta")).count(),
            "sender_preparation_ns":pack_ns,"transfer_and_recover_ns":wire_start.elapsed().as_nanos(),
            "receiver_recover_ns":recover_ns,
        })
    );
    Ok((wire, objects.len() as u64))
}

type StagedBlocks = HashMap<String, HashMap<String, Tensor>>;

pub(crate) async fn receive(
    socket: &mut TcpStream,
    header: &UsxfHeader,
    mode: &str,
) -> Result<StagedBlocks> {
    let spec = Spec::from_header(header);
    let dir = Scratch::new()?;
    let identity = dir.0.join("identity.json");
    fs::write(&identity, serde_json::to_vec(&spec.identity()?)?)?;
    let source = dir.0.join("incoming");
    let store = dir.0.join("receiver");
    private_dir(&source)?;
    copy_seed(&store)?;
    let MigrationMessage::CheckpointBegin {
        manifest_sha256,
        raw_sha256,
    } = recv_message_bounded(socket, MAX_CONTROL).await?
    else {
        bail!("expected a checkpoint offer");
    };
    ensure!(
        is_digest(&manifest_sha256),
        "invalid checkpoint manifest digest"
    );
    let bytes = frame(socket, MANIFEST, 0, MAX_MANIFEST).await?;
    ensure!(
        compute_sha256(&bytes) == format!("sha256:{manifest_sha256}"),
        "checkpoint manifest digest mismatch"
    );
    let doc: serde_json::Value = serde_json::from_slice(&bytes)?;
    ensure!(
        doc["version"] == if mode == V2 { 2 } else { 1 },
        "unexpected checkpoint manifest version"
    );
    let expected = spec.size()?;
    let positions = spec.sequence.div_ceil(spec.block);
    let expected_spans = x_product([spec.layers, positions, 2])?;
    let blocks = doc["blocks"]
        .as_array()
        .context("checkpoint manifest has no blocks")?;
    ensure!(
        blocks.len() == expected_spans,
        "checkpoint manifest block count mismatch"
    );
    let block_bytes = x_product([spec.heads, spec.width, spec.block, 4])? as u64;
    for (index, block) in blocks.iter().enumerate() {
        let layer = index / (2 * positions);
        let first = (index / 2 % positions) * spec.block;
        let kind = if index % 2 == 0 { "key" } else { "value" };
        let span = &block["span"];
        ensure!(
            span["name"] == format!("layer.{layer}.{kind}")
                && span["first_token"].as_u64() == Some(first as u64)
                && span["token_count"].as_u64()
                    == Some(spec.block.min(spec.sequence - first) as u64)
                && span["len"].as_u64() == Some(block_bytes)
                && span["dtype"] == "f32",
            "checkpoint manifest tensor geometry mismatch at span {index}"
        );
    }
    let manifest = dir.0.join("manifest");
    fs::write(&manifest, bytes)?;
    let objects = missing(&manifest, &manifest_sha256, &identity, &store)?;
    send_message(
        socket,
        &MigrationMessage::CheckpointWant {
            objects: objects.clone(),
        },
    )
    .await?;
    let mut remaining_budget = 2 * expected + 2 * objects.len();
    for (index, name) in objects.iter().enumerate() {
        let bytes = frame(socket, OBJECT, index as u64 + 1, MAX_OBJECT).await?;
        remaining_budget = remaining_budget
            .checked_sub(bytes.len())
            .context("checkpoint stream exceeds encoded byte budget")?;
        fs::write(source.join(name), bytes)?;
    }
    let restore_start = Instant::now();
    let restored = dir.0.join("restored");
    qatq(
        "recover",
        &[
            &manifest,
            Path::new(&manifest_sha256),
            &identity,
            &source,
            &store,
            &restored,
        ],
    )?;
    ensure!(
        restored.metadata()?.len() == expected as u64,
        "restored checkpoint length mismatch"
    );
    let bytes = file_bytes(&restored, MAX_STATE as u32)?;
    ensure!(
        compute_sha256(&bytes) == raw_sha256,
        "restored checkpoint digest mismatch"
    );
    let blocks = stage(&bytes, header)?;
    let recover_ns = u64::try_from(restore_start.elapsed().as_nanos())?;
    send_message(
        socket,
        &MigrationMessage::CheckpointReady {
            raw_sha256,
            recover_ns,
        },
    )
    .await?;
    Ok(blocks)
}

async fn frame(socket: &mut TcpStream, kind: u8, index: u64, cap: u32) -> Result<Vec<u8>> {
    let frame = recv_binary_frame(socket, cap).await?;
    ensure!(
        frame.kind == kind
            && frame.stream_id == 0
            && frame.frame_index == index
            && frame.flags == 0,
        "unexpected checkpoint frame"
    );
    Ok(frame.payload)
}

fn stage(bytes: &[u8], header: &UsxfHeader) -> Result<StagedBlocks> {
    let unique: HashSet<_> = header.block_hashes.iter().collect();
    ensure!(
        unique.len() == header.block_hashes.len(),
        "checkpoint block identities must be distinct"
    );
    let mut reader = BufReader::new(bytes);
    let mut blocks = HashMap::new();
    for layer in 0..header.model_cache_spec.n_layers {
        for hash in &header.block_hashes {
            for name in [format!("layer.{layer}.key"), format!("layer.{layer}.value")] {
                let count = block_float_count(header, &name);
                let mut data = vec![0; count * 4];
                reader.read_exact(&mut data)?;
                let values = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes)
                    .collect();
                let tensor = Tensor::new(values, target_block_shape(header, &name));
                blocks
                    .entry(hash.clone())
                    .or_insert_with(HashMap::new)
                    .insert(name, tensor);
            }
        }
    }
    let mut extra = [0];
    ensure!(
        reader.read(&mut extra)? == 0,
        "extra restored checkpoint bytes"
    );
    Ok(blocks)
}
