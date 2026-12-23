//! Deterministic ledger. Time advances only through committed leader ticks.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value as V;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Change {
    Tick(u64),
    Lease(u64),
    Transaction(V),
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct State {
    pub last: Option<LogId<u64>>,
    pub membership: StoredMembership<u64, BasicNode>,
    pub tick: u64,
    leases: BTreeMap<String, u64>,
    records: BTreeMap<String, V>,
}

fn text(v: &V) -> Result<&str> {
    v.as_str()
        .filter(|t| !t.is_empty())
        .context("missing string")
}
fn valid_key(v: &V) -> Result<&str> {
    let k = text(v)?;
    ensure!(
        k.len() <= 2048 && STANDARD.decode(k)?.starts_with(b"/permeant/"),
        "invalid key"
    );
    Ok(k)
}
pub(super) fn ops(v: &V) -> Result<&[V]> {
    let a = v.as_array().context("expected operation list")?;
    ensure!(a.len() <= 32, "too many operations");
    Ok(a)
}

impl State {
    pub fn ticking(&self) -> Option<u64> {
        (!self.leases.is_empty()).then_some(self.tick)
    }
    pub fn range(&self, body: &V) -> Result<V> {
        let k = valid_key(&body["key"])?;
        let rows: Vec<_> = self.records.get(k).into_iter().collect();
        Ok(
            json!({"header":{"revision":self.last.map(|l|l.index).unwrap_or(0).to_string()},"kvs":rows}),
        )
    }
    fn matches(&self, check: &V) -> Result<bool> {
        let old = self.records.get(valid_key(&check["key"])?);
        ensure!(check["result"] == "EQUAL", "invalid compare");
        match text(&check["target"])? {
            "VERSION" if check["version"] == "0" => Ok(old.is_none()),
            "MOD" => {
                let rev = text(&check["mod_revision"])?;
                Ok(old.is_some_and(|r| r["mod_revision"] == rev))
            }
            _ => bail!("invalid precondition"),
        }
    }
    pub fn read_txn(&self, body: &V) -> Result<V> {
        for c in ops(&body["compare"])? {
            if !self.matches(c)? {
                return Ok(json!({"succeeded":false}));
            }
        }
        let mut replies = vec![];
        for op in ops(&body["success"])? {
            if let Some(range) = op.get("request_range") {
                replies.push(json!({"response_range":self.range(range)?}));
            }
        }
        Ok(json!({"succeeded":true,"responses":replies}))
    }
    fn transaction(&mut self, body: &V, revision: &str) -> Result<V> {
        let mut seen = BTreeSet::new();
        let mut edits = vec![];
        for op in ops(&body["success"])? {
            ensure!(
                op.as_object().is_some_and(|m| m.len() == 1),
                "invalid operation"
            );
            let (k, value) = if let Some(p) = op.get("request_put") {
                let k = valid_key(&p["key"])?;
                let raw = STANDARD.decode(text(&p["value"])?)?;
                ensure!(raw.len() <= 180000, "oversized value");
                if raw.starts_with(b"PSB1") {
                    ensure!(
                        STANDARD.decode(k)?.ends_with(b"/backup"),
                        "wrong binary key"
                    );
                    crate::seed_recover::authority::decode_backup(&raw, false)?;
                } else {
                    let _: V = serde_json::from_slice(&raw)?;
                }
                let version = match self.records.get(k) {
                    Some(old) => text(&old["version"])?.parse::<u64>()? + 1,
                    None => 1,
                };
                let mut row = json!({"key":k,"value":p["value"],"version":version.to_string(),"mod_revision":revision});
                if let Some(id) = p.get("lease") {
                    ensure!(self.leases.contains_key(text(id)?), "expired lease");
                    row["lease"] = id.clone();
                }
                (k, Some(row))
            } else if let Some(d) = op.get("request_delete_range") {
                ensure!(
                    d.as_object().is_some_and(|m| m.len() == 1),
                    "range deletion unsupported"
                );
                (valid_key(&d["key"])?, None)
            } else {
                bail!("mixed or unsupported write")
            };
            ensure!(seen.insert(k), "duplicate write");
            edits.push((k, value));
        }
        // Validate all operations and guards before the first mutation.
        let result = self.read_txn(body)?;
        if result["succeeded"] == true {
            for (k, v) in edits {
                if let Some(v) = v {
                    self.records.insert(k.into(), v);
                } else {
                    self.records.remove(k);
                }
            }
        }
        Ok(result)
    }
    pub fn apply(&mut self, change: &Change, index: u64) -> Result<V> {
        let revision = index.to_string();
        let mut out = match change {
            Change::Lease(ttl) => {
                ensure!(
                    (1..=60).contains(ttl) && self.leases.len() < 4096,
                    "invalid lease"
                );
                // Round up one tick so a grant just before a tick never expires early.
                self.leases
                    .insert(revision.clone(), self.tick + ttl * 5 + 1);
                json!({"ID":revision,"TTL":ttl.to_string()})
            }
            Change::Tick(expected) => {
                if self.tick == *expected {
                    self.tick += 1;
                    self.leases.retain(|_, until| *until > self.tick);
                    self.records.retain(|_, r| {
                        r["lease"]
                            .as_str()
                            .is_none_or(|l| self.leases.contains_key(l))
                    });
                }
                json!({})
            }
            Change::Transaction(body) => self.transaction(body, &revision)?,
        };
        out["header"] = json!({"revision":revision});
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(id: &str, lease: &str) -> V {
        json!({"request_put":{"key":STANDARD.encode(format!("/permeant/{id}")),"value":STANDARD.encode(b"1"),"lease":lease}})
    }

    #[test]
    fn only_valid_binary_backups_can_commit() -> Result<()> {
        let mut state = State::default();
        let frame = b"PSB1\x05\x00PAS1a\x05\x00PAS1b{\"records\":[{},{}]}";
        let write = |suffix: &str, data: &[u8]| {
            let key = STANDARD.encode(format!("/permeant/v1/test/{suffix}"));
            Change::Transaction(json!({"compare":[], "success":[{"request_put":{
                "key":key,"value":STANDARD.encode(data)
            }}]}))
        };
        assert!(state.apply(&write("source", frame), 1).is_err());
        assert!(state.apply(&write("backup", &frame[..10]), 2).is_err());
        assert!(state.records.is_empty());
        state.apply(&write("backup", frame), 3)?;
        assert_eq!(state.records.len(), 1);
        Ok(())
    }

    #[test]
    fn delayed_ticks_cannot_double_count_or_renew_an_expired_owner() -> Result<()> {
        let mut state = State::default();
        state.apply(&Change::Lease(1), 1)?;
        let command = Change::Transaction(json!({"compare":[],"success":[write("owner","1")]}));
        state.apply(&command, 2)?;
        for n in 0..5 {
            state.apply(&Change::Tick(n), 3 + 2 * n)?;
            state.apply(&Change::Tick(n), 4 + 2 * n)?;
        }
        assert_eq!(state.tick, 5);
        assert_eq!(state.records.len(), 1);
        state.apply(&Change::Tick(5), 13)?;
        assert!(state.records.is_empty());
        assert!(state.apply(&command, 14).is_err());
        Ok(())
    }

    #[test]
    fn invalid_second_write_cannot_partially_commit() -> Result<()> {
        let mut state = State::default();
        state.apply(&Change::Lease(2), 1)?;
        let bad =
            Change::Transaction(json!({"compare":[],"success":[write("a","1"),write("b","99")]}));
        assert!(state.apply(&bad, 2).is_err());
        assert!(state.records.is_empty());
        Ok(())
    }
}
