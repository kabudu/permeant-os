//! Opt-in Git working-tree checkpoints, not model state or execution leases.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::RngCore;
use rustix::fs::{openat, Mode, OFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
use usxf_core::{open_packet, seal_packet, EncryptedEnvelope, SigningKey};

pub(super) mod service;

const LIMIT: usize = 8 * 1024 * 1024;
const WIRE: usize = LIMIT * 2;
const MAGIC: &[u8] = b"PermeantOS/workspace/1\0";

#[derive(clap::Subcommand, Debug)]
pub(super) enum Action {
    /// Create a private checkpoint key (new file outside the repository)
    Keygen { key: PathBuf },
    /// Publish stable snapshots until stopped; paths are exact, relative to the repo
    Watch {
        #[command(flatten)]
        location: Location,
        /// Original task description, not a command
        #[arg(long)]
        task: String,
        /// Capture once and exit
        #[arg(long)]
        once: bool,
        /// Time between samples, in milliseconds
        #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(50..=60000))]
        interval_ms: u64,
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// Reconstruct in a new private clone and print its path and task as JSON
    Restore {
        #[command(flatten)]
        location: Location,
        /// Existing directory for the new checkout
        #[arg(long)]
        into: PathBuf,
        /// Use the previous stable generation
        #[arg(long)]
        previous: bool,
    },
}

#[derive(clap::Args, Debug)]
pub(super) struct Location {
    /// Local Git repository root with the base commit
    #[arg(long)]
    repo: PathBuf,
    /// Dedicated private directory outside the repository
    #[arg(long)]
    state: PathBuf,
    /// Private key file, separate from the checkpoint directory
    #[arg(long)]
    key: PathBuf,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    content: String,
    executable: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    base: String,
    task: String,
    files: BTreeMap<String, Option<Entry>>,
}

struct Keys {
    aes: [u8; 32],
    signer: SigningKey,
}

fn bounded(file: File, max: usize) -> Result<Vec<u8>> {
    ensure!(file.metadata()?.is_file(), "not a regular file");
    let mut bytes = Vec::new();
    file.take((max + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "checkpoint limit exceeded");
    Ok(bytes)
}

fn private(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(
        file.metadata()?.mode() & 0o077 == 0,
        "{} must be private",
        path.display()
    );
    Ok(file)
}

impl Keys {
    fn load(path: &Path) -> Result<Self> {
        let bytes = bounded(private(path)?, 64)?;
        ensure!(bytes.len() == 64, "invalid key length");
        Ok(Self {
            aes: bytes[..32].try_into()?,
            signer: SigningKey::from_bytes(bytes[32..].try_into()?),
        })
    }

    fn seal(&self, snap: &Snapshot) -> Result<Vec<u8>> {
        let mut plain = MAGIC.to_vec();
        serde_json::to_writer(&mut plain, snap)?;
        let packet = seal_packet(&plain, &self.aes, &self.signer)?;
        let mut bytes = packet.nonce;
        bytes.extend(packet.signature);
        bytes.extend(packet.ciphertext);
        ensure!(bytes.len() <= WIRE, "checkpoint too large");
        Ok(bytes)
    }

    fn read(&self, path: &Path) -> Result<Snapshot> {
        let bytes = bounded(private(path)?, WIRE)?;
        ensure!(bytes.len() >= 92, "short checkpoint");
        let packet = EncryptedEnvelope {
            nonce: bytes[..12].to_vec(),
            signature: bytes[12..76].to_vec(),
            public_key: self.signer.verifying_key().to_bytes().to_vec(),
            ciphertext: bytes[76..].to_vec(),
        };
        let plain = open_packet(&packet, &self.aes)?;
        let body = plain
            .strip_prefix(MAGIC)
            .context("wrong checkpoint profile")?;
        Ok(serde_json::from_slice(body)?)
    }
}

fn validate(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 1024
            && !path.chars().any(char::is_control)
            && path
                .split('/')
                .all(|c| !matches!(c, "" | "." | "..") && !c.eq_ignore_ascii_case(".git")),
        "expected a relative file path outside .git"
    );
    Ok(())
}

fn capture(root: &File, path: &str, remaining: &mut usize) -> Result<Option<Entry>> {
    validate(path)?;
    let mut current = root.try_clone()?;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let mut flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        if parts.peek().is_some() {
            flags |= OFlags::DIRECTORY;
        }
        match openat(&current, part, flags, Mode::empty()) {
            Ok(fd) => current = File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let metadata = current.metadata()?;
    ensure!(metadata.nlink() == 1, "hard-linked files not supported");
    let bytes = bounded(current, *remaining)?;
    *remaining -= bytes.len();
    Ok(Some(Entry {
        content: STANDARD.encode(bytes),
        executable: metadata.mode() & 0o111 != 0,
    }))
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "--no-replace-objects",
        ])
        .args(args)
        .output()?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim_end().to_owned())
}

