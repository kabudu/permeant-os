//! Fenced PAS1 continuation with optional service state and durable tool intent.
use anyhow::{ensure, Context, Result};
#[path = "seed_ledger.rs"]
pub(crate) mod authority;
use chrono::Utc;
use permeant_ember::{Ember, Precision};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, IsTerminal, Read},
    net::SocketAddrV4,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use usxf_core::{agent_seed::ReplayPair, compute_sha256};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    agent: String,
    cluster: String,
    endpoints: [SocketAddrV4; 3],
    tls: PathBuf,
    snapshot: PathBuf,
    #[serde(default, alias = "python")]
    mlx_python: PathBuf,
    #[serde(default)]
    mlx_script: PathBuf,
    runtime: Option<RuntimeBundle>,
    ember_tokens: usize,
    runtime_tokens: usize,
    #[serde(default)]
    continuous: bool,
    replay_key_file: Option<PathBuf>,
    #[serde(default)]
    service: bool,
    #[serde(default = "default_tools")]
    allowed_tools: Vec<Tool>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeBundle {
    bundle: PathBuf,
    sha256: String,
}

#[derive(Clone, Copy, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Tool {
    ArchiveTokens,
    PublishJson,
    PostgresReport,
}

fn default_tools() -> Vec<Tool> {
    vec![Tool::ArchiveTokens]
}

impl Config {
    fn validate_runtime(&self) -> Result<()> {
        ensure!(
            self.runtime_tokens <= 128,
            "runtime stage exceeds 128 tokens"
        );
        if let Some(runtime) = &self.runtime {
            ensure!(
                self.runtime_tokens > 0
                    && runtime.bundle.is_absolute()
                    && runtime.sha256.len() == 64
                    && runtime
                        .sha256
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "configure a runtime stage, absolute bundle and lowercase SHA-256"
            );
        }
        if self.continuous && self.runtime_tokens > 0 {
            ensure!(self.service && self.runtime.is_some() && self.runtime_tokens < self.ember_tokens,
                "continuous handoff requires a service, approved bundle and at least one Ember token");
        }
        Ok(())
    }

    fn split(&self, remaining: usize) -> (usize, usize) {
        // Always leave a bridge token for independent MLX verification.
        let tail = self.runtime_tokens.min(remaining.saturating_sub(1));
        (remaining - tail, tail)
    }

    fn validate_service(&self) -> Result<()> {
        ensure!(
            self.continuous
                && self.replay_key_file.is_some()
                && (2..=128).contains(&self.ember_tokens)
                && self.agent.len() <= 63
                && !self.agent.is_empty()
                && self
                    .agent
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "service requires a short agent name, continuous mode and a private replay key"
        );
        Ok(())
    }
}

fn replay_key(path: &Path) -> Result<[u8; 32]> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() == 32,
        "expected 32 raw key bytes"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "use a private replay key file"
        );
    }
    let mut key = [0; 32];
    (&file).read_exact(&mut key)?;
    Ok(key)
}

fn now() -> Result<u64> {
    Ok(Utc::now().timestamp().try_into()?)
}

fn bounded(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(65537)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "file exceeds 64 KiB");
    Ok(bytes)
}

fn worker(python: &Path, script: &str, isolated: bool) -> Result<tokio::process::Child> {
    let mut command = Command::new(python);
    if isolated {
        command.arg("-S");
    }
    command
        .args(["-I", "-B", "-c", script])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HF_HUB_OFFLINE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("cannot start local Python worker")
}

async fn ledger(cfg: &Config, request: &Value) -> Result<Value> {
    let client = authority::Ledger::new(cfg.endpoints, &cfg.cluster, &cfg.tls)?;
    timeout(Duration::from_secs(35), client.run(request))
        .await
        .context("quorum operation timed out")?
}

pub(super) const MLX_PIN: &str =
    "sha256:0b5947b0ecffc8bba5c9d937bf1ee73d171f6e50d5350b8ff0877a7db8fe41d9";

