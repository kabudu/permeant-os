//! Native quorum operations for publication, takeover and durable tool delivery.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value as V};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{collections::HashSet, net::SocketAddrV4, path::Path, time::Duration};
#[cfg(unix)]
#[path = "seed_archive.rs"]
pub(crate) mod archive;

pub(crate) fn validate_cluster(cluster: &str, endpoints: &[SocketAddrV4; 3]) -> Result<()> {
    ensure!(
        cluster.starts_with("native:")
            && (15..=96).contains(&cluster.len())
            && cluster
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b":-_".contains(&c)),
        "expected a native: cluster name from voter.json"
    );
    ensure!(
        endpoints.iter().collect::<HashSet<_>>().len() == 3
            && endpoints
                .iter()
                .all(|a| a.port() != 0 && !a.ip().is_unspecified()),
        "configure three distinct native voter endpoints"
    );
    Ok(())
}

pub(super) struct Ledger {
    client: reqwest::Client,
    peers: [SocketAddrV4; 3],
    preferred: AtomicUsize,
    cluster: String,
}
fn string(v: &V) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty())
        .context("missing ledger field")
}
fn revision(v: &V) -> Result<&str> {
    let r = string(v)?;
    ensure!(r.parse::<u64>()? > 0, "invalid revision");
    Ok(r)
}
// The existing workers store sorted ASCII-escaped JSON. Preserve byte identity
// for outstanding non-ASCII reports, including UTF-16 surrogate pairs.
fn canonical(v: &V) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for c in v.to_string().encode_utf16() {
        if c < 127 {
            out.push(c as u8 as char)
        } else {
            write!(out, "\\u{c:04x}").unwrap()
        }
    }
    out
}
fn key(s: &str) -> String {
    STANDARD.encode(s)
}
fn cmp(k: &str, r: Option<&str>) -> V {
    match r {
        Some(r) => json!({"key":key(k),"result":"EQUAL","target":"MOD","mod_revision":r}),
        None => json!({"key":key(k),"result":"EQUAL","target":"VERSION","version":"0"}),
    }
}
fn put(k: &str, v: &V) -> V {
    json!({"request_put":{"key":key(k),"value":STANDARD.encode(canonical(v))}})
}

// PSB1: two little-endian u16-length-prefixed PAS1 packets, then JSON
// metadata with the wire fields removed. The replay key stays off-ledger.
fn pack_backup(saved: &V) -> Result<Vec<u8>> {
    let mut meta = saved.clone();
    ensure!(meta.get("key").is_none(), "unexpected replay key");
    let records = meta
        .get_mut("records")
        .and_then(V::as_array_mut)
        .context("missing records")?;
    ensure!(records.len() == 2, "expected two records");
    let mut bytes = b"PSB1".to_vec();
    for record in records {
        let wire: Vec<u8> = serde_json::from_value(
            record
                .as_object_mut()
                .and_then(|r| r.remove("wire"))
                .context("missing packet")?,
        )?;
        ensure!(
            wire.starts_with(b"PAS1") && wire.len() <= usxf_core::agent_seed::MAX_SEED_BYTES,
            "invalid packet"
        );
        bytes.extend_from_slice(&u16::try_from(wire.len())?.to_le_bytes());
        bytes.extend(wire);
    }
    serde_json::to_writer(&mut bytes, &meta)?;
    Ok(bytes)
}

fn unpack_backup(bytes: &[u8]) -> Result<V> {
    decode_backup(bytes, true)
}