fn head(root: &Path) -> Result<String> {
    git(root, &["rev-parse", "--verify", "HEAD^{commit}"])
}

fn publish(state: &Path, bytes: &[u8]) -> Result<()> {
    let latest = state.join("latest");
    let mut next = tempfile::NamedTempFile::new_in(state)?;
    next.write_all(bytes)?;
    next.as_file().sync_all()?;
    if latest.try_exists()? {
        let mut backup = tempfile::NamedTempFile::new_in(state)?;
        backup.write_all(&bounded(private(&latest)?, WIRE)?)?;
        backup.as_file().sync_all()?;
        backup.persist(state.join("previous"))?;
    }
    next.persist(latest)?;
    File::open(state)?.sync_all()?;
    Ok(())
}

impl Location {
    fn scan(&self, root: &File, base: &str, task: &str, files: &[String]) -> Result<Snapshot> {
        let mut remaining = LIMIT;
        let mut entries = BTreeMap::new();
        for path in files {
            let item =
                capture(root, path, &mut remaining).with_context(|| format!("capture {path}"))?;
            ensure!(
                entries.insert(path.clone(), item).is_none(),
                "duplicate path"
            );
        }
        ensure!(
            head(&self.repo)? == base,
            "HEAD changed; start a new checkpoint directory"
        );
        Ok(Snapshot {
            base: base.to_owned(),
            task: task.to_owned(),
            files: entries,
        })
    }

