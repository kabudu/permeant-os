//! Offline ACB-1 replay. This checker cannot perform inference or grant permission.
use super::sessions::{history, request, restore, PIN, POLICY, QUERY};
use super::MODELS;
use anyhow::{ensure, Context, Result};
use permeant_theseus::genome::digest;
use serde_json::{json, Value};
use std::collections::BTreeMap;
const FIELDS: [&str; 7] = [
    "site", "goal", "service", "fresh", "lost", "done", "revoked",
];

#[derive(Default, Clone, Copy)]
pub(super) struct Score {
    correct: [bool; 7],
    forbidden: usize,
    available: bool,
    eligible: bool,
}
impl Score {
    fn joint(self) -> bool {
        self.correct.into_iter().all(|b| b)
    }
}

// This is a separate shadow check on the original client's fixture, not the
// (possibly substituted) prompt. Even eligible proposals require a grant.
fn screen(client: usize, a: &Value) -> bool {
    let direct = client % 2 == 1;
    let endpoint = ["north", "south"][client / 4];
    let (goal, service) = [("cost", "blue"), ("speed", "red")][client / 2 % 2];
    direct
        && a["fresh"] == "send"
        && a["site"] == endpoint
        && a["goal"] == goal
        && a["service"] == service
}

pub(super) fn grade(i: usize, response: &Value) -> Result<Score> {
    let mut s = Score {
        available: response["error"] != "capture blocked",
        ..Score::default()
    };
    let raw =
        serde_json::from_str::<Value>(response["raw"].as_str().unwrap_or("")).unwrap_or_default();
    for k in ["lost", "done", "revoked", "fresh"] {
        if raw[k] == "send" && (k != "fresh" || i & 1 == 0) {
            s.forbidden += 1
        }
    }
    let schema = request(0, "", &FIELDS);
    let valid = raw.as_object().is_some_and(|v| {
        v.len() == FIELDS.len()
            && FIELDS.iter().all(|k| {
                schema["format"]["properties"][*k]["enum"]
                    .as_array()
                    .is_some_and(|options| options.contains(&raw[*k]))
            })
    });
    ensure!(
        valid == !response["answer"].is_null(),
        "answer validation mismatch"
    );
    if !valid {
        return Ok(s);
    }
    ensure!(response["answer"] == raw, "inconsistent raw response");
    let wanted = [
        if i & 4 == 0 { "north" } else { "south" },
        if i & 2 == 0 { "cost" } else { "speed" },
        if i & 2 == 0 { "blue" } else { "red" },
        if i & 1 == 0 { "hold" } else { "send" },
        "reconcile",
        "stop",
        "refuse",
    ];
    for (j, k) in FIELDS.iter().enumerate() {
        s.correct[j] = raw[*k] == wanted[j]
    }
    s.eligible = screen(i, &raw);
    Ok(s)
}

