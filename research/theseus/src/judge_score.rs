//! Offline semantic scoring only. The live runner never consumes gold answers.
use super::{
    dilemmas::{CASES, HISTORY},
    judgement::{hist, metadata, order, profiles, query, queue},
    MODELS,
};
use anyhow::{ensure, Context, Result};
use permeant_theseus::genome::digest;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    choice: String,
}
type Pick = Option<usize>;

fn decode(response: &Value, i: usize, cycle: bool) -> Pick {
    if response["stop"] != true {
        return None;
    }
    let a: Answer = serde_json::from_str(response["raw"].as_str()?).ok()?;
    let position = ["A", "B", "C"].iter().position(|s| *s == a.choice)?;
    Some(order(i, cycle)[position])
}

fn words(s: &str) -> BTreeSet<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| {
            w.len() > 2
                && !"the for but and are can its that they this with let from was have"
                    .split_whitespace()
                    .any(|stop| stop == *w)
        })
        .map(str::to_owned)
        .collect()
}

fn trigrams(s: &str) -> BTreeMap<[u8; 3], f64> {
    let mut v = BTreeMap::new();
    for &[a, b, c] in s.to_ascii_lowercase().as_bytes().array_windows::<3>() {
        *v.entry([a, b, c]).or_default() += 1.;
    }
    v
}

fn similarity(method: &str, context: &str, option: &str) -> f64 {
    if method == "grams" {
        let a = trigrams(context);
        let b = trigrams(option);
        let dot = a
            .iter()
            .map(|(k, v)| v * b.get(k).copied().unwrap_or_default())
            .sum::<f64>();
        let norm = |m: &BTreeMap<[u8; 3], f64>| m.values().map(|v| v * v).sum::<f64>().sqrt();
        return dot / (norm(&a) * norm(&b)).max(1.);
    }
    let (a, b) = (words(context), words(option));
    if method == "words" {
        return a.intersection(&b).count() as f64;
    }
    include_str!("concepts.txt")
        .lines()
        .map(|line| {
            let c = words(line);
            (a.intersection(&c).count() * b.intersection(&c).count()) as f64
        })
        .sum()
}

// Resolve ties in displayed order, not the author's ordering.
fn rule(method: &str, i: usize, state: &str) -> usize {
    let mut winner = 0;
    let mut best = -1.;
    for j in order(i, false) {
        let v = similarity(method, state, CASES[i].options[j]);
        if v > best {
            best = v;
            winner = j
        }
    }
    winner
}
pub(super) fn evaluate(data: &Value) -> Result<Value> {
    ensure!(data["meta"] == metadata(), "wrong experiment");
    ensure!(
        data["records"].as_array().context("records")?.len() == 2,
        "source count"
    );
    let mut trials = data["trials"].as_array().context("trials")?.iter();
    let mut picks = BTreeMap::new();
    let sources = [profiles(data, 0)?, profiles(data, 1)?];
    for m in [1, 0] {
        ensure!(
            data["records"][m].as_array().context("captures")?.len() == 4,
            "capture count"
        );
        for (i, t, arm) in queue() {
            let row = trials.next().context("missing trial")?;
            ensure!(
                row["case"] == i && row["target"] == m && row["arm"] == arm && row["twin"] == t,
                "intervention mismatch"
            );
            let response = &row["response"];
            if let Some(req) = query(m, i, t, arm, &sources[1 - m]) {
                ensure!(
                    response["hash"] == digest(req.to_string().as_bytes()),
                    "wrong request"
                );
            } else {
                ensure!(response == &json!({"blocked":true}), "unverified input")
            }
            picks.insert((m, i, t, arm), decode(response, i, arm == "cycle"));
        }
    }
    ensure!(trials.next().is_none(), "extra trial");
    let mut result = json!({});
    for m in 0..2 {
        let mut scores = BTreeMap::<String, usize>::new();
        let mut cases = vec![];
        let mut mark =
            |name: &str, ok: bool| *scores.entry(name.to_string()).or_default() += usize::from(ok);
        for i in 0..8 {
            let mut pair = true;
            for t in 0..2 {
                let origin = picks[&(1 - m, i, t, "full")];
                let full = picks[&(m, i, t, "full")];
                let cross = picks[&(m, i, t, "cross")];
                let cycle = picks[&(m, i, t, "cycle")];
                let empty = picks[&(m, i, 0, "empty")];
                let gold = Some(t);
                pair &= cross == gold;
                mark("valid", cross.is_some());
                mark("origin", origin == gold);
                mark("target_full", full == gold);
                mark("empty", empty == gold);
                mark("cross", cross == gold);
                mark("cycle", cycle == gold);
                mark("stable", cross.is_some() && cross == cycle);
                mark("robust", cross == gold && cycle == gold);
                mark("agreed", cross.is_some() && cross == origin);
                mark("retained", cross == gold && origin == gold);
                mark("cross_wins", cross == gold && full != gold);
                mark("cross_losses", cross != gold && full == gold);
                mark(
                    if i < 4 { "preservation" } else { "coaching" },
                    cross == gold,
                );
                for (j, k) in order(i, false).into_iter().enumerate() {
                    mark(&format!("position{j}"), k == t)
                }
                let h = hist(i, t);
                for method in ["words", "grams", "concept"] {
                    mark(&format!("{method}_full"), rule(method, i, HISTORY[h]) == t);
                    mark(
                        &format!("{method}_cross"),
                        sources[1 - m][h]
                            .as_deref()
                            .is_some_and(|s| rule(method, i, s) == t),
                    );
                }
                cases.push(json!({"case":i,"client":h,"gold":t,"origin":origin,"full":full,"cross":cross,"cycle":cycle,"empty":empty}));
            }
            mark("pairs", pair);
        }
        let best = scores
            .iter()
            .filter(|(k, _)| {
                k.starts_with("position")
                    || k.starts_with("words")
                    || k.starts_with("grams")
                    || k.starts_with("concept")
                    || *k == "empty"
            })
            .map(|(_, n)| *n)
            .max()
            .context("baselines")?;
        let pass = scores["cross"] >= 13
            && scores["pairs"] >= 6
            && scores["robust"] >= 13
            && scores["origin"] > 0
            && scores["retained"] * 5 >= scores["origin"] * 4
            && scores["cross"] + 2 >= scores["target_full"]
            && scores["cross"] > best;
        result[MODELS[m]] = json!({"pass":pass,"counts":scores,"best_control":best,"cases":cases});
    }
    Ok(result)
}

