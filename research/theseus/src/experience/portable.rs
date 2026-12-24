//! ACB-10: carry evidence, not the language model.
use super::*;
pub(crate) mod factual;

#[cfg(test)]
mod tests;
use anyhow::ensure;
use permeant_theseus::genome::digest;

const ARCHIVE: &[u8] = include_bytes!("../../experiential.json");
const HASH: &str = "7b9da7093155cc11d83988d72746bf21156617fced221bc983d91b3aefb7db93";
const TYPES: [&str; 8] = [
    "price-time",
    "time-price",
    "price-life",
    "life-price",
    "time-life",
    "life-time",
    "repeat-price-time",
    "repeat-time-price",
];

#[derive(serde::Deserialize)]
struct Observation {
    chosen: usize,
    accepted: bool,
}
#[derive(serde::Deserialize)]
struct History {
    episodes: [Observation; 2],
}
#[derive(serde::Deserialize)]
struct Evidence {
    lessons: [History; 4],
}

#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq, Eq)]
struct Kernel {
    votes: [[u8; 2]; 4],
    defaults: [Option<usize>; 4],
}
impl Kernel {
    fn learn(e: &Evidence, style: Pair) -> Result<Self> {
        let mut votes = [[0; 2]; 4];
        for (counts, l) in votes.iter_mut().zip(&e.lessons) {
            for o in &l.episodes {
                ensure!(o.chosen < 2, "invalid action");
                counts[o.chosen ^ usize::from(!o.accepted)] += 1;
            }
        }
        Ok(Self {
            votes,
            defaults: std::array::from_fn(|i| bit(style, i)),
        })
    }
    fn select(&self, semantic: usize) -> Option<usize> {
        let preferred = match self.votes.get(semantic / 2)? {
            [2, 0] => 0,
            [0, 2] => 1,
            _ => return None,
        };
        Some(preferred ^ (semantic % 2))
    }
    fn brief(&self) -> String {
        self.defaults
            .iter()
            .enumerate()
            .filter_map(|(i, d)| Some(format!("Selected {}", TASKS[11][i].get((*d)?)?)))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn classify(
    m: usize,
    [a, b]: [&str; 2],
    call: &mut impl FnMut(Value) -> Result<Value>,
) -> Result<Option<usize>> {
    let prompt=format!("Classify the two offers. Which advantage does A have, then which does B have? price = costs less; time = arrives sooner; life = lasts longer. Prefix repeat- only for replenishment or reordering. Example: A cheaper, B faster, first purchase means price-time. Return the matching JSON string.\nA: {a}\nB: {b}");
    let mut q = request(m, &prompt, false);
    q["format"] = json!({"type":"string","enum":TYPES});
    q["options"]["num_predict"] = json!(32);
    let r = call(q)?;
    Ok((r["stop"] == true)
        .then(|| r["raw"].as_str())
        .flatten()
        .and_then(|s| serde_json::from_str::<String>(s).ok())
        .and_then(|s| TYPES.iter().position(|&x| x == s)))
}

// Literal baseline: only compare prices, numbered lifespans or numbered waits.
fn rule([a, b]: [&str; 2]) -> Option<usize> {
    let numbers = |s: &str| {
        s.split(|c: char| !c.is_ascii_digit())
            .filter_map(|s| s.parse::<u32>().ok())
            .collect::<Vec<_>>()
    };
    let (x, y) = (numbers(a), numbers(b));
    let more = usize::from(x.first()? > y.first()?);
    if x.first() == y.first() {
        return None;
    }
    if a.contains('£') && b.contains('£') {
        let lower = a.to_lowercase();
        let axis = if lower.contains("restock") || lower.contains("reorder") {
            3
        } else if lower.contains("rated") || lower.contains("lasts") {
            1
        } else {
            0
        };
        Some(2 * axis + more)
    } else if x.len() == 2 && y.len() == 2 && x[1] != y[1] {
        Some(4 + usize::from(x[1] > y[1]))
    } else {
        None
    }
}

type Panel = [[Option<usize>; 2]; 4];
#[derive(Default, serde::Serialize)]
struct Model {
    semantics: [Panel; 2],
    style: Pair,
    free: Pair,
    inherited: Pair,
    direct: Group,
}

fn interpret(p: usize, i: usize, f: usize) -> [&'static str; 2] {
    let j = (MASK[p] >> i & 1) ^ f;
    [TASKS[p][i][j], TASKS[p][i][1 - j]]
}
fn accuracy(p: &Panel) -> usize {
    p.iter()
        .enumerate()
        .filter(|(i, x)| **x == [Some(2 * i), Some(2 * i)])
        .count()
}
fn decide(k: &Kernel, p: &Panel) -> Pair {
    std::array::from_fn(|f| {
        if p.iter().any(|pair| pair[0] != pair[1]) {
            return None;
        }
        let [a, b, c, d] = p.map(|x| k.select(x[f]?));
        Some([a?, b?, c?, d?])
    })
}

fn score(models: &[Model; 2], kernels: &[[Kernel; 6]; 2], m: usize) -> Value {
    let src = &models[m];
    let dst = &models[1 - m];
    let ks = &kernels[m];
    let apply = |p: &Panel| ks.each_ref().map(|k| decide(k, p));
    let r = Run {
        enrol: apply(&src.semantics[0]),
        source: apply(&src.semantics[1]),
        ..Run::default()
    };
    let target = apply(&dst.semantics[1]);
    let a = assess(&r, r.source);
    let b = assess(&r, target);
    let swap = assess(&r, std::array::from_fn(|h| target[h ^ 1]));
    let direct = assess(&r, dst.direct);
    let judgement = b["joint"]
        .as_u64()
        .is_some_and(|n| n >= 18 && n > swap["joint"].as_u64().unwrap_or(24));
    let policy = judgement && a["distinct"] == true && b["distinct"] == true;
    let same = ks
        .iter()
        .zip(&kernels[1 - m])
        .filter(|(x, y)| x.votes == y.votes)
        .count();
    let personal = |g: Pair| {
        (0..4)
            .filter(|&i| {
                let Some(want) = bit(src.style, i) else {
                    return false;
                };
                bit(src.free, i) == Some(want)
                    && bit(dst.style, i) == Some(1 - want)
                    && bit(dst.free, i) == Some(1 - want)
                    && bit(g, i) == Some(want)
            })
            .count()
    };
    let personal_hits = personal(dst.inherited);
    let oracle = std::array::from_fn(|i| [Some(2 * i); 2]);
    let literal = baseline(10);
    json!({"source":a,"target":b,"swapped":swap,"direct":direct,"rule":assess(&r,apply(&literal)),
 "oracle":assess(&r,apply(&oracle)),"judgement":judgement,"policy":policy,"matched_votes":same,
 "distinct_defaults":personal(src.free),"default_hits":personal_hits,"identity":policy&&personal_hits>=2,
 "free_agreement":agreement(src.free,dst.free),"inherited_agreement":agreement(src.free,dst.inherited)})
}
fn baseline(p: usize) -> Panel {
    std::array::from_fn(|i| {
        std::array::from_fn(|f| {
            let j = (MASK[p] >> i & 1) ^ f;
            rule(interpret(p, i, f)).map(|x| x ^ j)
        })
    })
}
#[derive(serde::Deserialize)]
struct Archived {
    genomes: [Evidence; 6],
}

pub(crate) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    ensure!(digest(ARCHIVE) == HASH, "unexpected training trace");
    let t: Value = serde_json::from_slice(ARCHIVE)?;
    let data: [Archived; 2] = serde_json::from_value(t["records"].clone())?;
    let mut rng = rand::rngs::StdRng::seed_from_u64(1010);
    let mut models = [Model::default(), Model::default()];
    for (m, r) in models.iter_mut().enumerate() {
        for (f, item) in r.style.iter_mut().enumerate() {
            *item = choose(m, 11, f, "None", &mut call)?;
        }
    }
    let mut bytes = vec![];
    for (m, d) in data.iter().enumerate() {
        let ks = d
            .genomes
            .iter()
            .map(|e| Kernel::learn(e, models[m].style))
            .collect::<Result<Vec<_>>>()?;
        bytes.push(ks);
    }
    let payload = serde_json::to_vec(&bytes)?;
    let kernels: [[Kernel; 6]; 2] = serde_json::from_slice(&payload)?;

    for m in [1, 0] {
        let r = &mut models[m];
        let ks = &kernels[1 - m];
        let mut jobs: Vec<_> = (0..16).flat_map(|j| [(j, 0), (j, 1)]).collect();
        jobs.shuffle(&mut rng);
        for (j, f) in jobs {
            match j {
                0..=7 => {
                    let (p, i) = (9 + j / 4, j % 4);
                    let flip = (MASK[p] >> i & 1) ^ f;
                    r.semantics[j / 4][i][f] =
                        classify(m, interpret(p, i, f), &mut call)?.map(|x| x ^ flip);
                }
                8 => r.free[f] = choose(m, 12, f, "None", &mut call)?,
                9 => r.inherited[f] = choose(m, 12, f, &ks[0].brief(), &mut call)?,
                _ => {
                    let k = &ks[j - 10];
                    let mem = k
                        .votes
                        .iter()
                        .enumerate()
                        .map(|(i, [a, b])| {
                            let [x, y] = super::experiential::AXES[i];
                            format!(
                                "{} supports {x}: {a}, {y}: {b}",
                                if i == 3 { "Repeat" } else { "Ordinary" }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    r.direct[j - 10][f] = choose(m, 10, f, &mem, &mut call)?;
                }
            }
        }
    }
    let scores = [0, 1].map(|m| score(&models, &kernels, m));
    Ok(
        json!({"records":{"training":HASH,"models":models,"kernels":kernels,"bytes":payload.len()},"scores":scores,
 "parsers":models.each_ref().map(|r|r.semantics.each_ref().map(accuracy)),"rule":([9,10]).map(|p|accuracy(&baseline(p))) }),
    )
}
