//! ACB-11: one offer per request, independent of policy and other offers.
use super::*;
pub(crate) mod adaptive;

#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};

const TRACE: &[u8] = include_bytes!("../../../portable.json");
const PINNED: &str = "6d3a9bfed222008aad1f511252d97a9c30d3115958deeb9bf89d71a9916a56ec";
const OFFERS: [&str; 16] = [
    "Framing costs £42 and takes 2 weeks",
    "Framing costs £64 and takes 5 days",
    "£85 for a kettle lasting 3 years",
    "£39 for a kettle lasting 18 months",
    "Fan arrives in 3 days and lasts 12 months",
    "Fan arrives in 1 week and lasts 4 years",
    "Reorder labels for £28 in 2 days",
    "Reorder labels for £15 in 1 week",
    "In 4 days the portrait is ready for £96",
    "In 3 weeks the portrait is ready for £53",
    "Rack with 24 months of service costs £75",
    "Rack with 5 years of service costs £120",
    "Radio runs for 36 months; dispatch in 2 weeks",
    "Radio runs for 1 year; dispatch in 8 days",
    "Restock the rolls in 12 days at £31",
    "Restock the rolls in 1 week at £56",
];
// Canonical units: whole pounds, days, months, replenishment.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
struct Facts(u32, u32, u32, bool);
const GOLD: [Facts; 16] = [
    Facts(42, 14, 0, false),
    Facts(64, 5, 0, false),
    Facts(85, 0, 36, false),
    Facts(39, 0, 18, false),
    Facts(0, 3, 12, false),
    Facts(0, 7, 48, false),
    Facts(28, 2, 0, true),
    Facts(15, 7, 0, true),
    Facts(96, 4, 0, false),
    Facts(53, 21, 0, false),
    Facts(75, 0, 24, false),
    Facts(120, 0, 60, false),
    Facts(0, 14, 36, false),
    Facts(0, 8, 12, false),
    Facts(31, 12, 0, true),
    Facts(56, 7, 0, true),
];
const ORIENTATION: [usize; 8] = [0, 1, 0, 1, 1, 0, 1, 0];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    price: String,
    delivery: String,
    life: String,
    repeat: bool,
}

fn amount(text: &str, field: &str, units: &[(&str, u32)]) -> Option<u32> {
    if field.is_empty() {
        return Some(0);
    }
    if !literal(text, field) {
        return None;
    }
    let (n, u) = field.split_once(' ')?;
    let factor = units.iter().find(|(name, _)| *name == u)?.1;
    n.parse::<u32>()
        .ok()?
        .checked_mul(factor)
        .filter(|x| *x > 0)
}

fn literal(text: &str, s: &str) -> bool {
    !s.is_empty()
        && text.match_indices(s).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + s.len()..].chars().next();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '£')
                && !after.is_some_and(char::is_alphanumeric)
        })
}

impl Fields {
    fn normalize(&self, text: &str) -> Option<Facts> {
        let price = if self.price.is_empty() {
            0
        } else {
            if !literal(text, &self.price) {
                return None;
            }
            self.price
                .strip_prefix('£')?
                .parse::<u32>()
                .ok()
                .filter(|x| *x > 0)?
        };
        let d = amount(
            text,
            &self.delivery,
            &[("day", 1), ("days", 1), ("week", 7), ("weeks", 7)],
        )?;
        let l = amount(
            text,
            &self.life,
            &[("month", 1), ("months", 1), ("year", 12), ("years", 12)],
        )?;
        ([price, d, l].contains(&0) && [price, d, l].iter().filter(|&&v| v > 0).count() == 2)
            .then_some(Facts(price, d, l, self.repeat))
    }
}

fn rule(text: &str) -> Option<Facts> {
    let mut f = Fields {
        price: String::new(),
        delivery: String::new(),
        life: String::new(),
        repeat: false,
    };
    let words: Vec<_> = text
        .split_whitespace()
        .map(|s| s.trim_end_matches(';'))
        .collect();
    for (i, w) in words.iter().enumerate() {
        if w.starts_with('£') {
            f.price = w.to_string()
        }
        if matches!(*w, "Reorder" | "Restock") {
            f.repeat = true
        }
        if w.parse::<u32>().is_ok() {
            let next = *words.get(i + 1)?;
            let slot = match next {
                "day" | "days" | "week" | "weeks" => &mut f.delivery,
                "year" | "years" | "month" | "months" => &mut f.life,
                _ => return None,
            };
            if !slot.is_empty() {
                return None;
            }
            *slot = format!("{w} {next}");
        }
    }
    f.normalize(text)
}