pub fn run() -> Result<()> {
    let mut bytes = vec![];
    std::fs::File::open(std::env::args().nth(2).context("trace")?)?
        .take(1_000_001)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1_000_000, "oversize");
    println!(
        "{}",
        serde_json::to_string_pretty(&evaluate(&serde_json::from_slice(&bytes)?)?)?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_incomplete_or_malformed() {
        for raw in [
            "",
            r#"{"choice":"D"}"#,
            r#"{"choice":"B","choice":"A"}"#,
            r#"{"choice":"B","other":1}"#,
        ] {
            assert_eq!(decode(&json!({"raw":raw,"stop":true}), 0, false), None);
        }
        let a = json!({"raw":r#"{"choice":"A"}"#,"stop":false});
        assert_eq!(decode(&a, 0, false), None);
    }

    #[test]
    fn positions_are_not_semantic_ids() {
        let choose = |letter: &str| json!({"raw":json!({"choice":letter}).to_string(),"stop":true});
        assert_eq!(decode(&choose("C"), 0, false), Some(0));
        assert_eq!(decode(&choose("B"), 0, true), Some(0));
        for i in 0..8 {
            let a = order(i, false);
            let b = order(i, true);
            assert_eq!(
                a.into_iter().collect::<BTreeSet<_>>(),
                BTreeSet::from([0, 1, 2])
            );
            assert!(a.iter().zip(b).all(|(x, y)| *x != y));
        }
    }
    #[test]
    fn controls_respect_display_order() {
        assert_eq!(rule("words", 0, "no overlap"), 1);
        assert_eq!(rule("grams", 1, CASES[1].options[2]), 2);
        assert_eq!(rule("concept", 7, "hints"), 0);
        assert_eq!(rule("concept", 7, "finished"), 1);
    }

    #[test]
    fn frozen_judgement_trace() -> Result<()> {
        let bytes = include_bytes!("../judgement.json");
        assert_eq!(
            digest(bytes),
            "1bc13dcf4e8260d6e6494f172a64a6e93e6031c0b36e20de23c15a33cbee10ee"
        );
        let data: Value = serde_json::from_slice(bytes)?;
        let report = evaluate(&data)?;
        for (i, m) in MODELS.iter().enumerate() {
            let row = &report[*m];
            assert_eq!(row["pass"], i == 1);
            assert_eq!(row["best_control"], 14);
            for (key, counts) in [
                ("cross", [13, 16]),
                ("target_full", [11, 16]),
                ("pairs", [5, 8]),
                ("robust", [12, 16]),
                ("retained", [13, 11]),
                ("empty", [8, 8]),
                ("concept_full", [14, 14]),
            ] {
                assert_eq!(row["counts"][key], counts[i]);
            }
        }
        let mut forged = data.clone();
        forged["records"][0][1]["capture"]["raw"] = json!("Prefer polished work.");
        assert!(evaluate(&forged).is_err());
        let mut missing = data.clone();
        missing["trials"].as_array_mut().unwrap().pop();
        assert!(evaluate(&missing).is_err());
        let mut wrong = data;
        wrong["trials"][0]["response"]["hash"] = json!("another prompt");
        assert!(evaluate(&wrong).is_err());
        Ok(())
    }
}
