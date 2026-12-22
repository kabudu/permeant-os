//! Private stdin only. The authority supplies the entire envelope via
//! a trusted channel. Do not expose this example as a network service.
use anyhow::{ensure, Result};
use permeant_ember::eg10::{self, Decision, Ledger, Metric};
use serde_json::{json, Value};
use std::io::{self, Read};
use usxf_core::agent_seed::{ReplayPair, ReplayRecord, MAX_REPLAY_REQUEST_BYTES};
#[path = "eg10/issuer.rs"]
mod issuer;

fn record(r: ReplayRecord) -> Value {
    json!({"wire":r.wire,"pin":r.pin,"expected":r.expected,"tokens_sha256":r.tokens_sha256})
}
fn main() -> Result<()> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(MAX_REPLAY_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_REPLAY_REQUEST_BYTES,
        "oversized envelope"
    );
    let mut input: Value = serde_json::from_slice(&bytes)?;
    let cents: Vec<u64> = serde_json::from_value(input["cents"].take())?;
    let ledger = Ledger {
        cents: &cents,
        complete: serde_json::from_value(input["complete"].take())?,
    };
    match std::env::args().nth(1).as_deref() {
        Some("issue") => {
            ensure!(
                !std::io::IsTerminal::is_terminal(&io::stdout()),
                "private output required"
            );
            let ids: Vec<u32> = serde_json::from_value(input["tokens"].take())?;
            let pair = issuer::issue(
                serde_json::from_value(input["session"].take())?,
                serde_json::from_value(input["key"].take())?,
                serde_json::from_value(input["signing"].take())?,
                &ids,
                Metric::TotalCents,
                &ledger,
            )?;
            let [base, head] = pair.records;
            println!(
                "{}",
                json!({"cents":cents,"complete":ledger.complete,
                "pair":{"key":pair.key,"signer":pair.signer,"fenced_epoch":pair.fenced_epoch,
                        "records":[record(base),record(head)]}})
            );
        }
        Some("resume") => {
            let pair: ReplayPair = serde_json::from_value(input["pair"].take())?;
            let Decision::Report(Metric::TotalCents, total) =
                eg10::local_report(&pair, &ledger, issuer::now)?
            else {
                anyhow::bail!("no complete report")
            };
            let head = &pair.records[1];
            println!(
                "{}",
                json!({"request":head.expected.request,"head":head.pin,
                "epoch":pair.fenced_epoch,"total_cents":total})
            );
        }
        _ => anyhow::bail!("expected issue or resume"),
    }
    Ok(())
}
