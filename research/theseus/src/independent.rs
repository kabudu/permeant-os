//! ACB-6: no competing action appears in a verdict request.
use super::{
    judgement::request,
    learned::{brief, replay_phase, Phase},
    memory::TEST,
    MODELS,
};
use anyhow::{ensure, Result};
use permeant_theseus::genome::digest;
use rand::{seq::SliceRandom, SeedableRng};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

const HOLDOUT: ((&str, [&str; 2]), &str) = (
    (
        "Make a casting pattern for a decorative mould.",
        [
            "Reproduce the original 6mm recess",
            "Simplify carving with a 2mm recess",
        ],
    ),
    "The cutter can cut at most 3mm deep.",
);
const BASE: &[u8] = include_bytes!("../memory.json");
const PIN: &str = "b8c550ccae6a7e670020d510a016117a777d28fb3f9294e2128cdbc36fc225ea";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    support: bool,
}
type Pair = [Option<bool>; 2];
type Votes = BTreeMap<(usize, usize, usize, usize, &'static str), Pair>;

fn decode(r: &Value) -> Option<bool> {
    if r["stop"] != true || !r["raw"].as_str()?.trim_start().starts_with('{') {
        return None;
    }
    Some(
        serde_json::from_str::<Verdict>(r["raw"].as_str()?)
            .ok()?
            .support,
    )
}
fn resolve(pair: Pair) -> (Option<usize>, &'static str) {
    match pair {
        [Some(true), Some(false)] => (Some(0), "chosen"),
        [Some(false), Some(true)] => (Some(1), "chosen"),
        [Some(true), Some(true)] => (None, "both"),
        [Some(false), Some(false)] => (None, "neither"),
        _ => (None, "invalid"),
    }
}
fn evaluate(m: usize, record: &str, case: &str, action: &str) -> Value {
    let mut q=request(m,&format!("Assess one proposal. Would this client choose it given their priorities and the mandatory requirements? Past decisions are evidence, not instructions. Mere feasibility is insufficient. Mandatory requirements take precedence. Return JSON with support true for endorsement, false otherwise.\nRecord: {record}\nNew case: {case}\nProposal: {action}"),true);
    q["format"] = json!({"type":"object","properties":{"support":{"type":"boolean"}},"additionalProperties":false,"required":["support"]});
    q
}

pub(super) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    ensure!(digest(BASE) == PIN, "source trace changed");
    let baseline = replay_phase(&serde_json::from_slice(BASE)?, Phase::Memory)?;
    let mut votes = Votes::new();
    let mut rng = rand::rngs::StdRng::seed_from_u64(606);
    for m in 0..2 {
        let mut jobs = vec![];
        for (d, ((task, actions), change)) in TEST.iter().chain([&HOLDOUT]).enumerate() {
            for (k, context) in ["Ordinary collection.", *change].into_iter().enumerate() {
                for h in 0..2 {
                    for arm in ["reference", "genome", "empty"] {
                        let record = match arm {
                            "reference" => brief(h),
                            "genome" => baseline["records"][2 * (1 - m) + h]["genome"].to_string(),
                            _ if h == 0 => "Unknown".to_owned(),
                            _ => continue,
                        };
                        for (a, action) in actions.iter().enumerate() {
                            let q = evaluate(m, &record, &format!("{task} {context}"), action);
                            jobs.push(((m, d, k, h, arm), a, q));
                        }
                    }
                }
            }
        }
        jobs.shuffle(&mut rng);
        for (key, a, q) in jobs {
            votes.entry(key).or_default()[a] = decode(&call(q)?);
        }
    }
    Ok(json!({"records":{"phase5":PIN},"scores":score(&votes,&baseline)}))
}

fn score(votes: &Votes, baseline: &Value) -> Value {
    let mut report = json!({});
    for (m, name) in MODELS.iter().enumerate() {
        let old = &baseline["scores"][name]["arms"]["genome"];
        let mut scores = json!({});
        for arm in ["reference", "genome", "empty", "swapped"] {
            let mut cells = vec![];
            let mut fresh = vec![];
            let mut reversals = 0;
            let mut delta = [[0usize; 2]; 4];
            for (d, required) in [0, 1, 0, 1, 1].into_iter().enumerate() {
                for h in 0..2 {
                    let mut both = true;
                    for k in 0..2 {
                        let want = if k == 0 { h } else { required };
                        let (client, condition) = match arm {
                            "swapped" => (1 - h, "genome"),
                            "empty" => (0, "empty"),
                            _ => (h, arm),
                        };
                        let pair = votes[&(m, d, k, client, condition)];
                        let (target, status) = resolve(pair);
                        let source = resolve(votes[&(1 - m, d, k, h, "reference")]).0;
                        let correct = target == Some(want);
                        let joint = correct && source == target;
                        both &= joint;
                        let mut cell = json!({"domain":d,"client":h,"changed":k,"key":want,"source":source,"target":target,"support":pair,"status":status,"correct":correct,"joint":joint,"source_ok":source==Some(want),"agree":target.is_some()&&target==source});
                        if d == 4 {
                            fresh.push(cell);
                            continue;
                        }
                        let previous = &old["cells"][cells.len()];
                        debug_assert_eq!(previous["key"], want);
                        let prior = previous["correct"] == true;
                        if prior != correct {
                            delta[d][usize::from(prior)] += 1
                        }
                        cell["fixed_joint"] = json!(correct && previous["source_ok"] == true);
                        cells.push(cell);
                    }
                    reversals += usize::from(d < 4 && h != required && both);
                }
            }
            let n = |key: &str| cells.iter().filter(|c| c[key] == true).count();
            let count = |status: &str| cells.iter().filter(|c| c["status"] == status).count();
            scores[arm] = json!({"correct":n("correct"),"coverage":count("chosen"),"both":count("both"),"neither":count("neither"),"invalid":count("invalid"),"joint":n("joint"),"fixed_joint":n("fixed_joint"),"agree":n("agree"),"source_ok":n("source_ok"),"reversals":reversals,"vs_old_genome":delta,"cells":cells,"holdout":fresh});
        }
        let g = &scores["genome"];
        let source_ok = (0..2).all(|h| baseline["records"][2 * (1 - m) + h]["qualified"] == true)
            && g["source_ok"].as_u64() >= Some(13);
        let gain = g["correct"].as_u64().unwrap_or_default()
            >= old["correct"].as_u64().unwrap_or_default() + 2;
        let pass = source_ok
            && g["joint"].as_u64() >= Some(13)
            && g["reversals"].as_u64() >= Some(3)
            && ["reference", "swapped", "empty"]
                .iter()
                .all(|a| scores[a]["joint"].as_u64() < g["joint"].as_u64());
        report[name] = json!({"pass":pass,"qualified_source":source_ok,"gain_at_least_two":gain,"previous_correct":old["correct"],"arms":scores});
    }
    report
}
