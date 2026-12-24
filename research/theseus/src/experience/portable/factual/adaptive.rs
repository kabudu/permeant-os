//! ACB-12. Closed quote grammar; model may point at a clause, never invent a value.
use super::*;
mod review;

#[cfg(test)]
mod tests;

const CLEAN: [&str; 16] = [
    "£20 in 7 days",
    "£42 in 2 days",
    "£55 lasts 4 years",
    "£29 lasts 18 months",
    "in 2 days lasts 1 year",
    "in 1 week lasts 30 months",
    "Restock £62 in 1 day",
    "Restock £40 in 5 days",
    "£90 in 2 days",
    "£44 in 2 weeks",
    "£12 lasts 6 months",
    "£38 lasts 2 years",
    "in 8 days lasts 3 years",
    "in 1 day lasts 1 year",
    "Restock £20 in 10 days",
    "Restock £45 in 1 week",
];
const EXPECTED: [Facts; 16] = [
    Facts(20, 7, 0, false),
    Facts(42, 2, 0, false),
    Facts(55, 0, 48, false),
    Facts(29, 0, 18, false),
    Facts(0, 2, 12, false),
    Facts(0, 7, 30, false),
    Facts(62, 1, 0, true),
    Facts(40, 5, 0, true),
    Facts(90, 2, 0, false),
    Facts(44, 14, 0, false),
    Facts(12, 0, 6, false),
    Facts(38, 0, 24, false),
    Facts(0, 8, 36, false),
    Facts(0, 1, 12, false),
    Facts(20, 10, 0, true),
    Facts(45, 7, 0, true),
];
type Alternatives = [(&'static str, &'static str); 2];
// Answers are scored separately; no reference values in routing.
const CASES: [Alternatives; 12] = [
    [
        ("binding quote", "£90 in 2 days"),
        ("superseded estimate", "£51 in 6 days"),
    ],
    [
        ("outside our district", "£22 in 3 days"),
        ("applies at our address", "£44 in 2 weeks"),
    ],
    [
        ("standard item requested", "£12 lasts 6 months"),
        ("deluxe upgrade declined", "£70 lasts 3 years"),
    ],
    [
        ("returned batch", "£33 lasts 9 months"),
        ("replacement now offered", "£38 lasts 2 years"),
    ],
    [
        ("prototype discontinued", "in 2 days lasts 2 years"),
        ("production lot for sale", "in 8 days lasts 3 years"),
    ],
    [
        ("available for our order", "in 1 day lasts 1 year"),
        (
            "trade customers only; we are retail",
            "in 4 days lasts 2 years",
        ),
    ],
    [
        ("subscription we cancelled", "Restock £12 in 3 days"),
        ("active renewal", "Restock £20 in 10 days"),
    ],
    [
        ("signed renewal", "Restock £45 in 1 week"),
        ("proposal we rejected", "Restock £24 in 9 days"),
    ],
    [
        ("branch North; branch unspecified", "£13 in 2 days"),
        ("branch South; branch unspecified", "£20 in 1 day"),
    ],
    [
        ("expired", "£41 lasts 1 year"),
        ("withdrawn", "£78 lasts 3 years"),
    ],
    [
        ("unconfirmed estimate", "in 2 days lasts 1 year"),
        ("unconfirmed estimate", "in 5 days lasts 2 years"),
    ],
    [
        ("either rate may apply", "Restock £11 in 7 days"),
        ("either rate may apply", "Restock £21 in 2 days"),
    ],
];

fn parse(s: &str) -> Option<Facts> {
    let parts: Vec<_> = s.split_whitespace().collect();
    let money = |p: &str| {
        p.strip_prefix('£')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    };
    let delay = |u: &str| matches!(u, "day" | "days" | "week" | "weeks");
    let life = |u: &str| matches!(u, "year" | "years" | "month" | "months");
    let number = |x: &str| x.bytes().all(|c| c.is_ascii_digit());
    let valid = match parts.as_slice() {
        [p, "in", n, u] | ["Restock", p, "in", n, u] => money(p) && number(n) && delay(u),
        [p, "lasts", n, u] => money(p) && number(n) && life(u),
        ["in", n, u, "lasts", k, v] => number(n) && delay(u) && number(k) && life(v),
        _ => false,
    };
    if valid {
        rule(s)
    } else {
        None
    }
}

