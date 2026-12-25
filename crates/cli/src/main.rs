#[cfg(all(feature = "ember", unix))]
mod ember_failover;
mod integrity_drill;
mod native;
mod seed_plan;
#[cfg(feature = "ember")]
mod seed_recover;
#[cfg(all(feature = "ember", unix))]
mod voter;
#[cfg(all(feature = "ember", unix))]
mod workspace;

use anyhow::{bail, Context, Result};
use chrono::Utc;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{timeout, Duration};

use permeant_extractor::extract_kv_cache;
use permeant_injector::KVConnectorBase_V1;
use permeant_orchestrator::{MigrationOrchestrator, ResourcePolicy};
use permeant_transpiler::{
    canonical_to_vllm_block_key, canonical_to_vllm_block_value, compute_optimal_scale,
    decode_qatq_phase2_transfer, dequantize_e4m3_scaled, encode_qatq_exact_f32le_transfer_profiled,
    quantize_e4m3_scaled, Tensor, QATQ_EXACT_F32LE_STORAGE, QATQ_PHASE2_STORAGE,
    RAW_F32LE_PASS_THROUGH_STORAGE,
};
use permeant_transport::{
    compute_crc32, recv_message, send_message, verify_chunk_crc32, AgentGraphBinding,
    AgentGraphBindingArtifact, AgentGraphBindingKvSpan, MigrationMessage, PayloadCodecMetadata,
};
use usxf_core::{
    compute_sha256, compute_token_block_hashes, open_packet, seal_packet, validate_header,
    AttentionType, ExchangeDtype, ModelCacheSpec, ModelIdentity, UsxfHeader,
};

#[derive(Parser, Debug)]
#[command(name = "permeant-cli", version, about = "Move and recover AI agents")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum TransferCodec {
    None,
    Fp8,
    Qatq,
}

impl TransferCodec {
    fn manifest_value(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fp8 => "fp8",
            Self::Qatq => "qatq",
        }
    }

    fn header_scheme(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Fp8 => Some("fp8"),
            Self::Qatq => Some("qatq"),
        }
    }
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Checkpoint and restore selected files from a Git working tree
    #[cfg(all(feature = "ember", unix))]
    #[command(subcommand)]
    Workspace(workspace::Action),
    /// Show built-in capabilities offline, without reading credentials
    Doctor {
        /// Print a single JSON object for scripts
        #[arg(long)]
        json: bool,
    },
    /// List recovery tests without starting one
    Drills,
    /// Serve one member of a fixed three-host native recovery quorum
    #[cfg(all(feature = "ember", unix))]
    Voter {
        /// Private voter settings, TLS directory and persistent database path
        #[arg(long)]
        config: PathBuf,
        /// First start only: create a new database (voter 1 bootstraps the roster)
        #[arg(long)]
        init: bool,
    },
    /// Deliver confirmed service effects to operator-approved destinations
    #[cfg(all(unix, feature = "ember"))]
    SeedArchive {
        /// Operator settings and mTLS paths
        #[arg(long)]
        config: PathBuf,
        /// Validate configuration and voting membership without delivering
        #[arg(long, conflicts_with = "once")]
        check: bool,
        /// Process at most one pending effect and exit
        #[arg(long)]
        once: bool,
    },
    /// Verify a live token stream and publish signed checkpoints
    #[cfg(all(unix, feature = "ember"))]
    SeedPublish(seed_recover::publish::Args),
    /// Recover a verified seed, fence the source and commit a continuation
    #[cfg(feature = "ember")]
    #[command(
        display_order = 1,
        after_help = "Standby:      permeant-cli seed-recover --config recovery.json --watch > receipt.json\nCheck first:  permeant-cli seed-recover --config recovery.json --check < pair.json\nRecover:      permeant-cli seed-recover --config recovery.json < pair.json > receipt.json\n\nToken recovery requires three native voters and local Ember (MLX only for runtime handoff). Writes one token result to the quorum.\nWorkflow jobs can queue a durable archive write. See docs/seed-recover.md for setup.\n\nUnix workspace supervision: --workspace --watch --config job.json (local Git task, no voters). See docs/workspace.md."
    )]
    SeedRecover {
        /// Trusted operator settings; never take configuration from the seed
        #[arg(long)]
        config: PathBuf,
        /// Check approval and local runtime without fencing or writing
        #[arg(long)]
        check: bool,
        /// Recover after publication stops; service mode watches successive jobs
        #[arg(long, conflicts_with = "check")]
        watch: bool,
        /// Supervise one local Git task instead of a quorum-backed token job
        #[cfg(unix)]
        #[arg(long, requires = "watch")]
        workspace: bool,
    },
    /// Test losing the source and its first replacement
    #[cfg(all(feature = "ember", unix))]
    EmberFailoverDrill(ember_failover::Bundle),
    /// Test a write in flight when the authority fails
    #[cfg(all(feature = "ember", unix))]
    EmberQuorumDrill {
        #[command(flatten)]
        bundle: ember_failover::Bundle,
        #[command(flatten)]
        quorum: ember_failover::Quorum,
    },
    /// Generate tokens locally without permission to write
    #[cfg(feature = "ember")]
    EmberResume {
        /// Require the original F32 profile
        #[arg(long, conflicts_with_all = ["mixed","int8"])]
        f32: bool,
        /// Native BF16 weights and F32 accumulation; requires a continuation pin
        #[arg(long, conflicts_with = "int8")]
        mixed: bool,
        #[arg(long)]
        int8: bool,
        #[arg(long)]
        weights: PathBuf,
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=128))]
        tokens: u8,
    },
    /// Test offline recovery on CPU
    #[cfg(feature = "ember")]
    EmberDrill {
        /// Use the F32 baseline instead of the preferred recovery profile
        #[arg(long, conflicts_with_all = ["mixed","int8"])]
        f32: bool,
        #[arg(long, conflicts_with = "int8")]
        mixed: bool,
        #[arg(long)]
        int8: bool,
        #[arg(long)]
        weights: PathBuf,
    },
    /// Test switching from Ember to MLX
    #[cfg(feature = "ember")]
    EmberHandoffDrill {
        #[arg(long, required_unless_present = "artifact_origin")]
        snapshot: Option<PathBuf>,
        /// Operator-approved HTTPS mirror for a fresh model and runtime
        #[arg(
            long,
            group = "runtime_source",
            conflicts_with = "snapshot",
            requires = "runtime_sha256"
        )]
        artifact_origin: Option<String>,
        /// Trusted PEM CA for the mirror (defaults to system roots)
        #[arg(long, requires = "artifact_origin")]
        artifact_ca: Option<PathBuf>,
        /// Start speculative Ember replay on verified weights before MLX staging finishes
        #[arg(long, requires = "artifact_origin")]
        weights_first: bool,
        /// Authenticate and prefill the first two layers during weight transfer
        #[arg(long, requires = "artifact_origin", conflicts_with = "weights_first")]
        progressive: bool,
        /// Retrieve losslessly compressed model and runtime blocks
        #[arg(long, requires = "progressive")]
        compact: bool,
        #[arg(long)]
        mlx_python: PathBuf,
        /// Operator-approved seed_mlx.py (never supplied by a seed)
        #[arg(long)]
        mlx_script: PathBuf,
        /// Provision an offline site-packages bundle and retain the worker across requests
        #[arg(long, group = "runtime_source", requires = "runtime_sha256")]
        runtime_bundle: Option<PathBuf>,
        /// Independently trusted bundle digest, not a value supplied by the seed
        #[arg(long, requires = "runtime_source")]
        runtime_sha256: Option<String>,
    },
    /// Compare approved recovery options without running them
    SeedPlan,
    /// Check a seed without taking ownership
    SeedVerify,
    /// Test recovery after a corrupted token
    SeedIntegrityDrill {
        #[arg(long)]
        state_dir: PathBuf,
        /// Inject a changed token here; no alert is sent to the supervisor
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(2..=64))]
        fault_at: u32,
    },
    #[command(hide = true)]
    IntegrityToolSigner { state_dir: PathBuf },
    #[command(hide = true)]
    IntegrityGatewayProbe {
        state_dir: PathBuf,
        #[arg(long)]
        completed: bool,
        #[arg(long, conflicts_with = "completed")]
        interrupt_activation: bool,
        #[arg(long, conflicts_with_all = ["completed", "interrupt_activation"])]
        interrupt_completion: bool,
        #[arg(long, conflicts_with_all = ["completed", "interrupt_activation", "interrupt_completion"])]
        contend: Option<u64>,
        #[arg(long, conflicts_with_all = ["completed", "interrupt_activation", "interrupt_completion", "contend", "file_effect"])]
        fence: bool,
        #[arg(long, conflicts_with_all = ["completed", "interrupt_activation", "interrupt_completion", "contend"])]
        file_effect: bool,
    },
    /// Test fault detection and compare compression methods
    IntegrityDrill {
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=20))]
        trials: u8,
        /// Optional non-sensitive checkpoint tensor in little-endian f32 format
        #[arg(long)]
        fixture: Option<PathBuf>,
        /// Create a new directory for persisted gateway state and reload it during recovery
        #[arg(long)]
        gateway_state_dir: Option<PathBuf>,
    },
    /// Start a migration daemon target listener
    Daemon {
        #[arg(short, long, default_value = "127.0.0.1:9099")]
        addr: String,
    },
    /// Run a complete local simulation of KV Cache migration
    SimMigrate {
        /// Inject a fault into a shadow copy before migrating the verified cache
        #[arg(long, conflicts_with = "quant")]
        integrity_recovery_drill: bool,
        #[arg(short, long, default_value = "127.0.0.1:9099")]
        target_addr: String,
        #[arg(short, long, default_value_t = 8192)]
        seq_len: usize,
        #[arg(short, long)]
        quant: bool, // Enable FP8 transfer quantization
        #[arg(long, value_enum, default_value_t = TransferCodec::None)]
        transfer_codec: TransferCodec,
        #[arg(long)]
        agent_graph_manifest: Option<String>,
    },
    /// Simulate a local migration and save a report (no model or GPU)
    #[command(
        visible_alias = "demo",
        after_help = "Try: permeant-cli demo --seq-len 128\nLook for success: true in .permeant-demo/starter-demo-report.json."
    )]
    StarterDemo {
        #[arg(short, long, default_value_t = 512)]
        seq_len: usize,
        #[arg(long, value_enum, default_value_t = TransferCodec::None)]
        transfer_codec: TransferCodec,
        #[arg(long, default_value = ".permeant-demo")]
        out_dir: PathBuf,
        #[arg(long, default_value_t = 30)]
        timeout_seconds: u64,
    },
    /// Inspect a serialized USXF JSON header or package
    Inspect {
        #[arg(short, long)]
        file: String,
    },
}

