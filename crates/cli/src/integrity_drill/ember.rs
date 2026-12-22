//! Replay of the public MLX reservation fixture, optionally staging pinned artifacts.
use super::{Gateway, WriteLease};
use anyhow::{ensure, Result};
use permeant_ember::{Ember, Precision};
use std::{path::Path, time::Instant};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary, ReplayPair, ReplayRecord},
    compute_sha256, SigningKey,
};

const PREFILL: &str = "sha256:08a4ae6f2b985432a320783bc880f1e045ea4fbe0339f35fad88cb53959d59c7";
const CURSOR: &str = "sha256:44c5825448df600a9676112c4bf61cdfd5befaee4cedc69e20adb7081929c2a1";
const OUTPUT: &str = "sha256:67f8d5c3165e7465a73152e99975b4b1dc59f9aaa77e026b5ad11fb9feb18fe5";
const PERIOD: [u32; 21] = [
    3889, 2660, 517, 3126, 11906, 2530, 15592, 13, 1096, 9934, 374, 36204, 11504, 311, 1936, 264,
    11924, 3887, 84648, 6500, 624,
];

fn fixture(now: u64, mode: Precision) -> Result<ReplayPair> {
    let key = rand::random();
    let signer = SigningKey::from_bytes(&rand::random());
    let session = format!("{:032x}", rand::random::<u128>());
    let record = |generation, predecessor, count, reference: &str| -> Result<ReplayRecord> {
        let seed = AgentSeedV1 {
            tokens: PERIOD.into_iter().cycle().take(count).collect(),
            boundary: Boundary {
                agent: "reservation".into(),
                session: session.clone(),
                generation,
                predecessor,
                epoch: 1,
                issued: now,
                expires: now + 600,
                profile: mode.profile(),
                policy: compute_sha256(OUTPUT.as_bytes()),
                memory: compute_sha256(b"reserved"),
                witness: reference.to_owned(),
                objective: "confirm".into(),
                cursor: 1,
                operation: "2".into(),
                request: compute_sha256(b"confirm"),
                input_count: 1920,
                evaluated_count: if generation == 1 { 1920 } else { 1935 },
            },
        };
        let wire = seed.seal(&key, &signer)?;
        Ok(ReplayRecord {
            pin: compute_sha256(&wire),
            wire,
            expected: seed.boundary,
            tokens_sha256: reference.to_owned(),
        })
    };
    let first = record(1, None, 1920, PREFILL)?;
    let last = record(2, Some(first.pin.clone()), 1936, CURSOR)?;
    Ok(ReplayPair {
        key,
        signer: signer.verifying_key().to_bytes(),
        fenced_epoch: 2,
        records: [first, last],
    })
}

pub(crate) fn run(path: &Path, mode: Precision) -> Result<()> {
    recover(path, mode, None, false, None)
}

fn staging_dir(prefix: &str) -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.prefix(prefix).tempdir()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retrieval {
    Serial,
    WeightsFirst,
    Progressive,
    Compact,
}

pub(crate) struct Fetch {
    command: Command,
    retrieval: Retrieval,
}

pub(crate) fn fetch_handoff(
    python: &Path,
    script: &Path,
    origin: &str,
    ca: Option<&Path>,
    retrieval: Retrieval,
    pin: &str,
) -> Result<()> {
    let staging = staging_dir("ember-fetch-")?;
    let root = staging.path();
    let mut fetch = Command::new(python);
    fetch
        .env_clear()
        .args(["-I", "-B", "-S"])
        .arg(script)
        .args([
            match retrieval {
                Retrieval::Compact => "fetch-compact",
                Retrieval::Progressive => "fetch-progressive",
                Retrieval::WeightsFirst => "fetch-stream",
                Retrieval::Serial => "fetch",
            },
            origin,
            pin,
        ])
        .arg(root)
        .args(ca)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    handoff(
        &root.join("7ae557604adf67be50417f59c2c2f167def9a775"),
        python,
        script,
        Some((&root.join("runtime.zip"), pin)),
        Some(Fetch {
            command: fetch,
            retrieval,
        }),
    )
}

