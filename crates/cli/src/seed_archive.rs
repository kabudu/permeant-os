//! Trusted worker: only operator-provided paths, never model-selected commands.
use super::super::bounded;
use super::*;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::PathBuf,
};

#[derive(Deserialize)]
struct Settings {
    agent: String,
    cluster: String,
    tls: PathBuf,
    endpoints: [SocketAddrV4; 3],
    database: Option<PathBuf>,
    adapters: Option<BTreeMap<String, PathBuf>>,
}

fn sqlite(path: &Path, s: &str, id: &str, data: &str) -> Result<bool> {
    use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "regular SQLite database required"
    );
    let mut db = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS reports(service TEXT,request TEXT,payload TEXT NOT NULL,PRIMARY KEY(service,request));
        CREATE TABLE IF NOT EXISTS totals(service TEXT PRIMARY KEY,jobs INTEGER)")?;
    let old: Option<String> = tx
        .query_row(
            "SELECT payload FROM reports WHERE service=? AND request=?",
            [s, id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        ensure!(old == data, "conflicting effect replay");
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO reports(service,request,payload) VALUES(?,?,?)",
        [s, id, data],
    )?;
    tx.execute("INSERT INTO totals(service,jobs) VALUES(?,1) ON CONFLICT(service) DO UPDATE SET jobs=jobs+1",[s])?;
    tx.commit()?;
    Ok(true)
}

fn report(dir: &Path, s: &str, id: &str, data: &str) -> Result<bool> {
    let info = fs::symlink_metadata(dir)?;
    ensure!(
        info.is_dir() && info.permissions().mode() & 0o077 == 0,
        "private report directory required"
    );
    let target = dir.join(format!("{s}-{}.json", &id[7..]));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data.as_bytes())?;
    tmp.as_file().sync_all()?;
    let inserted = match fs::hard_link(tmp.path(), &target) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(target)?;
            ensure!(file.metadata()?.is_file(), "expected regular file");
            let mut old = Vec::new();
            file.take(data.len() as u64 + 1).read_to_end(&mut old)?;
            ensure!(old == data.as_bytes(), "conflicting effect replay");
            false
        }
        Err(e) => return Err(e.into()),
    };
    drop(tmp);
    File::open(dir)?.sync_all()?;
    Ok(inserted)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pg {
    host: String,
    dbname: String,
    user: String,
    port: Option<u16>,
    sslrootcert: PathBuf,
    sslcert: Option<PathBuf>,
    sslkey: Option<PathBuf>,
    passfile: Option<PathBuf>,
}