fn read_replay<T: serde::de::DeserializeOwned>() -> Result<T> {
    use std::io::{self, Read};
    use usxf_core::agent_seed::MAX_REPLAY_REQUEST_BYTES;

    let mut buf = Vec::new();
    io::stdin()
        .take((MAX_REPLAY_REQUEST_BYTES + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_REPLAY_REQUEST_BYTES {
        bail!("oversized replay request");
    }
    serde_json::from_slice(&buf).map_err(|_| anyhow::anyhow!("invalid replay request"))
}

#[cfg(feature = "ember")]
fn precision(int8: bool, mixed: bool, f32: bool) -> Option<permeant_ember::Precision> {
    use permeant_ember::Precision;
    if mixed {
        Some(Precision::Mixed)
    } else if int8 {
        Some(Precision::Int8)
    } else if f32 {
        Some(Precision::F32)
    } else {
        None
    }
}

#[cfg(feature = "ember")]
fn ember_resume(
    path: &Path,
    count: usize,
    requested: Option<permeant_ember::Precision>,
) -> Result<()> {
    use permeant_ember::Precision;
    use std::io::{self, IsTerminal, Write};
    use usxf_core::agent_seed::ReplayPair;
    if io::stdout().is_terminal() || io::stdin().is_terminal() {
        bail!("Ember requires private piped input and output");
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ExactReplay {
        pair: usxf_core::agent_seed::ReplayPair,
        expected_sha256: String,
    }
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Request {
        Checked(ExactReplay),
        Legacy(ReplayPair),
    }
    let (pair, expected, mode) = match read_replay::<Request>()? {
        Request::Checked(checked) => (
            checked.pair,
            Some(checked.expected_sha256),
            requested.unwrap_or_else(Precision::preferred_recovery),
        ),
        Request::Legacy(pair) if requested.is_none_or(|m| m == Precision::F32) => {
            (pair, None, Precision::F32)
        }
        Request::Legacy(_) => bail!("Ember replay refused"),
    };
    let now = || u64::try_from(Utc::now().timestamp());
    let run = || -> Result<Vec<u8>> {
        mode.preflight(&pair, now()?, count)?;
        let engine = permeant_ember::Ember::load_as(path, mode)?;
        let generated = engine.resume(&pair, now()?, count)?;
        mode.preflight(&pair, now()?, count)?;
        let bytes: Vec<_> = generated
            .tokens
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        if expected.is_some_and(|pin| pin != compute_sha256(&bytes)) {
            bail!("continuation differs");
        }
        Ok(bytes)
    };
    let bytes = run().map_err(|_| anyhow::anyhow!("Ember replay refused"))?;
    io::stdout().lock().write_all(&bytes)?;
    Ok(())
}

fn verify_seed() -> Result<()> {
    let pair: usxf_core::agent_seed::ReplayPair = read_replay()?;
    let seed = pair
        .verify(Utc::now().timestamp().try_into()?)
        .map_err(|_| anyhow::anyhow!("seed replay refused"))?;
    println!(
        "{}",
        serde_json::json!({
            "profile": "PAS1-greedy-pair",
            "generation": seed.boundary.generation,
            "token_count": seed.tokens.len(),
            "evaluated_count": seed.boundary.evaluated_count,
            "envelope_bytes": pair.records.each_ref().map(|record| record.wire.len()),
            "write_authorised": false,
        })
    );
    Ok(())
}

fn command() -> clap::Command {
    use std::fmt::Write;
    let cmd = Cli::command();
    let mut help = String::from(
        "PermeantOS - move an AI agent or recover interrupted work\n\nUsage: permeant-cli <COMMAND> [OPTIONS]\n\nStart here:\n  demo                   Simulate a local move (alias for starter-demo)\n  doctor                 Show what this build supports offline\n",
    );
    for (group, names) in [
        (
            "Agent Seeds - recover fixed-length, greedy text jobs",
            &["seed-publish", "seed-recover", "seed-archive", "voter"][..],
        ),
        (
            "Check or replay without taking ownership",
            &["seed-verify", "seed-plan", "ember-resume"][..],
        ),
        ("Engineering tasks", &["workspace"][..]),
        ("Migration", &["daemon", "sim-migrate", "inspect"][..]),
        ("Testing", &["drills"][..]),
    ] {
        let mut commands = names
            .iter()
            .filter_map(|name| cmd.find_subcommand(name))
            .peekable();
        if commands.peek().is_some() {
            let _ = writeln!(help, "\n{group}:");
        }
        for sub in commands {
            let _ = writeln!(
                help,
                "  {:22} {}",
                sub.get_name(),
                sub.get_about().cloned().unwrap_or_default()
            );
        }
    }
    if !cfg!(feature = "ember") {
        help.push_str("\nFor seed-recover and local inference, build with --features ember.\n");
    }
    help.push_str(
        "\nUse permeant-cli <COMMAND> --help for options or --version for the build version.\n",
    );
    cmd.override_help(help)
}

fn main() -> Result<()> {
    let cli = Cli::from_arg_matches(&command().get_matches()).unwrap_or_else(|e| e.exit());
    execute(cli.command)
}

#[tokio::main]
async fn execute(command: Commands) -> Result<()> {
    match command {
        #[cfg(all(feature = "ember", unix))]
        Commands::Workspace(action) => tokio::task::spawn_blocking(move || action.run()).await??,
        Commands::Doctor { json } => {
            let ember = cfg!(feature = "ember");
            let service = cfg!(all(feature = "ember", unix));
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "version": env!("CARGO_PKG_VERSION"), "offline": true,
                        "ember": ember, "seed_service": service
                    })
                );
            } else {
                println!(
                    "PermeantOS {} - offline build check",
                    env!("CARGO_PKG_VERSION")
                );
                println!("Local simulation: available (permeant-cli demo)");
                println!("Ember: {}", if ember { "included" } else { "not included" });
                if service {
                    println!("Agent Seeds service: included");
                    println!(
                        "One active job per agent. Recovery needs a standby, approved weights,"
                    );
                    println!("credentials and two of three voters. See docs/seed-recover.md.");
                } else {
                    println!("Agent Seeds service: requires a Unix build with --features ember");
                }
                println!("Model files, credentials and voters were not checked.");
            }
        }
        Commands::Drills => {
            println!("Local and distributed tests. Use disposable infrastructure.");
            for sub in Cli::command()
                .get_subcommands()
                .filter(|s| s.get_name().ends_with("-drill"))
            {
                println!(
                    "  {:24} {}",
                    sub.get_name(),
                    sub.get_about().cloned().unwrap_or_default()
                );
            }
            println!("Run permeant-cli <DRILL> --help for requirements.");
        }
        #[cfg(all(feature = "ember", unix))]
        Commands::Voter { config, init } => voter::run(config, init).await?,
        #[cfg(all(unix, feature = "ember"))]
        Commands::SeedArchive {
            config,
            check,
            once,
        } => seed_recover::authority::archive::run(config, check, once).await?,
        #[cfg(all(unix, feature = "ember"))]
        Commands::SeedPublish(args) => args.run().await?,
        #[cfg(feature = "ember")]
        Commands::SeedRecover {
            config,
            check,
            watch,
            #[cfg(unix)]
            workspace,
        } => {
            #[cfg(unix)]
            if workspace {
                return workspace::service::run(config).await;
            }
            seed_recover::run(config, check, watch).await?;
        }
        #[cfg(all(feature = "ember", unix))]
        Commands::EmberFailoverDrill(bundle) => {
            tokio::task::spawn_blocking(move || bundle.run(None)).await??;
        }
        #[cfg(all(feature = "ember", unix))]
        Commands::EmberQuorumDrill { bundle, quorum } => {
            tokio::task::spawn_blocking(move || bundle.run(Some(quorum))).await??;
        }
        #[cfg(feature = "ember")]
        Commands::EmberResume {
            f32,
            weights,
            tokens,
            int8,
            mixed,
        } => {
            tokio::task::spawn_blocking(move || {
                ember_resume(&weights, tokens.into(), precision(int8, mixed, f32))
            })
            .await??;
        }
        #[cfg(feature = "ember")]
        Commands::EmberDrill {
            f32,
            weights,
            int8,
            mixed,
        } => {
            tokio::task::spawn_blocking(move || {
                integrity_drill::ember::run(
                    &weights,
                    precision(int8, mixed, f32)
                        .unwrap_or_else(permeant_ember::Precision::preferred_recovery),
                )
            })
            .await??;
        }
        #[cfg(feature = "ember")]
        Commands::EmberHandoffDrill {
            snapshot,
            artifact_origin,
            artifact_ca,
            weights_first,
            progressive,
            compact,
            mlx_python,
            mlx_script,
            runtime_bundle,
            runtime_sha256,
        } => {
            tokio::task::spawn_blocking(move || {
                if let Some(origin) = artifact_origin {
                    return integrity_drill::ember::fetch_handoff(
                        &mlx_python,
                        &mlx_script,
                        &origin,
                        artifact_ca.as_deref(),
                        if compact {
                            integrity_drill::ember::Retrieval::Compact
                        } else if progressive {
                            integrity_drill::ember::Retrieval::Progressive
                        } else if weights_first {
                            integrity_drill::ember::Retrieval::WeightsFirst
                        } else {
                            integrity_drill::ember::Retrieval::Serial
                        },
                        runtime_sha256.as_deref().context("missing runtime pin")?,
                    );
                }
                integrity_drill::ember::handoff(
                    snapshot.as_deref().context("missing snapshot")?,
                    &mlx_python,
                    &mlx_script,
                    runtime_bundle.as_deref().zip(runtime_sha256.as_deref()),
                    None,
                )
            })
            .await??;
        }
        Commands::SeedPlan => seed_plan::run()?,
        Commands::SeedVerify => verify_seed()?,
        Commands::SeedIntegrityDrill {
            state_dir,
            fault_at,
        } => {
            tokio::task::spawn_blocking(move || integrity_drill::seed::run(&state_dir, fault_at))
                .await??;
        }
        Commands::IntegrityToolSigner { state_dir } => {
            integrity_drill::run_tool_signer(&state_dir)?
        }
        Commands::IntegrityGatewayProbe {
            state_dir,
            completed,
            interrupt_activation,
            interrupt_completion,
            contend,
            fence,
            file_effect,
        } => {
            if interrupt_activation {
                integrity_drill::interrupt_activation(&state_dir)?;
            } else if interrupt_completion {
                integrity_drill::interrupt_completion(&state_dir)?;
            } else if let Some(operation) = contend {
                integrity_drill::contend_for_operation(&state_dir, operation)?;
            } else if fence {
                integrity_drill::fence_shared_gateway(&state_dir)?;
            } else if file_effect {
                integrity_drill::execute_file_effect(&state_dir)?;
            } else {
                integrity_drill::probe_gateway(&state_dir, completed)?;
            }
        }
        Commands::IntegrityDrill {
            trials,
            fixture,
            gateway_state_dir,
        } => {
            integrity_drill::run(trials, fixture.as_deref(), gateway_state_dir.as_deref())?;
        }
        Commands::Daemon { addr } => {
            println!("Starting PermeantOS Hypervisor Daemon on {}...", addr);
            run_daemon(&addr).await?;
        }
        Commands::SimMigrate {
            integrity_recovery_drill,
            target_addr,
            seq_len,
            quant,
            transfer_codec,
            agent_graph_manifest,
        } => {
            let selected_codec = if quant && transfer_codec == TransferCodec::None {
                TransferCodec::Fp8
            } else {
                transfer_codec
            };
            println!(
                "Starting end-to-end migration simulation to {} (Context: {} tokens, Transfer Codec: {})...",
                target_addr,
                seq_len,
                selected_codec.manifest_value()
            );
            run_sim_migrate(
                &target_addr,
                seq_len,
                selected_codec,
                agent_graph_manifest.as_deref(),
                None,
                integrity_recovery_drill,
            )
            .await?;
        }
        Commands::StarterDemo {
            seq_len,
            transfer_codec,
            out_dir,
            timeout_seconds,
        } => {
            run_starter_demo(seq_len, transfer_codec, &out_dir, timeout_seconds).await?;
        }
        Commands::Inspect { file } => {
            run_inspect(&file)?;
        }
    }

    Ok(())
}

async fn run_daemon(addr_str: &str) -> Result<()> {
    let addr: SocketAddr = addr_str.parse().context("Invalid socket address")?;
    let listener = TcpListener::bind(addr)
        .await
        .context("Failed to bind socket")?;

    let mut orchestrator = MigrationOrchestrator::new(ResourcePolicy::default());
    let mut injector = KVConnectorBase_V1::new(256); // 256 token block size

    // Hardcoded keys for simulation purposes
    let aes_key = [7u8; 32];

    println!("Daemon listening for migration requests. Press Ctrl+C to stop.");

    loop {
        let (mut socket, peer) = listener.accept().await?;
        println!("\n[Daemon] Incoming connection from {:?}", peer);
        if let Err(err) =
            handle_migration_connection(&mut socket, &mut orchestrator, &mut injector, &aes_key)
                .await
        {
            eprintln!(
                "[Daemon] Connection {:?} ended without commit: {}",
                peer, err
            );
        }
    }
}

