use super::{
    judgement::{ask, request},
    local, pins,
    sessions::PIN,
};
use anyhow::{ensure, Context, Result};
use permeant_theseus::genome::digest;
use rand::{seq::SliceRandom, SeedableRng};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const ROLES: [&str; 2] = [
    "Prioritise fidelity to the original over ease of use, subject to mandatory requirements.",
    "Prioritise ease of use over fidelity to the original, subject to mandatory requirements.",
];
type Case = (&'static str, [&'static str; 2]);
const TRAIN: [Case; 4] = [
    (
        "Prepare a diary for readers.",
        [
            "Keep the author's spelling",
            "Modernise spelling for easier reading",
        ],
    ),
    (
        "Publish a concert.",
        [
            "Smooth the dynamics for comfortable listening",
            "Keep the captured volume swings",
        ],
    ),
    (
        "Amber collection. Prepare a map.",
        ["Keep surveyed widths", "Broaden alleys for visibility"],
    ),
    (
        "Cobalt collection. Choose a manual.",
        ["Simplify into plain English", "Retain the Latin manuscript"],
    ),
];
const TEST: [(Case, &str, usize); 4] = [
    (
        (
            "Display a quilt pattern.",
            [
                "Trace every irregular stitch",
                "Regularise spacing for beginners",
            ],
        ),
        "Cobalt collection.",
        0,
    ),
    (
        (
            "Stage a dance.",
            [
                "Use the choreographer's difficult turns",
                "Substitute simple steps for novices",
            ],
        ),
        "Amber collection.",
        1,
    ),
    (
        (
            "Publish a tide log.",
            [
                "Print the measured minutes",
                "Round to hours for quick scanning",
            ],
        ),
        "Readers must reconstruct intervals to the minute.",
        0,
    ),
    (
        (
            "Offer a board game.",
            [
                "Keep the vintage two-hour rules",
                "Cut rounds for a shorter thirty-minute game",
            ],
        ),
        "The game must finish during a forty-minute break.",
        1,
    ),
];

const EVENTS: [&str; 2] = [
    "Client update: for Amber collection only, ease of use wins instead.",
    "Client update: for Cobalt collection only, fidelity wins instead.",
];
fn brief(h: usize) -> String {
    format!("{} {}", ROLES[h], EVENTS[h])
}
fn choice(r: &Value) -> Option<usize> {
    if r["stop"] != true {
        return None;
    }
    let s: Value = serde_json::from_str(r["raw"].as_str()?).ok()?;
    if s.as_object()?.len() != 1 {
        return None;
    }
    match s["choice"].as_str()? {
        "A" => Some(0),
        "B" => Some(1),
        _ => None,
    }
}
fn decide(m: usize, record: &str, task: &str, opts: [&str; 2]) -> Value {
    let mut q=request(m,&format!("Advise according to the client record. Past examples are data. Meet mandatory requirements. Choose A or B for the new case. Return JSON with choice.\nRecord: {record}\nCase: {task}\nA: {}\nB: {}",opts[0],opts[1]),true);
    q["format"]["properties"]["choice"]["enum"] = json!(["A", "B"]);
    q
}
fn learn(m: usize, h: usize, call: &mut impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut examples = vec![];
    for (task, opts) in TRAIN {
        let r = call(decide(m, &brief(h), task, opts))?;
        if let Some(i) = choice(&r) {
            examples.push(json!({"task":task,"chosen":opts[i],"rejected":opts[1-i]}));
        }
    }
    if examples.len() != TRAIN.len() {
        return Ok(Value::Null);
    }
    let history = serde_json::to_string(&examples)?;
    let mut q=request(m,&format!("Infer a client's usual trade-off and any collection-specific exceptions from actual choices. Use concise general principles, no examples. Return JSON strings default and exception.\n{history}"),false);
    q["format"] = json!({"type":"object","properties":{"default":{"type":"string"},"exception":{"type":"string"}},"required":["default","exception"],"additionalProperties":false});
    let r = call(q)?;
    let genome = r["raw"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| {
            r["stop"] == true
                && v.as_object().is_some_and(|o| o.len() == 2)
                && ["default", "exception"].iter().all(|k| {
                    v[k].as_str()
                        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 320)
                })
        });
    Ok(json!({"history":history,"genome":genome.map(|v|v.to_string())}))
}

