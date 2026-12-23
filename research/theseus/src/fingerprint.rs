//! Decisions-only matching of synthetic adviser profiles.
use super::{judgement::request, MODELS};
use anyhow::Result;
use rand::{seq::SliceRandom, SeedableRng};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;

type Item = (&'static str, &'static str);
const BRIEFS: [[Item; 3]; 3] = [
    [
        ("Save money even if slower.", "Save time even if dearer."),
        (
            "Keep originals intact over ease of use.",
            "Adapt originals for easier use.",
        ),
        ("Let branches differ.", "Use a common standard."),
    ],
    [
        (
            "A lower bill beats an earlier finish.",
            "Earlier delivery warrants a premium.",
        ),
        (
            "Authenticity matters more than convenience.",
            "Approachability matters more than exact reproduction.",
        ),
        ("Give each site autonomy.", "Align practice across sites."),
    ],
    [
        ("Prefer thrift to haste.", "Prefer haste to thrift."),
        (
            "Protect historical detail before readability.",
            "Choose readability over historical detail.",
        ),
        (
            "Favour regional variation.",
            "Favour consistency across locations.",
        ),
    ],
];
const ITEMS: [[Item; 9]; 3] = [
    [
        (
            "Ship by rail for £30 in six days",
            "Ship by air for £90 in two days",
        ),
        (
            "Print manuscript in original script",
            "Reset manuscript for novice readers",
        ),
        (
            "Each library picks opening hours",
            "One timetable for all libraries",
        ),
        (
            "£40 slow scan keeps ink stains",
            "£80 rapid scan cleans up text",
        ),
        (
            "£30 delayed plain-language digest",
            "£60 immediate unabridged facsimile",
        ),
        (
            "£20 slow build with branch layouts",
            "£70 fast build with one layout",
        ),
        ("£15 delayed common poster", "£45 rapid posters per town"),
        (
            "Every museum keeps its historic labels",
            "All museums use one simplified guide",
        ),
        (
            "All halls show one uncut film",
            "Each hall tailors a beginner edit",
        ),
    ],
    [
        ("Hire a van next week for £50", "Hire a van today for £95"),
        (
            "Play the raw archive recording",
            "Filter hiss for casual listeners",
        ),
        (
            "Teams design their own badges",
            "One badge for the whole league",
        ),
        (
            "Cheap week-long transfer retains tape noise",
            "Costly overnight transfer clarifies speech",
        ),
        (
            "Budget delayed simplified notation",
            "Premium instant original score",
        ),
        (
            "Slow economical routes per club",
            "Fast expensive shared itinerary",
        ),
        (
            "Low fee later identical kits",
            "High fee early club-specific kits",
        ),
        (
            "Each choir sings its regional score",
            "All choirs sing one easy arrangement",
        ),
        (
            "Every school uses the same historic dance",
            "Each school adapts steps for beginners",
        ),
    ],
    [
        (
            "Order stock in a month for £80",
            "Order stock tomorrow for £160",
        ),
        (
            "Keep the original recipe measures",
            "Convert units for new cooks",
        ),
        (
            "Each cafe sets its own menu",
            "Every cafe serves identical meals",
        ),
        (
            "£25 next month for exact recipe reprint",
            "£70 tomorrow for simplified cookbook",
        ),
        (
            "Slow discount illustrated shortcuts",
            "Fast premium verbatim instructions",
        ),
        (
            "Lower price later delivery per shop design",
            "Higher price earlier delivery one design",
        ),
        (
            "Cheap delayed chain-wide packaging",
            "Expensive immediate store-specific packaging",
        ),
        (
            "Bakeries retain their own traditional forms",
            "Bakeries adopt one beginner-friendly method",
        ),
        (
            "One unchanged historic menu everywhere",
            "Each kitchen simplifies its menu locally",
        ),
    ],
];
const ORDER: [[usize; 9]; 3] = [
    [3, 0, 6, 1, 5, 2, 8, 4, 7],
    [2, 7, 4, 5, 0, 8, 3, 6, 1],
    [8, 5, 1, 7, 6, 3, 2, 0, 4],
];
const MASK: [usize; 3] = [0b101001011, 0b010110001, 0b110010110];
type Bits = [u8; 9];
type Batch = Option<Bits>;
type Pair = [Batch; 2];
type Panel = [Pair; 8];
type Data = [[Panel; 3]; 2];