struct Runtime {
    child: tokio::process::Child,
    _stage: Option<tempfile::TempDir>,
}

impl Runtime {
    async fn start(cfg: &Config) -> Result<Self> {
        let bytes = bounded(&cfg.mlx_script).context("read MLX adapter")?;
        ensure!(
            compute_sha256(&bytes) == MLX_PIN,
            "use the seed_mlx.py shipped with this build"
        );
        let script = format!(
            "__name__='permeant_mlx'\n{}\nrun_handoffs()",
            std::str::from_utf8(&bytes)?
        );
        let mut init = json!({"snapshot":cfg.snapshot});
        let stage = if let Some(bundle) = &cfg.runtime {
            let root = tempfile::tempdir()?;
            init["bundle"] = json!(bundle.bundle);
            init["pin"] = json!(bundle.sha256);
            init["root"] = json!(root.path());
            Some(root)
        } else {
            None
        };
        let child = worker(&cfg.mlx_python, &script, stage.is_some())?;
        let mut runtime = Self {
            child,
            _stage: stage,
        };
        ensure!(
            runtime
                .exchange(init)
                .await
                .context("check approved MLX bundle, snapshot and interpreter")?
                == true,
            "runtime unavailable"
        );
        Ok(runtime)
    }

    async fn exchange(&mut self, frame: Value) -> Result<Value> {
        use tokio::io::{AsyncBufReadExt, BufReader};
        timeout(Duration::from_secs(45), async {
            let mut data = serde_json::to_vec(&frame)?;
            ensure!(data.len() < 65535, "oversized handoff");
            data.push(b'\n');
            self.child
                .stdin
                .as_mut()
                .context("MLX input closed")?
                .write_all(&data)
                .await?;
            let out = self.child.stdout.as_mut().context("MLX output closed")?;
            let mut reply = Vec::new();
            BufReader::new(out.take(4096))
                .read_until(b'\n', &mut reply)
                .await?;
            ensure!(
                reply.last() == Some(&b'\n'),
                "missing or oversized MLX response"
            );
            serde_json::from_slice(&reply).context("invalid MLX response")
        })
        .await
        .context("MLX timeout")?
    }
}

fn checked_tail(replay: &Value, bridge: &[u32], count: usize) -> Result<Vec<u32>> {
    let mut ids = tokens(replay, bridge.len() + count)?;
    ensure!(
        ids.starts_with(bridge),
        "MLX disagrees with Ember; no result committed"
    );
    Ok(ids.split_off(bridge.len()))
}

#[cfg(test)]
#[test]
fn runtime_must_verify_every_bridge_id() {
    let replay = json!([17, 18, 19]);
    assert_eq!(checked_tail(&replay, &[17, 18], 1).unwrap(), [19]);
    assert!(checked_tail(&replay, &[17, 20], 1).is_err());
    assert!(checked_tail(&replay, &[17, 18], 2).is_err());
}

fn tokens(value: &Value, count: usize) -> Result<Vec<u32>> {
    let ids: Vec<u32> = serde_json::from_value(value.clone()).context("invalid token output")?;
    ensure!(
        ids.len() == count && ids.iter().all(|&id| id < 151936),
        "invalid continuation"
    );
    Ok(ids)
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Workflow {
    previous: Option<String>,
    updates: std::collections::BTreeMap<String, String>,
    tool: Tool,
}

impl Workflow {
    fn digest(&self, cfg: &Config) -> Result<String> {
        ensure!(
            cfg.service && cfg.allowed_tools.contains(&self.tool),
            "workflow tool not enabled"
        );
        ensure!(
            self.updates.len() <= 64
                && self
                    .updates
                    .iter()
                    .all(|(k, v)| !k.is_empty() && k.len() <= 64 && v.len() <= 1024)
                && self.previous.as_ref().is_none_or(|id| id
                    .strip_prefix("sha256:")
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))),
            "invalid workflow"
        );
        let data = serde_json::to_vec(&("workflow-v1", cfg.ember_tokens, self))?;
        ensure!(data.len() <= 8192, "workflow too large");
        Ok(compute_sha256(&data))
    }
}

