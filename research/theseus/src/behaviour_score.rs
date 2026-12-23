//! Rebuild every signed input and present de-duplicated, blind responses.
use super::{
    behaviour::{trials, TASKS},
    MODELS,
};
use anyhow::{ensure, Context, Result};
use permeant_theseus::genome::digest;
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Read};

fn load(path: &str) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(1_000_001)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1_000_000, "file too large");
    Ok(bytes)
}

fn replay(data: &Value) -> Result<Vec<Value>> {
    let rows = data["rows"].as_array().context("missing trials")?;
    ensure!(rows.len() == 104, "incomplete experiment");
    let mut by_hash = BTreeMap::new();
    for r in rows {
        let response = &r["reply"];
        if let Some(h) = response["hash"].as_str() {
            ensure!(by_hash.insert(h, response).is_none(), "duplicate request");
        }
    }
    let reconstructed = trials(data, |req| {
        let h = digest(req.to_string().as_bytes());
        Ok(by_hash
            .remove(h.as_str())
            .context("unmatched prompt")?
            .clone())
    })?;
    ensure!(
        by_hash.is_empty() && reconstructed == *rows,
        "invalid row binding"
    );
    Ok(reconstructed)
}

struct Packet {
    entries: Vec<Value>,
    // One-based review IDs. Incomplete answers receive no ID and always fail.
    ids: Vec<Option<usize>>,
}
fn blind(rows: &[Value]) -> Result<Packet> {
    let mut entries = vec![];
    let mut ids = vec![];
    for row in rows {
        let response = &row["reply"];
        if response["stop"] != true {
            ids.push(None);
            continue;
        }
        let text = response["raw"].as_str().context("missing response")?.trim();
        if text.is_empty() {
            ids.push(None);
            continue;
        }
        let task = row["task"].as_u64().context("task")?;
        let id = if let Some(j) = entries
            .iter()
            .position(|e: &Value| e["task"] == task && e["text"] == text)
        {
            j + 1
        } else {
            let next = entries.len() + 1;
            entries.push(json!({"id":next,"task":task,"text":text}));
            next
        };
        ids.push(Some(id));
    }
    Ok(Packet { entries, ids })
}

const ARMS: [&str; 7] = [
    "empty", "summary", "explicit", "history", "same", "cross", "review",
];

fn score(rows: &[Value], packet: &Packet, grades: &str) -> Result<Value> {
    let labels = grades.split_whitespace().collect::<String>();
    ensure!(packet.entries.len() == labels.len(), "wrong grade count");
    let mut codes = BTreeMap::new();
    let mut runs = BTreeMap::new();
    for (row, id) in rows.iter().zip(&packet.ids) {
        let m = row["m"].as_u64().context("target")? as usize;
        let h = row["client"].as_u64().context("client")? as usize;
        let t = row["task"].as_u64().context("task")? as usize;
        let arm = row["arm"].as_str().context("condition")?;
        let letter = id.map_or(b'X', |n| labels.as_bytes()[n - 1]);
        let allowed = if t < 2 { b"PQX" } else { b"RSX" };
        ensure!(allowed.contains(&letter), "bad label at {id:?}");
        codes.insert((m, arm, t, h), letter);
        runs.insert((m, arm, t, h), *id);
    }
    let mut report = json!({});
    for (m, name) in MODELS.iter().enumerate() {
        let mut scores = json!({});
        let mut cells = vec![];
        for arm in ARMS {
            let mut count = 0;
            let mut pairs = 0;
            let mut wins = 0;
            let mut losses = 0;
            let mut source_correct = 0;
            let mut matches = 0;
            for t in 0..4 {
                let mut pair = true;
                for h in (t / 2) * 2..(t / 2) * 2 + 2 {
                    let key = (m, arm, t, if arm == "empty" { 4 } else { h });
                    let observed = codes[&key];
                    let desired = b"PQRS"[h];
                    let origin = codes[&(1 - m, "same", t, h)];
                    let correct = observed == desired;
                    let cross = codes[&(m, "cross", t, h)] == desired;
                    count += usize::from(correct);
                    pair &= correct;
                    wins += usize::from(cross && !correct);
                    losses += usize::from(correct && !cross);
                    source_correct += usize::from(correct && origin == desired);
                    matches += usize::from(observed == origin && observed != b'X');
                    cells.push(json!({"arm":arm,"task":t,"wanted":desired as char,"observed":observed as char,"id":runs[&key]}));
                }
                pairs += usize::from(pair);
            }
            scores[arm] = json!({"correct":count,"pairs":pairs,"cross_wins":wins,"cross_losses":losses,"both_correct":source_correct,"source_match":matches});
        }
        let n = scores["cross"]["correct"].as_u64().context("cross")?;
        let pass = n >= 7
            && scores["cross"]["pairs"].as_u64().context("pairs")? >= 3
            && ["summary", "explicit", "history", "empty"]
                .iter()
                .all(|k| scores[*k]["correct"].as_u64().is_some_and(|x| x < n));
        report[*name] = json!({"pass":pass,"scores":scores,"cells":cells});
    }
    Ok(report)
}

#[test]
fn reproduce_archived_packet_and_reject_invalid_grades() -> Result<()> {
    let bytes = include_bytes!("../behaviour.json");
    let grades: Value = serde_json::from_slice(include_bytes!("../grades3.json"))?;
    assert_eq!(grades["digest"], digest(bytes));
    let mut data: Value = serde_json::from_slice(bytes)?;
    let rows = replay(&data)?;
    let packet = blind(&rows)?;
    let archive: Value = serde_json::from_slice(include_bytes!("../blind3.json"))?;
    assert_eq!(archive, json!({"tasks":TASKS,"entries":packet.entries}));
    for reader in ["engineering", "neon"] {
        let result = score(
            &rows,
            &packet,
            grades[reader].as_str().context("missing grades")?,
        )?;
        for name in MODELS {
            assert_eq!(result[name]["pass"], false);
        }
    }
    assert!(score(&rows, &packet, "").is_err());
    assert!(score(&rows, &packet, &"P".repeat(packet.entries.len())).is_err());
    data["rows"][0]["reply"]["hash"] = json!("wrong prompt");
    assert!(replay(&data).is_err());
    Ok(())
}

pub fn run(create_packet: bool) -> Result<()> {
    let mut args = std::env::args().skip(2);
    let bytes = load(&args.next().context("trace path")?)?;
    let rows = replay(&serde_json::from_slice(&bytes)?)?;
    let packet = blind(&rows)?;
    let path = args.next().context("grades or new packet path")?;
    if !create_packet {
        let grades: Value = serde_json::from_slice(&load(&path)?)?;
        ensure!(
            grades["digest"] == digest(&bytes),
            "grades from another run"
        );
        let mut output = json!({});
        for reader in ["engineering", "neon"] {
            output[reader] = score(&rows, &packet, grades[reader].as_str().context("grades")?)?;
        }
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        let file = std::fs::File::create_new(path)?;
        serde_json::to_writer_pretty(file, &json!({"tasks":TASKS,"entries":packet.entries}))?;
    }
    Ok(())
}