pub(crate) fn handoff(
    snapshot: &Path,
    python: &Path,
    script: &Path,
    bundle: Option<(&Path, &str)>,
    fetch: Option<Fetch>,
) -> Result<()> {
    let mut worker = Command::new(python);
    worker.arg("-I").arg("-B");
    let _staging = if let Some((archive, pin)) = bundle {
        ensure!(
            pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid runtime pin"
        );
        let dir = staging_dir("ember-mlx-")?;
        worker
            .arg("-S")
            .arg(script)
            .arg("serve")
            .arg(snapshot)
            .arg(archive)
            .arg(pin)
            .arg(dir.path());
        Some(dir)
    } else {
        worker.arg(script).arg("ember").arg(snapshot);
        None
    };
    worker
        .env_clear()
        .env("HF_HUB_OFFLINE", "1")
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    recover(
        &snapshot.join("model.safetensors"),
        Precision::Mixed,
        Some(worker),
        bundle.is_some(),
        fetch,
    )
}

const BRIDGE: usize = 32;
const REMAINING: usize = 112 - BRIDGE;
async fn finish_mode(
    mut worker: Child,
    history: &[u32],
    limit: Duration,
    persistent: bool,
) -> Result<Vec<u32>> {
    let bytes: Vec<_> = history.iter().flat_map(|id| id.to_le_bytes()).collect();
    let mut input = worker
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("missing worker input"))?;
    let mut output = worker
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("missing worker output"))?;
    let mut reply = Vec::new();
    let result = timeout(limit, async {
        if persistent {
            let batch = REMAINING / 2;
            for i in 0..2 {
                let position = history.len() + i * batch;
                input.write_u32_le(position as u32).await?;
                input.write_u32_le(batch as u32).await?;
                if i == 0 {
                    input.write_all(&bytes).await?;
                }
                let cursor = output.read_u32_le().await? as usize;
                let n = output.read_u32_le().await? as usize;
                ensure!(
                    cursor == position + batch && n == batch,
                    "unexpected worker cursor"
                );
                for j in 0..batch {
                    let id = output.read_u32_le().await?;
                    ensure!(
                        id == PERIOD[(position + j) % PERIOD.len()],
                        "worker token mismatch"
                    );
                    reply.extend_from_slice(&id.to_le_bytes());
                }
            }
        } else {
            input.write_all(&bytes).await?;
        }
        drop(input);
        (&mut output)
            .take((REMAINING * 4 + 1 - reply.len()) as u64)
            .read_to_end(&mut reply)
            .await?;
        ensure!(reply.len() == REMAINING * 4, "invalid handoff response");
        ensure!(worker.wait().await?.success(), "worker failed");
        Ok::<_, anyhow::Error>(())
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        let _ = worker.kill().await;
        anyhow::bail!("MLX handoff refused");
    }
    Ok(reply
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect())
}