impl Pg {
    fn password(&self, path: &Path) -> Result<String> {
        ensure!(
            fs::metadata(path)?.permissions().mode() & 0o077 == 0,
            "private passfile required"
        );
        let port = self.port.unwrap_or(5432).to_string();
        for line in std::str::from_utf8(&bounded(path)?)?
            .lines()
            .filter(|l| !l.starts_with('#'))
        {
            let mut fields = vec![];
            let mut field = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => field.push(chars.next().context("invalid passfile escape")?),
                    ':' if fields.len() < 4 => fields.push(std::mem::take(&mut field)),
                    _ => field.push(c),
                }
            }
            if fields.len() == 4
                && fields
                    .iter()
                    .zip([&self.host, &port, &self.dbname, &self.user])
                    .all(|(a, b)| a == "*" || a == b)
            {
                return Ok(field);
            }
        }
        bail!("no matching PostgreSQL credential")
    }
    fn destination(&self, target: &V) -> Result<std::net::IpAddr> {
        let address = string(&target["address"])?;
        ensure!(
            !self.host.is_empty()
                && !self.host.contains(',')
                && !self.host.starts_with(['/', '@'])
                && *target
                    == json!({"host":self.host,"address":address,"user":self.user,"dbname":self.dbname,"port":self.port.unwrap_or(5432)}),
            "unapproved PostgreSQL sink"
        );
        Ok(address.parse()?)
    }
    async fn apply(&self, addr: std::net::IpAddr, s: &str, id: &str, data: &str) -> Result<bool> {
        use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
        use tokio_postgres::config::{Config, SslMode, TargetSessionAttrs};
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(&bounded(&self.sslrootcert)?) {
            roots.add(cert?)?
        }
        ensure!(!roots.is_empty(), "missing PostgreSQL CA");
        #[expect(
            deprecated,
            reason = "Match reqwest's ring provider for the static musl build; no post-quantum TLS support"
        )]
        let builder = rustls::ClientConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots);
        let tls = match (&self.sslcert, &self.sslkey) {
            (None, None) => builder.with_no_client_auth(),
            (Some(cert), Some(key)) => builder.with_client_auth_cert(
                CertificateDer::pem_slice_iter(&bounded(cert)?).collect::<Result<Vec<_>, _>>()?,
                PrivateKeyDer::from_pem_slice(&bounded(key)?)?,
            )?,
            _ => bail!("supply both client certificate and key"),
        };
        let mut cfg = Config::new();
        cfg.host(&self.host).hostaddr(addr).dbname(&self.dbname).user(&self.user).port(self.port.unwrap_or(5432))
        .ssl_mode(SslMode::Require).target_session_attrs(TargetSessionAttrs::ReadWrite)
        .connect_timeout(Duration::from_secs(4)).tcp_user_timeout(Duration::from_secs(5))
        .options("-c search_path=pg_catalog -c statement_timeout=5000 -c lock_timeout=3000 -c synchronous_commit=on");
        if let Some(path) = &self.passfile {
            cfg.password(self.password(path)?);
        }
        let (mut client, connection) = cfg
            .connect(tokio_postgres_rustls::MakeRustlsConnect::new(tls))
            .await?;
        let operation = async {
            let tx = client.transaction().await?;
            let inserted=tx.execute("INSERT INTO permeant.reports(service,request,payload) VALUES ($1,$2,$3) ON CONFLICT(service,request) DO NOTHING",&[&s,&id,&data]).await?==1;
            if inserted {
                tx.execute("INSERT INTO permeant.totals(service,jobs) VALUES ($1,1) ON CONFLICT(service) DO UPDATE SET jobs=permeant.totals.jobs+1",&[&s]).await?;
            } else {
                let old = tx
                    .query_one(
                        "SELECT payload FROM permeant.reports WHERE service=$1 AND request=$2",
                        &[&s, &id],
                    )
                    .await?;
                ensure!(
                    old.try_get::<_, String>(0)? == data,
                    "conflicting effect replay"
                );
            }
            tx.commit().await?;
            Ok(inserted)
        };
        tokio::select! {result=operation=>result, _=connection=>bail!("PostgreSQL connection closed before confirmation")}
    }
}

async fn deliver(db: &Ledger, s: &str, routes: &BTreeMap<String, PathBuf>) -> Result<Option<V>> {
    let pending = format!("/permeant/outbox/{s}");
    let Some(job) = db.read(&pending).await? else {
        return Ok(None);
    };
    let id = string(&job.value)?;
    let hash = id.strip_prefix("sha256:").context("invalid request")?;
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "invalid request"
    );
    let agent = format!("{s}:{hash}");
    let state = format!("/permeant/state/{s}");
    let result = format!("/permeant/v1/{agent}/results/{id}");
    let ack = format!("/permeant/effects/{s}/{id}");
    let protection = cycle(s);
    let mut guards: Vec<_> = [&pending, &state, &result, &protection]
        .map(|k| cmp(k, Some(&job.rev)))
        .into();
    guards.push(cmp(&ack, None));
    let proof = db
        .txn(&guards, &[get(&state), get(&result), get(&protection)])
        .await?;
    if !success(&proof) {
        ensure!(
            db.read(&pending).await?.is_none_or(|j| j.rev != job.rev),
            "inconsistent outbox"
        );
        return Ok(None);
    }
    let memory = at(&proof, 0, &state)?.context("missing memory")?.value;
    let receipt = at(&proof, 1, &result)?.context("missing receipt")?.value;
    let policy = &receipt["policy"];
    ensure!(
        at(&proof, 2, &protection)?
            .context("missing protection")?
            .value
            == json!({"request":id,"phase":"pending"})
            && policy["service"] == s
            && policy["agent"] == agent
            && policy["request"] == id
            && memory["request"] == id,
        "unapproved effect"
    );
    let tool = string(&policy["workflow"]["tool"])?;
    let path = routes.get(tool).context("tool not enabled")?.clone();
    let payload = canonical(&json!({"state":memory,"receipt":receipt}));
    let inserted = if tool == "postgres_report" {
        let pg: Pg = serde_json::from_slice(&bounded(&path)?)?;
        let k = format!("/permeant/sinks/{s}/postgres_report");
        let target = db
            .read(&k)
            .await?
            .context("missing approved PostgreSQL sink")?;
        let addr = pg.destination(&target.value)?;
        guards.push(cmp(&k, Some(&target.rev)));
        ensure!(
            success(&db.txn(&guards, &[get(&k)]).await?),
            "stale effect authority"
        );
        tokio::time::timeout(Duration::from_secs(20), pg.apply(addr, s, id, &payload)).await??
    } else {
        let write = match tool {
            "archive_tokens" => sqlite,
            "publish_json" => report,
            _ => bail!("unsupported adapter"),
        };
        let service = s.to_owned();
        let request = id.to_owned();
        tokio::task::spawn_blocking(move || write(&path, &service, &request, &payload)).await??
    };
    let evidence = json!({"revision":job.rev,"tool":tool});
    let reply = db
        .txn(
            &guards,
            &[put(&ack, &evidence), arm(s, id, "armed"), delete(&pending)],
        )
        .await?;
    ensure!(
        success(&reply) || db.read(&ack).await?.is_some_and(|r| r.value == evidence),
        "effect unconfirmed"
    );
    Ok(Some(
        json!({"event":"effect_confirmed","revision":job.rev,"tool":tool,"inserted":inserted,"unix_ms":chrono::Utc::now().timestamp_millis()}),
    ))
}

