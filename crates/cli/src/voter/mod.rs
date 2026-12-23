//! Fixed-membership native Agent Seeds authority. Separate client and peer mTLS listeners.
mod machine;
use std::io::Cursor;
mod network;
mod store;
use anyhow::{bail, ensure, Context, Result};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    service::service_fn,
    Request, Response,
};
use machine::{Change, State};
use openraft::{BasicNode, LogId, Raft, StoredMembership};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddrV4,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use store::Store;
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;

openraft::declare_raft_types!(Kind: D=Change,R=V,);
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    id: u64,
    cluster: String,
    peers: [SocketAddrV4; 3],
    endpoints: [SocketAddrV4; 3],
    database: PathBuf,
    tls: PathBuf,
}

fn file(root: &Path, name: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = vec![];
    std::fs::File::open(root.join(name))?
        .take(65537)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= 65536, "oversized TLS file");
    Ok(data)
}
fn acceptor(root: &Path, peer: bool) -> Result<TlsAcceptor> {
    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
    let (ca, name) = if peer {
        ("peer.ca", "peer")
    } else {
        ("client.ca", "server")
    };
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(&file(root, ca)?) {
        roots.add(cert?)?;
    }
    #[expect(
        deprecated,
        reason = "Use the same ring provider as the static CLI HTTPS client"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots),
        provider.clone(),
    )
    .build()?;
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            CertificateDer::pem_slice_iter(&file(root, &format!("{name}.crt"))?)
                .collect::<Result<Vec<_>, _>>()?,
            PrivateKeyDer::from_pem_slice(&file(root, &format!("{name}.key"))?)?,
        )?;
    Ok(TlsAcceptor::from(Arc::new(tls)))
}

struct Node {
    raft: Raft<Kind>,
    db: Store,
    roster: String,
    config: Config,
}

impl Node {
    async fn api(&self, path: &str, body: V) -> Result<V> {
        let mut reply = match path {
            "/permeant/v1/cluster/member/list" => {
                self.raft.ensure_linearizable().await?;
                json!({"members":[{"ID":"1"},{"ID":"2"},{"ID":"3"}]})
            }
            "/permeant/v1/lease/grant" => {
                let ttl = body["TTL"].as_str().context("missing TTL")?.parse()?;
                self.raft.client_write(Change::Lease(ttl)).await?.data
            }
            "/permeant/v1/kv/range" => {
                self.raft.ensure_linearizable().await?;
                self.db.inspect(move |s| s.range(&body)).await?
            }
            "/permeant/v1/kv/txn" => {
                if machine::ops(&body["success"])?.iter().all(|op| {
                    op.as_object()
                        .is_some_and(|m| m.len() == 1 && m.contains_key("request_range"))
                }) {
                    self.raft.ensure_linearizable().await?;
                    self.db.inspect(move |s| s.read_txn(&body)).await?
                } else {
                    self.raft
                        .client_write(Change::Transaction(body))
                        .await?
                        .data
                }
            }
            _ => bail!("unsupported operation"),
        };
        reply["header"]["cluster_id"] = json!(self.config.cluster);
        Ok(reply)
    }