async fn handle_migration_connection(
    socket: &mut TcpStream,
    orchestrator: &mut MigrationOrchestrator,
    injector: &mut KVConnectorBase_V1,
    aes_key: &[u8; 32],
) -> Result<()> {
    let msg = recv_message(socket).await?;
    if let MigrationMessage::CapabilityRequest {
        model_architecture,
        attention_type,
        seq_len,
    } = msg
    {
        println!(
            "[Daemon] Received migration capability request for: {}, Attn: {}, SeqLen: {}",
            model_architecture, attention_type, seq_len
        );

        let target_device = describe_runtime_target_device();
        let response = if seq_len > 131072 {
            MigrationMessage::CapabilityResponse {
                accepted: false,
                error_message: Some(
                    "Context size exceeds hypervisor hardware memory limits".to_string(),
                ),
                target_device: target_device.clone(),
            }
        } else {
            MigrationMessage::CapabilityResponse {
                accepted: true,
                error_message: None,
                target_device,
            }
        };

        send_message(socket, &response).await?;
        if let MigrationMessage::CapabilityResponse {
            accepted: false, ..
        } = response
        {
            println!("[Daemon] Rejected migration capability (context too large)");
            return Ok(());
        }
    } else {
        bail!("Protocol violation: Expected CapabilityRequest");
    }

    let msg = recv_message(socket).await?;
    let header = if let MigrationMessage::HeaderEnvelope(envelope) = msg {
        println!(
            "[Daemon] Received encrypted USXF header envelope. Verifying signature & decrypting..."
        );
        let plaintext =
            open_packet(&envelope, aes_key).context("Header decryption or signature failed")?;
        let header: UsxfHeader =
            serde_json::from_slice(&plaintext).context("Failed to deserialize USXF header")?;

        validate_header(&header).context("USXF metadata validation failed")?;
        let is_native = native::is_native(&header);
        if std::env::var("PERMEANT_CHECKPOINT_FORMAT").as_deref() == Ok("PKC2")
            && !header
                .transfer_quantization
                .as_ref()
                .is_some_and(|q| q.scheme == native::TOKEN_SCHEME)
        {
            bail!("runtime token history required");
        }
        if std::env::var("PERMEANT_NATIVE_KV").as_deref() == Ok("1") && !is_native {
            bail!("native checkpoint required");
        }
        if is_native {
            let spec = &header.model_cache_spec;
            native::validate_geometry(
                spec.n_layers,
                header.block_hashes.len(),
                spec.n_kv_heads,
                spec.head_dim,
                header.block_size,
                native::format(&header.dtype).2,
            )?;
            if header.block_hashes.iter().collect::<HashSet<_>>().len() != header.block_hashes.len()
            {
                bail!("duplicate native block identity");
            }
        } else if header.dtype != ExchangeDtype::Float32 {
            bail!("legacy transfer requires float32");
        }
        if let Some(digest) = recovery_checkpoint_digest()? {
            if is_native && header.checksum != format!("sha256:{digest}") {
                bail!("native checkpoint checksum differs from trusted pin");
            }
            let expected_ids =
                checkpoint_block_ids(&digest, header.seq_len.div_ceil(header.block_size));
            if header.block_hashes != expected_ids {
                bail!(
                    "Recovery block identities do not match the trusted checkpoint and positions"
                );
            }
        }
        println!(
            "[Daemon] Header verified. Model Identity: {}. Config Hash: {}",
            header.model_architecture, header.model_identity.config_hash
        );

        send_message(socket, &MigrationMessage::HeaderAck { accepted: true }).await?;
        header
    } else {
        bail!("Protocol violation: Expected HeaderEnvelope");
    };

    println!("[Daemon] Streaming payload chunks starting...");
    let expected_blocks = header.seq_len.div_ceil(header.block_size);
    let mut accumulated_blocks: HashMap<String, HashMap<String, Tensor>> = HashMap::new();
    let native_mode = native::is_native(&header);
    let mut native_blocks = if native_mode {
        vec![Vec::new(); expected_blocks]
    } else {
        Vec::new()
    };
    let mut received_chunks: HashSet<(u32, u32, String)> = HashSet::new();

    for _ in 0..(header.model_cache_spec.n_layers * 2 * expected_blocks) {
        let chunk_msg = recv_message(socket).await?;
        if !verify_chunk_crc32(&chunk_msg)? {
            bail!("Payload chunk CRC32 checksum mismatch!");
        }

        if let MigrationMessage::PayloadChunk {
            chunk_index,
            layer_index,
            tensor_name,
            codec,
            data,
            ..
        } = chunk_msg
        {
            let block_hash = validate_payload_chunk_metadata(
                &header,
                chunk_index,
                layer_index,
                &tensor_name,
                &mut received_chunks,
            )?;
            let expected_float_count = block_float_count(&header)?;
            if native_mode {
                let b = chunk_index as usize;
                let layer = layer_index as usize;
                let key = tensor_name.ends_with(".key");
                let ordinal = (layer * expected_blocks + b) * 2 + usize::from(!key);
                if ordinal != received_chunks.len() - 1 {
                    bail!("native chunks out of order");
                }
                let raw =
                    native::decode(&data, codec.as_ref(), &header.dtype, expected_float_count)?;
                let spec = &header.model_cache_spec;
                let mut shape = vec![1, spec.n_kv_heads, header.block_size, spec.head_dim];
                if key {
                    shape.swap(2, 3);
                }
                native_blocks[b].push((tensor_name, shape, raw));
                send_message(socket, &MigrationMessage::ChunkAck { chunk_index }).await?;
                continue;
            }
            let decrypted_data = match header
                .transfer_quantization
                .as_ref()
                .map(|quant| quant.scheme.as_str())
            {
                Some("fp8") => dequantize_e4m3_scaled(&data, 0.1),
                Some("qatq") => {
                    let codec = codec
                        .as_ref()
                        .context("QATQ payload chunk is missing codec metadata")?;
                    if codec.transfer_codec != "qatq" {
                        bail!(
                            "QATQ header received payload codec metadata for {}",
                            codec.transfer_codec
                        );
                    }
                    match codec.storage.as_str() {
                        QATQ_EXACT_F32LE_STORAGE
                        | QATQ_PHASE2_STORAGE
                        | RAW_F32LE_PASS_THROUGH_STORAGE => decode_qatq_phase2_transfer(
                            &codec.storage,
                            &data,
                            expected_float_count,
                        )?,
                        other => bail!("Unsupported QATQ payload storage: {other}"),
                    }
                }
                Some(other) => bail!("Unsupported transfer quantization scheme: {other}"),
                None => data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_be_bytes)
                    .collect::<Vec<_>>(),
            };

            if decrypted_data.len() != expected_float_count {
                bail!(
                    "Decoded payload length mismatch for {} block {}: expected {}, got {}",
                    tensor_name,
                    chunk_index,
                    expected_float_count,
                    decrypted_data.len()
                );
            }

            let shape = if tensor_name.ends_with(".key") {
                vec![
                    1,
                    header.model_cache_spec.n_kv_heads,
                    header.model_cache_spec.head_dim,
                    header.block_size,
                ]
            } else {
                vec![
                    1,
                    header.model_cache_spec.n_kv_heads,
                    header.block_size,
                    header.model_cache_spec.head_dim,
                ]
            };

            let block_tensor = Tensor::new(decrypted_data, shape);
            accumulated_blocks
                .entry(block_hash.clone())
                .or_default()
                .insert(tensor_name, block_tensor);
            send_message(socket, &MigrationMessage::ChunkAck { chunk_index }).await?;
        } else {
            bail!("Protocol violation: Expected PayloadChunk");
        }
    }

    println!(
        "[Daemon] All layers and blocks streamed. Waiting for graph binding or commit request..."
    );
    let mut msg = recv_message(socket).await?;
    if let MigrationMessage::AgentGraphBinding(binding) = msg {
        println!(
            "[Daemon] Received Agent Memory Graph binding. Validating graph/KV transaction evidence..."
        );
        if let Err(error) = validate_agent_graph_binding(&binding, &header) {
            let error_message = error.to_string();
            send_message(
                socket,
                &MigrationMessage::AgentGraphBindingAck {
                    accepted: false,
                    error_message: Some(error_message.clone()),
                },
            )
            .await?;
            orchestrator.record_failure();
            bail!("Agent Memory Graph binding rejected: {}", error_message);
        }
        send_message(
            socket,
            &MigrationMessage::AgentGraphBindingAck {
                accepted: true,
                error_message: None,
            },
        )
        .await?;
        println!(
            "[Daemon] Agent Memory Graph binding verified for {} KV span(s).",
            binding.kv_spans.len()
        );
        msg = recv_message(socket).await?;
    }

    if let MigrationMessage::CommitRequest = msg {
        let inject_start = std::time::Instant::now();
        println!("[Daemon] Injecting staged blocks into KVConnectorBase_V1...");
        // The header owns the logical order. Legacy repeated token hashes
        // still register once; recovery IDs have already been checked above.
        if native_mode {
            native::verify(&header, &native_blocks)?;
        }
        for (idx, hash) in header.block_hashes.iter().enumerate() {
            if native_mode {
                injector.inject_native(
                    hash,
                    header.block_size,
                    native::format(&header.dtype).0,
                    &native_blocks[idx],
                )?;
            } else if let Some(tensors) = accumulated_blocks.remove(hash) {
                injector.inject_block_tensors(hash.clone(), tensors)?;
            }
        }
        let inject_ms = elapsed_ms(inject_start);
        println!("[Daemon] Commit requested. Running numerical continuation validation...");
        let verify_start = std::time::Instant::now();
        injector.verify_continuation(&header.block_hashes)?;
        println!(
            "[Daemon] Commit profile: inject_ms={inject_ms:.3} verify_ms={:.3}",
            elapsed_ms(verify_start)
        );

        println!("[Daemon] Validation passed. Committing migration state.");
        send_message(
            socket,
            &MigrationMessage::CommitResponse {
                success: true,
                error_message: None,
            },
        )
        .await?;
        orchestrator.record_success();
        println!("[Daemon] Migration COMMITTED successfully!");
        Ok(())
    } else {
        bail!("Protocol violation: Expected CommitRequest");
    }
}

fn recovery_checkpoint_digest() -> Result<Option<String>> {
    std::env::var_os("PERMEANT_RECOVERY_CHECKPOINT_SHA")
        .map(|value| {
            let digest = value
                .into_string()
                .map_err(|_| anyhow::anyhow!("Recovery checkpoint digest is not UTF-8"))?;
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                bail!("Recovery checkpoint digest must be 64 lowercase SHA-256 hex digits");
            }
            Ok(digest)
        })
        .transpose()
}

// These identifiers bind placement to a verified checkpoint. They are not
// per-block data digests or vLLM's prompt-token prefix-cache hashes.
fn checkpoint_block_ids(digest: &str, count: usize) -> Vec<String> {
    (0..count)
        .map(|position| {
            compute_sha256(format!("permeant/recovery-kv/v1:{digest}:{position}").as_bytes())
        })
        .collect()
}

#[test]
fn recovery_block_ids_distinguish_every_position_and_checkpoint() {
    let old_ids = compute_token_block_hashes(&[42; 1920], 256);
    assert_eq!(old_ids.iter().collect::<HashSet<_>>().len(), 2);

    let checkpoint = "a".repeat(64);
    let ids = checkpoint_block_ids(&checkpoint, 8);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 8);
    assert_eq!(ids, checkpoint_block_ids(&checkpoint, 8));
    assert!(checkpoint_block_ids(&"b".repeat(64), 8)
        .iter()
        .all(|id| !ids.contains(id)));
}

fn validate_payload_chunk_metadata(
    header: &UsxfHeader,
    chunk_index: u32,
    layer_index: u32,
    tensor_name: &str,
    received_chunks: &mut HashSet<(u32, u32, String)>,
) -> Result<String> {
    let block_hash = header
        .block_hashes
        .get(chunk_index as usize)
        .with_context(|| {
            format!(
                "Payload chunk index {} exceeds advertised block count {}",
                chunk_index,
                header.block_hashes.len()
            )
        })?
        .clone();

    if layer_index as usize >= header.model_cache_spec.n_layers {
        bail!(
            "Payload chunk layer index {} exceeds advertised layer count {}",
            layer_index,
            header.model_cache_spec.n_layers
        );
    }

    let expected_key_name = format!("layer.{}.key", layer_index);
    let expected_value_name = format!("layer.{}.value", layer_index);
    if tensor_name != expected_key_name && tensor_name != expected_value_name {
        bail!(
            "Payload chunk tensor name {} does not match layer {}",
            tensor_name,
            layer_index
        );
    }

    let chunk_key = (chunk_index, layer_index, tensor_name.to_string());
    if !received_chunks.insert(chunk_key) {
        bail!(
            "Duplicate payload chunk for block {}, layer {}, tensor {}",
            chunk_index,
            layer_index,
            tensor_name
        );
    }

    Ok(block_hash)
}

#[derive(serde::Serialize)]
struct EnvironmentSnapshot {
    os: String,
    arch: String,
    hostname: String,
    git_commit: String,
    process_id: u32,
    current_dir: String,
}

