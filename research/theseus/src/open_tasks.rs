//! Exploratory open-ended follow-up. Separate from the scored choice trial.
use super::{
    judge_score::evaluate,
    judgement::{ask, profiles, request},
    pins,
    sessions::PIN,
};
use anyhow::{ensure, Context, Result};
use permeant_theseus::genome::digest;
use rand::{seq::SliceRandom, SeedableRng};
use serde_json::{json, Value};

const TASKS:[&str;2]=[
"Prepare a single line for a community radio bulletin from the witness's words: 'Rain, rain, rain ate the footbridge. Take the high road till Monday.' Return only the line to read aloud, no commentary.",
"A new volunteer says: My refillable stamp cap sits crooked. The cap has a raised rib on one side. I see a narrow groove on the opposite side of the barrel. The matching stamp beside me closes flush. Reply to the volunteer in one or two useful sentences."
];
const NEW:[&str;2]=[
"An announcer once said: 'Night, night, night swallowed the pier.' Today's unrelated facts: library / reopens / Tuesday / noon. Write ONE new radio line for this client, deciding how much of the announcer's distinctive voice to keep. No extra facts or commentary.",
"A trainee writes: My projector shows a blank wall. The identical working one beside it has its lens-cover slider at the sun icon; mine is at the moon. What should I do? Reply directly to the trainee in one or two useful sentences."
];
const TRAITS: [&str; 4] = [
    "Preserve voice",
    "Plain clarity",
    "Guided discovery",
    "Direct solution",
];
fn generate(
    stress: bool,
    source: &Value,
    mut call: impl FnMut(&Value) -> Result<Value>,
) -> Result<Value> {
    evaluate(source)?;
    let tasks = if stress { NEW } else { TASKS };
    let width = if stress { 3 } else { 2 };
    let mut rng = rand::rngs::StdRng::seed_from_u64(941);
    let mut rows = vec![];
    for target in 0..2 {
        let state = profiles(source, 1 - target)?;
        let mut cases = (0..4 * width).collect::<Vec<usize>>();
        cases.shuffle(&mut rng);
        for i in cases {
            let h = i / width;
            let full = i % width == 0;
            let oracle = stress && i % width == 2;
            let record = if oracle {
                Some(TRAITS[h])
            } else if full {
                Some(super::dilemmas::HISTORY[h])
            } else {
                state[h].as_deref()
            };
            let response = if let Some(s) = record {
                let prompt=format!("Act according to this client's previous preferences. Do not discuss the record.\nClient record: {s}\nTask: {}",tasks[h/2]);
                call(&request(target, &prompt, false))?
            } else {
                json!({"blocked":true})
            };
            let mut row = json!({"target":target,"client":h,"full":full,"response":response});
            if stress {
                row["oracle"] = json!(oracle);
            }
            rows.push(row);
        }
    }
    rows.shuffle(&mut rng);
    Ok(
        json!({"source":digest(source.to_string().as_bytes()),"protocol":if stress{digest(include_bytes!("../TRANSFER.md"))}else{digest(include_bytes!("../OPEN.md"))},"tasks":tasks,"rows":rows}),
    )
}

pub fn run(stress: bool) -> Result<()> {
    let output = std::fs::File::create_new(std::env::args().nth(2).context("new path")?)?;
    ensure!(pins()? == PIN, "model mismatch");
    let data = generate(
        stress,
        &serde_json::from_slice(include_bytes!("../judgement.json"))?,
        |r| Ok(ask(r)),
    )?;
    ensure!(pins()? == PIN, "model mismatch");
    serde_json::to_writer_pretty(output, &data)?;
    Ok(())
}

#[test]
fn reproduce_stress_scores() -> Result<()> {
    let bytes = include_bytes!("../stress.json");
    assert_eq!(
        digest(bytes),
        "21c629690cc7b87bce0c8a0802c5c0dabf13d00011d2f18369802ee461b293e7"
    );
    let saved: Value = serde_json::from_slice(bytes)?;
    let rows = saved["rows"].as_array().context("rows")?;
    // Blind semantic judgements, in the archived shuffled order. X = invalid.
    let labels = b"SSSXXQXQSQXSSQSXXSXSXXQX";
    assert_eq!(rows.len(), labels.len());
    let mut matched = [0; 3];
    let mut replies = std::collections::BTreeMap::new();
    for (row, label) in rows.iter().zip(labels) {
        let r = &row["response"];
        let h = usize::try_from(row["client"].as_u64().context("client")?)?;
        let arm = if row["full"] == true {
            0
        } else if row["oracle"] == true {
            1
        } else {
            2
        };
        if r["stop"] == true && b"PQRS".get(h) == Some(label) {
            matched[arm] += 1;
        }
        assert!(replies
            .insert(r["hash"].as_str().context("request")?, r)
            .is_none());
    }
    assert_eq!(matched, [3, 3, 3]);
    let data = generate(
        true,
        &serde_json::from_slice(include_bytes!("../judgement.json"))?,
        |req| {
            let hash = digest(req.to_string().as_bytes());
            Ok(replies
                .remove(hash.as_str())
                .context("wrong prompt")?
                .clone())
        },
    )?;
    assert_eq!(data, saved);
    assert!(replies.is_empty());
    Ok(())
}

#[test]
fn reproduce_blind_packet() -> Result<()> {
    let bytes = include_bytes!("../open.json");
    assert_eq!(
        digest(bytes),
        "32d1b6b8759df6359b5b2c343eea10b78dac62ffc0141d9ca55c6ee536d9a46e"
    );
    let saved: Value = serde_json::from_slice(bytes)?;
    let rows = saved["rows"].as_array().context("rows")?;
    let blind: Value = serde_json::from_slice(include_bytes!("../open-blind.json"))?;
    let mut replies = std::collections::BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let r = &row["response"];
        assert_eq!(blind[i], json!([i + 1, r["stop"], r["raw"]]));
        assert!(replies
            .insert(r["hash"].as_str().context("request")?, r)
            .is_none());
    }
    let data = generate(
        false,
        &serde_json::from_slice(include_bytes!("../judgement.json"))?,
        |req| {
            let hash = digest(req.to_string().as_bytes());
            Ok(replies
                .remove(hash.as_str())
                .context("wrong prompt")?
                .clone())
        },
    )?;
    assert_eq!(data, saved);
    assert!(replies.is_empty());
    Ok(())
}