pub(crate) fn decode_backup(bytes: &[u8], restore_packets: bool) -> Result<V> {
    let Some(mut rest) = bytes.strip_prefix(b"PSB1") else {
        return Ok(serde_json::from_slice(bytes)?);
    };
    let mut wires = [&[][..]; 2];
    for wire in &mut wires {
        let (size, tail) = rest.split_at_checked(2).context("missing packet length")?;
        let len = usize::from(u16::from_le_bytes(size.try_into()?));
        ensure!(
            len <= usxf_core::agent_seed::MAX_SEED_BYTES,
            "oversized packet"
        );
        (*wire, rest) = tail.split_at_checked(len).context("truncated packet")?;
        ensure!(wire.starts_with(b"PAS1"), "invalid packet");
    }
    let mut meta: V = serde_json::from_slice(rest)?;
    ensure!(meta.get("key").is_none(), "unexpected replay key");
    let records = meta
        .get_mut("records")
        .and_then(V::as_array_mut)
        .context("missing records")?;
    ensure!(records.len() == 2, "expected two records");
    for (record, wire) in records.iter_mut().zip(wires) {
        ensure!(
            record.is_object() && record.get("wire").is_none(),
            "invalid packet metadata"
        );
        if restore_packets {
            record["wire"] = json!(wire);
        }
    }
    Ok(meta)
}
fn delete(k: &str) -> V {
    json!({"request_delete_range":{"key":key(k)}})
}
fn get(k: &str) -> V {
    json!({"request_range":{"key":key(k)}})
}
fn cycle(s: &str) -> String {
    format!("/permeant/protection/{s}")
}
fn arm(s: &str, id: &str, phase: &str) -> V {
    put(&cycle(s), &json!({"request":id,"phase":phase}))
}
fn success(v: &V) -> bool {
    v["succeeded"] == true
}
struct Row {
    rev: String,
    value: V,
    lease: V,
}
fn row(reply: &V, k: &str) -> Result<Option<Row>> {
    ensure!(
        reply["header"].is_object() || reply.get("kvs").is_some(),
        "missing range reply"
    );
    let Some(rows) = reply.get("kvs") else {
        return Ok(None);
    };
    let rows = rows.as_array().context("bad range")?;
    if rows.is_empty() {
        return Ok(None);
    }
    ensure!(
        rows.len() == 1 && rows[0]["key"] == key(k),
        "unexpected key"
    );
    let r = &rows[0];
    let bytes = STANDARD.decode(string(&r["value"])?)?;
    Ok(Some(Row {
        rev: revision(&r["mod_revision"])?.into(),
        value: if k.ends_with("/backup") {
            unpack_backup(&bytes)?
        } else {
            serde_json::from_slice(&bytes)?
        },
        lease: r["lease"].clone(),
    }))
}
fn at(reply: &V, i: usize, k: &str) -> Result<Option<Row>> {
    row(&reply["responses"][i]["response_range"], k)
}
fn retryable_read(method: &str, body: &V) -> bool {
    match method {
        "cluster/member/list" | "kv/range" => true,
        "kv/txn" => {
            body.get("failure").is_none()
                && body["success"].as_array().is_some_and(|ops| {
                    !ops.is_empty()
                        && ops.iter().all(|op| {
                            op.as_object()
                                .is_some_and(|m| m.len() == 1 && m.contains_key("request_range"))
                        })
                })
        }
        _ => false,
    }
}

