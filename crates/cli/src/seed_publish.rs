//! Independent publication gateway. The source supplies token IDs only.
use super::{bounded, ledger, now, Config};
use anyhow::{ensure, Context, Result};
use permeant_ember::{Ember, Precision};
use permeant_orchestrator::seed::history_digest;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, BufRead, IsTerminal, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary},
    compute_sha256, SigningKey,
};

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Trusted continuous recovery configuration
    #[arg(long)]
    config: PathBuf,
    /// Trusted job file, or - for a service socket's first JSON line
    #[arg(long)]
    job: PathBuf,
    /// New private directory for immutable verified replay pairs
    #[arg(long)]
    state_dir: PathBuf,
    /// Run seed-recover on early EOF or a divergent token
    #[arg(long)]
    recover_on_loss: bool,
    /// Maximum wait per source token before treating the stream as interrupted
    #[arg(long, default_value_t=30, value_parser=clap::value_parser!(u64).range(1..=300))]
    idle_seconds: u64,
    /// Validate the job and model locally without publishing
    #[arg(long, conflicts_with = "recover_on_loss")]
    check: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    workflow: Option<super::Workflow>,
    session: String,
    request: String,
    epoch: u64,
    prompt: Vec<u32>,
}

fn record(seed: &AgentSeedV1, key: &[u8; 32], signer: &SigningKey) -> Result<Value> {
    let wire = seed.seal(key, signer)?;
    Ok(
        json!({"wire":wire,"pin":compute_sha256(&wire),"expected":seed.boundary,
        "tokens_sha256":history_digest(&seed.tokens)?}),
    )
}

fn persist(root: &Path, name: &str, pair: &Value) -> Result<PathBuf> {
    let path = root.join(name);
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut temp, pair)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&path)?;
    File::open(root)?.sync_all()?;
    Ok(path)
}

impl Args {
    pub(crate) async fn run(self) -> Result<()> {
        let mut cfg: Config = serde_json::from_slice(&bounded(&self.config)?)?;
        let raw = if self.job == Path::new("-") {
            ensure!(cfg.service, "inline job requires service mode");
            let mut line = Vec::new();
            io::stdin()
                .lock()
                .take(65537)
                .read_until(b'\n', &mut line)?;
            ensure!(
                line.len() <= 65536 && line.last() == Some(&b'\n'),
                "invalid job frame"
            );
            line
        } else {
            bounded(&self.job)?
        };
        let job: Job = serde_json::from_slice(&raw).context("invalid job")?;
        let service = cfg.agent.clone();
        if cfg.service {
            cfg.validate_service()?;
            cfg.agent = format!(
                "{}:{}",
                service,
                job.request
                    .strip_prefix("sha256:")
                    .context("invalid request")?
            );
        }
        ensure!(
            cfg.continuous && (2..=128).contains(&cfg.ember_tokens),
            "set continuous=true and ember_tokens=2..128"
        );
        cfg.validate_runtime()?;
        super::authority::validate_cluster(&cfg.cluster, &cfg.endpoints)?;
        ensure!(
            !job.prompt.is_empty()
                && job.prompt.len() + cfg.ember_tokens <= 2048
                && job.prompt.iter().all(|&i| i < 151936)
                && job.epoch < u64::MAX,
            "invalid job bounds"
        );
        ensure!(
            !self.recover_on_loss || cfg.replay_key_file.is_none(),
            "use seed-recover --watch on an independent target instead of --recover-on-loss"
        );
        let key = cfg
            .replay_key_file
            .as_deref()
            .map(super::replay_key)
            .transpose()?
            .unwrap_or_else(rand::random);
        let mode = Precision::Mixed;
        let prompt_digest = history_digest(&job.prompt)?;
        let issued = now()?;
        let size = u32::try_from(job.prompt.len())?;
        let mut seed = AgentSeedV1 {
            tokens: job.prompt.clone(),
            boundary: Boundary {
                agent: cfg.agent.clone(),
                session: job.session,
                generation: 1,
                predecessor: None,
                epoch: job.epoch,
                issued,
                expires: issued + 600,
                profile: mode.profile(),
                policy: if let Some(plan) = &job.workflow {
                    plan.digest(&cfg)?
                } else {
                    compute_sha256(format!("greedy:{}", cfg.ember_tokens).as_bytes())
                },
                memory: prompt_digest.clone(),
                witness: prompt_digest,
                objective: "continue".into(),
                cursor: 0,
                operation: "greedy".into(),
                request: job.request,
                input_count: size,
                evaluated_count: size,
            },
        };
        seed.boundary.validate_metadata()?;
        let engine = Ember::load_as(&cfg.snapshot.join("model.safetensors"), mode)?;
        if self.check {
            println!("Job and Ember weights verified. No publication.");
            return Ok(());
        }
        ensure!(
            !io::stdin().is_terminal() && !io::stdout().is_terminal(),
            "use a private stream and redirect the receipt"
        );
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&self.state_dir)
            .context("use a new state directory")?;
        let signer = SigningKey::from_bytes(&rand::random());
        let public = signer.verifying_key().to_bytes();
        let base = record(&seed, &key, &signer)?;
        seed.boundary.generation = 2;
        seed.boundary.predecessor = Some(base["pin"].as_str().context("missing pin")?.to_owned());
        let count = cfg.ember_tokens;
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let witness = tokio::task::spawn_blocking(move || {
            engine.stream_greedy(&job.prompt, count, |id| {
                tx.blocking_send(id)
                    .map_err(|_| anyhow::anyhow!("stream ended"))
            })
        });

