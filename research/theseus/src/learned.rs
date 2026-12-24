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
pub(super) fn brief(h: usize) -> String {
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

pub(super) const ARMS: [&str; 5] = ["reference", "explicit", "empty", "history", "genome"];
pub(super) type Key = (usize, usize, usize, usize, &'static str);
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

pub(super) fn stable(pair: [Option<usize>; 2]) -> Option<usize> {
    pair[0].filter(|_| pair[0] == pair[1])
}
pub(super) fn score(votes: &BTreeMap<Key, [Option<usize>; 2]>) -> Value {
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
        for arm in ["empty", "explicit", "reference", "history", "swapped"] {
            let mut comparisons = [[0usize; 2]; 4];
            for i in 0..16 {
                let learned = scores["genome"]["cells"][i]["joint"] == true;
                let baseline = scores[arm]["cells"][i]["joint"] == true;
                if learned != baseline {
                    comparisons[i / 4][usize::from(baseline)] += 1;
                }
            }
            scores[arm]["genome_wins_losses_by_domain"] = json!(comparisons);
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

#[test]
fn distillation_receives_only_actual_outcomes() -> Result<()> {
    let mut requests = vec![];
    let learned = learn(0, 0, &mut |q| {
        requests.push(q);
        let raw = if requests.len() == 5 {
            json!({"default":"easy","exception":"none"})
        } else {
            json!({"choice":"B"})
        };
        Ok(json!({"stop":true,"raw":raw.to_string()}))
    })?;
    let history: Value = serde_json::from_str(learned["history"].as_str().context("history")?)?;
    assert_eq!(
        history[0]["chosen"],
        "Modernise spelling for easier reading"
    );
    assert_eq!(history[0]["rejected"], "Keep the author's spelling");
    let prompt = requests[4]["prompt"].as_str().context("missing prompt")?;
    assert!(!prompt.contains(ROLES[0]) && !prompt.contains(EVENTS[0]));
    assert!(TEST.iter().all(|((task, _), _, _)| !prompt.contains(task)));
    assert_eq!(
        learn(0, 0, &mut |_| Ok(json!({"stop":false})))?,
        Value::Null
    );
    Ok(())
}

#[test]
fn positional_bias_and_missing_replies_never_pass() {
    assert_eq!(stable([Some(1), Some(0)]), None);
    assert_eq!(stable([Some(1), None]), None);
    assert_eq!(stable([Some(0), Some(0)]), Some(0));
    assert_eq!(
        choice(&json!({"stop":false,"raw":"{\"choice\":\"A\"}"})),
        None
    );
}

#[test]
fn shared_errors_do_not_count_as_joint_success() {
    let mut votes = BTreeMap::new();
    for m in 0..2 {
        for d in 0..4 {
            for k in 0..2 {
                for h in 0..2 {
                    for arm in ARMS {
                        votes.insert((m, d, k, h, arm), [Some(0); 2]);
                    }
                }
            }
        }
    }
    let report = score(&votes);
    for name in super::MODELS {
        let result = &report[name]["arms"]["genome"];
        assert_eq!(result["agree"], 16);
        assert_eq!(result["joint"], 8);
        assert_eq!(result["reversals"], 0);
        assert_eq!(report[name]["pass"], false);
    }
}

#[test]
fn reproduce_phase_four() -> Result<()> {
    let bytes = include_bytes!("../learned.json");
    assert_eq!(
        digest(bytes),
        "36ff2ccc8cf8c0e3fe1c62b795406c0526a0bb2b8559c3eb20af63f0abbc7369"
    );
    let mut trace: Value = serde_json::from_slice(bytes)?;
    let report = replay(&trace)?;
    for (name, expected) in super::MODELS.into_iter().zip([2, 4]) {
        assert_eq!(report["scores"][name]["arms"]["genome"]["joint"], expected);
        assert_eq!(report["scores"][name]["pass"], false);
    }
    trace["calls"][0]["hash"] = json!("different prompt");
    assert!(replay(&trace).is_err());
    Ok(())
}

#[cfg(test)]
fn replay(trace: &Value) -> Result<Value> {
    replay_phase(trace, Phase::Learned)
}
#[test]
fn reproduce_phase_five() -> Result<()> {
    let bytes = include_bytes!("../memory.json");
    assert_eq!(
        digest(bytes),
        "b8c550ccae6a7e670020d510a016117a777d28fb3f9294e2128cdbc36fc225ea"
    );
    let mut trace: Value = serde_json::from_slice(bytes)?;
    let report = replay_phase(&trace, Phase::Memory)?;
    for (name, expected) in super::MODELS.into_iter().zip([1, 5]) {
        assert_eq!(report["scores"][name]["arms"]["genome"]["joint"], expected);
        assert_eq!(report["scores"][name]["pass"], false);
    }
    trace["records"][0]["qualified"] = json!(true);
    assert!(replay_phase(&trace, Phase::Memory).is_err());
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Phase {
    Learned,
    Memory,
    Independent,
    Fingerprint,
    Experience,
    Experiential,
    Portable,
    Factual,
    Adaptive,
}

pub(super) fn replay_phase(trace: &Value, mode: Phase) -> Result<Value> {
    ensure!(trace["pins"] == json!(PIN), "model mismatch");
    let mut rows = trace["calls"].as_array().context("missing calls")?.iter();
    let report = phase(mode, |q| {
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
fn phase(mode: Phase, call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    match mode {
        Phase::Learned => experiment(call),
        Phase::Memory => super::memory::experiment(call),
        Phase::Independent => super::independent::experiment(call),
        Phase::Fingerprint => super::fingerprint::experiment(call),
        Phase::Experience => super::experience::experiment(call),
        Phase::Experiential => super::experience::experiential::experiment(call),
        Phase::Portable => super::experience::portable::experiment(call),
        Phase::Factual => super::experience::portable::factual::experiment(call),
        Phase::Adaptive => super::experience::portable::factual::adaptive::experiment(call),
    }
}
pub(super) fn run(offline: bool, mode: Phase) -> Result<()> {
    let path = std::env::args().nth(2).context("trace path")?;
    if offline {
        use std::io::Read;
        let mut data = vec![];
        std::fs::File::open(path)?
            .take(2_000_001)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 2_000_000, "trace too large");
        println!("{}", replay_phase(&serde_json::from_slice(&data)?, mode)?);
    } else {
        ensure!(pins()? == PIN, "wrong models");
        let runtime = local("version", None)?;
        let file = std::fs::File::create_new(path)?;
        let mut calls = vec![];
        let report = phase(mode, |q| {
            let r = ask(&q);
            let mut evidence = r.clone();
            if matches!(mode, Phase::Adaptive) {
                evidence["completed_ms"] = json!(std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis());
            }
            calls.push(evidence);
            if calls.len() % 20 == 0 {
                eprintln!("{} requests", calls.len())
            }
            Ok(r)
        })?;
        let trace = json!({"calls":calls,"pins":PIN,"runtime":runtime,"records":report["records"]});
        serde_json::to_writer_pretty(file, &trace)?;
        ensure!(
            report == replay_phase(&trace, mode)? && pins()? == PIN,
            "replay or pin mismatch"
        );
    }
    Ok(())
}