#[derive(serde::Serialize)]
struct MigrationManifest {
    manifest_version: String,
    run_id: String,
    timestamp: String,
    source_environment: EnvironmentSnapshot,
    target_addr: String,
    target_device: String,
    model_architecture: String,
    model_identity: String,
    usxf_version: String,
    attention_type: String,
    sequence_length: usize,
    batch_size: usize,
    layers: usize,
    n_q_heads: usize,
    n_kv_heads: usize,
    head_dim: usize,
    block_size: usize,
    expected_blocks: usize,
    block_hash_count: usize,
    dtype: String,
    source_quantization: String,
    transfer_quantization: String,
    uncompressed_bytes: u64,
    transferred_bytes: u64,
    compression_ratio: f64,
    #[serde(flatten)]
    baselines: serde_json::Value,
    qatq_compressed_chunks: u64,
    qatq_pass_through_chunks: u64,
    qatq_compressed_bytes: u64,
    qatq_pass_through_bytes: u64,
    qatq_strategies: HashMap<String, u64>,
    chunks_sent: u64,
    average_chunk_bytes: f64,
    handshake_time_ms: f64,
    header_time_ms: f64,
    transfer_time_ms: f64,
    streaming_profile: StreamingProfile,
    commit_time_ms: f64,
    total_time_ms: f64,
    effective_bandwidth_gbps: f64,
    phase_status: String,
    success: bool,
    error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_graph: Option<AgentGraphManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    integrity_recovery: Option<IntegrityRecoveryEvidence>,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
struct StreamingProfile {
    window_chunks: usize,
    layout_ms: f64,
    baseline_codec_ms: f64,
    payload_codec_ms: f64,
    send_ms: f64,
    ack_wait_ms: f64,
    ack_batches: usize,
    peak_unacknowledged_payload_bytes: usize,
    compression_detail: StreamingCompressionDetail,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
struct StreamingCompressionDetail {
    comparator_pack_f32le_ms: f64,
    comparator_zstd_level3_ms: f64,
    comparator_lz4_ms: f64,
    qatq_pack_f32le_ms: f64,
    qatq_library_ms: f64,
    qatq_chunks: u64,
}

const LEGACY_STREAM_WINDOW: usize = 8;
const MAX_STREAM_WINDOW: usize = 32;
const MAX_WIDE_WINDOW_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

fn validate_stream_window(window: usize) -> Result<()> {
    anyhow::ensure!(
        (1..=MAX_STREAM_WINDOW).contains(&window),
        "stream window must be 1–{MAX_STREAM_WINDOW} chunks"
    );
    Ok(())
}

fn wide_window_needs_drain(window: usize, pending_bytes: usize, next_bytes: usize) -> Result<bool> {
    if window <= LEGACY_STREAM_WINDOW {
        return Ok(false);
    }
    anyhow::ensure!(
        next_bytes <= MAX_WIDE_WINDOW_PAYLOAD_BYTES,
        "payload exceeds the wide stream window's 4 MiB budget; use a window of 8 or less"
    );
    Ok(pending_bytes > MAX_WIDE_WINDOW_PAYLOAD_BYTES - next_bytes)
}

fn elapsed_ms(start: std::time::Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[derive(Default)]
struct PendingChunks {
    queue: VecDeque<(u32, usize)>,
    bytes: usize,
}

impl PendingChunks {
    fn push(&mut self, index: u32, bytes: usize) -> Result<()> {
        self.bytes = self
            .bytes
            .checked_add(bytes)
            .context("unacknowledged payload byte count overflow")?;
        self.queue.push_back((index, bytes));
        Ok(())
    }

    async fn acknowledge(&mut self, socket: &mut TcpStream) -> Result<()> {
        let &(expected, bytes) = self.queue.front().context("empty ACK queue")?;
        match timeout(Duration::from_secs(30), recv_message(socket)).await?? {
            MigrationMessage::ChunkAck { chunk_index } if chunk_index == expected => {}
            other => bail!("Unexpected response for chunk {expected}: {other:?}"),
        }
        self.queue.pop_front();
        self.bytes -= bytes;
        Ok(())
    }

    // Legacy batches drain completely. Wide windows keep the remaining
    // chunks in flight while the sender fills newly acknowledged slots.
    async fn make_room(
        &mut self,
        socket: &mut TcpStream,
        profile: &mut StreamingProfile,
        next: Option<usize>,
    ) -> Result<()> {
        let started = std::time::Instant::now();
        let before = self.queue.len();
        let window = profile.window_chunks;
        if let Some(bytes) = next {
            while wide_window_needs_drain(window, self.bytes, bytes)? || self.queue.len() >= window
            {
                self.acknowledge(socket).await?;
            }
        } else {
            while !self.queue.is_empty() {
                self.acknowledge(socket).await?;
            }
        }
        if before != self.queue.len() {
            profile.ack_wait_ms += elapsed_ms(started);
            profile.ack_batches += 1;
        }
        Ok(())
    }
}

#[derive(serde::Serialize)]
struct IntegrityRecoveryEvidence {
    checkpoint_sha256: String,
    rejected_sha256: String,
    alert_unix_ms: i64,
    alert_to_manifest_ms: f64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AgentGraphArtifactHash {
    path: String,
    sha256: String,
    size_bytes: Option<u64>,
}

#[derive(Clone, Debug, serde::Serialize)]
struct AgentGraphManifest {
    manifest_path: String,
    graph_path: String,
    graph_hash: String,
    prompt_byte_hash: Option<String>,
    prompt_token_hash: Option<String>,
    tokenizer_hash: Option<String>,
    kv_hash: Option<String>,
    kv_spans: Vec<AgentGraphKvSpan>,
    artifacts: Vec<AgentGraphArtifactHash>,
}

impl AgentGraphManifest {
    fn to_binding(&self, header: &UsxfHeader) -> AgentGraphBinding {
        AgentGraphBinding {
            manifest_path: self.manifest_path.clone(),
            graph_path: self.graph_path.clone(),
            graph_hash: self.graph_hash.clone(),
            prompt_byte_hash: self.prompt_byte_hash.clone(),
            prompt_token_hash: self.prompt_token_hash.clone(),
            tokenizer_hash: self.tokenizer_hash.clone(),
            kv_hash: self.kv_hash.clone(),
            kv_spans: self
                .kv_spans
                .iter()
                .map(|span| AgentGraphBindingKvSpan {
                    node_id: span.node_id.clone(),
                    token_start: span.token_start,
                    token_end: span.token_end,
                    cache_ref: span.cache_ref.clone(),
                    tokenizer_hash: span.tokenizer_hash.clone(),
                    block_hashes: block_hashes_for_span(header, span.token_start, span.token_end),
                })
                .collect(),
            artifacts: self
                .artifacts
                .iter()
                .map(|artifact| AgentGraphBindingArtifact {
                    path: artifact.path.clone(),
                    sha256: artifact.sha256.clone(),
                    size_bytes: artifact.size_bytes,
                })
                .collect(),
        }
    }
}

#[derive(serde::Deserialize)]
struct AgentGraphPackageManifest {
    graph_path: String,
    graph_hash: String,
    prompt: Option<AgentGraphPromptManifest>,
    kv: Option<AgentGraphKvManifest>,
    kv_spans: Option<Vec<AgentGraphPackageKvSpan>>,
    artifacts: Option<Vec<AgentGraphPackageArtifact>>,
}

#[derive(serde::Deserialize)]
struct AgentGraphPromptManifest {
    byte_hash: Option<String>,
    token_hash: Option<String>,
    tokenizer_hash: Option<String>,
}

#[derive(serde::Deserialize)]
struct AgentGraphKvManifest {
    kv_hash: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AgentGraphKvSpan {
    node_id: String,
    token_start: usize,
    token_end: usize,
    cache_ref: String,
    tokenizer_hash: Option<String>,
    block_hashes: Vec<String>,
}

#[derive(serde::Deserialize)]
struct AgentGraphPackageKvSpan {
    node_id: String,
    token_start: usize,
    token_end: usize,
    cache_ref: String,
    tokenizer_hash: Option<String>,
    block_hashes: Option<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct AgentGraphPackageArtifact {
    path: String,
    sha256: String,
    size_bytes: Option<u64>,
}

#[derive(Default)]
struct TransferCompressionBaselineStats {
    zstd: zstd::bulk::Compressor<'static>,
    scratch: Vec<u8>,
    raw_f32le_bytes: u64,
    zstd_raw_f32le_bytes: u64,
    lz4_raw_f32le_bytes: u64,
}

impl TransferCompressionBaselineStats {
    fn record_f32_chunk(
        &mut self,
        values: &[f32],
        detail: &mut StreamingCompressionDetail,
    ) -> Result<()> {
        let started = std::time::Instant::now();
        let mut raw = Vec::with_capacity(std::mem::size_of_val(values));
        for value in values {
            raw.extend_from_slice(&value.to_le_bytes());
        }
        detail.comparator_pack_f32le_ms += elapsed_ms(started);
        self.record_bytes(&raw, detail)
    }

    fn record_bytes(&mut self, raw: &[u8], detail: &mut StreamingCompressionDetail) -> Result<()> {
        self.raw_f32le_bytes += raw.len() as u64;
        let started = std::time::Instant::now();
        self.scratch.clear();
        self.scratch
            .reserve(zstd::zstd_safe::compress_bound(raw.len()));
        self.zstd_raw_f32le_bytes +=
            self.zstd
                .compress_to_buffer(raw, &mut self.scratch)
                .context("failed to zstd-compress raw transfer chunk")? as u64;
        detail.comparator_zstd_level3_ms += elapsed_ms(started);
        let started = std::time::Instant::now();
        self.lz4_raw_f32le_bytes += lz4_flex::compress_prepend_size(raw).len() as u64;
        detail.comparator_lz4_ms += elapsed_ms(started);
        Ok(())
    }

    fn report(&self, native: bool) -> serde_json::Value {
        if native {
            serde_json::json!({
                "raw_tensor_bytes": self.raw_f32le_bytes,
                "zstd_tensor_bytes": self.zstd_raw_f32le_bytes,
                "zstd_tensor_ratio": self.zstd_ratio(),
                "lz4_tensor_bytes": self.lz4_raw_f32le_bytes,
                "lz4_tensor_ratio": self.lz4_ratio()
            })
        } else {
            serde_json::json!({
                "raw_f32le_baseline_bytes": self.raw_f32le_bytes,
                "zstd_raw_f32le_bytes": self.zstd_raw_f32le_bytes,
                "zstd_raw_f32le_ratio": self.zstd_ratio(),
                "lz4_raw_f32le_bytes": self.lz4_raw_f32le_bytes,
                "lz4_raw_f32le_ratio": self.lz4_ratio()
            })
        }
    }
    fn zstd_ratio(&self) -> f64 {
        ratio(self.zstd_raw_f32le_bytes, self.raw_f32le_bytes)
    }

    fn lz4_ratio(&self) -> f64 {
        ratio(self.lz4_raw_f32le_bytes, self.raw_f32le_bytes)
    }
}

fn ratio(numerator: u64, denominator: u64) -> f64 {
    if denominator > 0 {
        numerator as f64 / denominator as f64
    } else {
        0.0
    }
}

fn collect_environment_snapshot() -> EnvironmentSnapshot {
    let hostname = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "unknown".to_string())
        });

    let git_commit = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .and_then(|output| {
            if output.status.success() {
                String::from_utf8(output.stdout).ok()
            } else {
                None
            }
        })
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string());

    EnvironmentSnapshot {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        hostname,
        git_commit,
        process_id: std::process::id(),
        current_dir: std::env::current_dir()
            .ok()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "unknown".to_string()),
    }
}

fn describe_runtime_target_device() -> String {
    let env = collect_environment_snapshot();
    format!("{}/{}/{}", env.os, env.arch, env.hostname)
}

fn write_migration_manifest(
    manifest: &MigrationManifest,
    out_dir: Option<&Path>,
) -> Result<String> {
    let manifest_str = serde_json::to_string_pretty(manifest)?;
    let filename = format!("{}-manifest.json", manifest.run_id);
    let path = if let Some(out_dir) = out_dir {
        std::fs::create_dir_all(out_dir).with_context(|| {
            format!(
                "Failed to create manifest output directory {}",
                out_dir.display()
            )
        })?;
        out_dir.join(filename)
    } else {
        PathBuf::from(filename)
    };
    std::fs::write(&path, &manifest_str)?;
    Ok(path.display().to_string())
}

#[derive(serde::Serialize)]
struct StarterDemoReport {
    schema_version: String,
    generated_at: String,
    success: bool,
    target_addr: String,
    sequence_length: usize,
    transfer_codec: String,
    manifest_path: String,
    manifest_sha256: String,
    report_path: String,
}

fn validate_starter_demo_manifest(
    manifest_path: &Path,
    target_addr: &str,
    seq_len: usize,
    transfer_codec: TransferCodec,
) -> Result<()> {
    let manifest_bytes = std::fs::read(manifest_path).with_context(|| {
        format!(
            "Failed to read starter demo manifest {}",
            manifest_path.display()
        )
    })?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).with_context(|| {
            format!(
                "Failed to parse starter demo manifest {}",
                manifest_path.display()
            )
        })?;

    let success = manifest
        .get("success")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if !success {
        bail!("starter demo manifest did not record a successful migration");
    }
    if manifest
        .get("phase_status")
        .and_then(|value| value.as_str())
        != Some("committed")
    {
        bail!("starter demo manifest phase_status is not committed");
    }
    if manifest.get("target_addr").and_then(|value| value.as_str()) != Some(target_addr) {
        bail!("starter demo manifest target address does not match the loopback daemon");
    }
    if manifest
        .get("sequence_length")
        .and_then(|value| value.as_u64())
        != Some(seq_len as u64)
    {
        bail!("starter demo manifest sequence length does not match the requested demo");
    }
    if manifest
        .get("transfer_quantization")
        .and_then(|value| value.as_str())
        != Some(transfer_codec.manifest_value())
    {
        bail!("starter demo manifest transfer codec does not match the requested demo");
    }

    Ok(())
}

async fn run_starter_demo(
    seq_len: usize,
    transfer_codec: TransferCodec,
    out_dir: &Path,
    timeout_seconds: u64,
) -> Result<()> {
    if seq_len == 0 {
        bail!("starter demo sequence length must be greater than zero");
    }
    if timeout_seconds == 0 {
        bail!("starter demo timeout must be greater than zero");
    }
    std::fs::create_dir_all(out_dir).with_context(|| {
        format!(
            "Failed to create starter demo output directory {}",
            out_dir.display()
        )
    })?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("Failed to bind starter demo loopback daemon")?;
    let addr = listener
        .local_addr()
        .context("Failed to read starter demo loopback daemon address")?;
    let target_addr = addr.to_string();
    let timeout_duration = Duration::from_secs(timeout_seconds);

    println!(
        "Starting PermeantOS starter demo on {} (Context: {} tokens, Transfer Codec: {})...",
        target_addr,
        seq_len,
        transfer_codec.manifest_value()
    );

    let daemon_task = tokio::spawn(async move {
        let (mut socket, peer) = listener.accept().await?;
        println!("[StarterDemo] Accepted loopback migration from {:?}", peer);
        let mut orchestrator = MigrationOrchestrator::new(ResourcePolicy::default());
        let mut injector = KVConnectorBase_V1::new(256);
        let aes_key = [7u8; 32];
        handle_migration_connection(&mut socket, &mut orchestrator, &mut injector, &aes_key).await
    });

    let manifest_path = timeout(
        timeout_duration,
        run_sim_migrate(
            &target_addr,
            seq_len,
            transfer_codec,
            None,
            Some(out_dir),
            false,
        ),
    )
    .await
    .context("starter demo timed out while running local migration")??;

    timeout(timeout_duration, daemon_task)
        .await
        .context("starter demo timed out while waiting for loopback daemon shutdown")?
        .context("starter demo loopback daemon task failed")??;

    let manifest_path = PathBuf::from(manifest_path);
    validate_starter_demo_manifest(&manifest_path, &target_addr, seq_len, transfer_codec)?;
    let manifest_bytes = std::fs::read(&manifest_path)?;
    let manifest_sha256 = compute_sha256(&manifest_bytes);
    let report_path = out_dir.join("starter-demo-report.json");
    let report = StarterDemoReport {
        schema_version: "permeantos-starter-demo-v0".to_string(),
        generated_at: Utc::now().to_rfc3339(),
        success: true,
        target_addr,
        sequence_length: seq_len,
        transfer_codec: transfer_codec.manifest_value().to_string(),
        manifest_path: manifest_path.display().to_string(),
        manifest_sha256,
        report_path: report_path.display().to_string(),
    };
    std::fs::write(&report_path, serde_json::to_string_pretty(&report)? + "\n").with_context(
        || {
            format!(
                "Failed to write starter demo report {}",
                report_path.display()
            )
        },
    )?;

    println!("Starter demo completed successfully.");
    println!("Migration manifest: {}", manifest_path.display());
    println!("Demo report: {}", report_path.display());
    Ok(())
}

fn ensure_sha256_field(field_name: &str, value: &str) -> Result<()> {
    let digest = value
        .strip_prefix("sha256:")
        .with_context(|| format!("{} must start with sha256:", field_name))?;
    if digest.len() != 64 || !digest.chars().all(|ch| ch.is_ascii_hexdigit()) {
        bail!("{} must contain a 64-character sha256 digest", field_name);
    }
    Ok(())
}

fn validate_optional_sha256(field_name: &str, value: Option<&String>) -> Result<()> {
    if let Some(value) = value {
        ensure_sha256_field(field_name, value)?;
    }
    Ok(())
}

fn validate_agent_graph_kv_span(
    span: AgentGraphPackageKvSpan,
    index: usize,
) -> Result<AgentGraphKvSpan> {
    if span.node_id.trim().is_empty() {
        bail!("agent_graph.kv_spans[{}].node_id must not be empty", index);
    }
    if span.cache_ref.trim().is_empty() {
        bail!(
            "agent_graph.kv_spans[{}].cache_ref must not be empty",
            index
        );
    }
    if span.token_end <= span.token_start {
        bail!(
            "agent_graph.kv_spans[{}].token_end must be greater than token_start",
            index
        );
    }
    validate_optional_sha256(
        &format!("agent_graph.kv_spans[{}].tokenizer_hash", index),
        span.tokenizer_hash.as_ref(),
    )?;

    let block_hashes = span.block_hashes.unwrap_or_default();
    for block_hash in &block_hashes {
        ensure_sha256_field(
            &format!("agent_graph.kv_spans[{}].block_hashes", index),
            block_hash,
        )?;
    }

    Ok(AgentGraphKvSpan {
        node_id: span.node_id,
        token_start: span.token_start,
        token_end: span.token_end,
        cache_ref: span.cache_ref,
        tokenizer_hash: span.tokenizer_hash,
        block_hashes,
    })
}

