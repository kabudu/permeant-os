//! Launch only the measured synthetic drill, never provision or terminate hosts.
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File},
    io::Read,
    net::Ipv4Addr,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use usxf_core::compute_sha256;

#[derive(Debug, clap::Args)]
pub(super) struct Bundle {
    /// Private directory containing pinned scripts, prompts.json and trusted peers.conf
    #[arg(long)]
    work_dir: PathBuf,
    #[arg(long, default_value = "/opt/permeant/report_worker")]
    worker: PathBuf,
    /// Independent sha256:<hex> pin for the local EG10 worker
    #[arg(long)]
    worker_sha256: String,
}

#[derive(Debug, clap::Args)]
pub(super) struct Quorum {
    #[arg(long, value_parser = ["primary", "standby"])]
    role: String,
    #[arg(long, value_parser = ["inflight", "pregrant", "lostack"])]
    window: String,
    /// Three distinct private IPv4 addresses, in west, witness, primary order
    #[arg(long, required = true, num_args = 3)]
    voters: Vec<Ipv4Addr>,
}

const QUORUM: &[(&str, &str)] = &[
    (
        "ember_quorum.py",
        "sha256:8591bec341f195e30be5ccd86f8f1638dafcac92499f2d64326273bb52074f82",
    ),
    (
        "ember_windows.py",
        "sha256:cc9c61c2ea1a283df860c14fe02ea327e89fdaf19194083bb3d1656d600b393d",
    ),
    (
        "seed_ha.py",
        "sha256:2def6f22c7a2b96d154331c4e689092d2137498aa1a65643e313f6b0ca368338",
    ),
    (
        "seed_cross.py",
        "sha256:57ea59180f132007d2250c7aa128eabfc3414e6eb674830dfa32f6996dacd25a",
    ),
    (
        "seed_drill.py",
        "sha256:f70ab3556fffb7b88c832be137f65a8c17f8a5a4cfe9db43b1e3a0410400f3d1",
    ),
    ("seed_mlx.py", crate::seed_recover::MLX_PIN),
    (
        "seed_offhost.py",
        "sha256:5de2fa1493fe41f0c2bdaef0036813f484be4bc50d99dc867840d7b546c7cfc0",
    ),
    (
        "seed_quorum.py",
        "sha256:8260621413bc84011e67763ad12621159cee3e03c9056ce64a2f7c4c40bb0b36",
    ),
    (
        "seed_vllm.py",
        "sha256:92c286e871d2786ede9ec24b9ad7c281bd8b03222485542f90bbae67945e82bc",
    ),
];

const BUNDLE: &[(&str, &str)] = &[
    (
        "ember_failover.py",
        "sha256:2352a78c082f12b6c7f94ae9091c4577d27d2aad048a49f7f83ad882437178de",
    ),
    (
        "ember_compete.py",
        "sha256:49b11be3f0e80c080d5306a66094e36a6493978a1d81ef197b1d65238155dd21",
    ),
    (
        "ember_host_loss.py",
        "sha256:ee0bf46353a09ba58ddb20183d0f25b664385679292f902e7737b06eabe91226",
    ),
    (
        "ember_report_drill.py",
        "sha256:6f2846f01b482b3bdc2367aace6cbb29e51ab23ea966a913d26d742354d4eb65",
    ),
    (
        "prompts.json",
        "sha256:104703adef56bd1a3e208b583d2fd7a1d9e36081313799f7f518a10a508a1eca",
    ),
];

fn verified(path: &Path, pin: &str, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    ensure!(file.metadata()?.is_file(), "regular file required");
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit && compute_sha256(&bytes) == pin,
        "pin mismatch or oversized file: {}",
        path.display()
    );
    Ok(bytes)
}

impl Bundle {
    pub(super) fn run(self, quorum: Option<Quorum>) -> Result<()> {
        let dir = self
            .work_dir
            .canonicalize()
            .context("resolve drill directory")?;
        let mut extra = &[][..];
        if let Some(q) = &quorum {
            ensure!(
                q.voters.len() == 3
                    && q.voters
                        .iter()
                        .enumerate()
                        .all(|(i, ip)| ip.is_private() && !q.voters[..i].contains(ip)),
                "three distinct private voters required"
            );
            for name in ["client.ca", "client.crt", "client.key"] {
                ensure!(
                    dir.join("private").join(name).is_file(),
                    "missing private/{name}"
                );
            }
            extra = QUORUM;
        }
        ensure!(
            dir.is_dir() && dir.metadata()?.permissions().mode() & 0o077 == 0,
            "private work directory required (chmod 700)"
        );
        ensure!(
            dir.join("peers.conf").is_file(),
            "missing trusted peers.conf"
        );
        // Run copies of the exact bytes verified, with no other local Python imports.
        let stage = tempfile::tempdir_in(&dir)?;
        fs::copy(dir.join("peers.conf"), stage.path().join("peers.conf"))?;
        for &(name, digest) in BUNDLE.iter().chain(extra) {
            fs::write(
                stage.path().join(name),
                verified(&dir.join(name), digest, 1 << 20)?,
            )?;
        }
        let binary = stage.path().join("report_worker");
        fs::write(
            &binary,
            verified(&self.worker, &self.worker_sha256, 128 << 20)?,
        )?;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))?;
        // Reserve a fresh DB namespace atomically. Keep it even on failure.
        let run = dir.join("failover-run");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&run)
            .context("reserve failover-run; use a fresh work directory for each drill")?;
        let mut command = Command::new("python3");
        command
            .current_dir(stage.path())
            .args([
                "-I",
                "-B",
                "-u",
                "-c",
                r#"
import os, sys
os.umask(0o077)
sys.path.insert(0, sys.argv[1])
import ember_compete
ember_compete.WORKER = sys.argv[2]
from pathlib import Path
run = Path(sys.argv[3])
if len(sys.argv) == 4:
    import ember_failover
    ember_failover.supervise(run / "report.sqlite")
else:
    import ember_windows
    role, window, *addresses = sys.argv[4:]
    os.chdir(run)
    handler = {"primary": ember_windows.primary, "standby": ember_windows.standby}[role]
    handler(ember_windows.voters(addresses), window)
"#,
            ])
            .arg(stage.path())
            .arg(binary)
            .arg(&run)
            .stdin(Stdio::null());
        if let Some(q) = quorum {
            std::os::unix::fs::symlink(dir.join("private"), run.join("private"))?;
            for name in ["peers.conf", "prompts.json"] {
                fs::copy(stage.path().join(name), run.join(name))?;
            }
            command
                .arg(q.role)
                .arg(q.window)
                .args(q.voters.iter().map(ToString::to_string));
        }
        let status = command.status().context("launch EG10 supervisor")?;
        ensure!(status.success(), "EG10 failover drill failed: {status}");
        Ok(())
    }
}