async fn standby(
    cfg: &mut Config,
    warm: Option<&std::sync::Arc<Ember>>,
    prepared: &mut Option<permeant_ember::Prefill>,
) -> Result<(ReplayPair, Value, Option<Workflow>)> {
    ensure!(cfg.continuous, "--watch requires continuous publication");
    let key = replay_key(
        cfg.replay_key_file
            .as_deref()
            .context("configure replay_key_file")?,
    )?;
    let mut poll = json!({"watch":true,
        "policy":{"agent":cfg.agent,"request":""}});
    if cfg.service {
        poll["service"] = json!(cfg.agent);
    }
    // Retain the last responsive voter and TLS pool across watch polls.
    let client = authority::Ledger::new(cfg.endpoints, &cfg.cluster, &cfg.tls)?;
    let mut prepared_rev = Value::Null;
    loop {
        let mut reply = timeout(Duration::from_secs(35), client.run(&poll))
            .await
            .context("quorum operation timed out")??;
        if reply["waiting"] == true {
            let candidate = reply["candidate"].take();
            if candidate != prepared_rev {
                *prepared = None;
                prepared_rev = Value::Null;
            }
            // Always retry the ordinary inactive watch after a preview miss.
            if warm.is_some()
                && candidate.is_string()
                && candidate != prepared_rev
                && poll["prepare"].is_null()
            {
                poll["prepare"] = candidate;
            } else {
                poll["prepare"] = Value::Null;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        }
        let rev = reply["revision"].take();
        let mut backup = reply["backup"].take();
        ensure!(
            rev.is_string() && backup.is_object() && backup.get("key").is_none(),
            "invalid backup"
        );
        backup["key"] = json!(key);
        if reply["preparing"] == true {
            poll["prepare"] = Value::Null;
            *prepared = None;
            prepared_rev = rev;
            let engine = warm.context("missing standby")?.clone();
            backup
                .as_object_mut()
                .context("invalid backup")?
                .remove("workflow");
            let pair: ReplayPair = serde_json::from_value(backup)?;
            // One bounded private prefill. No generation, grant or effects.
            *prepared =
                Some(tokio::task::spawn_blocking(move || engine.prepare(&pair, now()?)).await??);
            continue;
        }
        if rev != prepared_rev {
            *prepared = None;
        }
        eprintln!(
            "{}",
            json!({"event":"publication_inactive","unix_ms":Utc::now().timestamp_millis(),"revision":rev})
        );
        if cfg.service {
            cfg.agent = reply["agent"].as_str().context("missing agent")?.to_owned();
        }
        let workflow = serde_json::from_value(
            backup
                .as_object_mut()
                .context("invalid backup")?
                .remove("workflow")
                .unwrap_or(Value::Null),
        )?;
        return Ok((serde_json::from_value(backup)?, rev, workflow));
    }
}

pub(super) async fn run(path: PathBuf, check: bool, watch: bool) -> Result<()> {
    ensure!(
        (watch || !io::stdin().is_terminal()) && (check || !io::stdout().is_terminal()),
        "pipe a private replay pair in and redirect the private result"
    );
    let cfg: Config = serde_json::from_slice(&bounded(&path).context("read recovery config")?)
        .context("invalid recovery config")?;
    authority::validate_cluster(&cfg.cluster, &cfg.endpoints)?;
    cfg.validate_runtime()?;
    ensure!(
        (1..=128).contains(&cfg.ember_tokens),
        "expected 1..128 Ember tokens"
    );
    if cfg.service {
        cfg.validate_service()?;
        ensure!(watch, "service mode requires --watch");
    }
    if !cfg.service {
        return recover(cfg, check, watch, None, None).await;
    }
    let prepare_runtime = async {
        if cfg.runtime_tokens > 0 {
            Runtime::start(&cfg).await.map(Some)
        } else {
            Ok(None)
        }
    };
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let weights = cfg.snapshot.join("model.safetensors");
    // Join both preparations even on failure. Never advertise readiness
    // or attempt a claim while either model is still being verified.
    let (runtime, engine) = tokio::join!(
        prepare_runtime,
        tokio::task::spawn_blocking(move || Ember::load_as(&weights, Precision::Mixed)),
    );
    let mut runtime = runtime?;
    let warm = std::sync::Arc::new(engine??);
    eprintln!("Ember standby ready");
    loop {
        let next = recover(
            cfg.clone(),
            false,
            true,
            Some(warm.clone()),
            runtime.as_mut(),
        );
        #[cfg(unix)]
        tokio::select! {
            result = next => result?,
            _ = terminate.recv() => return Ok(()),
            _ = tokio::signal::ctrl_c() => return Ok(()),
        }
        #[cfg(not(unix))]
        next.await?;
        eprintln!(
            "{}",
            json!({"event":"receipt_verified","unix_ms":Utc::now().timestamp_millis()})
        );
    }
}

async fn recover(
    mut cfg: Config,
    check: bool,
    watch: bool,
    warm: Option<std::sync::Arc<Ember>>,
    runtime: Option<&mut Runtime>,
) -> Result<()> {
    let service = cfg.agent.clone();
    let mut prepared = None;
    let (pair, observed, workflow) = if watch {
        standby(&mut cfg, warm.as_ref(), &mut prepared).await?
    } else {
        (super::read_replay()?, Value::Null, None)
    };
    let seed = pair
        .verify(now()?)
        .map_err(|_| anyhow::anyhow!("seed verification failed"))?;
    let b = &seed.boundary;
    if let Some(plan) = &workflow {
        ensure!(
            b.policy == plan.digest(&cfg)?,
            "workflow signature mismatch"
        );
    } else if cfg.service {
        ensure!(
            b.policy == compute_sha256(format!("greedy:{}", cfg.ember_tokens).as_bytes()),
            "missing workflow"
        );
    }
    if cfg.service {
        ensure!(
            b.request
                .strip_prefix("sha256:")
                .is_some_and(|id| cfg.agent == format!("{service}:{id}")),
            "wrong service request"
        );
    }
    let prefix = &seed.tokens[b.input_count as usize..];
    if cfg.continuous {
        ensure!(prefix.len() < cfg.ember_tokens, "request already complete");
        (cfg.ember_tokens, cfg.runtime_tokens) = cfg.split(cfg.ember_tokens - prefix.len());
    }
    let count = cfg.ember_tokens + cfg.runtime_tokens;
    ensure!(
        cfg.agent == b.agent && seed.tokens.len() + count <= 2048,
        "wrong agent or insufficient context"
    );
    let mode = [Precision::F32, Precision::Mixed]
        .into_iter()
        .find(|m| m.profile() == b.profile)
        .context("unsupported Ember profile")?;
    mode.preflight(&pair, now()?, cfg.ember_tokens)?;
    // Only the service retains a verified worker across requests.
    let mut policy = json!({"agent":b.agent,"head":pair.records[1].pin,
        "signer":compute_sha256(&pair.signer),"epoch":b.epoch,"request":b.request,
        "ember_tokens":cfg.ember_tokens,"runtime_tokens":cfg.runtime_tokens});
    if cfg.continuous {
        policy["published_tokens"] = json!(prefix.len());
    }
    if cfg.service {
        policy["service"] = json!(service);
        if let Some(plan) = workflow {
            policy["workflow"] = json!(plan);
        }
    }
    let expires = b.expires.min(pair.records[0].expected.expires);
    let mut request = json!({"check":check,
        "policy":policy,"expires":expires});
    if cfg.service {
        request["service"] = json!(service);
    }
    if watch {
        request["observed"] = observed;
    }
    let reply = ledger(&cfg, &request)
        .await
        .context("cannot authorise recovery")?;
    if check {
        ensure!(reply["approved"] == true, "missing approval");
        if cfg.runtime_tokens == 0 {
            let weights = cfg.snapshot.join("model.safetensors");
            tokio::task::spawn_blocking(move || Ember::load_as(&weights, mode)).await??;
            ensure!(expires.saturating_sub(now()?) >= 7, "seed expiring");
            println!("Seed verified. Quorum approval and Ember checked. No ownership or writes.");
            return Ok(());
        }
        Runtime::start(&cfg).await?;
        println!("Seed verified. Quorum approval and MLX checked. No ownership or writes.");
        return Ok(());
    }
    let receipt = if let Some(existing) = reply.get("receipt") {
        existing.clone()
    } else {
        let grant = reply.get("grant").context("no quorum grant")?;
        ensure!(
            grant["revision"].is_string() && grant["source"].is_string(),
            "invalid grant"
        );
        request["grant"] = grant.clone();
        let weights = cfg.snapshot.join("model.safetensors");
        let n = cfg.ember_tokens;
        let decode = tokio::task::spawn_blocking(move || -> Result<_> {
            let engine = match warm {
                Some(engine) => engine,
                None => std::sync::Arc::new(Ember::load_as(&weights, mode)?),
            };
            let ids = match prepared {
                Some(ready) => engine.resume_prepared(&pair, now()?, n, ready)?,
                None => engine.resume(&pair, now()?, n)?,
            }
            .tokens;
            Ok((pair, ids))
        });
        // Both engines start from the verified history, after the grant.
        // MLX receives only the bridge length, not Ember's answers.
        let replay = async {
            if cfg.runtime_tokens == 0 {
                return Ok::<_, anyhow::Error>(None);
            }
            let worker = json!({"history":seed.tokens,"bridge_count":n,"count":cfg.runtime_tokens});
            let mut local;
            let engine = match runtime {
                Some(engine) => engine,
                None => {
                    local = Runtime::start(&cfg).await?;
                    &mut local
                }
            };
            engine
                .exchange(worker)
                .await
                .context("MLX handoff failed; no result committed")
                .map(Some)
        };
        let (decoded, continuation) = tokio::join!(decode, replay);
        let (pair, bridge) = decoded?.context("Ember recovery failed; source remains fenced")?;
        mode.preflight(&pair, now()?, n)?;
        let mut ids = if cfg.continuous {
            prefix.to_vec()
        } else {
            vec![]
        };
        ids.extend_from_slice(&bridge);
        if let Some(replay) = continuation? {
            ids.extend(checked_tail(&replay, &bridge, cfg.runtime_tokens)?);
        }
        mode.preflight(&pair, now()?, n)?;
        request["receipt"] = json!({"policy":policy,"epoch":pair.fenced_epoch,
            "fence_revision":grant["revision"],"cursor":seed.tokens.len()+count,"tokens":ids});
        let result = ledger(&cfg, &request)
            .await
            .context("commit unconfirmed; retry this same request")?;
        ensure!(
            result["receipt"] == request["receipt"],
            "unconfirmed result"
        );
        result["receipt"].clone()
    };
    let source_receipt = cfg.continuous
        && receipt["epoch"] == b.epoch
        && receipt["source_revision"].is_string()
        && receipt.get("fence_revision").is_none();
    ensure!(
        receipt["policy"] == policy
            && receipt["cursor"] == seed.tokens.len() + count
            && (source_receipt
                || (receipt["epoch"] == b.epoch + 1 && receipt["fence_revision"].is_string())),
        "receipt does not match the approved request"
    );
    let ids = tokens(
        &receipt["tokens"],
        count + if cfg.continuous { prefix.len() } else { 0 },
    )?;
    ensure!(
        !cfg.continuous || ids.starts_with(prefix),
        "receipt history mismatch"
    );
    ensure!(now()? < expires, "seed expired");
    serde_json::to_writer(io::stdout().lock(), &receipt)?;
    if cfg.service {
        println!();
    }
    Ok(())
}

#[cfg(unix)]
#[path = "seed_publish.rs"]
pub(super) mod publish;