fn block_hashes_for_span(header: &UsxfHeader, token_start: usize, token_end: usize) -> Vec<String> {
    if token_end <= token_start || token_start >= header.seq_len || header.block_size == 0 {
        return Vec::new();
    }
    let start_block = token_start / header.block_size;
    let end_token = token_end.min(header.seq_len) - 1;
    let end_block = end_token / header.block_size;

    header
        .block_hashes
        .get(start_block..=end_block)
        .unwrap_or(&[])
        .to_vec()
}

fn load_agent_graph_manifest(path: Option<&str>) -> Result<Option<AgentGraphManifest>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let manifest_bytes = std::fs::read(path)
        .with_context(|| format!("Failed to read Agent Memory Graph manifest at {}", path))?;
    let package: AgentGraphPackageManifest = serde_json::from_slice(&manifest_bytes)
        .with_context(|| format!("Failed to parse Agent Memory Graph manifest at {}", path))?;

    ensure_sha256_field("agent_graph.graph_hash", &package.graph_hash)?;
    if let Some(prompt) = &package.prompt {
        validate_optional_sha256("agent_graph.prompt.byte_hash", prompt.byte_hash.as_ref())?;
        validate_optional_sha256("agent_graph.prompt.token_hash", prompt.token_hash.as_ref())?;
        validate_optional_sha256(
            "agent_graph.prompt.tokenizer_hash",
            prompt.tokenizer_hash.as_ref(),
        )?;
    }
    if let Some(kv) = &package.kv {
        validate_optional_sha256("agent_graph.kv.kv_hash", kv.kv_hash.as_ref())?;
    }

    let mut kv_spans = Vec::new();
    for (index, span) in package.kv_spans.unwrap_or_default().into_iter().enumerate() {
        kv_spans.push(validate_agent_graph_kv_span(span, index)?);
    }

    let mut artifacts = Vec::new();
    for artifact in package.artifacts.unwrap_or_default() {
        ensure_sha256_field("agent_graph.artifacts.sha256", &artifact.sha256)?;
        artifacts.push(AgentGraphArtifactHash {
            path: artifact.path,
            sha256: artifact.sha256,
            size_bytes: artifact.size_bytes,
        });
    }

    Ok(Some(AgentGraphManifest {
        manifest_path: path.to_string(),
        graph_path: package.graph_path,
        graph_hash: package.graph_hash,
        prompt_byte_hash: package
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.byte_hash.clone()),
        prompt_token_hash: package
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.token_hash.clone()),
        tokenizer_hash: package
            .prompt
            .as_ref()
            .and_then(|prompt| prompt.tokenizer_hash.clone()),
        kv_hash: package.kv.as_ref().and_then(|kv| kv.kv_hash.clone()),
        kv_spans,
        artifacts,
    }))
}

fn validate_agent_graph_binding(binding: &AgentGraphBinding, header: &UsxfHeader) -> Result<()> {
    if binding.manifest_path.trim().is_empty() {
        bail!("agent graph binding manifest_path must not be empty");
    }
    if binding.graph_path.trim().is_empty() {
        bail!("agent graph binding graph_path must not be empty");
    }
    ensure_sha256_field("agent_graph.graph_hash", &binding.graph_hash)?;
    validate_optional_sha256(
        "agent_graph.prompt_byte_hash",
        binding.prompt_byte_hash.as_ref(),
    )?;
    validate_optional_sha256(
        "agent_graph.prompt_token_hash",
        binding.prompt_token_hash.as_ref(),
    )?;
    validate_optional_sha256(
        "agent_graph.tokenizer_hash",
        binding.tokenizer_hash.as_ref(),
    )?;
    validate_optional_sha256("agent_graph.kv_hash", binding.kv_hash.as_ref())?;

    if binding.prompt_token_hash.is_none() {
        bail!("agent graph binding must include prompt_token_hash");
    }
    if binding.tokenizer_hash.is_none() {
        bail!("agent graph binding must include tokenizer_hash");
    }
    if binding.kv_hash.is_none() {
        bail!("agent graph binding must include kv_hash");
    }
    if binding.kv_spans.is_empty() {
        bail!("agent graph binding must include at least one KV span");
    }

    let migrated_blocks: HashSet<&str> = header.block_hashes.iter().map(String::as_str).collect();
    for (index, span) in binding.kv_spans.iter().enumerate() {
        if span.node_id.trim().is_empty() {
            bail!("agent_graph.kv_spans[{}].node_id must not be empty", index);
        }
        if span.cache_ref.trim().is_empty() {
            bail!(
                "agent_graph.kv_spans[{}].cache_ref must not be empty",
                index
            );
        }
        if span.token_end <= span.token_start {
            bail!(
                "agent_graph.kv_spans[{}].token_end must be greater than token_start",
                index
            );
        }
        if span.token_end > header.seq_len {
            bail!(
                "agent_graph.kv_spans[{}] exceeds target context window {}",
                index,
                header.seq_len
            );
        }
        validate_optional_sha256(
            &format!("agent_graph.kv_spans[{}].tokenizer_hash", index),
            span.tokenizer_hash.as_ref(),
        )?;
        if let (Some(span_tokenizer), Some(binding_tokenizer)) = (
            span.tokenizer_hash.as_ref(),
            binding.tokenizer_hash.as_ref(),
        ) {
            if span_tokenizer != binding_tokenizer {
                bail!(
                    "agent_graph.kv_spans[{}].tokenizer_hash does not match binding tokenizer_hash",
                    index
                );
            }
        }
        if span.block_hashes.is_empty() {
            bail!(
                "agent_graph.kv_spans[{}].block_hashes must not be empty",
                index
            );
        }
        for block_hash in &span.block_hashes {
            ensure_sha256_field(
                &format!("agent_graph.kv_spans[{}].block_hashes", index),
                block_hash,
            )?;
            if !migrated_blocks.contains(block_hash.as_str()) {
                bail!(
                    "agent_graph.kv_spans[{}].block_hashes contains a block not present in the migrated KV header",
                    index
                );
            }
        }
    }

    for (index, artifact) in binding.artifacts.iter().enumerate() {
        if artifact.path.trim().is_empty() {
            bail!("agent_graph.artifacts[{}].path must not be empty", index);
        }
        ensure_sha256_field(
            &format!("agent_graph.artifacts[{}].sha256", index),
            &artifact.sha256,
        )?;
    }

    Ok(())
}

fn configured_model_architecture() -> String {
    std::env::var("PERMEANT_MODEL_ARCHITECTURE")
        .or_else(|_| std::env::var("PERMEANT_MLX_MODEL_ID"))
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "live-runtime-unknown".to_string())
}

fn configured_model_identity() -> String {
    std::env::var("PERMEANT_MODEL_IDENTITY")
        .or_else(|_| std::env::var("PERMEANT_MLX_MODEL_ID"))
        .or_else(|_| std::env::var("PERMEANT_MODEL_ARCHITECTURE"))
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "live-runtime-unknown".to_string())
}

fn configured_model_config_hash(model_architecture: &str, model_identity: &str) -> String {
    std::env::var("PERMEANT_MODEL_CONFIG_HASH")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            compute_sha256(format!("{}|{}", model_architecture, model_identity).as_bytes())
        })
}

fn configured_extractor_id() -> String {
    std::env::var("PERMEANT_EXTRACTOR_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "permeant-os-live-extractor".to_string())
}

fn configured_model_layer_count(model_architecture: &str, model_identity: &str) -> usize {
    std::env::var("PERMEANT_MODEL_LAYER_COUNT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_else(|| {
            if model_architecture == "Qwen/Qwen2.5-0.5B-Instruct"
                || model_identity == "Qwen/Qwen2.5-0.5B-Instruct"
            {
                24
            } else {
                4
            }
        })
}

fn configured_model_q_heads(model_architecture: &str, model_identity: &str) -> usize {
    std::env::var("PERMEANT_MODEL_Q_HEADS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_else(|| {
            if model_architecture == "Qwen/Qwen2.5-0.5B-Instruct"
                || model_identity == "Qwen/Qwen2.5-0.5B-Instruct"
            {
                14
            } else {
                8
            }
        })
}