fn recover(
    path: &Path,
    mode: Precision,
    mut command: Option<Command>,
    persistent: bool,
    fetch: Option<Fetch>,
) -> Result<()> {
    let pair = fixture(chrono::Utc::now().timestamp().try_into()?, mode)?;
    let (mut gateway, _) = Gateway::new();
    gateway.epoch = 1;
    let source = WriteLease(1);
    ensure!(gateway.write(source, 1), "reservation failed");
    let start = Instant::now();
    let epoch = gateway.fence()?;
    ensure!(
        epoch.0 == pair.fenced_epoch && !gateway.write(source, 2),
        "source not fenced"
    );
    let count = if command.is_some() { BRIDGE } else { 112 };
    if command.is_some() {
        mode.preflight(&pair, chrono::Utc::now().timestamp().try_into()?, count)?;
    }
    let handle = tokio::runtime::Handle::current();
    let fetching = Instant::now();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let retrieval = fetch.as_ref().map(|f| f.retrieval);
    let progressive = matches!(retrieval, Some(Retrieval::Progressive | Retrieval::Compact));
    let mut decoded_bytes = 0;
    let mut weights_ready_s = None;
    let mut prefix_started_s = None;
    let mut prefix_done_s = None;
    let signal = |child: &mut Child| -> Result<u64> {
        handle.block_on(async {
            let pipe = child
                .stdout
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("missing fetch pipe"))?;
            Ok(tokio::time::timeout_at(deadline, pipe.read_u64_le())
                .await
                .map_err(|_| anyhow::anyhow!("weight retrieval timed out"))??)
        })
    };
    let downloader = if let Some(mut fetch) = fetch {
        let mut child = fetch.command.spawn()?;
        if progressive {
            ensure!(
                signal(&mut child)? == permeant_ember::PREFIX_BYTES as u64,
                "invalid prefix signal"
            );
        } else if fetch.retrieval == Retrieval::WeightsFirst {
            let weights = signal(&mut child)?;
            ensure!(weights == 988_097_824, "unexpected weight length");
            weights_ready_s = Some(start.elapsed().as_secs_f64());
            mode.preflight(&pair, chrono::Utc::now().timestamp().try_into()?, count)?;
        }
        Some(child)
    } else {
        None
    };
    let generate = |loading: Instant| -> Result<_> {
        let engine = Ember::load_as(path, mode)?;
        let loaded = loading.elapsed();
        let seed = pair.verify(chrono::Utc::now().timestamp().try_into()?)?;
        let replay = engine.resume_checked(
            &pair,
            chrono::Utc::now().timestamp().try_into()?,
            count,
            PERIOD[1936 % PERIOD.len()],
        )?;
        Ok((loaded, seed, replay))
    };
    // Join both branches even on failure: neither can outlive private staging.
    let (worker, artifact_bytes, artifact_fetch_s, generated) = if let Some(mut child) = downloader
    {
        std::thread::scope(|scope| -> Result<_> {
            let decoding = if progressive {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let prefix_start = &mut prefix_started_s;
                let prefix_end = &mut prefix_done_s;
                let pair = &pair;
                let task = scope.spawn(move || -> Result<_> {
                    let loading = Instant::now();
                    let staged = permeant_ember::Progressive::begin(
                        path,
                        pair,
                        chrono::Utc::now().timestamp().try_into()?,
                        count,
                    )?;
                    *prefix_start = Some(staged.started().duration_since(start).as_secs_f64());
                    *prefix_end = Some(start.elapsed().as_secs_f64());
                    let loaded = staged.started().duration_since(loading);
                    rx.recv()?;
                    let seed = pair.verify(chrono::Utc::now().timestamp().try_into()?)?;
                    let replay = staged.finish(PERIOD[1936 % PERIOD.len()])?;
                    Ok((loaded, seed, replay))
                });
                ensure!(signal(&mut child)? == 988_097_824, "invalid weights signal");
                weights_ready_s = Some(start.elapsed().as_secs_f64());
                let _ = tx.send(());
                Some(task)
            } else {
                weights_ready_s.map(|_| scope.spawn(|| generate(Instant::now())))
            };
            let result = handle
                .block_on(async {
                    tokio::time::timeout_at(deadline, child.wait_with_output()).await
                })
                .map_err(|_| anyhow::anyhow!("artifact retrieval timed out"))??;
            ensure!(
                result.status.success(),
                "artifact retrieval or verification failed"
            );
            let report = std::str::from_utf8(&result.stdout)?.trim();
            let (decoded, wire) = if retrieval == Some(Retrieval::Compact) {
                report
                    .split_once(' ')
                    .ok_or_else(|| anyhow::anyhow!("missing transfer size"))?
            } else {
                (report, report)
            };
            decoded_bytes = decoded.parse::<u64>()?;
            let bytes = wire.parse::<u64>()?;
            ensure!(
                decoded_bytes > 988_097_824 && bytes > 0,
                "incomplete artifact set"
            );
            let elapsed = fetching.elapsed().as_secs_f64();
            mode.preflight(&pair, chrono::Utc::now().timestamp().try_into()?, count)?;
            let loading = Instant::now();
            let worker = command.as_mut().map(Command::spawn).transpose()?;
            let generated = match decoding {
                Some(task) => task
                    .join()
                    .map_err(|_| anyhow::anyhow!("Ember worker panicked"))??,
                None => generate(loading)?,
            };
            Ok((worker, bytes, elapsed, generated))
        })?
    } else {
        let worker = command.as_mut().map(Command::spawn).transpose()?;
        (worker, 0, 0.0, generate(start)?)
    };
    let (loaded, seed, replay) = generated;
    let mut output = seed.tokens[1920..].to_vec();
    output.extend(replay.tokens);
    let mut handoff_s = None;
    if let Some(worker) = worker {
        ensure!(
            chrono::Utc::now().timestamp() < seed.boundary.expires as i64,
            "expired seed"
        );
        ensure!(
            output
                .iter()
                .enumerate()
                .all(|(i, &id)| id == PERIOD[(1920 + i) % PERIOD.len()]),
            "invalid bridge"
        );
        let mut history = seed.tokens;
        history.extend_from_slice(&output[16..]);
        ensure!(
            history.len() == 1936 + BRIDGE && !gateway.write(source, 2),
            "invalid fenced cursor"
        );
        handoff_s = Some(start.elapsed().as_secs_f64());
        output.extend(tokio::runtime::Handle::current().block_on(finish_mode(
            worker,
            &history,
            Duration::from_secs(30),
            persistent,
        ))?);
    }
    let bytes: Vec<_> = output.into_iter().flat_map(u32::to_le_bytes).collect();
    ensure!(
        compute_sha256(&bytes) == OUTPUT,
        "Ember continuation mismatch: activation refused"
    );
    ensure!(
        chrono::Utc::now().timestamp() < seed.boundary.expires as i64,
        "expired seed"
    );
    let lease = gateway.activate_target(epoch, &bytes, OUTPUT)?;
    ensure!(
        !gateway.write(source, 2)
            && !gateway.write(lease, 1)
            && gateway.write(lease, 2)
            && !gateway.write(lease, 2),
        "invalid effect"
    );
    println!(
        "{}",
        serde_json::json!({"engine":"ember","profile":mode.profile(),"load_s":loaded.as_secs_f64(),
        "artifact_bytes":artifact_bytes,"artifact_fetch_s":artifact_fetch_s,
        "decoded_artifact_bytes":decoded_bytes,
        "weights_ready_s":weights_ready_s,
        "prefix_started_s":prefix_started_s,"prefix_done_s":prefix_done_s,
        "first_id_verified":true,"fence_to_first_s":replay.first_token_at.duration_since(start).as_secs_f64(),
        "prefill_to_first_s":replay.first_token.as_secs_f64(),
        "fence_to_completion_s":start.elapsed().as_secs_f64(),"new_tokens":112,"exact_ids":128,
        "output_sha256":OUTPUT,"kv_transfer_bytes":0,"source_fenced":true,"duplicate_rejected":true,
        "effects":"local-simulation","ember_tokens":count,"mlx_tokens":112-count,"handoff_s":handoff_s,
        "runtime_provisioned":persistent,"mlx_requests":if persistent {2}else{usize::from(handoff_s.is_some())},
        "cursor_bytes":if handoff_s.is_some(){(1936+BRIDGE)*4}else{0}})
    );
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires EMBER_WEIGHTS pointing at the pinned Qwen safetensors"]
    fn progressive_prefills_without_tail_and_rejects_corruption() -> Result<()> {
        use permeant_ember::{Progressive, PREFIX_BYTES};
        use std::io::{Read, Write};
        let now = chrono::Utc::now().timestamp().try_into()?;
        let pair = fixture(now, Precision::Mixed)?;
        let source = std::fs::File::open(std::env::var("EMBER_WEIGHTS")?)?;
        let mut staged = tempfile::NamedTempFile::new()?;
        std::io::copy(&mut source.take(PREFIX_BYTES as u64), &mut staged)?;
        let prefix = Progressive::begin(staged.path(), &pair, now, BRIDGE)?;
        assert_eq!(staged.as_file().metadata()?.len(), PREFIX_BYTES as u64);
        staged.as_file().set_len(988_097_824)?;
        let err = prefix.finish(PERIOD[1936 % PERIOD.len()]).err().unwrap();
        assert_eq!(err.to_string(), "untrusted Ember segment");
        use std::io::Seek;
        staged.rewind()?;
        staged.write_all(b"invalid")?;
        assert!(Progressive::begin(staged.path(), &pair, now, BRIDGE).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn worker_failure_never_returns_a_continuation() {
        for script in [
            "cat >/dev/null; exit 1",
            "cat >/dev/null; printf short",
            "cat >/dev/null; head -c 321 /dev/zero",
            "exec sleep 2",
        ] {
            let worker = Command::new("sh")
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            assert!(
                finish_mode(worker, &[42; 1968], Duration::from_millis(300), false)
                    .await
                    .is_err()
            );
        }
    }
}
