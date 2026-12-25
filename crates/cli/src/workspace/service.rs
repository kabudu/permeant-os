//! Explicit opt-in local process supervision. No quorum or tool authority.
use super::{bounded, head, private, publish, Location, Snapshot};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rustix::process::{kill_process_group, test_kill_process_group, Pid, Signal};
use serde::Deserialize;
use serde_json::json;
use std::{
    fs::{self, File, OpenOptions},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Agent {
    Codex,
    Neon,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    repo: PathBuf,
    standby: PathBuf,
    output: PathBuf,
    key: PathBuf,
    state: PathBuf,
    source: Agent,
    replacement: Agent,
    codex: PathBuf,
    neon: PathBuf,
    files: Vec<String>,
    task: String,
}

struct Worker {
    child: Child,
    group: Pid,
}

impl Worker {
    fn start(job: &Job, agent: Agent, root: &Path, request: &str) -> Result<Self> {
        let mut cmd = match agent {
            Agent::Codex => {
                let mut c = Command::new(&job.codex);
                c.args([
                    "exec",
                    "--ephemeral",
                    "--ignore-user-config",
                    "--no-read-memories",
                    "--no-subagents",
                    "--skip-git-repo-check",
                    "--sandbox",
                    "workspace-write",
                    "--web-search",
                    "disabled",
                ]);
                c
            }
            Agent::Neon => {
                let mut c = Command::new(&job.neon);
                c.args([
                    "--no-server",
                    "--model",
                    "gemini-4-neon-high",
                    "--sandbox",
                    "--mode",
                    "accept-edits",
                    "--disable-slash-commands",
                    "--print",
                ]);
                c
            }
        };
        let child = cmd
            .arg(request)
            .current_dir(root)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let group = Pid::from_raw(child.id().try_into()?).context("invalid child PID")?;
        let worker = Self { child, group };
        println!(
            "{}",
            json!({"event":"started","agent":agent,"pid":worker.child.id()})
        );
        Ok(worker)
    }

    fn status(&mut self) -> Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            for _ in 0..50 {
                if test_kill_process_group(self.group) == Err(rustix::io::Errno::SRCH) {
                    return Ok(status);
                }
                thread::sleep(Duration::from_millis(20));
            }
            anyhow::bail!("agent group still active; refusing handoff");
        }
        Ok(None)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = kill_process_group(self.group, Signal::KILL);
            let _ = self.child.wait();
        }
    }
}

fn request(snap: &Snapshot) -> Result<String> {
    let mut prompt = snap.task.clone();
    for (name, file) in &snap.files {
        if let Some(file) = file {
            let bytes = STANDARD.decode(&file.content)?;
            ensure!(
                prompt.len() + bytes.len() + name.len() + 32 <= 96 * 1024,
                "workspace prompt too large"
            );
            prompt.push_str(&format!("\nExisting file {name}:\n"));
            prompt.push_str(std::str::from_utf8(&bytes).context("workspace agents require text")?);
        }
    }
    ensure!(!prompt.contains('\0'), "invalid prompt");
    Ok(prompt)
}

fn supervise(path: PathBuf, stop: &AtomicBool) -> Result<()> {
    let job: Job = serde_json::from_slice(&bounded(private(&path)?, 128 * 1024)?)?;
    ensure!(
        !job.task.trim().is_empty()
            && job.task.len() <= 16384
            && !job.task.trim_start().starts_with('-')
            && (1..=256).contains(&job.files.len())
            && job.source != job.replacement,
        "invalid workspace job"
    );
    let mut source = Location {
        repo: job.repo.clone(),
        key: job.key.clone(),
        state: job.state.clone(),
    };
    let keys = source.prepare(true)?;
    let mut standby = Location {
        repo: job.standby.clone(),
        key: job.key.clone(),
        state: source.state.clone(),
    };
    standby.prepare(false)?;
    let output = job.output.canonicalize()?;
    ensure!(
        !source.repo.starts_with(&standby.repo)
            && !standby.repo.starts_with(&source.repo)
            && output.is_dir()
            && !output.starts_with(&source.repo)
            && !output.starts_with(&standby.repo)
            && !output.starts_with(&source.state),
        "use separate checkout paths"
    );
    for tool in [&job.codex, &job.neon] {
        ensure!(
            tool.is_absolute() && tool.is_file() && !tool.canonicalize()?.starts_with(&source.repo),
            "agent programs must be absolute external files"
        );
    }
    let lock = File::open(&source.state)?;
    lock.try_lock().context("protection already active")?;
    ensure!(
        fs::read_dir(&source.state)?.next().is_none(),
        "job state already used; refusing replay"
    );
    let base = head(&source.repo)?;
    ensure!(base == head(&standby.repo)?, "standby HEAD differs");
    let root = File::open(&source.repo)?;
    let scan = || source.scan(&root, &base, &job.task, &job.files);
    let mut sample = scan()?;
    let interval = Duration::from_millis(100);
    thread::sleep(interval);
    ensure!(sample == scan()?, "workspace changed during setup");
    let initial = request(&sample)?;
    // Claim before either external process can start. Do not retry an uncertain launch.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(source.state.join("claimed"))?
        .sync_all()?;
    lock.sync_all()?;
    let mut latest = keys.seal(&sample)?;
    publish(&source.state, &latest)?;
    let mut previous = sample;
    sample = scan()?;
    ensure!(!stop.load(Ordering::Acquire), "cancelled");
    let mut worker = Worker::start(&job, job.source, &source.repo, &initial)?;
    let mut changed = false;
    loop {
        thread::sleep(interval);
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(status) = worker.status()? {
            if status.success() {
                println!("{}", json!({"event":"source_finished"}));
                return Ok(());
            }
            ensure!(changed, "agent failed before publishing work");
            break;
        }
        let fresh = scan()?;
        if fresh == sample && fresh != previous {
            request(&fresh)?;
            latest = keys.seal(&fresh)?;
            publish(&source.state, &latest)?;
            previous = sample;
            changed = true;
            println!(
                "{}",
                json!({"event":"checkpoint","bytes":latest.len(),"base":base})
            );
        }
        sample = fresh;
    }

    let start = Instant::now();
    println!("{}", json!({"event":"source_lost"}));
    let packet = source.state.join("latest");
    let restored = keys.read(&packet)?;
    ensure!(
        restored == previous && bounded(private(&packet)?, super::WIRE)? == latest,
        "unexpected checkpoint"
    );
    let checkout = standby.checkout(&restored, output)?;
    println!(
        "{}",
        json!({"event":"restored","checkout":checkout,"restore_ms":start.elapsed().as_millis()})
    );
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut next = Worker::start(&job, job.replacement, &checkout, &request(&restored)?)?;
    while !stop.load(Ordering::Acquire) {
        if let Some(status) = next.status()? {
            ensure!(
                status.success(),
                "replacement failed; inspect recovered checkout"
            );
            println!(
                "{}",
                json!({"event":"replacement_finished","elapsed_ms":start.elapsed().as_millis()})
            );
            return Ok(());
        }
        thread::sleep(interval);
    }
    Ok(())
}

pub(crate) async fn run(path: PathBuf) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let token = stop.clone();
    let mut sig = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut service = tokio::task::spawn_blocking(move || supervise(path, &token));
    tokio::select! {
        result=&mut service=>return result?,
        _=sig.recv()=>(),
        _=tokio::signal::ctrl_c()=>(),
    }
    stop.store(true, Ordering::Release);
    service.await?
}