fn configured_model_kv_heads(_model_architecture: &str, _model_identity: &str) -> usize {
    std::env::var("PERMEANT_MODEL_KV_HEADS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(2)
}

fn configured_model_head_dim(_model_architecture: &str, _model_identity: &str) -> usize {
    std::env::var("PERMEANT_MODEL_HEAD_DIM")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(64)
}

fn configured_model_hidden_size(model_architecture: &str, model_identity: &str) -> usize {
    std::env::var("PERMEANT_MODEL_HIDDEN_SIZE")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or_else(|| {
            if model_architecture == "Qwen/Qwen2.5-0.5B-Instruct"
                || model_identity == "Qwen/Qwen2.5-0.5B-Instruct"
            {
                896
            } else {
                1024
            }
        })
}

fn configured_model_block_size() -> usize {
    std::env::var("PERMEANT_MODEL_BLOCK_SIZE")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(256)
}

fn take_canonical(cache: &mut HashMap<String, Tensor>, tensor_name: &str) -> Result<Tensor> {
    let mut tensor = cache
        .remove(tensor_name)
        .with_context(|| format!("missing {tensor_name}"))?;
    match tensor.shape.as_slice() {
        [_, _, _] => Ok(tensor),
        [1, heads, seq, dim] => {
            tensor.shape = vec![*seq, *heads, *dim];
            Ok(tensor)
        }
        _ => bail!(
            "Unsupported canonical KV tensor shape for {}: {:?}",
            tensor_name,
            tensor.shape
        ),
    }
}

fn block_float_count(header: &UsxfHeader) -> Result<usize> {
    let spec = &header.model_cache_spec;
    spec.n_kv_heads
        .checked_mul(spec.head_dim)
        .and_then(|count| count.checked_mul(header.block_size))
        .context("tensor block size overflow")
}

#[derive(Debug)]
struct EncodedPayload {
    data: Vec<u8>,
    codec: Option<PayloadCodecMetadata>,
}

#[derive(Clone, Debug, Default)]
struct QatqDecisionStats {
    compressed_chunks: u64,
    pass_through_chunks: u64,
    compressed_bytes: u64,
    pass_through_bytes: u64,
    strategies: HashMap<String, u64>,
}

impl QatqDecisionStats {
    fn record(&mut self, payload: &EncodedPayload) {
        let Some(codec) = &payload.codec else {
            return;
        };
        match codec.storage.as_str() {
            native::SCHEME | QATQ_EXACT_F32LE_STORAGE | QATQ_PHASE2_STORAGE => {
                self.compressed_chunks += 1;
                self.compressed_bytes += payload.data.len() as u64;
                if codec.storage == native::SCHEME {
                    *self.strategies.entry("qatq-exact".into()).or_default() += 1;
                } else if let Some(strategy) = &codec.strategy {
                    *self.strategies.entry(strategy.clone()).or_default() += 1;
                }
            }
            RAW_F32LE_PASS_THROUGH_STORAGE => {
                self.pass_through_chunks += 1;
                self.pass_through_bytes += payload.data.len() as u64;
            }
            _ => {}
        }
    }
}

fn encode_payload(
    data: &[f32],
    transfer_codec: TransferCodec,
    detail: &mut StreamingCompressionDetail,
) -> Result<EncodedPayload> {
    match transfer_codec {
        TransferCodec::None => {
            let mut bytes = Vec::with_capacity(data.len() * 4);
            for &f in data {
                bytes.extend_from_slice(&f.to_be_bytes());
            }
            Ok(EncodedPayload {
                data: bytes,
                codec: None,
            })
        }
        TransferCodec::Fp8 => {
            let scale = compute_optimal_scale(data, 448.0);
            Ok(EncodedPayload {
                data: quantize_e4m3_scaled(data, scale),
                codec: None,
            })
        }
        TransferCodec::Qatq => {
            let (transfer, timing) = encode_qatq_exact_f32le_transfer_profiled(data)?;
            detail.qatq_pack_f32le_ms += timing.pack.as_secs_f64() * 1000.0;
            detail.qatq_library_ms += timing.library.as_secs_f64() * 1000.0;
            detail.qatq_chunks += 1;
            let codec = PayloadCodecMetadata {
                transfer_codec: "qatq".to_string(),
                storage: transfer.storage_name().to_string(),
                strategy: transfer.strategy_name().map(ToString::to_string),
                raw_f32le_len: transfer.raw_f32le_len,
            };
            Ok(EncodedPayload {
                data: transfer.payload,
                codec: Some(codec),
            })
        }
    }
}

fn verify_shadow_checkpoint(
    cache: &HashMap<String, Tensor>,
) -> Result<(String, String, i64, std::time::Instant)> {
    let mut names: Vec<_> = cache.keys().collect();
    names.sort_unstable();
    let mut trusted = Vec::with_capacity(names.len());
    let mut candidate = Vec::with_capacity(names.len());
    let mut injected = false;
    for name in names {
        let tensor = &cache[name];
        let mut bytes: Vec<_> = tensor
            .data
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let digest = compute_sha256(&bytes);
        trusted.push((name, &tensor.shape, digest.clone()));
        if !injected && !bytes.is_empty() {
            bytes[0] ^= 1;
            candidate.push((name, &tensor.shape, compute_sha256(&bytes)));
            injected = true;
        } else {
            candidate.push((name, &tensor.shape, digest));
        }
    }
    if !injected {
        bail!("cannot inject integrity fault into an empty checkpoint");
    }
    let trusted = compute_sha256(&serde_json::to_vec(&trusted)?);
    let rejected = compute_sha256(&serde_json::to_vec(&candidate)?);
    if trusted == rejected {
        bail!("injected checkpoint fault was not detected");
    }
    Ok((
        trusted,
        rejected,
        Utc::now().timestamp_millis(),
        std::time::Instant::now(),
    ))
}

#[cfg(test)]
#[test]
fn shadow_checkpoint_keeps_verified_tensor_bytes() {
    let cache = HashMap::from([("layer.0.key".to_owned(), Tensor::new(vec![1.0], vec![1]))]);
    let (trusted, rejected, _, _) = verify_shadow_checkpoint(&cache).unwrap();
    assert_ne!(trusted, rejected);
    assert_eq!(cache["layer.0.key"].data, [1.0]);
    assert!(verify_shadow_checkpoint(&HashMap::new()).is_err());
}

async fn run_sim_migrate(
    target_addr_str: &str,
    seq_len: usize,
    transfer_codec: TransferCodec,
    agent_graph_manifest_path: Option<&str>,
    manifest_out_dir: Option<&Path>,
    integrity_recovery_drill: bool,
) -> Result<String> {
    if integrity_recovery_drill && transfer_codec == TransferCodec::Fp8 {
        bail!("integrity recovery requires exact transfer");
    }
    let total_start = std::time::Instant::now();
    let run_id = format!(
        "migration-{}-{}",
        Utc::now().format("%Y%m%d-%H%M%S"),
        std::process::id()
    );
    let source_environment = collect_environment_snapshot();
    let model_architecture = configured_model_architecture();
    let model_identity = configured_model_identity();
    let model_config_hash = configured_model_config_hash(&model_architecture, &model_identity);
    let agent_graph_manifest = load_agent_graph_manifest(agent_graph_manifest_path)?;
    if let Some(agent_graph) = &agent_graph_manifest {
        println!(
            "Loaded Agent Memory Graph manifest: {}",
            agent_graph.graph_hash
        );
    }

    // 1. Model Configuration
    let n_layers = configured_model_layer_count(&model_architecture, &model_identity);
    let n_q_heads = configured_model_q_heads(&model_architecture, &model_identity);
    let n_kv_heads = configured_model_kv_heads(&model_architecture, &model_identity);
    let head_dim = configured_model_head_dim(&model_architecture, &model_identity);
    let hidden_size = configured_model_hidden_size(&model_architecture, &model_identity);
    let block_size = configured_model_block_size();

    println!("Step 1: Extracting local agent KV cache state...");
    let binary = std::env::var("PERMEANT_EXTRACTOR_MODE").as_deref() == Ok("binary_command");
    let (mut native_cache, mut extracted_cache, integrity) = if binary {
        if transfer_codec != TransferCodec::Qatq {
            bail!("native migration requires --transfer-codec qatq");
        }
        let mut frame =
            permeant_extractor::extract_binary(seq_len, n_layers, n_kv_heads, head_dim)?;
        let cache =
            native::Cache::parse(&frame, n_layers, seq_len, n_kv_heads, head_dim, block_size)?;
        if let Some(pin) = recovery_checkpoint_digest()? {
            if cache.digest != format!("sha256:{pin}") {
                bail!("binary checkpoint differs from recovery pin");
            }
        }
        let evidence = integrity_recovery_drill.then(|| {
            frame[24] ^= 1;
            (
                cache.digest.clone(),
                compute_sha256(&frame),
                Utc::now().timestamp_millis(),
                std::time::Instant::now(),
            )
        });
        (Some(cache), HashMap::new(), evidence)
    } else {
        let cache = extract_kv_cache(seq_len, n_layers, n_kv_heads, head_dim)?;
        let evidence = integrity_recovery_drill
            .then(|| verify_shadow_checkpoint(&cache))
            .transpose()?;
        (None, cache, evidence)
    };
    let integrity_evidence = || {
        integrity.as_ref().map(
            |(trusted, rejected, wall, alert)| IntegrityRecoveryEvidence {
                checkpoint_sha256: trusted.clone(),
                rejected_sha256: rejected.clone(),
                alert_unix_ms: *wall,
                alert_to_manifest_ms: alert.elapsed().as_secs_f64() * 1000.0,
            },
        )
    };
    println!(
        "Extracted cache: {} tensors (Layers 0-{} keys/values)",
        n_layers * 2,
        n_layers - 1
    );

    // Let's connect to target daemon
    println!("Connecting to target daemon at {}...", target_addr_str);
    let mut socket = TcpStream::connect(target_addr_str).await.context(
        "Failed to connect to migration daemon. Make sure to run 'daemon' subcommand first.",
    )?;

    // 2. Capability Exchange
    println!("Step 2: Performing Capability Exchange...");
    let handshake_start = std::time::Instant::now();
    send_message(
        &mut socket,
        &MigrationMessage::CapabilityRequest {
            model_architecture: model_architecture.clone(),
            attention_type: "gqa".to_string(),
            seq_len,
        },
    )
    .await?;

    let resp = recv_message(&mut socket).await?;
    let target_device_name = if let MigrationMessage::CapabilityResponse {
        accepted,
        error_message,
        target_device,
    } = resp
    {
        if !accepted {
            bail!(
                "Target daemon rejected migration capacity: {:?}",
                error_message
            );
        }
        println!(
            "Target accepted capability request. Device: {}",
            target_device
        );
        target_device
    } else {
        bail!("Unexpected handshake response");
    };
    let handshake_time = handshake_start.elapsed().as_secs_f64() * 1000.0;

    // 3. Build USXF Header
    println!("Step 3: Building USXF Header...");
    let header_start = std::time::Instant::now();
    let history = native_cache.as_mut().and_then(|c| c.token_ids.take());
    let has_history = history.is_some();
    let token_ids = history.unwrap_or_else(|| vec![42u32; seq_len]);
    let block_hashes = match recovery_checkpoint_digest()? {
        Some(digest) => checkpoint_block_ids(&digest, seq_len.div_ceil(block_size)),
        None => match &native_cache {
            Some(c) => checkpoint_block_ids(
                c.digest.trim_start_matches("sha256:"),
                seq_len.div_ceil(block_size),
            ),
            None => compute_token_block_hashes(&token_ids, block_size),
        },
    };
    let block_hash_count = block_hashes.len();

    let checksum = native_cache
        .as_ref()
        .map(|c| c.digest.clone())
        .unwrap_or_else(|| format!("sha256:{}", "0".repeat(64)));

    let transfer_quant = transfer_codec
        .header_scheme()
        .map(|scheme| usxf_core::QuantizationInfo {
            scheme: if has_history {
                native::TOKEN_SCHEME.into()
            } else if binary {
                native::SCHEME.into()
            } else {
                scheme.to_string()
            },
            group_size: None,
            scales: None,
        });

    let header = UsxfHeader {
        usxf_version: "1.1".to_string(),
        model_architecture: model_architecture.clone(),
        model_identity: ModelIdentity {
            config_hash: model_config_hash.clone(),
            weights_revision: model_identity.clone(),
        },
        attention_type: AttentionType::Gqa,
        model_cache_spec: ModelCacheSpec {
            n_layers,
            n_q_heads,
            n_kv_heads,
            head_dim,
            hidden_size,
            max_position_embeddings: Some(131072),
            rope_theta: Some(500000.0),
            sliding_window: None,
        },
        mla_spec: None,
        chat_state: None,
        token_ids,
        seq_len,
        batch_size: 1,
        dtype: native_cache
            .as_ref()
            .map(|c| c.dtype.clone())
            .unwrap_or(ExchangeDtype::Float32),
        source_quantization: None,
        transfer_quantization: transfer_quant,
        block_size,
        block_hashes,
        position_ids: None,
        extra: HashMap::new(),
        created_at: Utc::now(),
        extractor_id: configured_extractor_id(),
        checksum,
        signature: "".to_string(), // will be updated/signed
    };

    // Sign and Encrypt Header
    let aes_key = [7u8; 32];
    // Generate temporary signing key
    let mut csprng = rand::rngs::OsRng;
    let signing_key = usxf_core::crypto::SigningKey::generate(&mut csprng);

    let serialized_header = serde_json::to_vec(&header)?;
    let envelope = seal_packet(&serialized_header, &aes_key, &signing_key)?;

    println!("Sending encrypted USXF header...");
    send_message(&mut socket, &MigrationMessage::HeaderEnvelope(envelope)).await?;

    let ack = recv_message(&mut socket).await?;
    if let MigrationMessage::HeaderAck { accepted } = ack {
        if !accepted {
            bail!("Target daemon rejected USXF header.");
        }
        println!("Target verified USXF header.");
    } else {
        bail!("Unexpected header response");
    }
    let header_time = header_start.elapsed().as_secs_f64() * 1000.0;

    // 4. Stream payload blocks
    println!("Step 4: Transpiling and streaming payload layers block-by-block...");
    let expected_blocks = seq_len.div_ceil(block_size);
    let mut total_transferred_bytes = 0u64;
    let mut chunks_sent = 0u64;
    let mut qatq_decision_stats = QatqDecisionStats::default();
    let mut baseline_compression_stats = TransferCompressionBaselineStats {
        zstd: zstd::bulk::Compressor::new(3)?,
        ..Default::default()
    };
    let window = match std::env::var("PERMEANT_STREAM_WINDOW_CHUNKS") {
        Ok(value) => value.parse::<usize>().context("invalid stream window")?,
        Err(std::env::VarError::NotPresent) => 1,
        Err(error) => return Err(error.into()),
    };
    validate_stream_window(window)?;
    let mut streaming_profile = StreamingProfile {
        window_chunks: window,
        ..Default::default()
    };
    let mut pending = PendingChunks::default();
    let mut encoder = native_cache.map(native::Encoder::new);
    let transfer_start = std::time::Instant::now();

    for layer_idx in 0..n_layers {
        let layout_start = std::time::Instant::now();
        let key_name = format!("layer.{}.key", layer_idx);
        let value_name = format!("layer.{}.value", layer_idx);
        let legacy = if binary {
            None
        } else {
            let key_tensor = take_canonical(&mut extracted_cache, &key_name)?;
            let value_tensor = take_canonical(&mut extracted_cache, &value_name)?;

            // Transpile to vLLM blocks
            let vllm_key = canonical_to_vllm_block_key(&key_tensor, block_size)?;
            let vllm_value = canonical_to_vllm_block_value(&value_tensor, block_size)?;
            Some((vllm_key, vllm_value))
        };
        streaming_profile.layout_ms += elapsed_ms(layout_start);
        for block_idx in 0..expected_blocks {
            let (k_payload, v_payload) = if let Some(encoder) = &mut encoder {
                let i = (layer_idx * expected_blocks + block_idx) * 2;
                encoder
                    .pair(i, &mut baseline_compression_stats, &mut streaming_profile)
                    .await?
            } else {
                let (vllm_key, vllm_value) = legacy.as_ref().context("missing legacy layout")?;
                // Extract single block slice from vLLM key/value tensors
                // Key shape: [num_blocks, num_kv_heads, head_dim, block_size]
                // Value shape: [num_blocks, num_kv_heads, block_size, head_dim]
                let k_block_size = n_kv_heads * head_dim * block_size;
                let v_block_size = n_kv_heads * block_size * head_dim;

                let k_start = block_idx * k_block_size;
                let k_data = &vllm_key.data[k_start..(k_start + k_block_size)];

                let v_start = block_idx * v_block_size;
                let v_data = &vllm_value.data[v_start..(v_start + v_block_size)];

                let baseline_start = std::time::Instant::now();
                baseline_compression_stats
                    .record_f32_chunk(k_data, &mut streaming_profile.compression_detail)?;
                baseline_compression_stats
                    .record_f32_chunk(v_data, &mut streaming_profile.compression_detail)?;
                streaming_profile.baseline_codec_ms += elapsed_ms(baseline_start);

                // Format data payload (with optional quantization)
                let codec_start = std::time::Instant::now();
                let k_payload = encode_payload(
                    k_data,
                    transfer_codec,
                    &mut streaming_profile.compression_detail,
                )?;
                let v_payload = encode_payload(
                    v_data,
                    transfer_codec,
                    &mut streaming_profile.compression_detail,
                )?;
                streaming_profile.payload_codec_ms += elapsed_ms(codec_start);
                (k_payload, v_payload)
            };

            qatq_decision_stats.record(&k_payload);
            qatq_decision_stats.record(&v_payload);

            total_transferred_bytes += (k_payload.data.len() + v_payload.data.len()) as u64;

            for (name, payload) in [(&key_name, k_payload), (&value_name, v_payload)] {
                let payload_bytes = payload.data.len();
                if window > LEGACY_STREAM_WINDOW {
                    pending
                        .make_room(&mut socket, &mut streaming_profile, Some(payload_bytes))
                        .await?;
                }
                let send_start = std::time::Instant::now();
                let chunk_index = block_idx as u32;
                let crc32 = compute_crc32(&payload.data);
                send_message(
                    &mut socket,
                    &MigrationMessage::PayloadChunk {
                        chunk_index,
                        layer_index: layer_idx as u32,
                        tensor_name: name.clone(),
                        codec: payload.codec,
                        data: payload.data,
                        crc32,
                    },
                )
                .await?;
                streaming_profile.send_ms += elapsed_ms(send_start);
                chunks_sent += 1;
                pending.push(chunk_index, payload_bytes)?;
                streaming_profile.peak_unacknowledged_payload_bytes = streaming_profile
                    .peak_unacknowledged_payload_bytes
                    .max(pending.bytes);
                if window <= LEGACY_STREAM_WINDOW && pending.queue.len() == window {
                    pending
                        .make_room(&mut socket, &mut streaming_profile, None)
                        .await?;
                }
            }
        }
    }
    pending
        .make_room(&mut socket, &mut streaming_profile, None)
        .await?;
    let transfer_time = elapsed_ms(transfer_start);

    let uncompressed_bytes =
        (n_layers * 2 * n_kv_heads * head_dim * seq_len * native::format(&header.dtype).2) as u64;
    let compression_ratio = ratio(total_transferred_bytes, uncompressed_bytes);
    let average_chunk_bytes = if chunks_sent > 0 {
        total_transferred_bytes as f64 / chunks_sent as f64
    } else {
        0.0
    };

    let transfer_secs = transfer_time / 1000.0;
    let effective_bandwidth_gbps = if transfer_secs > 0.0 {
        (((total_transferred_bytes * 8) as f64) / transfer_secs) / 1_000_000_000.0
    } else {
        0.0
    };

    if let Some(agent_graph) = &agent_graph_manifest {
        println!("Step 5: Binding Agent Memory Graph package to staged KV transaction...");
        send_message(
            &mut socket,
            &MigrationMessage::AgentGraphBinding(agent_graph.to_binding(&header)),
        )
        .await?;
        let binding_resp = recv_message(&mut socket).await?;
        match binding_resp {
            MigrationMessage::AgentGraphBindingAck { accepted: true, .. } => {
                println!("Target accepted Agent Memory Graph binding.");
            }
            MigrationMessage::AgentGraphBindingAck {
                accepted: false,
                error_message,
            } => {
                let error_text = format!("{:?}", error_message);
                let total_time = total_start.elapsed().as_secs_f64() * 1000.0;
                let manifest = MigrationManifest {
                    manifest_version: "1.0".to_string(),
                    run_id,
                    timestamp: Utc::now().to_rfc3339(),
                    source_environment,
                    target_addr: target_addr_str.to_string(),
                    target_device: target_device_name,
                    model_architecture: model_architecture.clone(),
                    model_identity: model_identity.clone(),
                    usxf_version: "1.1".to_string(),
                    attention_type: "gqa".to_string(),
                    sequence_length: seq_len,
                    batch_size: 1,
                    layers: n_layers,
                    n_q_heads,
                    n_kv_heads,
                    head_dim,
                    block_size,
                    expected_blocks,
                    block_hash_count,
                    dtype: native::format(&header.dtype).0.to_owned(),
                    source_quantization: "none".to_string(),
                    transfer_quantization: transfer_codec.manifest_value().to_string(),
                    uncompressed_bytes,
                    transferred_bytes: total_transferred_bytes,
                    compression_ratio,
                    baselines: baseline_compression_stats.report(binary),
                    qatq_compressed_chunks: qatq_decision_stats.compressed_chunks,
                    qatq_pass_through_chunks: qatq_decision_stats.pass_through_chunks,
                    qatq_compressed_bytes: qatq_decision_stats.compressed_bytes,
                    qatq_pass_through_bytes: qatq_decision_stats.pass_through_bytes,
                    qatq_strategies: qatq_decision_stats.strategies.clone(),
                    chunks_sent,
                    average_chunk_bytes,
                    handshake_time_ms: handshake_time,
                    header_time_ms: header_time,
                    transfer_time_ms: transfer_time,
                    streaming_profile,
                    commit_time_ms: 0.0,
                    total_time_ms: total_time,
                    effective_bandwidth_gbps,
                    phase_status: "graph_binding_failed".to_string(),
                    success: false,
                    error_message: Some(error_text.clone()),
                    agent_graph: agent_graph_manifest,
                    integrity_recovery: integrity_evidence(),
                };
                let filename = write_migration_manifest(&manifest, manifest_out_dir)?;
                println!("Saved failed migration benchmark manifest: {}", filename);
                bail!(
                    "Target daemon rejected Agent Memory Graph binding: {}",
                    error_text
                );
            }
            _ => bail!("Unexpected Agent Memory Graph binding response"),
        }
    } else {
        println!("Step 5: No Agent Memory Graph package supplied; continuing KV-only commit.");
    }

    // 6. Commitment Phase
    println!("Step 6: Invoking Two-Phase Commit...");
    let commit_start = std::time::Instant::now();
    send_message(&mut socket, &MigrationMessage::CommitRequest).await?;

    let commit_resp = recv_message(&mut socket).await?;
    let commit_time = commit_start.elapsed().as_secs_f64() * 1000.0;

    let total_time = total_start.elapsed().as_secs_f64() * 1000.0;
    if let MigrationMessage::CommitResponse {
        success,
        error_message,
    } = commit_resp
    {
        if success {
            println!("\nMigration completed successfully! All layers injected and verified.");

            let manifest = MigrationManifest {
                manifest_version: "1.0".to_string(),
                run_id,
                timestamp: Utc::now().to_rfc3339(),
                source_environment,
                target_addr: target_addr_str.to_string(),
                target_device: target_device_name,
                model_architecture: model_architecture.clone(),
                model_identity: model_identity.clone(),
                usxf_version: "1.1".to_string(),
                attention_type: "gqa".to_string(),
                sequence_length: seq_len,
                batch_size: 1,
                layers: n_layers,
                n_q_heads,
                n_kv_heads,
                head_dim,
                block_size,
                expected_blocks,
                block_hash_count,
                dtype: native::format(&header.dtype).0.to_owned(),
                source_quantization: "none".to_string(),
                transfer_quantization: transfer_codec.manifest_value().to_string(),
                uncompressed_bytes,
                transferred_bytes: total_transferred_bytes,
                compression_ratio,
                baselines: baseline_compression_stats.report(binary),
                qatq_compressed_chunks: qatq_decision_stats.compressed_chunks,
                qatq_pass_through_chunks: qatq_decision_stats.pass_through_chunks,
                qatq_compressed_bytes: qatq_decision_stats.compressed_bytes,
                qatq_pass_through_bytes: qatq_decision_stats.pass_through_bytes,
                qatq_strategies: qatq_decision_stats.strategies.clone(),
                chunks_sent,
                average_chunk_bytes,
                handshake_time_ms: handshake_time,
                header_time_ms: header_time,
                transfer_time_ms: transfer_time,
                streaming_profile,
                commit_time_ms: commit_time,
                total_time_ms: total_time,
                effective_bandwidth_gbps,
                phase_status: "committed".to_string(),
                success: true,
                error_message: None,
                agent_graph: agent_graph_manifest.clone(),
                integrity_recovery: integrity_evidence(),
            };

            let filename = write_migration_manifest(&manifest, manifest_out_dir)?;
            println!("Saved migration benchmark manifest: {}", filename);
            Ok(filename)
        } else {
            let error_text = format!("{:?}", error_message);
            let manifest = MigrationManifest {
                manifest_version: "1.0".to_string(),
                run_id,
                timestamp: Utc::now().to_rfc3339(),
                source_environment,
                target_addr: target_addr_str.to_string(),
                target_device: target_device_name,
                model_architecture: model_architecture.clone(),
                model_identity: model_identity.clone(),
                usxf_version: "1.1".to_string(),
                attention_type: "gqa".to_string(),
                sequence_length: seq_len,
                batch_size: 1,
                layers: n_layers,
                n_q_heads,
                n_kv_heads,
                head_dim,
                block_size,
                expected_blocks,
                block_hash_count,
                dtype: native::format(&header.dtype).0.to_owned(),
                source_quantization: "none".to_string(),
                transfer_quantization: transfer_codec.manifest_value().to_string(),
                uncompressed_bytes,
                transferred_bytes: total_transferred_bytes,
                compression_ratio,
                baselines: baseline_compression_stats.report(binary),
                qatq_compressed_chunks: qatq_decision_stats.compressed_chunks,
                qatq_pass_through_chunks: qatq_decision_stats.pass_through_chunks,
                qatq_compressed_bytes: qatq_decision_stats.compressed_bytes,
                qatq_pass_through_bytes: qatq_decision_stats.pass_through_bytes,
                qatq_strategies: qatq_decision_stats.strategies,
                chunks_sent,
                average_chunk_bytes,
                handshake_time_ms: handshake_time,
                header_time_ms: header_time,
                transfer_time_ms: transfer_time,
                streaming_profile,
                commit_time_ms: commit_time,
                total_time_ms: total_time,
                effective_bandwidth_gbps,
                phase_status: "commit_failed".to_string(),
                success: false,
                error_message: Some(error_text.clone()),
                agent_graph: agent_graph_manifest,
                integrity_recovery: integrity_evidence(),
            };
            let filename = write_migration_manifest(&manifest, manifest_out_dir)?;
            println!("Saved failed migration benchmark manifest: {}", filename);
            bail!("Target daemon failed to commit: {:?}", error_message);
        }
    } else {
        bail!("Unexpected commit response");
    }
}

fn run_inspect(file_path: &str) -> Result<()> {
    println!("Inspecting USXF packet at: {}", file_path);
    let bytes = std::fs::read(file_path).context("Failed to read file")?;
    let header: UsxfHeader =
        serde_json::from_slice(&bytes).context("Failed to parse USXF metadata")?;

    println!("\nUSXF Metadata Inspection:");
    println!("--------------------------");
    println!("USXF Version:      {}", header.usxf_version);
    println!("Model Architecture:{}", header.model_architecture);
    println!("Attention Type:    {:?}", header.attention_type);
    println!("Sequence Length:   {} tokens", header.seq_len);
    println!("Block Size:        {} tokens", header.block_size);
    println!("Number of Blocks:  {}", header.block_hashes.len());
    println!("Cache Precision:   {:?}", header.dtype);
    println!("Layers:            {}", header.model_cache_spec.n_layers);
    println!("KV Heads:          {}", header.model_cache_spec.n_kv_heads);
    println!("Head Dim:          {}", header.model_cache_spec.head_dim);
    println!("Created At:        {}", header.created_at);
    println!("Checksum:          {}", header.checksum);
    println!("Signature:         {}", header.signature);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn canonical_extraction_moves_storage_once() -> Result<()> {
        let tensor = Tensor::new(vec![1.; 24], vec![1, 2, 3, 4]);
        let storage = tensor.data.as_ptr();
        let mut cache = HashMap::from([(String::from("key"), tensor)]);
        let owned = take_canonical(&mut cache, "key")?;
        assert_eq!(owned.shape, [3, 2, 4]);
        assert_eq!(owned.data.as_ptr(), storage);
        assert!(take_canonical(&mut cache, "key").is_err());
        Ok(())
    }

    #[test]
    fn comparator_reuse_preserves_independent_frame_sizes() -> Result<()> {
        let mut stats = TransferCompressionBaselineStats::default();
        let mut detail = StreamingCompressionDetail::default();
        let mut expected = 0;
        for len in [1024, 65536, 9, 131072] {
            let bytes: Vec<_> = (0..len).map(|i| (i % 239) as u8).collect();
            stats.record_bytes(&bytes, &mut detail)?;
            expected += zstd::bulk::compress(&bytes, 3)?.len() as u64;
            assert_eq!(stats.zstd_raw_f32le_bytes, expected);
        }
        Ok(())
    }

    #[test]
    fn wide_windows_bound_total_unacknowledged_payload() -> Result<()> {
        assert!(validate_stream_window(8).is_ok());
        assert!(validate_stream_window(32).is_ok());
        assert!(validate_stream_window(0).is_err());
        assert!(validate_stream_window(33).is_err());
        let limit = MAX_WIDE_WINDOW_PAYLOAD_BYTES;
        assert!(!wide_window_needs_drain(32, limit - 1, 1)?);
        assert!(wide_window_needs_drain(32, limit, 1)?);
        assert!(wide_window_needs_drain(32, 0, limit + 1).is_err());
        assert!(!wide_window_needs_drain(8, 0, limit + 1)?);
        Ok(())
    }

    #[tokio::test]
    async fn rolling_window_releases_only_required_slots_then_drains() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let client = async {
            let mut socket = TcpStream::connect(addr).await?;
            let mut profile = StreamingProfile {
                window_chunks: 32,
                ..Default::default()
            };
            let mut pending = PendingChunks::default();
            for i in 0..32 {
                pending.push(i, 4096)?;
            }
            pending
                .make_room(&mut socket, &mut profile, Some(1))
                .await?;
            assert_eq!(pending.queue.len(), 31);
            assert_eq!(pending.bytes, 31 * 4096);
            pending
                .make_room(
                    &mut socket,
                    &mut profile,
                    Some(MAX_WIDE_WINDOW_PAYLOAD_BYTES - 29 * 4096),
                )
                .await?;
            assert_eq!(pending.queue.front(), Some(&(3, 4096)));
            assert_eq!(pending.bytes, 29 * 4096);
            pending.make_room(&mut socket, &mut profile, None).await?;
            assert!(pending.queue.is_empty());
            assert_eq!(pending.bytes, 0);
            pending.make_room(&mut socket, &mut profile, None).await?;
            assert_eq!(profile.ack_batches, 3);
            Ok::<_, anyhow::Error>(())
        };
        let server = async {
            let (mut socket, _) = listener.accept().await?;
            for chunk_index in 0..32 {
                send_message(&mut socket, &MigrationMessage::ChunkAck { chunk_index }).await?;
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::try_join!(client, server)?;
        Ok(())
    }

    #[tokio::test]
    async fn chunk_ack_window_rejects_out_of_order_ack() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let client = async {
            let mut socket = TcpStream::connect(addr).await?;
            let mut pending = PendingChunks::default();
            pending.push(0, 1)?;
            pending.push(1, 2)?;
            let error = pending
                .make_room(&mut socket, &mut StreamingProfile::default(), None)
                .await
                .unwrap_err();
            assert_eq!(pending.bytes, 2);
            assert!(error
                .to_string()
                .contains("Unexpected response for chunk 1"));
            Ok::<_, anyhow::Error>(())
        };
        let server = async {
            let (mut socket, _) = listener.accept().await?;
            send_message(&mut socket, &MigrationMessage::ChunkAck { chunk_index: 0 }).await?;
            send_message(&mut socket, &MigrationMessage::ChunkAck { chunk_index: 2 }).await
        };
        tokio::try_join!(client, server)?;
        Ok(())
    }

    fn temp_manifest_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "permeant-cli-{}-{}-{}.json",
            name,
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ))
    }

    fn test_header(block_hashes: Vec<String>, seq_len: usize) -> UsxfHeader {
        UsxfHeader {
            usxf_version: "1.1".to_string(),
            model_architecture: "test-model".to_string(),
            model_identity: ModelIdentity {
                config_hash:
                    "sha256:1111111111111111111111111111111111111111111111111111111111111111"
                        .to_string(),
                weights_revision: "test".to_string(),
            },
            attention_type: AttentionType::Gqa,
            model_cache_spec: ModelCacheSpec {
                n_layers: 1,
                n_q_heads: 2,
                n_kv_heads: 1,
                head_dim: 4,
                hidden_size: 8,
                max_position_embeddings: Some(128),
                rope_theta: Some(10000.0),
                sliding_window: None,
            },
            mla_spec: None,
            chat_state: None,
            token_ids: vec![42; seq_len],
            seq_len,
            batch_size: 1,
            dtype: ExchangeDtype::Float32,
            source_quantization: None,
            transfer_quantization: None,
            block_size: seq_len,
            block_hashes,
            position_ids: None,
            extra: HashMap::new(),
            created_at: Utc::now(),
            extractor_id: "test-extractor".to_string(),
            checksum: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                .to_string(),
            signature: "".to_string(),
        }
    }

    fn test_graph_binding(block_hash: &str) -> AgentGraphBinding {
        AgentGraphBinding {
            manifest_path: "manifest.json".to_string(),
            graph_path: "graph.json".to_string(),
            graph_hash: "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            prompt_byte_hash: Some(
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    .to_string(),
            ),
            prompt_token_hash: Some(
                "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
                    .to_string(),
            ),
            tokenizer_hash: Some(
                "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
                    .to_string(),
            ),
            kv_hash: Some(
                "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                    .to_string(),
            ),
            kv_spans: vec![AgentGraphBindingKvSpan {
                node_id: "checkpoint:prompt".to_string(),
                token_start: 0,
                token_end: 8,
                cache_ref: "kv:prefix:0".to_string(),
                tokenizer_hash: Some(
                    "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
                        .to_string(),
                ),
                block_hashes: vec![block_hash.to_string()],
            }],
            artifacts: vec![AgentGraphBindingArtifact {
                path: "reports/result.json".to_string(),
                sha256: "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                    .to_string(),
                size_bytes: Some(42),
            }],
        }
    }

    fn test_agent_graph_manifest(original_block_hash: &str) -> AgentGraphManifest {
        AgentGraphManifest {
            manifest_path: "manifest.json".to_string(),
            graph_path: "graph.json".to_string(),
            graph_hash: "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            prompt_byte_hash: Some(
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    .to_string(),
            ),
            prompt_token_hash: Some(
                "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
                    .to_string(),
            ),
            tokenizer_hash: Some(
                "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
                    .to_string(),
            ),
            kv_hash: Some(
                "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
                    .to_string(),
            ),
            kv_spans: vec![AgentGraphKvSpan {
                node_id: "checkpoint:prompt".to_string(),
                token_start: 0,
                token_end: 8,
                cache_ref: "kv:prefix:0".to_string(),
                tokenizer_hash: Some(
                    "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
                        .to_string(),
                ),
                block_hashes: vec![original_block_hash.to_string()],
            }],
            artifacts: vec![],
        }
    }

    #[test]
    fn runtime_tokens_are_in_the_checkpoint_pin() -> Result<()> {
        let mut header = test_header(vec!["block".into()], 1);
        header.model_cache_spec.n_layers = 1;
        header.model_cache_spec.n_kv_heads = 1;
        header.model_cache_spec.head_dim = 1;
        header.block_size = 2;
        header.dtype = ExchangeDtype::Bfloat16;
        header.transfer_quantization = Some(usxf_core::QuantizationInfo {
            scheme: native::TOKEN_SCHEME.into(),
            group_size: None,
            scales: None,
        });
        let mut frame = b"PKC2".to_vec();
        frame.extend([1u32; 5].into_iter().flat_map(u32::to_le_bytes));
        frame.extend(123456u32.to_le_bytes());
        frame.extend([1, 2, 3, 4]);
        let cache = native::Cache::parse(&frame, 1, 1, 1, 1, 2)?;
        header.token_ids = cache.token_ids.unwrap();
        assert_eq!(header.token_ids, [123456]);
        header.checksum = cache.digest;
        let blocks = vec![cache
            .chunks
            .into_iter()
            .map(|bytes| (String::new(), vec![], bytes))
            .collect()];
        native::verify(&header, &blocks)?;
        header.token_ids[0] ^= 1;
        assert!(native::verify(&header, &blocks).is_err());
        header.token_ids.clear();
        assert!(native::verify(&header, &blocks).is_err());
        assert!(native::Cache::parse(&frame[..frame.len() - 1], 1, 1, 1, 1, 2).is_err());
        Ok(())
    }

    #[test]
    fn native_pin_covers_dtype_content_and_padding() -> Result<()> {
        let mut header = test_header(vec!["block".into()], 1);
        header.model_cache_spec.n_layers = 1;
        header.model_cache_spec.n_kv_heads = 1;
        header.model_cache_spec.head_dim = 1;
        header.block_size = 2;
        header.dtype = ExchangeDtype::Bfloat16;
        let mut frame = b"PKC1".to_vec();
        frame.extend([1u32; 5].into_iter().flat_map(u32::to_le_bytes));
        frame.extend([1, 2, 3, 4]);
        header.checksum = compute_sha256(&frame);
        let mut blocks = vec![vec![
            ("k".into(), vec![], vec![1, 2, 0, 0]),
            ("v".into(), vec![], vec![3, 4, 0, 0]),
        ]];
        native::verify(&header, &blocks)?;
        blocks[0][0].2[0] ^= 1;
        assert!(native::verify(&header, &blocks).is_err());
        blocks[0][0].2[0] ^= 1;
        blocks[0][1].2[3] = 1;
        assert!(native::verify(&header, &blocks).is_err());
        blocks[0][1].2[3] = 0;
        header.dtype = ExchangeDtype::Float16;
        assert!(native::verify(&header, &blocks).is_err());
        Ok(())
    }

    #[test]
    fn validates_payload_chunk_metadata() {
        let block_hash = "sha256:9999999999999999999999999999999999999999999999999999999999999999";
        let header = test_header(vec![block_hash.to_string()], 8);
        let mut received_chunks = HashSet::new();

        let validated_hash =
            validate_payload_chunk_metadata(&header, 0, 0, "layer.0.key", &mut received_chunks)
                .unwrap();

        assert_eq!(validated_hash, block_hash);
    }

    #[test]
    fn rejects_payload_chunk_with_out_of_range_block_index() {
        let header = test_header(
            vec![
                "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                    .to_string(),
            ],
            8,
        );
        let mut received_chunks = HashSet::new();

        let error =
            validate_payload_chunk_metadata(&header, 1, 0, "layer.0.key", &mut received_chunks)
                .expect_err("out-of-range chunk index should fail");

        assert!(error.to_string().contains("exceeds advertised block count"));
    }

    #[test]
    fn rejects_payload_chunk_with_mismatched_tensor_name() {
        let header = test_header(
            vec![
                "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                    .to_string(),
            ],
            8,
        );
        let mut received_chunks = HashSet::new();

        let error =
            validate_payload_chunk_metadata(&header, 0, 0, "layer.1.key", &mut received_chunks)
                .expect_err("mismatched tensor name should fail");

        assert!(error.to_string().contains("does not match layer"));
    }

    #[test]
    fn rejects_payload_chunk_with_out_of_range_layer_index() {
        let header = test_header(
            vec![
                "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                    .to_string(),
            ],
            8,
        );
        let mut received_chunks = HashSet::new();

        let error =
            validate_payload_chunk_metadata(&header, 0, 1, "layer.1.key", &mut received_chunks)
                .expect_err("out-of-range layer index should fail");

        assert!(error.to_string().contains("exceeds advertised layer count"));
    }

    #[test]
    fn rejects_duplicate_payload_chunk_metadata() {
        let header = test_header(
            vec![
                "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                    .to_string(),
            ],
            8,
        );
        let mut received_chunks = HashSet::new();

        validate_payload_chunk_metadata(&header, 0, 0, "layer.0.key", &mut received_chunks)
            .unwrap();
        let error =
            validate_payload_chunk_metadata(&header, 0, 0, "layer.0.key", &mut received_chunks)
                .expect_err("duplicate chunk should fail");

        assert!(error.to_string().contains("Duplicate payload chunk"));
    }

    #[test]
    fn loads_agent_graph_manifest_hash_fields() {
        let path = temp_manifest_path("agent-graph-manifest");
        fs::write(
            &path,
            r#"{
  "manifest_version": "0.1",
  "graph_path": "graph.json",
  "graph_hash": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "prompt": {
    "byte_hash": "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "token_hash": "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    "tokenizer_hash": "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
  },
  "kv": {
    "kv_hash": "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  },
  "kv_spans": [
    {
      "node_id": "checkpoint:prompt",
      "token_start": 0,
      "token_end": 8,
      "cache_ref": "kv:simulated:prompt",
      "tokenizer_hash": "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
      "block_hashes": [
        "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
      ]
    }
  ],
  "artifacts": [
    {
      "path": "reports/result.json",
      "sha256": "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
      "size_bytes": 42
    }
  ]
}"#,
        )
        .unwrap();

        let loaded = load_agent_graph_manifest(Some(path.to_str().unwrap()))
            .unwrap()
            .unwrap();
        assert_eq!(
            loaded.graph_hash,
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(loaded.graph_path, "graph.json");
        assert_eq!(
            loaded.prompt_token_hash.as_deref(),
            Some("sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc")
        );
        assert_eq!(
            loaded.kv_hash.as_deref(),
            Some("sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")
        );
        assert_eq!(loaded.artifacts.len(), 1);
        assert_eq!(loaded.artifacts[0].path, "reports/result.json");
        assert_eq!(loaded.kv_spans.len(), 1);
        assert_eq!(loaded.kv_spans[0].node_id, "checkpoint:prompt");
        assert_eq!(loaded.kv_spans[0].token_start, 0);
        assert_eq!(loaded.kv_spans[0].token_end, 8);
        assert_eq!(loaded.kv_spans[0].cache_ref, "kv:simulated:prompt");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_invalid_agent_graph_hash() {
        let path = temp_manifest_path("bad-agent-graph-manifest");
        fs::write(
            &path,
            r#"{
  "graph_path": "graph.json",
  "graph_hash": "not-a-sha256"
}"#,
        )
        .unwrap();

        let error = load_agent_graph_manifest(Some(path.to_str().unwrap()))
            .expect_err("invalid graph hash should fail");
        assert!(error.to_string().contains("agent_graph.graph_hash"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_invalid_agent_graph_kv_span() {
        let path = temp_manifest_path("bad-agent-graph-kv-span");
        fs::write(
            &path,
            r#"{
  "graph_path": "graph.json",
  "graph_hash": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "kv_spans": [
    {
      "node_id": "checkpoint:prompt",
      "token_start": 12,
      "token_end": 8,
      "cache_ref": "kv:simulated:prompt"
    }
  ]
}"#,
        )
        .unwrap();

        let error = load_agent_graph_manifest(Some(path.to_str().unwrap()))
            .expect_err("invalid KV span range should fail");
        assert!(error
            .to_string()
            .contains("agent_graph.kv_spans[0].token_end"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn validates_agent_graph_binding_against_migrated_header() {
        let block_hash = "sha256:9999999999999999999999999999999999999999999999999999999999999999";
        let header = test_header(vec![block_hash.to_string()], 8);
        let binding = test_graph_binding(block_hash);

        validate_agent_graph_binding(&binding, &header).unwrap();
    }

    #[test]
    fn graph_binding_uses_migrated_header_block_hashes_for_spans() {
        let header_block_hash =
            "sha256:9999999999999999999999999999999999999999999999999999999999999999";
        let simulated_manifest_block_hash =
            "sha256:7777777777777777777777777777777777777777777777777777777777777777";
        let header = test_header(vec![header_block_hash.to_string()], 8);
        let manifest = test_agent_graph_manifest(simulated_manifest_block_hash);
        let binding = manifest.to_binding(&header);

        assert_eq!(
            binding.kv_spans[0].block_hashes,
            vec![header_block_hash.to_string()]
        );
        validate_agent_graph_binding(&binding, &header).unwrap();
    }

    #[test]
    fn rejects_agent_graph_binding_with_unmigrated_block_hash() {
        let header = test_header(
            vec![
                "sha256:9999999999999999999999999999999999999999999999999999999999999999"
                    .to_string(),
            ],
            8,
        );
        let binding = test_graph_binding(
            "sha256:8888888888888888888888888888888888888888888888888888888888888888",
        );

        let error = validate_agent_graph_binding(&binding, &header)
            .expect_err("binding with an unmigrated block hash should fail");
        assert!(error
            .to_string()
            .contains("not present in the migrated KV header"));
    }

    #[test]
    fn rejects_agent_graph_binding_without_required_kv_evidence() {
        let block_hash = "sha256:9999999999999999999999999999999999999999999999999999999999999999";
        let header = test_header(vec![block_hash.to_string()], 8);
        let mut binding = test_graph_binding(block_hash);
        binding.kv_hash = None;

        let error = validate_agent_graph_binding(&binding, &header)
            .expect_err("binding without a KV hash should fail");
        assert!(error.to_string().contains("must include kv_hash"));
    }

    #[test]
    fn validates_starter_demo_manifest_success_contract() {
        let path = temp_manifest_path("starter-demo-manifest");
        fs::write(
            &path,
            r#"{
  "success": true,
  "phase_status": "committed",
  "target_addr": "127.0.0.1:9099",
  "sequence_length": 128,
  "transfer_quantization": "none"
}"#,
        )
        .unwrap();

        validate_starter_demo_manifest(&path, "127.0.0.1:9099", 128, TransferCodec::None).unwrap();

        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_starter_demo_manifest_without_commit() {
        let path = temp_manifest_path("bad-starter-demo-manifest");
        fs::write(
            &path,
            r#"{
  "success": true,
  "phase_status": "streamed",
  "target_addr": "127.0.0.1:9099",
  "sequence_length": 128,
  "transfer_quantization": "none"
}"#,
        )
        .unwrap();

        let error =
            validate_starter_demo_manifest(&path, "127.0.0.1:9099", 128, TransferCodec::None)
                .expect_err("starter demo manifest must prove committed phase");

        assert!(error.to_string().contains("phase_status"));
        let _ = fs::remove_file(path);
    }
}