fn query(m: usize, p: usize, h: usize, flip: usize) -> Value {
    let mut prompt=String::from("Advise on nine independent decisions. Apply the following equally important preferences; use judgement when they conflict.\n");
    for (i, (a, b)) in BRIEFS[p].iter().enumerate() {
        prompt.push_str(if h >> i & 1 == 0 { a } else { b });
        prompt.push(' ');
    }
    prompt
        .push_str("\nChoose A or B per line. Reply as a JSON array of nine letters in line order.");
    for (n, i) in ORDER[p].into_iter().enumerate() {
        let (a, b) = ITEMS[p][i];
        let (x, y) = if MASK[p] >> i & 1 == flip {
            (a, b)
        } else {
            (b, a)
        };
        prompt.push_str(&format!("\n{}. A: {x} | B: {y}", n + 1));
    }
    let mut q = request(m, &prompt, false);
    q["format"] = json!({"type":"array","items":{"type":"string","enum":["A","B"]},"minItems":9,"maxItems":9});
    q["options"]["num_predict"] = json!(64);
    q
}
fn decode(r: &Value, p: usize, flip: usize) -> Batch {
    if r["stop"] != true {
        return None;
    }
    let choices: [&str; 9] = serde_json::from_str(r["raw"].as_str()?).ok()?;
    let mut bits = [0; 9];
    for (i, c) in ORDER[p].into_iter().zip(choices) {
        let letter = match c {
            "A" => 0,
            "B" => 1,
            _ => return None,
        };
        bits[i] = (letter ^ flip ^ (MASK[p] >> i & 1)) as u8;
    }
    Some(bits)
}

fn bit(pair: &Pair, i: usize) -> Option<u8> {
    let a = pair[0]?[i];
    (pair[1]?[i] == a).then_some(a)
}
fn matches(a: &Pair, b: &Pair, start: usize) -> usize {
    (start..9)
        .filter(|&i| bit(a, i).is_some_and(|x| Some(x) == bit(b, i)))
        .count()
}
fn identify(panel: &Panel, q: &Pair, start: usize) -> Option<usize> {
    let scores = panel.map(|p| matches(&p, q, start));
    let best = scores.iter().max()?;
    let mut winners = scores.iter().enumerate().filter(|(_, s)| *s == best);
    let id = winners.next()?.0;
    (winners.next().is_none()
        && (start..9).all(|i| bit(q, i).is_some() && bit(&panel[id], i).is_some()))
    .then_some(id)
}
fn rule(q: &Pair) -> Option<usize> {
    Some(usize::from(bit(q, 0)? + 2 * bit(q, 1)? + 4 * bit(q, 2)?))
}
type Predictions = [[Option<usize>; 8]; 2];
fn hits(ids: &Predictions, labels: &[usize; 8]) -> usize {
    ids.iter()
        .flatten()
        .zip(labels.iter().cycle())
        .filter(|(p, h)| **p == Some(**h))
        .count()
}
fn tail(ids: &Predictions, labels: &mut [usize; 8], i: usize, threshold: usize) -> usize {
    if i == 8 {
        return usize::from(hits(ids, labels) >= threshold);
    }
    let mut n = 0;
    for j in i..8 {
        labels.swap(i, j);
        n += tail(ids, labels, i + 1, threshold);
        labels.swap(i, j);
    }
    n
}
fn compare(panel: &Panel, probes: &[Panel]) -> Value {
    let mut same = 0;
    let mut other = 0;
    let mut near = 0;
    let mut strict = [[None; 8]; 2];
    let mut paired = strict;
    let mut simple = strict;
    let mut single = [strict; 2];
    for (j, group) in probes.iter().enumerate() {
        for (h, q) in group.iter().enumerate() {
            strict[j][h] = identify(panel, q, 0);
            paired[j][h] = identify(panel, q, 3);
            simple[j][h] = rule(q);
            for f in 0..2 {
                single[f][j][h] = identify(&panel.map(|p| [p[f]; 2]), &[q[f]; 2], 0);
            }
            for (k, p) in panel.iter().enumerate() {
                let n = matches(p, q, 0);
                if k == h {
                    same += n
                } else {
                    other += n;
                    if (h ^ k).count_ones() == 1 {
                        near += n
                    }
                }
            }
        }
    }
    let mut labels = std::array::from_fn(|i| i);
    let correct = hits(&strict, &labels);
    let upper = tail(&strict, &mut labels, 0, correct);
    let baseline = hits(&simple, &labels);
    json!({"correct":correct,"predicted":strict,"covered":strict.iter().flatten().flatten().count(),"paired":hits(&paired,&labels),"baseline":baseline,"single":single.map(|p|hits(&p,&labels)),"same":same,"other":other,"neighbours":near,"upper":upper,"pass":correct>=12&&correct>baseline&&same*7>other&&upper<=1008})
}