    async fn handle(&self, peer: bool, req: Request<Incoming>) -> Result<V> {
        ensure!(req.method() == hyper::Method::POST, "POST required");
        let (parts, body) = req.into_parts();
        let header = |k: &str| {
            parts
                .headers
                .get(k)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
        };
        if peer {
            ensure!(
                header("x-permeant-roster") == self.roster
                    && header("x-permeant-target") == self.config.id.to_string(),
                "wrong roster"
            );
        } else {
            ensure!(
                header("x-permeant-cluster") == self.config.cluster,
                "wrong cluster"
            );
        }
        let bytes = Limited::new(body, if peer { 4 * 1024 * 1024 } else { 262144 })
            .collect()
            .await
            .map_err(|_| anyhow::anyhow!("invalid body"))?
            .to_bytes();
        let path = parts.uri.path();
        if !peer {
            return self.api(path, serde_json::from_slice(&bytes)?).await;
        }
        match path {
            "/vote" => Ok(serde_json::to_value(
                self.raft.vote(serde_json::from_slice(&bytes)?).await?,
            )?),
            "/append" => Ok(serde_json::to_value(
                self.raft
                    .append_entries(serde_json::from_slice(&bytes)?)
                    .await?,
            )?),
            "/snapshot" => {
                let rpc: openraft::raft::InstallSnapshotRequest<Kind> =
                    serde_json::from_slice(&bytes)?;
                ensure!(
                    rpc.offset.saturating_add(rpc.data.len() as u64) <= 64 * 1024 * 1024,
                    "snapshot too large"
                );
                Ok(serde_json::to_value(
                    self.raft.install_snapshot(rpc).await?,
                )?)
            }
            _ => bail!("invalid peer method"),
        }
    }
    async fn serve(
        self: Arc<Self>,
        listener: TcpListener,
        tls: TlsAcceptor,
        peer: bool,
    ) -> Result<()> {
        let slots = Arc::new(tokio::sync::Semaphore::new(if peer { 16 } else { 48 }));
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            while tasks.try_join_next().is_some() {}
            let slot = slots.clone().acquire_owned().await?;
            let (stream, _) = listener.accept().await?;
            stream.set_nodelay(true)?;
            let node = self.clone();
            let tls = tls.clone();
            tasks.spawn(async move {
                let _slot = slot;
                let Ok(Ok(stream)) = timeout(Duration::from_secs(3), tls.accept(stream)).await
                else {
                    return;
                };
                let handler =
                    service_fn(move |req| {
                        let node = node.clone();
                        async move {
                            let (status, body) =
                                match timeout(Duration::from_millis(1400), node.handle(peer, req))
                                    .await
                                {
                                    Ok(Ok(v)) => (200, v),
                                    _ => (503, json!({"error":"authority unavailable"})),
                                };
                            Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(status)
                                    .body(Full::new(Bytes::from(body.to_string())))
                                    .unwrap(),
                            )
                        }
                    });
                let conn = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), handler);
                let _ = timeout(Duration::from_secs(30), conn).await;
            });
        }
    }
    async fn ticks(&self) -> Result<()> {
        let diagnostics = std::env::var_os("PERMEANT_VOTER_DIAGNOSTICS").is_some();
        let metrics = self.raft.metrics();
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if diagnostics {
                let m = metrics.borrow();
                eprintln!(
                    "voter={} term={} leader={:?} log={:?} applied={:?} quorum_ms={:?}",
                    self.config.id,
                    m.current_term,
                    m.current_leader,
                    m.last_log_index,
                    m.last_applied.map(|id| id.index),
                    m.millis_since_quorum_ack
                );
            }
            if self.raft.current_leader().await == Some(self.config.id) {
                if let Some(n) = self.db.inspect(|s| Ok(s.ticking())).await? {
                    if diagnostics {
                        eprintln!("lease_tick={n}");
                    }
                    // Delayed proposals for the same tick are idempotent. Loss
                    // of a majority pauses expiry rather than trusting wall clocks.
                    let _ = timeout(
                        Duration::from_secs(1),
                        self.raft.client_write(Change::Tick(n)),
                    )
                    .await;
                }
            }
        }
    }
}
pub async fn run(path: PathBuf, init: bool) -> Result<()> {
    use sha2::{Digest, Sha256};
    ensure!(path.metadata()?.len() <= 65536, "oversized config");
    let cfg: Config = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!((1..=3).contains(&cfg.id), "invalid voter id");
    crate::seed_recover::authority::validate_cluster(&cfg.cluster, &cfg.endpoints)?;
    let sockets: BTreeSet<_> = cfg.peers.iter().chain(&cfg.endpoints).collect();
    ensure!(
        sockets.len() == 6
            && sockets
                .iter()
                .all(|a| a.port() != 0 && !a.ip().is_unspecified()),
        "six distinct fixed addresses required"
    );
    let roster = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            &cfg.cluster,
            cfg.peers,
            cfg.endpoints
        ))?)
    );
    let idx = cfg.id as usize - 1;
    let peers = TcpListener::bind(cfg.peers[idx]).await?;
    let clients = TcpListener::bind(cfg.endpoints[idx]).await?;
    let peer_tls = acceptor(&cfg.tls, true)?;
    let client_tls = acceptor(&cfg.tls, false)?;
    let mut pem = file(&cfg.tls, "peer.crt")?;
    pem.push(b'\n');
    pem.extend(file(&cfg.tls, "peer.key")?);
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .tls_built_in_root_certs(false)
        .add_root_certificate(reqwest::Certificate::from_pem(&file(&cfg.tls, "peer.ca")?)?)
        .identity(reqwest::Identity::from_pem(&pem)?)
        .timeout(Duration::from_secs(2))
        .build()?;
    // PSB1 changes deterministic write validation. Reject incompatible
    // peers in both directions, without changing the on-disk roster ID.
    let peer_roster = format!("PSB1:{roster}");
    let net = network::Network {
        client,
        roster: peer_roster.clone(),
        addresses: cfg.peers,
    };
    let options = openraft::Config {
        cluster_name: cfg.cluster.clone(),
        heartbeat_interval: 100,
        election_timeout_min: 400,
        election_timeout_max: 800,
        max_payload_entries: 8,
        snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(256),
        snapshot_max_chunk_size: 128 * 1024,
        max_in_snapshot_log_to_keep: 64,
        purge_batch_size: 32,
        replication_lag_threshold: 512,
        ..Default::default()
    }
    .validate()?;
    let db = Store::open(&cfg.database, &format!("{roster}:{}", cfg.id), init)?;
    let (logs, state) = openraft::storage::Adaptor::new(db.clone());
    let raft = Raft::new(cfg.id, Arc::new(options), net, logs, state).await?;
    if init && cfg.id == 1 {
        let members: BTreeMap<_, _> = cfg
            .peers
            .iter()
            .enumerate()
            .map(|(i, addr)| (i as u64 + 1, BasicNode::new(addr)))
            .collect();
        raft.initialize(members).await?;
    }
    let node = Arc::new(Node {
        raft,
        db,
        config: cfg,
        roster: peer_roster,
    });
    let wait = node.raft.wait(None);
    tokio::select! {
        result=node.clone().serve(peers,peer_tls,true)=>result?,
        result=node.clone().serve(clients,client_tls,false)=>result?,
        result=node.ticks()=>result?,
        _=tokio::signal::ctrl_c()=>(),
        _=wait.metrics(|m|m.running_state.is_err(),"raft stopped")=>bail!("voter stopped"),
    }
    node.raft.shutdown().await?;
    Ok(())
}