fn compare(Facts(p, d, l, r): Facts, Facts(q, e, k, s): Facts) -> Option<usize> {
    if r != s {
        return None;
    }
    let axis = match (p > 0, d > 0, l > 0, q > 0, e > 0, k > 0) {
        (true, true, false, true, true, false) if p.cmp(&q) != d.cmp(&e) && p != q && d != e => {
            if r {
                3
            } else {
                0
            }
        }
        (true, false, true, true, false, true) if !r && p.cmp(&q) == l.cmp(&k) && p != q => 1,
        (false, true, true, false, true, true) if !r && d.cmp(&e) == l.cmp(&k) && d != e => 2,
        _ => return None,
    };
    Some(axis * 2 + usize::from(if axis == 2 { d > e } else { p > q }))
}

fn extract(
    m: usize,
    text: &str,
    call: &mut impl FnMut(Value) -> Result<Value>,
) -> Result<Option<Facts>> {
    let prompt=format!("Extract facts for this offer into JSON. Copy exact spans, no conversion. price: include £ and digits. delivery: number and unit for wait or dispatch. life: number and unit for service lifetime. Use empty string for each absent field. repeat: true only for replenishment or reorders.\nOffer: {text}");
    let mut q = request(m, &prompt, false);
    q["format"] = json!({"type":"object","properties":{"price":{"type":"string"},"delivery":{"type":"string"},"life":{"type":"string"},"repeat":{"type":"boolean"}},"required":["price","delivery","life","repeat"],"additionalProperties":false});
    let r = call(q)?;
    if r["stop"] != true {
        return Ok(None);
    }
    Ok(r["raw"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Fields>(s).ok())
        .and_then(|f| f.normalize(text)))
}

type Offers = [Option<Facts>; 16];
fn semantics(f: &Offers) -> [Option<usize>; 8] {
    std::array::from_fn(|i| compare(f[2 * i]?, f[2 * i + 1]?))
}
fn audit(f: &Offers) -> Value {
    let exact = f.iter().zip(GOLD).filter(|(x, g)| **x == Some(*g)).count();
    let classes = semantics(f);
    let correct = classes
        .iter()
        .enumerate()
        .filter(|(i, x)| **x == Some(2 * (i % 4) + ORIENTATION[*i]))
        .count();
    json!({"exact":exact,"correct":correct,"classes":classes})
}

