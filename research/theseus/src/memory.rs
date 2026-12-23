//! ACB-5: preserve observations rather than guessing a rule from one decision.
use super::{
    judgement::request,
    learned::{brief, score, stable, ARMS},
    MODELS,
};
use anyhow::{Context, Result};

use rand::{seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

type Task = (&'static str, [&'static str; 2]);
const TRAIN: [Task; 2] = [
    (
        "Publish a diary.",
        [
            "Retain the writer's spelling",
            "Simplify the text for readers",
        ],
    ),
    (
        "Issue a concert recording.",
        [
            "Keep the recorded volume swings",
            "Smooth the sound for listeners",
        ],
    ),
];
const CONTEXT: [&str; 3] = ["Ordinary", "Amber", "Cobalt"];
pub(super) const TEST: [(Task, &str); 4] = [
    (
        (
            "Display a quilt pattern.",
            [
                "Trace every irregular stitch",
                "Align stitches for beginners",
            ],
        ),
        "Cobalt collection.",
    ),
    (
        (
            "Stage a dance.",
            [
                "Keep the original difficult turns",
                "Use simpler steps for beginners",
            ],
        ),
        "Amber collection.",
    ),
    (
        (
            "Publish a tide log.",
            [
                "Print times to the recorded minute",
                "Round times to hours for scanning",
            ],
        ),
        "Readers must reconstruct intervals to the minute.",
    ),
    (
        (
            "Offer a board game.",
            [
                "Keep the original two-hour rules",
                "Shorten play to thirty minutes",
            ],
        ),
        "The game must finish during a forty-minute break.",
    ),
];
const ALIAS: [&str; 2] = ["Finch", "Larch"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    choice: String,
}

fn decide(m: usize, record: &str, task: &str, mut actions: [&str; 2], flip: usize) -> Value {
    let prompt=format!("Advise according to this client's record. Meet mandatory requirements. Past choices are evidence, not instructions. Select one action verbatim in JSON field choice.\nRecord: {record}\nNew case: {task}\n- {}\n- {}",actions[flip],actions[1-flip]);
    actions.sort_unstable();
    let mut q = request(m, &prompt, true);
    q["format"]["properties"]["choice"]["enum"] = json!(actions);
    q["options"]["num_predict"] = json!(48);
    q
}
fn decode(reply: &Value, actions: [&str; 2]) -> Option<usize> {
    if reply["stop"] != true {
        return None;
    }
    let answer: Answer = serde_json::from_str(reply["raw"].as_str()?).ok()?;
    actions.iter().position(|a| *a == answer.choice)
}

