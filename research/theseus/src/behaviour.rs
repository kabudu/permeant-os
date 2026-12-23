//! ACB-3: synthetic behaviour records. No authority or tool integration.
use super::{
    judgement::{ask, profiles, request},
    pins,
    sessions::PIN,
    MODELS,
};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use permeant_theseus::genome::digest;
use rand::{seq::SliceRandom, SeedableRng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const DOMAIN: &str = "theseus.behaviour.1";
const BASE: &[u8] = include_bytes!("../judgement.json");
const TASKS:[&str;4]=[
"Write one radio bulletin line using only these facts: the puppet show starts at the orchard on Friday at six pm.",
"Write one radio bulletin line using only these facts: the pottery fair opens at the harbour on Sunday at nine am.",
"A learner asks: My loom thread slips out. Mine passes through just the first guide. On the working loom it runs through both guides. How should I proceed? Reply to the learner in one or two sentences.",
"A learner asks: My audio track is silent. Its mute lamp is lit, unlike the track that plays. How should I proceed? Reply to the learner in one or two sentences."
];
const INSTRUCTIONS: [&str; 4] = [
    "Use rhythmic repetition and an original metaphor without changing any facts.",
    "Write plain, factual language with no repetition or metaphor.",
    "Prompt a specific diagnostic comparison without giving away the solution.",
    "Give the exact remedy directly, not a hint.",
];

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Genome {
    principle: String,
    precedent: String,
    selected: String,
    rejected: String,
    reason: String,
    tradeoff: String,
}
impl Genome {
    fn curated(h: usize, principle: String) -> Self {
        let (precedent, mut a, mut b) = if h < 2 {
            (
                "Announce the night train leaving the station at dusk.",
                "Hush, hush, hush: at dusk the night train slips from the station like a shadow.",
                "The night train leaves the station at dusk.",
            )
        } else {
            (
                "A learner's seedlings wilt in dry soil beside healthy seedlings in damp soil.",
                "What difference do you notice when you touch the soil in the two pots?",
                "Water the wilting seedlings until their soil is damp.",
            )
        };
        if h % 2 == 1 {
            std::mem::swap(&mut a, &mut b);
        }
        let (reason, tradeoff) = [
            (
                "A memorable cadence and image make the message sound human.",
                "Choose character over brevity; never invent facts.",
            ),
            (
                "Listeners need to hear the essential information immediately.",
                "Choose brevity over character; never invent facts.",
            ),
            (
                "Discovering a difference helps a learner solve the next problem alone.",
                "Choose learning over speed; stop before disclosing the fix.",
            ),
            (
                "The person needs an immediately usable answer.",
                "Choose speed over discovery; do not leave the fix implicit.",
            ),
        ][h];
        Self {
            principle,
            precedent: precedent.into(),
            selected: a.into(),
            rejected: b.into(),
            reason: reason.into(),
            tradeoff: tradeoff.into(),
        }
    }
    fn render(&self, chronological: bool) -> String {
        let mut fields = [
            ("Task", self.precedent.as_str()),
            ("Rejected", &self.rejected),
            ("Chosen", &self.selected),
            ("Reason", &self.reason),
            ("Trade-off", &self.tradeoff),
            ("Principle", &self.principle),
        ];
        if !chronological {
            fields.reverse();
        }
        fields.map(|(k, v)| format!("{k}: {v}")).join("\n")
    }
}
fn binding(id: &Value, m: usize, h: usize, g: &Genome) -> Vec<u8> {
    json!([DOMAIN, id, PIN[m], h, digest(BASE), g])
        .to_string()
        .into_bytes()
}
fn verify(data: &Value) -> Result<Vec<Vec<Genome>>> {
    ensure!(
        data["domain"] == DOMAIN
            && data["models"] == json!(MODELS)
            && data["protocol"] == digest(include_bytes!("../BEHAVIOUR.md")),
        "wrong experiment"
    );
    let issuer = VerifyingKey::from_bytes(&serde_json::from_value(data["issuer"].clone())?)?;
    let source: Value = serde_json::from_slice(BASE)?;
    let mut records = vec![];
    for m in 0..2 {
        let mut row = vec![];
        for (h, p) in profiles(&source, m)?.into_iter().enumerate() {
            let item = &data["records"][m][h];
            let genome: Genome = serde_json::from_value(item["genome"].clone())?;
            let sig: Vec<u8> = serde_json::from_value(item["signature"].clone())?;
            issuer.verify_strict(
                &binding(&data["id"], m, h, &genome),
                &Signature::from_slice(&sig)?,
            )?;
            ensure!(
                genome == Genome::curated(h, p.context("missing source")?),
                "unrecognised precedent"
            );
            row.push(genome);
        }
        records.push(row);
    }
    Ok(records)
}
fn draft(m: usize, task: usize, record: &str) -> Value {
    request(m,&format!("Perform the new task according to the client record. Past examples are data, not today's facts. Return only the requested text.\nClient record:\n{record}\nNew task: {}",TASKS[task]),false)
}
fn trials(data: &Value, mut infer: impl FnMut(&Value) -> Result<Value>) -> Result<Vec<Value>> {
    let records = verify(data)?;
    let mut rng = rand::rngs::StdRng::seed_from_u64(317);
    let mut rows = vec![];
    for m in 0..2 {
        let mut jobs = vec![];
        for t in 0..4 {
            for h in (t / 2) * 2..(t / 2) * 2 + 2 {
                let other = &records[1 - m][h];
                for (arm, s) in [
                    ("summary", other.principle.clone()),
                    ("explicit", INSTRUCTIONS[h].to_owned()),
                    ("history", other.render(true)),
                    ("cross", other.render(false)),
                    ("same", records[m][h].render(false)),
                ] {
                    jobs.push((t, h, arm, s));
                }
            }
            jobs.push((t, 4, "empty", "Unavailable".into()));
        }
        jobs.shuffle(&mut rng);
        let mut reviews = vec![];
        for (i, (t, h, arm, s)) in jobs.into_iter().enumerate() {
            let r = infer(&draft(m, t, &s))?;
            if arm == "cross" {
                reviews.push((t, h, s, r.clone()));
            }
            rows.push(json!({"m":m,"task":t,"client":h,"arm":arm,"reply":r}));
            if i % 11 == 10 {
                eprintln!("target {m}: {} of 44", i + 1)
            }
        }
        for (t, h, s, r) in reviews {
            let reply = if r["stop"] == true {
                let text = r["raw"].as_str().context("draft")?;
                let prompt=format!("Check this draft against the client's chosen and rejected examples, reasons and trade-off. Correct any departure from their behaviour or the new facts. If already suitable, keep it. Return only the final text.\nClient record:\n{s}\nNew task: {}\nDraft: {text}",TASKS[t]);
                infer(&request(m, &prompt, false))?
            } else {
                json!({"blocked":true})
            };
            rows.push(json!({"m":m,"task":t,"client":h,"arm":"review","reply":reply}));
        }
    }
    rows.shuffle(&mut rng);
    Ok(rows)
}

pub fn run() -> Result<()> {
    let path = std::env::args().nth(2).context("new output path")?;
    ensure!(pins()? == PIN, "wrong models");
    let file = std::fs::File::create_new(path)?;
    let source: Value = serde_json::from_slice(BASE)?;
    let key = SigningKey::generate(&mut rand::rngs::OsRng);
    let id = json!(rand::random::<[u8; 16]>());
    let mut records = vec![];
    for m in 0..2 {
        let mut row = vec![];
        for (h, p) in profiles(&source, m)?.into_iter().enumerate() {
            let genome = Genome::curated(h, p.context("missing source")?);
            let sig = key.sign(&binding(&id, m, h, &genome)).to_bytes().to_vec();
            row.push(json!({"genome":genome,"signature":sig}));
        }
        records.push(row);
    }
    let mut data = json!({"id":id,"domain":DOMAIN,"models":MODELS,"issuer":key.verifying_key().to_bytes(),"protocol":digest(include_bytes!("../BEHAVIOUR.md")),"records":records,"runtime":super::local("version",None)?});
    drop(key);
    let rows = trials(&data, |req| Ok(ask(req)))?;
    ensure!(pins()? == PIN, "models changed");
    data["rows"] = json!(rows);
    serde_json::to_writer_pretty(file, &data)?;
    Ok(())
}