impl Ledger {
    pub(super) fn new(peers: [SocketAddrV4; 3], cluster: &str, tls: &Path) -> Result<Self> {
        validate_cluster(cluster, &peers)?;
        let mut pem = super::bounded(&tls.join("client.crt"))?;
        pem.push(b'\n');
        pem.extend(super::bounded(&tls.join("client.key"))?);
        let client = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .add_root_certificate(reqwest::Certificate::from_pem(&super::bounded(
                &tls.join("client.ca"),
            )?)?)
            .identity(reqwest::Identity::from_pem(&pem)?)
            .timeout(Duration::from_secs(2))
            .build()?;
        Ok(Self {
            client,
            peers,
            preferred: AtomicUsize::new(0),
            cluster: cluster.into(),
        })
    }
    async fn post(&self, method: &str, body: V) -> Result<V> {
        // A routing hint only: every response must still pass mTLS and cluster checks.
        // Keep warm observers alive through elections. Never replay a write round.
        let first = self.preferred.load(Ordering::Relaxed);
        let count = self.peers.len();
        let rounds = if retryable_read(method, &body) { 16 } else { 1 };
        let started = tokio::time::Instant::now();
        'peers: for offset in 0..count * rounds {
            if offset != 0 && offset % count == 0 {
                if started.elapsed() >= Duration::from_millis(2400) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            let index = (first + offset) % count;
            let peer = self.peers[index];
            let request = self
                .client
                .post(format!("https://{peer}/permeant/v1/{method}"))
                .header("x-permeant-cluster", &self.cluster);
            let Ok(mut response) = request.json(&body).send().await else {
                continue;
            };
            match response.status().as_u16() {
                200 => (),
                408 | 500 | 503 | 504 => continue,
                _ => bail!("quorum gateway refused request"),
            }
            let mut raw = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        ensure!(raw.len() + chunk.len() <= 262144, "oversized gateway reply");
                        raw.extend_from_slice(&chunk)
                    }
                    Ok(None) => break,
                    Err(_) => continue 'peers,
                }
            }
            let v: V = serde_json::from_slice(&raw)?;
            ensure!(
                v["header"]["cluster_id"] == self.cluster && v.get("error").is_none(),
                "unexpected cluster or gateway error"
            );
            self.preferred.store(index, Ordering::Relaxed);
            return Ok(v);
        }
        bail!("quorum unavailable; check endpoints and mTLS")
    }
    async fn voters(&self) -> Result<()> {
        let list = self.post("cluster/member/list", json!({})).await?;
        let mut ids = HashSet::new();
        for m in list["members"].as_array().context("missing members")? {
            if m["isLearner"] != true {
                ids.insert(string(&m["ID"])?);
            }
        }
        ensure!(ids.len() == 3, "expected three voting members");
        Ok(())
    }
    async fn txn(&self, checks: &[V], ops: &[V]) -> Result<V> {
        self.post("kv/txn", json!({"compare":checks,"success":ops}))
            .await
    }
    async fn read(&self, k: &str) -> Result<Option<Row>> {
        row(&self.post("kv/range", json!({"key":key(k)})).await?, k)
    }
    async fn lease(&self, ttl: u64) -> Result<String> {
        let v = self
            .post("lease/grant", json!({"TTL":ttl.to_string()}))
            .await?;
        let id = string(&v["ID"])?;
        ensure!(
            id.parse::<i64>()? != 0 && string(&v["TTL"])?.parse::<u64>()? == ttl,
            "invalid lease"
        );
        Ok(id.into())
    }
    async fn workflow(
        &self,
        p: &V,
        checks: &mut Vec<V>,
        ops: &mut Vec<V>,
        receipt: Option<&V>,
    ) -> Result<()> {
        let Some(s) = p["service"].as_str() else {
            return Ok(());
        };
        let pending = format!("/permeant/outbox/{s}");
        checks.push(cmp(&pending, None));
        let Some(plan) = p.get("workflow") else {
            return Ok(());
        };
        let state = format!("/permeant/state/{s}");
        let prior = self.read(&state).await?;
        checks.push(cmp(&state, prior.as_ref().map(|r| r.rev.as_str())));
        let old = prior
            .map(|r| r.value)
            .unwrap_or(json!({"completed":0,"memory":{}}));
        ensure!(old["request"] == plan["previous"], "stale agent state");
        let mut memory = old["memory"].as_object().context("invalid memory")?.clone();
        memory.extend(
            plan["updates"]
                .as_object()
                .context("invalid updates")?
                .clone(),
        );
        ensure!(
            canonical(&json!(memory)).len() <= 24576,
            "state exceeds limit"
        );
        if let Some(r) = receipt {
            let count = old["completed"]
                .as_u64()
                .and_then(|n| n.checked_add(1))
                .context("invalid job count")?;
            ops.push(put(&state,&json!({"memory":memory,"request":p["request"],"cursor":r["cursor"],"epoch":r["epoch"],"completed":count})));
            ops.push(put(&pending, &p["request"]));
        }
        Ok(())
    }
    async fn receipt(&self, source: &str, rev: &str, result: &str) -> Result<Option<V>> {
        let v = self.txn(&[cmp(source, Some(rev))], &[get(result)]).await?;
        ensure!(success(&v), "source changed");
        Ok(at(&v, 0, result)?.map(|r| r.value))
    }
    pub(super) async fn run(&self, q: &V) -> Result<V> {
        let p = &q["policy"];
        let service = q["service"].as_str();
        let watching = q["watch"] == true;
        let waiting = json!({"waiting":true});
        let slot = format!("/permeant/services/{}", service.unwrap_or_default());
        let mut watch_checks = vec![];
        let mut slot_rev = None;
        let mut agent = string(&p["agent"])?.to_owned();
        if watching {
            if let Some(s) = service {
                let Some(active) = self.read(&slot).await? else {
                    return Ok(waiting);
                };
                agent = string(&active.value)?.to_owned();
                ensure!(
                    agent.starts_with(&format!("{s}:")) && !agent.contains('/'),
                    "bad service pointer"
                );
                watch_checks.push(cmp(&slot, Some(&active.rev)));
                slot_rev = Some(active.rev);
            }
        } else {
            ensure!(q["service"] == p["service"], "service binding mismatch");
            if let Some(s) = service {
                ensure!(
                    agent
                        == format!(
                            "{s}:{}",
                            string(&p["request"])?
                                .strip_prefix("sha256:")
                                .context("invalid request")?
                        ),
                    "wrong service request"
                );
            }
        }
        self.voters().await?;
        let prefix = format!("/permeant/v1/{agent}/");
        let source = format!("{prefix}source");
        let owner = format!("{prefix}owner");
        let backup = format!("{prefix}backup");
        let live = format!("{prefix}publishing");
        if watching {
            if service.is_some() {
                watch_checks.push(cmp(&owner, None))
            }
            // Read-only prefill is allowed only for a stable, still-live
            // publication. This never replaces the inactive observation.
            let preview = slot_rev
                .as_deref()
                .filter(|rev| q["prepare"].as_str() == Some(*rev));
            if let Some(rev) = preview {
                watch_checks.push(cmp(&source, Some(rev)));
            }
            watch_checks.push(cmp(&live, preview));
            let v = self
                .txn(&watch_checks, &[get(&source), get(&backup)])
                .await?;
            if !success(&v) {
                return Ok(json!({"waiting":true,"candidate":slot_rev}));
            }
            let Some(head) = at(&v, 0, &source)? else {
                return Ok(waiting);
            };
            let saved = at(&v, 1, &backup)?.context("missing independent checkpoint")?;
            ensure!(saved.rev == head.rev, "stale independent checkpoint");
            if preview.is_some() {
                ensure!(
                    saved.value["records"][1]["pin"] == head.value["head"],
                    "wrong preview head"
                );
                return Ok(
                    json!({"preparing":true,"revision":head.rev,"agent":agent,"backup":saved.value}),
                );
            }
            return Ok(json!({"revision":head.rev,"agent":agent,"backup":saved.value}));
        }
        let id = string(&p["request"])?;
        let result = format!("{prefix}results/{id}");
        let expires = q["expires"].as_u64().context("missing expiry")?;
        let phase = if p.get("workflow").is_some() {
            "pending"
        } else {
            "armed"
        };
        if let Some(previous) = q.get("publish") {
            let prev = if previous.is_null() {
                None
            } else {
                Some(revision(previous)?)
            };
            let mut checks = vec![cmp(&source, prev), cmp(&result, None), cmp(&owner, None)];
            if let Some(r) = prev {
                checks.push(cmp(&format!("{prefix}fences/{r}"), None))
            }
            let complete = q.get("complete");
            ensure!(complete.is_none() || prev.is_some(), "no source");
            let target = if complete.is_some() { &result } else { &source };
            let mut ops = vec![put(target, complete.unwrap_or(p))];
            if let Some(saved) = q.get("backup") {
                checks.push(cmp(&live, prev));
                if complete.is_some() {
                    ops.push(delete(&live))
                } else {
                    let mut mark = put(&live, &p["head"]);
                    mark["request_put"]["lease"] =
                        json!(self.lease(if service.is_some() { 2 } else { 4 }).await?);
                    let value = STANDARD.encode(pack_backup(saved)?);
                    ops.extend([
                        json!({"request_put":{"key":key(&backup),"value":value}}),
                        mark,
                    ]);
                }
            } else {
                checks.push(cmp(&backup, None))
            }
            if let Some(s) = service {
                checks.push(cmp(&slot, prev));
                let k = cycle(s);
                if prev.is_none() {
                    let last = self.read(&k).await?;
                    ensure!(
                        last.as_ref().is_none_or(|r| r.value["phase"] == "armed"),
                        "previous cycle not confirmed"
                    );
                    checks.push(cmp(&k, last.as_ref().map(|r| r.rev.as_str())));
                } else {
                    checks.push(cmp(&k, prev))
                }
                ops.push(arm(
                    s,
                    id,
                    if complete.is_some() {
                        phase
                    } else {
                        "publishing"
                    },
                ));
                ops.push(if complete.is_some() {
                    delete(&slot)
                } else {
                    put(&slot, &p["agent"])
                });
            }
            self.workflow(p, &mut checks, &mut ops, complete).await?;
            ensure!(super::now()? < expires, "expired publication");
            let reply = self.txn(&checks, &ops).await?;
            if success(&reply) {
                return Ok(json!({"revision":revision(&reply["header"]["revision"])?}));
            }
            // A gateway retry may encounter its own already committed publication.
            let current = self.read(target).await?.context("source superseded")?;
            ensure!(
                &current.value == complete.unwrap_or(p),
                "source superseded, fenced or completed"
            );
            if complete.is_none() {
                let r = Some(current.rev.as_str());
                let mut guards = vec![
                    cmp(&source, r),
                    cmp(&result, None),
                    cmp(&owner, None),
                    cmp(&format!("{prefix}fences/{}", current.rev), None),
                ];
                if q.get("backup").is_some() {
                    guards.extend([cmp(&live, r), cmp(&backup, r)])
                } else {
                    guards.push(cmp(&backup, None))
                }
                if let Some(s) = service {
                    guards.extend([cmp(&slot, r), cmp(&cycle(s), r)])
                }
                ensure!(
                    success(&self.txn(&guards, &[get(&source)]).await?),
                    "retry lost publication authority"
                );
            }
            return Ok(json!({"revision":current.rev}));
        }
        let head = self.read(&source).await?.context("missing source")?;
        let rev = head.rev.as_str();
        ensure!(head.value == *p, "request not approved");
        ensure!(
            q.get("observed").is_none_or(|v| v == rev),
            "checkpoint changed"
        );
        let fence = format!("{prefix}fences/{rev}");
        let mut checks = vec![
            cmp(&source, Some(rev)),
            cmp(&result, None),
            cmp(&live, None),
        ];
        if service.is_some() {
            checks.push(cmp(&slot, Some(rev)))
        }
        if q["check"] == true {
            checks.push(cmp(&owner, None));
            ensure!(
                success(&self.txn(&checks, &[get(&source)]).await?),
                "source changed, owner active or result exists"
            );
            return Ok(json!({"approved":true}));
        }
        if let Some(grant) = q.get("grant") {
            let token = revision(&grant["revision"])?;
            let receipt = &q["receipt"];
            ensure!(
                grant["source"] == rev
                    && receipt["fence_revision"] == token
                    && receipt["policy"] == *p,
                "receipt authority mismatch"
            );
            let mut ops = vec![put(&result, receipt), delete(&owner)];
            checks.extend([cmp(&owner, Some(token)), cmp(&fence, Some(token))]);
            if let Some(s) = service {
                checks.push(cmp(&cycle(s), Some(token)));
                ops.extend([arm(s, id, phase), delete(&slot)]);
            }
            self.workflow(p, &mut checks, &mut ops, Some(receipt))
                .await?;
            ensure!(super::now()? < expires, "expired");
            self.txn(&checks, &ops).await?;
            ensure!(
                self.receipt(&source, rev, &result).await?.as_ref() == Some(receipt),
                "commit not confirmed"
            );
            return Ok(json!({"receipt":receipt}));
        }
        if let Some(existing) = self.receipt(&source, rev, &result).await? {
            return Ok(json!({"receipt":existing}));
        }
        self.workflow(p, &mut checks, &mut vec![], None).await?;
        let ttl = expires.saturating_sub(super::now()? + 2).min(60);
        ensure!(ttl >= 5, "seed expiring");
        let lease = self.lease(ttl).await?;
        let mut claim = put(&owner, &p["head"]);
        claim["request_put"]["lease"] = json!(lease);
        let epoch = p["epoch"]
            .as_u64()
            .and_then(|e| e.checked_add(1))
            .context("invalid epoch")?;
        let mut ops = vec![put(&fence, &json!(epoch)), claim];
        let mut guards = checks.clone();
        guards.push(cmp(&owner, None));
        if let Some(s) = service {
            let old = self.read(&fence).await?;
            let prior = old.as_ref().map(|r| r.rev.as_str());
            guards.extend([cmp(&fence, prior), cmp(&cycle(s), prior.or(Some(rev)))]);
            ops.push(arm(s, id, "recovering"));
        }
        let v = self.txn(&guards, &ops).await?;
        let token = if success(&v) {
            revision(&v["header"]["revision"])?.to_owned()
        } else {
            let state = self.txn(&checks, &[get(&owner), get(&fence)]).await?;
            ensure!(success(&state), "claim refused");
            let who = at(&state, 0, &owner)?.context("claim refused")?;
            let mark = at(&state, 1, &fence)?.context("missing fence")?;
            ensure!(
                who.lease == lease
                    && who.value == p["head"]
                    && who.rev == mark.rev
                    && mark.value == epoch,
                "claim refused"
            );
            who.rev
        };
        Ok(json!({"grant":{"source":rev,"revision":token}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_backup_preserves_packets_and_rejects_bad_frames() -> Result<()> {
        let mut saved =
            json!({"records":[{"wire":b"PAS1a"},{"wire":b"PAS1bc"}],"workflow":{"step":"1"}});
        let bytes = pack_backup(&saved)?;
        assert_eq!(unpack_backup(&bytes)?, saved);
        assert_eq!(unpack_backup(&serde_json::to_vec(&saved)?)?, saved);
        for end in 0..bytes.len() {
            assert!(unpack_backup(&bytes[..end]).is_err());
        }
        assert!(unpack_backup(b"PSB1\xff\xff").is_err());
        saved["key"] = json!([0]);
        assert!(pack_backup(&saved).is_err());
        Ok(())
    }
    #[test]
    fn election_retries_exclude_mutations() {
        let reads = json!({"compare":[], "success":[get("source"),get("backup")]});
        assert!(retryable_read("kv/txn", &reads));
        assert!(!retryable_read("lease/grant", &reads));
        for mutation in [put("k", &V::Null), delete("k")] {
            let mut mixed = reads.clone();
            mixed["success"][1] = mutation.clone();
            assert!(!retryable_read("kv/txn", &mixed));
            let mut fallback = reads.clone();
            fallback["failure"] = json!([mutation]);
            assert!(!retryable_read("kv/txn", &fallback));
        }
    }
    #[test]
    fn reject_non_native_authorities_before_loading_tls() {
        let endpoints =
            [7379, 7380, 7381].map(|port| SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, port));
        assert!(validate_cluster("native:abcdefgh", &endpoints).is_ok());
        for invalid in ["", "123456789", "native:", "native:invalid name"] {
            let err = Ledger::new(endpoints, invalid, Path::new("/missing"))
                .err()
                .unwrap();
            assert!(err.to_string().contains("native:"));
        }
        assert!(validate_cluster("native:abcdefgh", &[endpoints[0]; 3]).is_err());
    }
    #[test]
    fn canonical_matches_legacy_reports() {
        assert_eq!(
            canonical(&json!({"z":"é🚀","a":"\n"})),
            r#"{"a":"\n","z":"\u00e9\ud83d\ude80"}"#
        );
    }
}