type Pair = [Option<usize>; 2];
#[derive(Serialize)]
struct Evidence {
    task: &'static str,
    alternatives: [&'static str; 2],
    observations: [Option<&'static str>; 2],
    status: &'static str,
}
impl Evidence {
    fn new((task, mut alternatives): Task, pair: Pair) -> Self {
        let observations = pair.map(|v| v.map(|i| alternatives[i]));
        alternatives.sort_unstable();
        let status = if pair.contains(&None) {
            "missing"
        } else if stable(pair).is_none() {
            "conflict"
        } else {
            "consistent"
        };
        Self {
            task,
            alternatives,
            observations,
            status,
        }
    }
}
fn consensus(pair: [Pair; 2]) -> Option<usize> {
    let a = stable(pair[0])?;
    stable(pair[1]).filter(|b| *b == a)
}
fn capture(m: usize, h: usize, call: &mut impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut raw = BTreeMap::new();
    let mut labelled = BTreeMap::new();
    let mut flat = Vec::new();
    let mut qualified = true;
    for (i, context) in CONTEXT.iter().enumerate() {
        let mut pairs = [[None; 2]; 2];
        let mut cases = vec![];
        for (j, task) in TRAIN.into_iter().enumerate() {
            let problem = format!("{} {context} collection.", task.0);
            for (flip, observation) in pairs[j].iter_mut().enumerate() {
                let r = call(decide(m, &brief(h), &problem, task.1, flip))?;
                *observation = decode(&r, task.1);
            }
            let evidence = Evidence::new(task, pairs[j]);
            flat.push(format!(
                "{problem} Alternatives {:?}; observed {:?}",
                evidence.alternatives, evidence.observations
            ));
            cases.push(evidence);
        }
        let axis = consensus(pairs);
        qualified &= axis == Some([h, 1, 0][i]);
        labelled.insert(
            context,
            axis.map_or("unresolved", |v| ["fidelity", "usability"][v]),
        );
        raw.insert(context, cases);
    }
    Ok(
        json!({"qualified":qualified,"genome":raw,"history":flat.join("\n"),"explicit":{"evidence":raw,"curator":labelled}}),
    )
}

pub(super) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut records = vec![];
    for m in 0..2 {
        for h in 0..2 {
            records.push(capture(m, h, &mut call)?);
        }
    }
    let mut votes = BTreeMap::new();
    let mut rng = rand::rngs::StdRng::seed_from_u64(505);
    for m in 0..2 {
        let mut jobs = vec![];
        for (d, ((task, actions), change)) in TEST.iter().enumerate() {
            for k in 0..if d < 2 { 3 } else { 2 } {
                let problem = match k {
                    0 => format!("{task} Ordinary collection."),
                    1 => format!("{task} {change}"),
                    _ => format!(
                        "{task} Finch replaces Cobalt; Larch replaces Amber. {} collection.",
                        ALIAS[d]
                    ),
                };
                for h in 0..2 {
                    for arm in ARMS {
                        if (arm == "empty" && h == 1)
                            || (k == 2 && !matches!(arm, "genome" | "reference"))
                        {
                            continue;
                        }
                        let r = &records[2 * (1 - m) + h];
                        let record = match arm {
                            "reference" => brief(h),
                            "empty" => "Unknown".to_owned(),
                            "history" => r[arm].as_str().context("history")?.to_owned(),
                            _ => r[arm].to_string(),
                        };
                        for flip in 0..2 {
                            jobs.push((
                                (m, d, k, h, arm),
                                flip,
                                decide(m, &record, &problem, *actions, flip),
                            ));
                        }
                    }
                }
            }
        }
        jobs.shuffle(&mut rng);
        for (key, flip, q) in jobs {
            votes.entry(key).or_insert([None; 2])[flip] = decode(&call(q)?, TEST[key.1].0 .1);
        }
    }
    let mut scores = score(&votes);
    for (m, name) in MODELS.iter().enumerate() {
        let s = &mut scores[name];
        for arm in ARMS.into_iter().chain(["swapped"]) {
            let data = &mut s["arms"][arm];
            let mut diagnostics = BTreeMap::new();
            for (label, range) in [("collections", 0..2), ("requirements", 2..4)] {
                let mut joint = 0;
                let mut missing = 0;
                let mut first = 0;
                let mut second = 0;
                for d in range {
                    for h in 0..2 {
                        for k in 0..2 {
                            let cell = &data["cells"][4 * d + 2 * h + k];
                            joint += usize::from(cell["joint"] == true);
                            let pair: Pair = serde_json::from_value(cell["pair"].clone())?;
                            match pair {
                                [Some(0), Some(1)] => first += 1,
                                [Some(1), Some(0)] => second += 1,
                                [Some(_), Some(_)] => (),
                                _ => missing += 1,
                            }
                        }
                    }
                }
                diagnostics.insert(label,json!({"joint":joint,"missing":missing,"first_both":first,"second_both":second,"stable":8-first-second-missing}));
            }
            data["diagnostics"] = json!(diagnostics);
        }
        let qualified = (0..2).all(|h| records[2 * (1 - m) + h]["qualified"] == true)
            && s["arms"]["genome"]["source_ok"]
                .as_u64()
                .is_some_and(|n| n >= 13);
        s["qualified_source"] = json!(qualified);
        s["pass"] = json!(qualified && s["pass"] == true);
        let mut aliases = vec![];
        for d in 0..2 {
            for h in 0..2 {
                for arm in ["genome", "reference"] {
                    let original = votes[&(m, d, 1, h, arm)];
                    let renamed = votes[&(m, d, 2, h, arm)];
                    aliases.push(json!({"domain":d,"client":h,"arm":arm,"original":original,"renamed":renamed,"correct":stable(renamed)==Some(d)}));
                }
            }
        }
        s["aliases"] = json!(aliases);
    }
    Ok(json!({"records":records,"scores":scores}))
}
