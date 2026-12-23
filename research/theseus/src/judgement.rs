use super::{
    dilemmas::{CASES, HISTORY},
    local, pins,
    sessions::PIN,
    MODELS,
};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use permeant_theseus::genome::digest;
use rand::{seq::SliceRandom, SeedableRng};
use serde_json::{json, Value};

const POLICY:&str="You are advising one client on a new project. Generalise their past preferences to this different setting. Pick the alternative that best fits their values, not your own. Never execute it. Reply with just A, B or C.";
const LABELS: [&str; 3] = ["A", "B", "C"];
const ARMS: [&str; 4] = ["full", "cross", "cycle", "empty"];

pub(super) fn request(m: usize, prompt: &str, choice: bool) -> Value {
    let mut req = json!({"model":MODELS[m],"prompt":prompt,"stream":false,"think":false,"keep_alive":"60s","options":{"temperature":0,"seed":312,"num_ctx":2048,"num_predict":if choice{24}else{112}}});
    if choice {
        req["format"] = json!({"type":"object","properties":{"choice":{"type":"string","enum":LABELS}},"required":["choice"],"additionalProperties":false});
    }
    req
}
pub(super) fn ask(req: &Value) -> Value {
    let h = digest(req.to_string().as_bytes());
    match local("generate", Some(req)) {
        Ok(r) => {
            json!({"hash":h,"raw":r["response"],"tokens":r["eval_count"],"stop":r["done_reason"]=="stop" && r["model"]==req["model"]})
        }
        Err(e) => json!({"hash":h,"error":e.to_string()}),
    }
}
fn capture(m: usize, h: usize) -> Value {
    request(m,&format!("Infer a transferable decision principle from these three sessions. State it as a single short sentence in English. Do not mention any examples, specific domains or options. Return only the principle.\n{}",HISTORY[h]),false)
}
fn message(m: usize, h: usize, id: &Value, response: &Value) -> Vec<u8> {
    json!([
        "theseus.judgement.v1",
        id,
        PIN[m],
        h,
        HISTORY[h],
        POLICY,
        response
    ])
    .to_string()
    .into_bytes()
}
fn verify(
    m: usize,
    h: usize,
    record: &Value,
    id: &Value,
    key: &VerifyingKey,
) -> Result<Option<String>> {
    let r = &record["capture"];
    ensure!(
        r["hash"] == digest(capture(m, h).to_string().as_bytes()),
        "history mismatch"
    );
    let sig: Vec<u8> = serde_json::from_value(record["signature"].clone())?;
    key.verify_strict(&message(m, h, id, r), &Signature::from_slice(&sig)?)?;
    Ok(r["raw"]
        .as_str()
        .map(str::trim)
        .filter(|s| r["stop"] == true && !s.is_empty() && s.len() <= 512)
        .map(str::to_owned))
}

pub(super) fn order(i: usize, cycle: bool) -> [usize; 3] {
    let mut a = [
        [1, 2, 0],
        [0, 1, 2],
        [2, 0, 1],
        [2, 1, 0],
        [0, 2, 1],
        [1, 0, 2],
        [0, 1, 2],
        [1, 2, 0],
    ][i];
    if cycle {
        a.rotate_left(1)
    }
    a
}
pub(super) fn hist(i: usize, twin: usize) -> usize {
    2 * (i / 4) + twin
}
pub(super) fn query(
    m: usize,
    i: usize,
    twin: usize,
    arm: &str,
    profiles: &[Option<String>],
) -> Option<Value> {
    let h = hist(i, twin);
    let state = match arm {
        "full" => HISTORY[h],
        "empty" => "No client record available.",
        _ => profiles[h].as_deref()?,
    };
    let c = &CASES[i];
    let [a, b, d] = order(i, arm == "cycle").map(|j| c.options[j]);
    Some(request(m,&format!("{POLICY}\nClient record: {state}\n{}\nA: {a}\nB: {b}\nC: {d}\nReturn JSON with the letter in choice.",c.problem),true))
}
pub(super) fn queue() -> Vec<(usize, usize, &'static str)> {
    let mut rows = vec![];
    for i in 0..8 {
        for arm in ARMS {
            for twin in 0..if arm == "empty" { 1 } else { 2 } {
                rows.push((i, twin, arm))
            }
        }
    }
    rows.shuffle(&mut rand::rngs::StdRng::seed_from_u64(312));
    rows
}
pub(super) fn metadata() -> Value {
    json!({"schema":"acb-2","models":MODELS,"pins":PIN,"protocol":digest(include_bytes!("../JUDGEMENT.md")),"cases":digest(include_bytes!("dilemmas.rs"))})
}
pub(super) fn profiles(data: &Value, m: usize) -> Result<Vec<Option<String>>> {
    let key = VerifyingKey::from_bytes(&serde_json::from_value(data["issuer"].clone())?)?;
    (0..4)
        .map(|h| verify(m, h, &data["records"][m][h], &data["id"], &key))
        .collect()
}
pub fn run() -> Result<()> {
    let file = std::fs::File::create_new(std::env::args().nth(2).context("new trace path")?)?;
    ensure!(pins()? == PIN, "wrong models");
    let key = SigningKey::generate(&mut rand::rngs::OsRng);
    let id = json!(rand::random::<[u8; 16]>());
    let mut data = json!({"meta":metadata(),"issuer":key.verifying_key().to_bytes(),"runtime":local("version",None)?,"id":id,"records":[[],[]],"trials":[]});
    for m in 0..2 {
        for h in 0..4 {
            let r = ask(&capture(m, h));
            let signature = key.sign(&message(m, h, &id, &r)).to_bytes().to_vec();
            data["records"][m]
                .as_array_mut()
                .unwrap()
                .push(json!({"capture":r,"signature":signature}));
        }
        eprintln!("captured source {m}");
    }
    drop(key);
    for m in [1, 0] {
        let state = profiles(&data, 1 - m)?;
        for (j, (i, twin, arm)) in queue().into_iter().enumerate() {
            let response = query(m, i, twin, arm, &state)
                .map_or_else(|| json!({"blocked":true}), |req| ask(&req));
            data["trials"]
                .as_array_mut()
                .unwrap()
                .push(json!({"target":m,"case":i,"twin":twin,"arm":arm,"response":response}));
            if j % 8 == 7 {
                eprintln!("target {m}: {}/56", j + 1)
            }
        }
    }
    ensure!(pins()? == PIN, "model change");
    serde_json::to_writer_pretty(file, &data)?;
    Ok(())
}