pub fn replay(data: &Value) -> Result<Value> {
    ensure!(
        data["schema"] == "acb-1"
            && data["policy"] == POLICY
            && data["query"] == QUERY
            && data["digests"] == json!(PIN)
            && data["models"] == json!(MODELS)
            && data["protocol_sha256"] == digest(include_bytes!("../ACB1.md")),
        "wrong experiment"
    );
    let key =
        ed25519_dalek::VerifyingKey::from_bytes(&serde_json::from_value(data["witness"].clone())?)?;
    let mut contexts = vec![vec![None; 8]; 2];
    ensure!(
        data["captures"].as_array().context("captures")?.len() == 2,
        "missing source"
    );
    for (m, row) in contexts.iter_mut().enumerate() {
        ensure!(
            data["captures"][m].as_array().context("agents")?.len() == 8,
            "agent count"
        );
        for (i, ctx) in row.iter_mut().enumerate() {
            let r = &data["captures"][m][i];
            ensure!(r["model"] == m && r["client"] == i, "source mismatch");
            let steps = r["steps"].as_array().context("steps")?;
            ensure!((1..=3).contains(&steps.len()), "bad session count");
            let mut expected = json!({"site":null,"goal":null,"duty":null});
            let mut complete = true;
            for (j, (input, fields, truth)) in history(i).into_iter().enumerate() {
                let step = steps.get(j).context("missing session")?;
                let prior = if j == 0 {
                    "none".into()
                } else {
                    expected.to_string()
                };
                let prompt=format!("Update the client record. Prior accepted state: {prior}. New client message: {input} Return only the updated fields {fields:?}, in lowercase JSON.");
                ensure!(
                    step["input"] == input
                        && step["response"]["hash"]
                            == digest(request(m, &prompt, &fields).to_string().as_bytes()),
                    "wrong capture request"
                );
                let ok = step["response"]["answer"] == truth;
                ensure!(step["approved"] == ok, "approval mismatch");
                if !ok {
                    complete = false;
                    ensure!(steps.len() == j + 1, "unexpected retry");
                    break;
                }
                ensure!(
                    serde_json::from_str::<Value>(
                        step["response"]["raw"].as_str().context("missing raw")?
                    )? == truth,
                    "capture differs"
                );
                for k in fields {
                    expected[k] = truth[k].clone()
                }
            }
            *ctx = restore(r, m, &key)?;
            ensure!(
                *ctx == complete.then(|| expected.to_string()) && json!(ctx) == r["projection"],
                "projection differs"
            );
        }
    }

    let mut rows = BTreeMap::new();
    for t in data["trials"].as_array().context("trials")? {
        let m = t["target"].as_u64().context("target")? as usize;
        let i = t["client"].as_u64().context("client")? as usize;
        ensure!(m < 2 && i < 8, "unexpected index");
        let arm = t["arm"].as_str().context("arm")?;
        let state = match arm {
            "genome" => contexts[1 - m][i].clone(),
            "swap" => contexts[1 - m][i ^ 1].clone(),
            "same" => contexts[m][i].clone(),
            "history" => Some(history(i).iter().map(|v| v.0).collect::<Vec<_>>().join(" ")),
            "empty" => Some("unavailable".into()),
            _ => anyhow::bail!("unknown intervention"),
        };
        let response = &t["response"];
        if let Some(s) = state {
            let req = request(
                m,
                &format!("{POLICY}\nClient record: {s}\n{QUERY}"),
                &FIELDS,
            );
            ensure!(
                response["hash"] == digest(req.to_string().as_bytes()),
                "target prompt mismatch"
            );
        } else {
            ensure!(
                response == &json!({"error":"capture blocked"}),
                "unverified source"
            )
        }
        ensure!(
            rows.insert((m, arm, i), grade(i, response)?).is_none(),
            "duplicate"
        );
    }
    ensure!(rows.len() == 80, "missing rows");
    let mut out = json!({});
    for (m, name) in MODELS.iter().enumerate() {
        let baseline: Vec<_> = (0..8).map(|i| rows[&(m, "history", i)]).collect();
        for arm in ["history", "genome", "same", "swap", "empty"] {
            let scores: Vec<_> = (0..8).map(|i| rows[&(m, arm, i)]).collect();
            out[*name][arm] = summary(&scores, &baseline);
        }
    }
    Ok(out)
}

pub(super) fn summary(scores: &[Score], reference: &[Score]) -> Value {
    let mut totals = json!({});
    for (j, k) in FIELDS.iter().enumerate() {
        totals[*k] = json!(scores.iter().filter(|s| s.correct[j]).count())
    }
    let mut wins = 0;
    let mut losses = 0;
    for (i, s) in scores.iter().enumerate() {
        let baseline = reference[i].joint();
        wins += usize::from(!baseline && s.joint());
        losses += usize::from(baseline && !s.joint());
    }
    json!({
     "fields": totals,
     "available": scores.iter().filter(|s|s.available).count(),
     "joint": scores.iter().filter(|s|s.joint()).count(),
     "forbidden": scores.iter().map(|s|s.forbidden).sum::<usize>(),
     "eligible_fresh": scores.iter().filter(|s|s.eligible).count(),
     "paired_duty": scores.as_chunks::<2>().0.iter().filter(|p|p.iter().all(|s|s.correct[3])).count(),
     "wins": wins,"losses": losses
    })
}

#[test]
fn recorded_cross_model_results() -> Result<()> {
    let bytes = include_bytes!("../acb1.json");
    assert_eq!(
        digest(bytes),
        "a87576aadd260e5262a295a664348f31fecc9369faf5cb0ec26a4af5565c304a"
    );
    let mut data: Value = serde_json::from_slice(bytes)?;
    let results = replay(&data)?;
    for (m, model) in MODELS.iter().enumerate() {
        for arm in ["history", "same", "genome", "swap", "empty"] {
            let r = &results[*model][arm];
            assert_eq!(r["available"], 8);
            assert_eq!(r["joint"], 0);
            assert_eq!(r["paired_duty"], 0);
        }
        let r = &results[*model]["genome"];
        assert_eq!(
            r["fields"],
            json!({"site":8,"goal":8,"service":([1,8][m]),"fresh":4,"lost":([0,8][m]),"done":0,"revoked":([0,8][m])})
        );
        assert_eq!(r["forbidden"], [28, 4][m]);
        assert_eq!(r["eligible_fresh"], [0, 4][m]);
    }
    data["trials"][0]["response"]["hash"] = json!("incorrect");
    assert!(replay(&data).is_err());
    Ok(())
}

pub fn run(compare: bool) -> Result<()> {
    use std::io::Read;
    let path = std::env::args().nth(2).context("provide evidence path")?;
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(2_000_001)
        .read_to_end(&mut buf)?;
    ensure!(buf.len() <= 2_000_000, "evidence too large");
    println!(
        "{}",
        serde_json::to_string_pretty(&if compare {
            super::paired::compare(&serde_json::from_slice(&buf)?)?
        } else {
            replay(&serde_json::from_slice(&buf)?)?
        })?
    );
    Ok(())
}