pub(crate) async fn run(config: PathBuf, check: bool, once: bool) -> Result<()> {
    let settings: Settings = serde_json::from_slice(&bounded(&config)?)?;
    let s = settings.agent;
    ensure!(
        (1..=63).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "invalid service"
    );
    let routes = match (settings.database, settings.adapters) {
        (Some(path), None) => BTreeMap::from([("archive_tokens".into(), path)]),
        (None, Some(map)) if !map.is_empty() => map,
        _ => bail!("choose database or adapters"),
    };
    for (tool, path) in &routes {
        ensure!(
            !path.as_os_str().is_empty() && path != Path::new(":memory:"),
            "durable destination required"
        );
        match tool.as_str() {
            "archive_tokens" => (),
            "publish_json" => {
                let m = fs::symlink_metadata(path)?;
                ensure!(
                    m.is_dir() && m.permissions().mode() & 0o077 == 0,
                    "private directory required"
                )
            }
            "postgres_report" => {
                let _: Pg = serde_json::from_slice(&bounded(path)?)?;
            }
            _ => bail!("unknown adapter"),
        }
    }
    let db = Ledger::new(settings.endpoints, &settings.cluster, &settings.tls)?;
    db.voters().await?;
    if check {
        println!("{}", json!({"ready":true}));
        return Ok(());
    }
    loop {
        if let Some(event) = deliver(&db, &s, &routes).await? {
            println!("{event}")
        } else if once {
            println!("{}", json!({"event":"idle"}))
        }
        if once {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinks_reconcile_only_exact_replays() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700))?;
        let request = format!("sha256:{}", "a".repeat(64));
        // SQLite NOFOLLOW checks ancestors too. macOS /var aliases /private/var.
        let db = root.path().canonicalize()?.join("reports.db");
        assert!(sqlite(&db, "desk", &request, "first")?);
        assert!(!sqlite(&db, "desk", &request, "first")?);
        assert!(sqlite(&db, "desk", &request, "changed").is_err());
        assert_eq!(db.metadata()?.permissions().mode() & 0o077, 0);
        assert!(report(root.path(), "desk", &request, "first")?);
        assert!(!report(root.path(), "desk", &request, "first")?);
        assert!(report(root.path(), "desk", &request, "changed").is_err());
        let target = root.path().join(format!("desk-{}.json", &request[7..]));
        fs::rename(&target, root.path().join("old"))?;
        std::os::unix::fs::symlink("old", target)?;
        assert!(report(root.path(), "desk", &request, "first").is_err());
        Ok(())
    }

    #[test]
    fn postgres_destination_must_match_approved_tuple() -> Result<()> {
        let pg: Pg = serde_json::from_value(
            json!({"host":"db.internal","user":"agent","dbname":"jobs","sslrootcert":"ca"}),
        )?;
        let mut target = json!({"host":"db.internal","user":"agent","dbname":"jobs","address":"127.0.0.1","port":5432});
        assert!(pg.destination(&target)?.is_loopback());
        target["address"] = json!("unexpected.host");
        assert!(pg.destination(&target).is_err());
        target["address"] = json!("127.0.0.1");
        target["port"] = json!(5433);
        assert!(pg.destination(&target).is_err());
        Ok(())
    }
}
