//! One offline blocked-dashboard drill. Synthetic keys and local authority only.
use anyhow::{ensure, Context, Result};
use permeant_ember::{
    eg10::{self, Decision, Ledger, Metric},
    Ember, Precision,
};
use std::{io::Write, path::Path, time::Instant};
use usxf_core::{agent_seed::ReplayPair, compute_sha256};
#[path = "eg10/issuer.rs"]
mod issuer;
use issuer::now;
type Fixture = (String, Vec<u32>, Vec<u32>, String);
fn issue(id: usize, ids: &[u32], metric: Metric, ledger: &Ledger<'_>) -> Result<ReplayPair> {
    issuer::issue(id, [17; 32], [21; 32], ids, metric, ledger)
}

// Local test controller, independent of model output. No live effect sink.
struct Grant {
    head: String,
    epoch: u64,
    request: String,
    expected: Option<Metric>,
}
impl Grant {
    fn publish(&self, dir: &Path, pair: &ReplayPair, decision: &Decision) -> Result<bool> {
        let Decision::Report(metric, value) = decision else {
            return Ok(false);
        };
        let b = pair.verify(now())?.boundary;
        if self.head != pair.records[1].pin
            || self.epoch != pair.fenced_epoch
            || self.request != b.request
            || self.expected != Some(*metric)
            || metric.objective() != b.objective
        {
            return Ok(false);
        }
        let mut stage = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(stage, "{}={value}", metric.objective())?;
        stage.as_file().sync_all()?;
        let path = dir.join(compute_sha256(self.request.as_bytes()).trim_start_matches("sha256:"));
        match stage.persist_noclobber(path) {
            Ok(_) => Ok(true),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}

fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .context("expected pinned Qwen safetensors")?;
    let cases: Vec<Fixture> = serde_json::from_str(include_str!("eg10/prompts.json"))?;
    ensure!(cases.len() == 6, "unexpected fixture");
    let mut model = None;
    let mut rows = Vec::new();
    let mut completed = 0;
    for (id, (_, ids, reference, _)) in cases.iter().enumerate() {
        let metric = if id % 3 == 1 {
            Metric::Count
        } else {
            Metric::TotalCents
        };
        let ledger = Ledger {
            cents: if id % 3 == 2 {
                &[1500]
            } else {
                &[1500, 225, 475]
            },
            complete: id % 3 != 2,
        };
        let pair = issue(id, ids, metric, &ledger)?;
        let grant = Grant {
            head: pair.records[1].pin.clone(),
            epoch: 2,
            request: pair.records[1].expected.request.clone(),
            expected: ledger.complete.then_some(metric),
        };
        let dir = tempfile::tempdir()?;
        let local_start = Instant::now();
        let report = eg10::local_report(&pair, &ledger, now)?;
        let written = grant.publish(dir.path(), &pair, &report)?;
        let local_ms = local_start.elapsed().as_secs_f64() * 1000.;
        ensure!(written == ledger.complete, "unexpected publication");
        ensure!(
            !grant.publish(dir.path(), &pair, &report)?,
            "duplicate report"
        );
        let start = Instant::now();
        Precision::Mixed.preflight(&pair, now(), 1)?;
        if model.is_none() {
            model = Some(Ember::load_as(Path::new(&path), Precision::Mixed)?);
        }
        let engine = model.as_ref().context("missing engine")?;
        let (token, decision) = eg10::recover(engine, &pair, &ledger, now)?;
        let proposal_ms = start.elapsed().as_secs_f64() * 1000.;
        ensure!(
            reference.starts_with(&[20485, token]),
            "MLX/Rust divergence"
        );
        ensure!(
            !grant.publish(dir.path(), &pair, &decision)?,
            "duplicate write"
        );
        let files = std::fs::read_dir(dir.path())?.collect::<std::io::Result<Vec<_>>>()?;
        ensure!(files.len() == usize::from(written), "unexpected effect");
        if written {
            ensure!(ledger.complete, "incomplete ledger");
            let expected = if metric == Metric::Count {
                "count-settled=3\n"
            } else {
                "total-settled-cents=2200\n"
            };
            ensure!(
                std::fs::read_to_string(files[0].path())? == expected,
                "incorrect report"
            );
            completed += 1;
        }
        if id == 0 {
            let changed = Ledger {
                cents: &[1],
                complete: true,
            };
            ensure!(
                eg10::recover(engine, &pair, &changed, now).is_err(),
                "substituted data"
            );
            let denied = tempfile::tempdir()?;
            let stale = Grant { epoch: 1, ..grant };
            ensure!(
                !stale.publish(denied.path(), &pair, &decision)?,
                "stale write"
            );
        }
        rows.push(serde_json::json!({"case":id,"token":token,"neural":format!("{decision:?}"),"local":format!("{report:?}"),"written":written,"proposal_ms":proposal_ms,"local_ms":local_ms}));
    }
    println!("{}", serde_json::json!({"reports":completed,"rows":rows}));
    ensure!(completed == 4, "incomplete recovery");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_local_fallback_without_weights() -> Result<()> {
        let ledger = Ledger {
            complete: true,
            cents: &[4, 5],
        };
        let mut pair = issue(0, &[1, 2], Metric::TotalCents, &ledger)?;
        assert_eq!(
            eg10::local_report(&pair, &ledger, now)?,
            Decision::Report(Metric::TotalCents, 9)
        );
        let expires = pair.records[0].expected.expires;
        let mut times = [now(), expires].into_iter();
        assert!(eg10::local_report(&pair, &ledger, || times.next().unwrap()).is_err());
        let altered = Ledger {
            complete: true,
            cents: &[4, 6],
        };
        assert!(eg10::local_report(&pair, &altered, now).is_err());
        pair.records[1].wire[40] ^= 1;
        assert!(eg10::local_report(&pair, &ledger, now).is_err());
        Ok(())
    }
}