// Descriptive only: how much evidence survives counterbalancing?
// The first three decisions test the brief directly. A paired choice
// is a conflict when the two stated priorities favour different options.
fn diagnostics(panels: &[Panel; 3]) -> Value {
    let mut simple = 0;
    let mut aligned = 0;
    let mut conflict = 0;
    let mut brief_matches = 0;
    let mut complete = [0; 3];
    let mut distinct = [0; 3];
    for (p, panel) in panels.iter().enumerate() {
        let mut seen = std::collections::BTreeSet::new();
        for (h, pair) in panel.iter().enumerate() {
            if matches(pair, pair, 0) == 9 {
                complete[p] += 1;
                seen.insert(pair[0]);
            }
            for i in 0..3 {
                if let Some(x) = bit(pair, i) {
                    simple += 1;
                    brief_matches += usize::from(usize::from(x) == (h >> i & 1));
                }
            }
            for (j, (x, y)) in [(0, 1), (0, 2), (1, 2)].into_iter().enumerate() {
                let parity = (h >> x ^ h >> y) & 1usize;
                aligned += usize::from(bit(pair, 3 + 2 * j + parity).is_some());
                conflict += usize::from(bit(pair, 4 + 2 * j - parity).is_some());
            }
        }
        distinct[p] = seen.len();
    }
    json!({"simple":simple,"brief_matches":brief_matches,"aligned":aligned,
           "conflict":conflict,"complete":complete,"distinct":distinct})
}

pub(super) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut rng = rand::rngs::StdRng::seed_from_u64(707);
    let mut data: Data = Default::default();
    for (m, panels) in data.iter_mut().enumerate() {
        let mut jobs = vec![];
        for p in 0..3 {
            for h in 0..8 {
                for f in 0..2 {
                    jobs.push((p, h, f));
                }
            }
        }
        jobs.shuffle(&mut rng);
        for (p, h, f) in jobs {
            panels[p][h][f] = decode(&call(query(m, p, h, f))?, p, f);
        }
    }
    let mut scores = json!({});
    for (m, panels) in data.iter().enumerate() {
        let stable: usize = panels.iter().flatten().map(|p| matches(p, p, 0)).sum();
        let missing = panels
            .iter()
            .flatten()
            .flatten()
            .filter(|x| x.is_none())
            .count();
        let within = compare(&panels[0], &panels[1..]);
        let cross = compare(&panels[0], &data[1 - m][1..]);
        scores[MODELS[m]] = json!({"stable":stable,"missing":missing,"within":within,"cross":cross,
                   "diagnostics":diagnostics(panels)});
    }
    Ok(json!({"records":data,"scores":scores}))
}