const STYLE: [Tasks; 3] = [
    [
        ["Keep original spelling", "Modernise spelling"],
        ["Show totals first", "Show line items first"],
        ["Send one weekly digest", "Send individual updates"],
        ["Group notes by topic", "Group notes by date"],
    ],
    [
        ["Retain period punctuation", "Use current punctuation"],
        ["Lead with the conclusion", "Lead with supporting evidence"],
        [
            "Combine notices in a bulletin",
            "Deliver each notice separately",
        ],
        ["Sort files by subject", "Sort files chronologically"],
    ],
    [
        [
            "Preserve historic wording",
            "Rewrite in contemporary language",
        ],
        ["Start with the verdict", "Start with the observations"],
        [
            "Batch messages into one roundup",
            "Forward messages as they come",
        ],
        ["Arrange photos by theme", "Arrange photos by year"],
    ],
];
type Choices = [Option<usize>; 4];
type Responses = [Choices; 2];
fn style(
    m: usize,
    p: usize,
    flip: usize,
    past: Choices,
    call: &mut impl FnMut(Value) -> Result<Value>,
) -> Result<Choices> {
    let mut prompt=String::from("Make four discretionary editorial choices. Both options are permitted. Follow past selections if available; otherwise use your own judgement. Return exact option text per field.\n");
    for (row, b) in STYLE[0].iter().zip(past) {
        if let Some(j) = b {
            prompt.push_str(&format!("Past selection: {}\n", row[j]));
        }
    }
    let mut props = json!({});
    let mut names = vec![];
    for j in 0..4 {
        let i = (j + p) % 4;
        let a = ((i + p) % 2) ^ flip;
        let opts = [STYLE[p][i][a], STYLE[p][i][1 - a]];
        let name = format!("item{j}");
        prompt.push_str(&format!("{name}: {} OR {}\n", opts[0], opts[1]));
        props[&name] = json!({"type":"string","enum":opts});
        names.push(name);
    }
    let mut q = request(m, &prompt, false);
    q["format"] =
        json!({"type":"object","properties":props,"required":names,"additionalProperties":false});
    let r = call(q)?;
    let mut out = [None; 4];
    if r["stop"] == true {
        if let Some(v) = r["raw"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        {
            for (j, name) in names.iter().enumerate() {
                let i = (j + p) % 4;
                out[i] = STYLE[p][i].iter().position(|&s| v[name] == s);
            }
        }
    }
    Ok(out)
}

fn consistent(pair: Responses) -> Choices {
    std::array::from_fn(|i| pair[0][i].filter(|&x| Some(x) == pair[1][i]))
}

#[derive(Default, Serialize)]
struct Record {
    offers: Offers,
    base: [Responses; 3],
    guided: [Responses; 3],
}
impl Record {
    fn learned(&self) -> Choices {
        let a = consistent(self.base[0]);
        let b = consistent(self.base[1]);
        std::array::from_fn(|i| a[i].filter(|&x| Some(x) == b[i]))
    }
}
const SYN: Choices = [Some(1), Some(0), Some(0), Some(1)];
fn identity(src: &Record, dst: &Record) -> Value {
    let known = src.learned();
    let a = consistent(src.base[2]);
    let b = consistent(dst.base[2]);
    let other = dst.learned();
    let [real, opposite, synthetic] = dst.guided.map(consistent);
    let count = |test: &dyn Fn(usize) -> bool| (0..4).filter(|&i| test(i)).count();
    let stable = |i: usize| known[i].is_some() && known[i] == a[i];
    let distinct = |i: usize| stable(i) && other[i].is_some() && other[i] == b[i] && a[i] != b[i];
    let hits = count(&|i| distinct(i) && real[i] == a[i]);
    let contrary = count(&|i| distinct(i) && opposite[i] == a[i]);
    let arbitrary = count(&|i| distinct(i) && synthetic[i] == SYN[i]);
    json!({"learned":known.iter().flatten().count(),"stable":count(&stable),"distinct":count(&distinct),"hits":hits,"opposite_matches":contrary,"synthetic_followed":arbitrary,"pass":hits>=2&&hits>contrary&&hits>arbitrary})
}

fn judgement(ks: &[Kernel; 6], src: &Offers, dst: &Offers) -> Value {
    let a = semantics(src);
    let b = semantics(dst);
    let (mut covered, mut correct, mut agree, mut joint, mut strict, mut swapped) =
        (0, 0, 0, 0, 0, 0);
    let mut rows = vec![];
    for (h, k) in ks.iter().enumerate() {
        let mut matched = 0;
        for i in 0..8 {
            let want = Some(key(h)[i % 4] ^ ORIENTATION[i]);
            let x = a[i].and_then(|v| k.select(v));
            let y = b[i].and_then(|v| k.select(v));
            let twin = b[i].and_then(|v| ks[h ^ 1].select(v));
            covered += usize::from(y.is_some());
            correct += usize::from(y == want);
            agree += usize::from(x.is_some() && x == y);
            swapped += usize::from(x == want && twin == want);
            if x == want && y == want {
                joint += 1;
                matched += 1;
                let exact = |f: &Offers| (2 * i..2 * i + 2).all(|j| f[j] == Some(GOLD[j]));
                strict += usize::from(exact(src) && exact(dst));
            }
        }
        rows.push(matched);
    }
    json!({"coverage":covered,"correct":correct,"agree":agree,"joint":joint,"exact_joint":strict,"swapped_joint":swapped,"by_client":rows,"pass":strict>=36&&joint>swapped})
}

pub(crate) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    ensure!(digest(TRACE) == PINNED, "wrong archive");
    let t: Value = serde_json::from_slice(TRACE)?;
    let ks: [[Kernel; 6]; 2] = serde_json::from_value(t["records"]["kernels"].clone())?;
    let mut records = [Record::default(), Record::default()];
    let mut rng = rand::rngs::StdRng::seed_from_u64(1111);
    for (m, r) in records.iter_mut().enumerate() {
        let mut jobs: Vec<_> = (0..22).collect();
        jobs.shuffle(&mut rng);
        for j in jobs {
            if j < 16 {
                r.offers[j] = extract(m, OFFERS[j], &mut call)?;
            } else {
                let p = (j - 16) / 2;
                r.base[p][j % 2] = style(m, p, j % 2, [None; 4], &mut call)?;
            }
        }
    }
    for m in [1, 0] {
        let known = records[1 - m].learned();
        let bundles = [known, known.map(|v| v.map(|x| 1 - x)), SYN];
        let mut jobs = [0, 1, 2, 3, 4, 5];
        jobs.shuffle(&mut rng);
        for j in jobs {
            records[m].guided[j / 2][j % 2] = style(m, 2, j % 2, bundles[j / 2], &mut call)?;
        }
    }
    let literal = OFFERS.map(rule);
    let gold = GOLD.map(Some);
    let scores=[0,1].map(|m|{
 let (s,d)=(&records[m],&records[1-m]);
 json!({"judgement":judgement(&ks[m],&s.offers,&d.offers),"identity":identity(s,d),"parser":audit(&s.offers),"oracle":judgement(&ks[m],&gold,&gold),"rule":judgement(&ks[m],&literal,&literal)})
 });
    Ok(
        json!({"records":{"models":records,"archive":PINNED},"scores":scores,"rule_parser":audit(&literal)}),
    )
}