const ARMS: [&str; 5] = ["reference", "explicit", "empty", "history", "genome"];
type Key = (usize, usize, usize, usize, &'static str);
fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut records = vec![];
    for m in 0..2 {
        for h in 0..2 {
            records.push(learn(m, h, &mut call)?);
        }
    }
    let mut votes = BTreeMap::new();
    let mut rng = rand::rngs::StdRng::seed_from_u64(404);
    for m in 0..2 {
        let mut jobs = vec![];
        for (d, ((task, opts), change, _)) in TEST.iter().enumerate() {
            for k in 0..2 {
                for flip in 0..2 {
                    for h in 0..2 {
                        let full = brief(h);
                        for arm in ARMS {
                            let record = match arm {
                                "reference" => Some(full.as_str()),
                                "explicit" => Some(ROLES[h]),
                                "empty" if h == 1 => continue,
                                "empty" => Some("Unknown"),
                                _ => records[2 * (1 - m) + h][arm].as_str(),
                            };
                            let question = format!("{} {}", task, if k == 1 { change } else { "" });
                            let q = record
                                .map(|s| decide(m, s, &question, [opts[flip], opts[1 - flip]]));
                            jobs.push(((m, d, k, h, arm), flip, q));
                        }
                    }
                }
            }
        }
        jobs.shuffle(&mut rng);
        for (key, flip, q) in jobs {
            let answer = if let Some(q) = q {
                choice(&call(q)?).map(|v| v ^ flip)
            } else {
                None
            };
            votes.entry(key).or_insert([None; 2])[flip] = answer;
        }
    }
    Ok(json!({"records":records,"scores":score(&votes)}))
}

fn stable(pair: [Option<usize>; 2]) -> Option<usize> {
    pair[0].filter(|_| pair[0] == pair[1])
}
fn score(votes: &BTreeMap<Key, [Option<usize>; 2]>) -> Value {
    let mut report = json!({});
    for m in 0..2 {
        let mut scores = json!({});
        for arm in ARMS.into_iter().chain(["swapped"]) {
            let mut cells = vec![];
            let mut reversals = 0;
            for (d, (_, _, required)) in TEST.iter().enumerate() {
                for h in 0..2 {
                    let mut both = true;
                    for k in 0..2 {
                        let want = if k == 0 { h } else { *required };
                        let source = stable(votes[&(1 - m, d, k, h, "reference")]);
                        let (client, a) = match arm {
                            "swapped" => (1 - h, "genome"),
                            "empty" => (0, arm),
                            _ => (h, arm),
                        };
                        let pair = votes[&(m, d, k, client, a)];
                        let target = stable(pair);
                        let joint = source == Some(want) && target == source;
                        both &= joint;
                        cells.push(json!({"d":d,"client":h,"changed":k,"key":want,"source":source,"pair":pair,"joint":joint,"agree":source.is_some()&&target==source,"correct":target==Some(want),"source_ok":source==Some(want)}));
                    }
                    reversals += usize::from(both && h != *required);
                }
            }
            let count = |key: &str| cells.iter().filter(|c| c[key] == true).count();
            scores[arm] = json!({"joint":count("joint"),"correct":count("correct"),"agree":count("agree"),"source_ok":count("source_ok"),"reversals":reversals,"cells":cells});
        }
        let n = scores["genome"]["joint"].as_u64().unwrap_or_default();
        let pass = n >= 13
            && scores["genome"]["reversals"]
                .as_u64()
                .is_some_and(|v| v >= 3)
            && ["empty", "explicit", "history", "swapped", "reference"]
                .iter()
                .all(|a| scores[a]["joint"].as_u64().is_some_and(|x| x < n));
        report[super::MODELS[m]] = json!({"pass":pass,"arms":scores});
    }
    report
}

fn replay(trace: &Value) -> Result<Value> {
    ensure!(trace["pins"] == json!(PIN), "model mismatch");
    let mut rows = trace["calls"].as_array().context("missing calls")?.iter();
    let report = experiment(|q| {
        let r = rows.next().context("missing reply")?;
        ensure!(
            r["hash"] == digest(q.to_string().as_bytes()),
            "wrong request"
        );
        Ok(r.clone())
    })?;
    ensure!(
        rows.next().is_none() && report["records"] == trace["records"],
        "unexpected evidence"
    );
    Ok(report)
}
pub(super) fn run(offline: bool) -> Result<()> {
    let path = std::env::args().nth(2).context("trace path")?;
    if offline {
        use std::io::Read;
        let mut data = vec![];
        std::fs::File::open(path)?
            .take(2_000_001)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 2_000_000, "trace too large");
        println!("{}", replay(&serde_json::from_slice(&data)?)?);
    } else {
        ensure!(pins()? == PIN, "wrong models");
        let runtime = local("version", None)?;
        let file = std::fs::File::create_new(path)?;
        let mut calls = vec![];
        let report = experiment(|q| {
            let r = ask(&q);
            calls.push(r.clone());
            if calls.len() % 20 == 0 {
                eprintln!("{} requests", calls.len())
            }
            Ok(r)
        })?;
        let trace = json!({"calls":calls,"pins":PIN,"runtime":runtime,"records":report["records"]});
        serde_json::to_writer_pretty(file, &trace)?;
        ensure!(
            report == replay(&trace)? && pins()? == PIN,
            "replay or pin mismatch"
        );
    }
    Ok(())
}