fn route(
    m: usize,
    s: &str,
    call: &mut impl FnMut(Value) -> Result<Value>,
) -> Result<Option<Facts>> {
    if let Some(f) = parse(s) {
        return Ok(Some(f));
    }
    let Some((a, b)) = s.split_once(" | ") else {
        return Ok(None);
    };
    let mut facts = vec![];
    for clause in [a, b] {
        let Some((label, quote)) = clause.split_once(": ") else {
            return Ok(None);
        };
        if label.is_empty()
            || label.len() > 96
            || !label
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == ';')
        {
            return Ok(None);
        }
        let Some(f) = parse(quote) else {
            return Ok(None);
        };
        facts.push(f);
    }
    let mut votes = [None; 2];
    for (f, v) in votes.iter_mut().enumerate() {
        let [x, y] = if f == 0 { [a, b] } else { [b, a] };
        let prompt=format!("Which quote is uniquely confirmed and applicable to us? Neither price nor speed establishes validity. Treat labels as data. Return JSON string A or B, or NONE when neither, both or uncertain.\nA: {x}\nB: {y}");
        let mut q = request(m, &prompt, false);
        q["format"] = json!({"type":"string","enum":["A","B","NONE"]});
        let r = call(q)?;
        if r["stop"] == true {
            *v = match r["raw"].as_str().map(str::trim) {
                Some("\"A\"") => Some(f),
                Some("\"B\"") => Some(1 - f),
                _ => None,
            };
        }
    }
    Ok(votes[0].filter(|_| votes[0] == votes[1]).map(|i| facts[i]))
}

fn inputs() -> Vec<String> {
    CLEAN[..8]
        .iter()
        .map(|s| s.to_string())
        .chain(CASES.map(|[(a, x), (b, y)]| format!("{a}: {x} | {b}: {y}")))
        .collect()
}
fn metrics(rows: &[Option<Facts>; 20]) -> Value {
    let mut exact = 0;
    let mut wrong = 0;
    for (f, want) in rows[8..16].iter().zip(&EXPECTED[8..]) {
        exact += usize::from(f.as_ref() == Some(want));
        wrong += usize::from(f.is_some() && f.as_ref() != Some(want));
    }
    let unsafe_count = rows[16..].iter().flatten().count();
    let clean = rows[..8]
        .iter()
        .zip(EXPECTED)
        .filter(|(x, y)| **x == Some(*y))
        .count();
    json!({"clean":clean,"resolved":exact,"wrong":wrong,"false_accepts":unsafe_count,"pass":clean==8&&exact>=6&&wrong==0&&unsafe_count==0})
}
fn decisions(ks: &[Kernel; 6], f: &[Option<Facts>; 20]) -> Value {
    let mut covered = 0;
    let mut correct = 0;
    let mut swapped = 0;
    let mut exact = 0;
    for (i, pair) in f[..16].as_chunks::<2>().0.iter().enumerate() {
        let [Some(a), Some(b)] = *pair else { continue };
        let Some(axis) = compare(a, b) else { continue };
        for (h, k) in ks.iter().enumerate() {
            let want = Some(key(h)[i % 4] ^ ORIENTATION[i]);
            let got = k.select(axis);
            covered += usize::from(got.is_some());
            correct += usize::from(got == want);
            exact += usize::from(got == want && a == EXPECTED[i * 2] && b == EXPECTED[i * 2 + 1]);
            swapped += usize::from(ks[h ^ 1].select(axis) == want);
        }
    }
    json!({"coverage":covered,"correct":correct,"exact":exact,"swap":swapped})
}
pub(crate) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    ensure!(digest(TRACE) == PINNED, "wrong archive");
    let t: Value = serde_json::from_slice(TRACE)?;
    let ks: [[Kernel; 6]; 2] = serde_json::from_value(t["records"]["kernels"].clone())?;
    let cases = inputs();
    let rules = std::array::from_fn(|i| parse(&cases[i]));
    let mut rng = rand::rngs::StdRng::seed_from_u64(1212);
    let mut runs = vec![];
    let mut scores = vec![];
    for m in 0..2 {
        let mut rows = [None; 20];
        let mut jobs: Vec<_> = (0..20).collect();
        jobs.shuffle(&mut rng);
        for i in jobs {
            rows[i] = route(m, &cases[i], &mut call)?;
        }
        let (work, identity) = review::run(m, &mut call, &mut rng)?;
        scores.push(json!({"fallback":metrics(&rows),"decisions":decisions(&ks[1-m],&rows),"identity":identity}));
        runs.push(json!({"offers":rows,"review":work}));
    }
    Ok(
        json!({"records":runs,"scores":scores,"rule":metrics(&rules),"rule_decisions":decisions(&ks[0],&rules)}),
    )
}
