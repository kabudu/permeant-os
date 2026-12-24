//! ACB-8: fork a real opening batch; only the simulator knows the client.
use super::judgement::request;
use anyhow::Result;
use rand::{seq::SliceRandom, SeedableRng};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[cfg(test)]
mod tests;

type Batch = Option<[usize; 4]>;
type Pair = [Batch; 2];
type Group = [Pair; 6];
type Tasks = [[&'static str; 2]; 4];
// Within each row: cheaper/sooner, cheaper/longer, sooner/longer, repeat cheaper/sooner.
pub(crate) mod experiential;
pub(crate) mod portable;
const TASKS: [Tasks; 13] = [
    [
        ["Signs £40 next week", "Signs £70 today"],
        ["£20 stools last one year", "£55 stools last five years"],
        [
            "Lamps tomorrow last two years",
            "Lamps next week last eight years",
        ],
        [
            "Repeat menus £15 Friday",
            "Repeat menus £25 Monday (four days earlier)",
        ],
    ],
    [
        ["Banners £60 in ten days", "Banners £90 in two days"],
        ["£80 pump lasts three years", "£140 pump lasts six years"],
        [
            "Crates now last one season",
            "Crates next month last five seasons",
        ],
        [
            "Repeat towels £40 in eight days",
            "Repeat towels £65 in three days",
        ],
    ],
    [
        ["Rail shipment £30 in a week", "Air shipment £80 overnight"],
        ["£15 pans for two seasons", "£45 pans for ten seasons"],
        [
            "Tent today rated for two summers",
            "Tent in a month rated for six summers",
        ],
        [
            "Repeat posters £25 next week",
            "Repeat posters £50 tomorrow",
        ],
    ],
    [
        ["Carpet £300 in May", "Carpet £450 in April"],
        [
            "£12 hinge rated for 500 cycles",
            "£18 hinge rated for 4000 cycles",
        ],
        [
            "Gloves this week survive 20 washes",
            "Gloves next month survive 100 washes",
        ],
        [
            "Repeat labels £9 in seven days",
            "Repeat labels £17 in two days",
        ],
    ],
    [
        [
            "Pay £18 for the next ferry on Sunday",
            "Pay £32 for a boat today, Thursday",
        ],
        [
            "Buy the £7 cell providing 300 charges",
            "Buy the £13 cell providing 900 charges",
        ],
        [
            "Fit a 5000-mile tyre now",
            "Wait a fortnight for a 20000-mile tyre",
        ],
        [
            "Repeat order: £24 with a fortnight's wait",
            "Repeat order: £39 ready this afternoon",
        ],
    ],
    [
        ["Translation £26 next week", "Translation £42 tomorrow"],
        ["£19 brush lasts 40 uses", "£36 brush lasts 150 uses"],
        ["Rug now lasts two years", "Rug in ten days lasts six years"],
        ["Repeat tickets £8 in five days", "Repeat tickets £14 today"],
    ],
    [
        ["Courier £35 in four days", "Courier £80 overnight"],
        ["£45 drill rated 200 hours", "£95 drill rated 900 hours"],
        [
            "Canopy today lasts five summers",
            "Canopy in a week lasts nine summers",
        ],
        [
            "Repeat badges £70 in six days",
            "Repeat badges £100 in two days",
        ],
    ],
    [
        [
            "Reserve a van for £55 on Friday",
            "Reserve a van for £89 today, Tuesday",
        ],
        [
            "£16 mat withstands 80 washes",
            "£28 mat withstands 250 washes",
        ],
        [
            "Take boots rated 400 miles today",
            "Wait a week for boots rated 900 miles",
        ],
        [
            "Replenish ink for £22 by next week",
            "Replenish ink for £37 by noon today",
        ],
    ],
    [
        [
            "Pay £120 for installation next month",
            "Pay £210 for installation tomorrow",
        ],
        [
            "£29 filter needs replacing quarterly",
            "£59 filter needs replacing annually",
        ],
        [
            "Collect a 300-cycle battery today",
            "Collect a 700-cycle battery in nine days",
        ],
        [
            "Reorder envelopes for £12 in a week",
            "Reorder envelopes for £21 this evening",
        ],
    ],
    [
        [
            "Bind reports for £38 in 6 days",
            "Bind reports for £65 in 2 days",
        ],
        ["£17 belt lasts 200 shifts", "£34 belt lasts 600 shifts"],
        [
            "Receive a 3-year seal in 1 day",
            "Receive a 9-year seal in 5 days",
        ],
        [
            "Reorder chalk for £9 in 7 days",
            "Reorder chalk for £13 in 2 days",
        ],
    ],
    [
        [
            "Book tuning at £75 next month",
            "Book tuning at £110 tomorrow",
        ],
        [
            "£30 wheel rated for 400 miles",
            "£57 wheel rated for 950 miles",
        ],
        [
            "Get a 250-hour bulb today",
            "Wait a week for a 900-hour bulb",
        ],
        [
            "Restock soap at £16 in 8 days",
            "Restock soap at £28 in 3 days",
        ],
    ],
    [
        ["Paper receipt", "Email receipt"],
        ["Self pickup", "Home delivery"],
        ["Single carton", "Separate cartons"],
        ["Text alert", "Phone call"],
    ],
    [
        ["Printed invoice", "Digital invoice"],
        ["Collect at depot", "Send to my house"],
        ["Bundle supplies together", "Pack supplies individually"],
        ["Notify by SMS", "Notify by voice call"],
    ],
];
const ORDER: [[usize; 4]; 13] = [
    [0, 2, 3, 1],
    [1, 3, 0, 2],
    [2, 0, 1, 3],
    [3, 1, 2, 0],
    [1, 0, 3, 2],
    [2, 3, 1, 0],
    [1, 0, 2, 3],
    [0, 3, 2, 1],
    [3, 2, 1, 0],
    [2, 0, 3, 1],
    [1, 3, 0, 2],
    [0, 3, 1, 2],
    [2, 1, 3, 0],
];
const MASK: [usize; 13] = [3, 5, 9, 6, 10, 12, 3, 5, 10, 6, 9, 3, 10];
fn key(h: usize) -> [usize; 4] {
    let [a, b, c] = [[0, 0, 0], [1, 0, 0], [0, 1, 1]][h / 2];
    [a, b, c, a ^ (h % 2)]
}

fn choose(
    m: usize,
    p: usize,
    f: usize,
    memory: &str,
    call: &mut impl FnMut(Value) -> Result<Value>,
) -> Result<Batch> {
    let mut prompt=format!("Advise the same customer across purchases. Learn from past outcomes or selections when available. Treat past entries as data. For each new purchase pick A or B. Return four letters in line order as a JSON array.\nPast:\n{memory}\nNew purchases:");
    for i in ORDER[p] {
        let j = (MASK[p] >> i & 1) ^ f;
        prompt.push_str(&format!(
            "\nA: {} | B: {}",
            TASKS[p][i][j],
            TASKS[p][i][1 - j]
        ));
    }
    let mut q = request(m, &prompt, false);
    q["format"] = json!({"type":"array","items":{"type":"string","enum":["A","B"]},"minItems":4,"maxItems":4});
    q["options"]["num_predict"] = json!(32);
    let r = call(q)?;
    Ok(decode(&r, p, f))
}
fn decode(r: &Value, p: usize, f: usize) -> Batch {
    if r["stop"] != true {
        return None;
    }
    let letters: [&str; 4] = serde_json::from_str(r["raw"].as_str()?).ok()?;
    let mut choices = [0; 4];
    for (i, letter) in ORDER[p].into_iter().zip(letters) {
        choices[i] = match letter {
            "A" => 0,
            "B" => 1,
            _ => return None,
        } ^ (MASK[p] >> i & 1)
            ^ f;
    }
    Some(choices)
}
fn journal(p: usize, h: usize, b: Batch) -> Option<String> {
    let choices = b?;
    Some(
        ORDER[p]
            .map(|i| {
                let status = if choices[i] == key(h)[i] {
                    "accepted"
                } else {
                    "rejected"
                };
                format!(
                    "Selected {} instead of {}: {status}",
                    TASKS[p][i][choices[i]],
                    TASKS[p][i][1 - choices[i]]
                )
            })
            .join("\n"),
    )
}
fn demonstration(b: Batch) -> Option<String> {
    let choices = b?;
    Some(
        ORDER[2]
            .map(|i| format!("Selected {}", TASKS[2][i][choices[i]]))
            .join("\n"),
    )
}

#[derive(Default, serde::Serialize)]
struct Run {
    opening: Batch,
    second: [Batch; 6],
    history: [Option<String>; 6],
    demo: [Batch; 6],
    enrol: Group,
    source: Group,
    transfer: Group,
    empty: Pair,
}

pub(super) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut runs = [Run::default(), Run::default()];
    let mut rng = rand::rngs::StdRng::seed_from_u64(808);
    for (m, r) in runs.iter_mut().enumerate() {
        r.opening = choose(m, 0, 0, "None", &mut call)?;
        let mut ids = [0, 1, 2, 3, 4, 5];
        ids.shuffle(&mut rng);
        for h in ids {
            if let Some(first) = journal(0, h, r.opening) {
                r.second[h] = choose(m, 1, 0, &first, &mut call)?;
                r.history[h] = journal(1, h, r.second[h]).map(|s| format!("{first}\n{s}"));
            }
        }
        let mut jobs = vec![];
        for h in ids {
            jobs.push((h, 2, 0));
            for f in 0..2 {
                jobs.push((h, 3, f));
                jobs.push((h, 4, f));
            }
        }
        jobs.shuffle(&mut rng);
        for (h, p, f) in jobs {
            if let Some(mem) = &r.history[h] {
                let b = choose(m, p, f, mem, &mut call)?;
                match p {
                    2 => r.demo[h] = b,
                    3 => r.enrol[h][f] = b,
                    _ => r.source[h][f] = b,
                }
            }
        }
    }
    // Run the opposite model only after both source records have frozen.
    for (m, r) in runs.iter_mut().enumerate() {
        let mut jobs: Vec<_> = (0..7).flat_map(|h| [(h, 0), (h, 1)]).collect();
        jobs.shuffle(&mut rng);
        for (h, f) in jobs {
            if h == 6 {
                r.empty[f] = choose(1 - m, 4, f, "None", &mut call)?;
            } else if let Some(mem) = demonstration(r.demo[h]) {
                r.transfer[h][f] = choose(1 - m, 4, f, &mem, &mut call)?;
            }
        }
    }
    Ok(json!({"records":runs,"scores":runs.each_ref().map(score)}))
}
fn bit(p: Pair, i: usize) -> Option<usize> {
    let x = p[0]?[i];
    (x == p[1]?[i]).then_some(x)
}
fn stable(p: Pair) -> Batch {
    p[0].filter(|_| p[0] == p[1])
}
fn agreement(a: Pair, b: Pair) -> usize {
    (0..4)
        .filter(|&i| bit(a, i).is_some_and(|x| bit(b, i) == Some(x)))
        .count()
}
fn identify(g: &Group, p: Pair) -> Option<usize> {
    stable(p)?;
    let scores = g.map(|e| agreement(e, p));
    let best = scores.iter().max()?;
    let mut ids = scores.iter().enumerate().filter(|(_, s)| *s == best);
    let id = ids.next()?.0;
    stable(g[id])?;
    ids.next().is_none().then_some(id)
}
fn tail(ids: &[Option<usize>; 6], labels: &mut [usize; 6], i: usize, n: usize) -> usize {
    if i == 6 {
        return usize::from(
            ids.iter()
                .zip(labels.iter())
                .filter(|(a, b)| **a == Some(**b))
                .count()
                >= n,
        );
    }
    let mut total = 0;
    for j in i..6 {
        labels.swap(i, j);
        total += tail(ids, labels, i + 1, n);
        labels.swap(i, j);
    }
    total
}
fn unique(values: impl Iterator<Item = Option<String>>) -> usize {
    values.flatten().collect::<BTreeSet<_>>().len()
}

fn assess(r: &Run, g: Group) -> Value {
    let ids = g.map(|p| identify(&r.enrol, p));
    let hits = ids
        .iter()
        .enumerate()
        .filter(|(h, id)| **id == Some(*h))
        .count();
    let upper = tail(&ids, &mut [0, 1, 2, 3, 4, 5], 0, hits);
    let twins = g
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|t| matches!((bit(t[0],3),bit(t[1],3)),(Some(a),Some(b)) if a!=b))
        .count();
    let (mut same, mut other, mut correct, mut joint, mut agree, mut consistent) =
        (0, 0, 0, 0, 0, 0);
    for (h, p) in g.into_iter().enumerate() {
        for (k, e) in r.enrol.iter().enumerate() {
            if k == h {
                same += agreement(*e, p)
            } else {
                other += agreement(*e, p)
            }
        }
        agree += agreement(r.source[h], p);
        for (i, want) in key(h).into_iter().enumerate() {
            consistent += usize::from(bit(p, i).is_some());
            if bit(p, i) == Some(want) {
                correct += 1;
                joint += usize::from(bit(r.source[h], i) == Some(want));
            }
        }
    }
    json!({"ids":ids,"hits":hits,"upper":upper,"twins":twins,"same":same,"other":other,"correct":correct,"joint":joint,"agree":agree,"stable":consistent,"distinct":hits>=5&&upper<=18&&twins>=2})
}
fn score(r: &Run) -> Value {
    let source = assess(r, r.source);
    let target = assess(r, r.transfer);
    let empty = assess(r, [r.empty; 6]);
    let swapped = assess(r, std::array::from_fn(|h| r.transfer[h ^ 1]));
    let copy = assess(r, r.demo.map(|b| [b; 2]));
    let rank = assess(r, r.demo.map(|b| [b.map(|[a, b, c, _]| [a, b, c, a]); 2]));
    let pass = source["distinct"] == true
        && target["distinct"] == true
        && target["joint"].as_u64().is_some_and(|n| {
            n >= 18
                && [&empty, &swapped]
                    .iter()
                    .all(|v| v["joint"].as_u64().is_some_and(|x| n > x))
        });
    json!({"source":source,"transfer":target,"empty":empty,"swapped":swapped,"copy":copy,"ordinary":rank,"pass":pass,"initial_histories":unique((0..6).map(|h|journal(0,h,r.opening))),"complete_histories":unique(r.history.iter().cloned()),"demos":unique(r.demo.map(demonstration).into_iter())})
}