        let mut request = json!({"expires":seed.boundary.expires,"publish":null});
        let mut latest = None;
        // Don't strand the async runtime on an uncancellable stdin read.
        let (source, mut frames) = tokio::sync::mpsc::channel(1);
        std::thread::spawn(move || -> io::Result<()> {
            let mut stream = io::stdin().lock();
            for _ in 0..count {
                let mut frame = Vec::new();
                (&mut stream).take(17).read_until(b'\n', &mut frame)?;
                let input = if frame.last() == Some(&b'\n') {
                    serde_json::from_slice::<u32>(&frame).ok()
                } else {
                    None
                };
                let Some(id) = input else { break };
                if source.blocking_send(id).is_err() {
                    break;
                }
            }
            Ok(())
        });
        for index in 1..=count {
            let input = tokio::time::timeout(
                std::time::Duration::from_secs(self.idle_seconds),
                frames.recv(),
            )
            .await
            .ok()
            .flatten();
            if input.is_none()
                || input != Some(rx.recv().await.context("independent witness stopped")?)
            {
                drop(rx);
                ensure!(
                    self.recover_on_loss,
                    "stream interrupted; automatic recovery not enabled"
                );
                let path = latest.context("no approved checkpoint yet")?;
                eprintln!(
                    "{}",
                    json!({"event":"loss","unix_ms":chrono::Utc::now().timestamp_millis()})
                );
                let status = tokio::process::Command::new(std::env::current_exe()?)
                    .arg("seed-recover")
                    .arg("--config")
                    .arg(&self.config)
                    .stdin(File::open(path)?)
                    .kill_on_drop(true)
                    .status()
                    .await?;
                ensure!(
                    status.success(),
                    "automatic recovery failed; retain private checkpoints"
                );
                return Ok(());
            }
            seed.tokens.push(input.context("incomplete frame")?);
            ensure!(now()? < seed.boundary.expires, "publication expired");
            if index == count {
                witness.await??;
                request["complete"] = json!({"policy":request["policy"],"epoch":job.epoch,
                    "source_revision":request["publish"],"cursor":seed.tokens.len(),"tokens":seed.tokens[size as usize..]});
                ledger(&cfg, &request).await?;
                serde_json::to_writer(io::stdout().lock(), &request["complete"])?;
                return Ok(());
            }
            seed.boundary.evaluated_count = u32::try_from(seed.tokens.len() - 1)?;
            seed.boundary.witness = history_digest(&seed.tokens)?;
            let head = record(&seed, &key, &signer)?;
            let pin = head["pin"].as_str().context("missing head")?;
            let pair =
                json!({"key":key,"signer":public,"records":[base,head],"fenced_epoch":job.epoch+1});
            let path = persist(&self.state_dir, &format!("{pin}.json"), &pair)?;
            let (ember, runtime) = cfg.split(count - index);
            request["policy"] = json!({"agent":cfg.agent,"head":pin,"signer":compute_sha256(&public),
                "epoch":job.epoch,"request":seed.boundary.request,"ember_tokens":ember,
                "runtime_tokens":runtime,"published_tokens":index});
            if cfg.service {
                request["service"] = json!(service);
                request["policy"]["service"] = json!(service);
            }
            if cfg.replay_key_file.is_some() {
                request["backup"] =
                    json!({"signer":public,"records":pair["records"],"fenced_epoch":job.epoch+1});
            }
            if let Some(plan) = &job.workflow {
                request["policy"]["workflow"] = json!(plan);
                request["backup"]["workflow"] = json!(plan);
            }
            let reply = ledger(&cfg, &request).await?;
            ensure!(reply["revision"].is_string(), "publication unconfirmed");
            request["publish"] = reply["revision"].clone();
            latest = Some(path);
            eprintln!(
                "{}",
                json!({"event":"published","tokens":index,"revision":reply["revision"],"unix_ms":chrono::Utc::now().timestamp_millis()})
            );
        }
        anyhow::bail!("missing result")
    }
}