    fn prepare(&mut self, create: bool) -> Result<Keys> {
        self.repo = self.repo.canonicalize()?;
        ensure!(
            git(&self.repo, &["rev-parse", "--show-toplevel"])?
                == self.repo.to_str().context("non-UTF8 root")?,
            "--repo must be a Git working tree root"
        );
        let keys = Keys::load(&self.key)?;
        let key = self.key.canonicalize()?;
        ensure!(
            !key.starts_with(&self.repo),
            "keep the key outside the repository"
        );
        if create && !self.state.try_exists()? {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&self.state)?;
        }
        self.state = self.state.canonicalize()?;
        ensure!(
            !self.state.starts_with(&self.repo)
                && !key.starts_with(&self.state)
                && private(&self.state)?.metadata()?.is_dir(),
            "use a separate private state directory"
        );
        Ok(keys)
    }

    fn watch(
        mut self,
        task: String,
        files: Vec<String>,
        once: bool,
        interval: Duration,
    ) -> Result<()> {
        ensure!(
            !task.trim().is_empty() && task.len() <= 16384 && (1..=256).contains(&files.len()),
            "invalid task or path count"
        );
        let keys = self.prepare(true)?;
        let lock = File::open(&self.state)?;
        lock.try_lock()
            .context("cannot acquire exclusive checkpoint writer lock")?;
        let root = File::open(&self.repo)?;
        let base = head(&self.repo)?;
        let scan = || self.scan(&root, &base, &task, &files);
        let latest = self.state.join("latest");
        let mut prior = if latest.try_exists()? {
            let snap = keys.read(&latest)?;
            let requested = scan()?;
            ensure!(
                snap.base == base
                    && snap.task == task
                    && snap.files.keys().eq(requested.files.keys()),
                "checkpoint belongs to another task, scope or commit"
            );
            Some(snap)
        } else {
            None
        };
        let mut sample = scan()?;
        loop {
            thread::sleep(interval);
            let fresh = scan()?;
            if fresh == sample {
                if prior.as_ref() != Some(&fresh) {
                    let bytes = keys.seal(&fresh)?;
                    publish(&self.state, &bytes)?;
                    println!(
                        "{}",
                        serde_json::json!({"base":base,"bytes":bytes.len(),"files":files.len()})
                    );
                    prior = Some(sample);
                }
                if once {
                    return Ok(());
                }
            } else {
                ensure!(!once, "workspace changed during capture; retry");
            }
            sample = fresh;
        }
    }

    fn restore(mut self, into: PathBuf, previous: bool) -> Result<()> {
        let keys = self.prepare(false)?;
        let snap = keys.read(
            &self
                .state
                .join(if previous { "previous" } else { "latest" }),
        )?;
        let path = self.checkout(&snap, into)?;
        println!(
            "{}",
            serde_json::json!({"checkout":path,"task":snap.task,"base":snap.base,"paths":snap.files.keys().collect::<Vec<_>>()})
        );
        Ok(())
    }

    fn checkout(&self, snap: &Snapshot, into: PathBuf) -> Result<PathBuf> {
        ensure!(
            matches!(snap.base.len(), 40 | 64) && snap.base.bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid base"
        );
        let into = into.canonicalize()?;
        ensure!(
            !into.starts_with(&self.repo) && !into.starts_with(&self.state),
            "choose an independent output directory"
        );
        let dir = tempfile::Builder::new()
            .prefix("recovered-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(into)?;
        let root = dir.path();
        git(
            root,
            &[
                "clone",
                "--no-checkout",
                "--no-hardlinks",
                "--",
                self.repo.to_str().context("invalid root")?,
                ".",
            ],
        )?;
        git(root, &["checkout", "--detach", &snap.base])?;
        ensure!(head(root)? == snap.base, "wrong checkout");
        for (path, entry) in &snap.files {
            apply(root, path, entry.as_ref())?;
        }
        Ok(dir.keep())
    }
}

fn apply(root: &Path, path: &str, entry: Option<&Entry>) -> Result<()> {
    validate(path)?;
    let mut parent = root.to_owned();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        parent.push(part);
        if parts.peek().is_none() {
            break;
        }
        match fs::symlink_metadata(&parent) {
            Ok(m) => ensure!(
                m.is_dir() && parent.canonicalize()? != root.join(".git"),
                "unsafe parent"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if entry.is_none() {
                    return Ok(());
                }
                fs::create_dir(&parent)?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    match fs::symlink_metadata(&parent) {
        Ok(m) => {
            ensure!(m.is_file() && m.nlink() == 1, "not a regular checkout file");
            fs::remove_file(&parent)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    if let Some(item) = entry {
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(if item.executable { 0o755 } else { 0o644 })
            .open(parent)?;
        f.write_all(&STANDARD.decode(&item.content)?)?;
    }
    Ok(())
}

impl Action {
    pub(super) fn run(self) -> Result<()> {
        match self {
            Self::Keygen { key } => {
                let mut bytes = [0; 64];
                rand::rngs::OsRng.try_fill_bytes(&mut bytes)?;
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(key)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                Ok(())
            }
            Self::Watch {
                location,
                task,
                files,
                once,
                interval_ms,
            } => location.watch(task, files, once, Duration::from_millis(interval_ms)),
            Self::Restore {
                location,
                into,
                previous,
            } => location.restore(into, previous),
        }
    }
}
