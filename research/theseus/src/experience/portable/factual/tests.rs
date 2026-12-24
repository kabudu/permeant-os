use super::*;

#[test]
fn no_repeat_life_policy() {
    assert_eq!(compare(Facts(0, 3, 12, true), Facts(0, 7, 48, true)), None);
    assert_eq!(
        compare(Facts(0, 3, 12, false), Facts(0, 7, 48, false)),
        Some(4)
    );
}

#[test]
fn phase_eleven_replay() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    let bytes = include_bytes!("../../../../factual.json");
    assert_eq!(
        digest(bytes),
        "d7c8fac68530fc4ba1eee011d9854036ba691b270fd8f4f4676923d8bf33169b"
    );
    let mut trace: Value = serde_json::from_slice(bytes)?;
    let v = replay_phase(&trace, Phase::Factual)?;
    for (m, (exact, target)) in [(0, 48), (16, 0)].into_iter().enumerate() {
        let s = &v["scores"][m];
        assert_eq!(s["parser"]["exact"], exact);
        assert_eq!(s["judgement"]["correct"], target);
        assert_eq!(s["judgement"]["exact_joint"], 0);
        assert_eq!(s["identity"]["distinct"], 0);
        assert_eq!(s["rule"]["exact_joint"], 48);
    }
    trace["records"]["models"][1]["offers"][0][3] = json!(true);
    assert!(replay_phase(&trace, Phase::Factual).is_err());
    Ok(())
}

#[test]
fn one_missing_fact_affects_only_one_pair() -> Result<()> {
    let t: Value = serde_json::from_slice(TRACE)?;
    let ks: [[Kernel; 6]; 2] = serde_json::from_value(t["records"]["kernels"].clone())?;
    let gold = GOLD.map(Some);
    let mut actual = gold;
    actual[0] = None;
    let s = judgement(&ks[0], &gold, &actual);
    assert_eq!(s["coverage"], 42);
    assert_eq!(s["exact_joint"], 42);
    actual[0] = Some(Facts(41, 14, 0, false));
    let s = judgement(&ks[0], &gold, &actual);
    assert_eq!(s["joint"], 48);
    assert_eq!(s["exact_joint"], 42);
    Ok(())
}

#[test]
fn gold_pairs_reverse_and_rules_match() {
    assert_eq!(OFFERS.map(rule), GOLD.map(Some));
    for (i, pair) in GOLD.as_chunks::<2>().0.iter().enumerate() {
        let code = 2 * (i % 4) + ORIENTATION[i];
        assert_eq!(compare(pair[0], pair[1]), Some(code));
        assert_eq!(compare(pair[1], pair[0]), Some(code ^ 1));
    }
}

#[test]
fn invalid_tradeoffs_and_quantities_abstain() {
    let a = Facts(10, 4, 0, false);
    for b in [
        a,
        Facts(10, 3, 0, false),
        Facts(12, 5, 0, false),
        Facts(14, 3, 0, true),
        Facts(0, 3, 20, false),
    ] {
        assert_eq!(compare(a, b), None);
        assert_eq!(compare(b, a), None);
    }
    assert_eq!(rule("£44 in 4294967295 weeks"), None);
    assert_eq!(rule("£44 in 8 fortnights"), None);
    let mut f = Fields {
        price: "£4".into(),
        delivery: "12 days".into(),
        life: String::new(),
        repeat: false,
    };
    assert_eq!(f.normalize("£44 in 12 days"), None);
    f.price = "£44".into();
    f.delivery = "2 days".into();
    assert_eq!(f.normalize("£44 in 12 days"), None);
}

#[test]
fn no_history_or_second_offer_in_extraction() -> Result<()> {
    let mut seen = std::collections::BTreeMap::new();
    let v = experiment(|q| {
        let p = q["prompt"].as_str().unwrap();
        if let Some((head, item)) = p.split_once("Offer: ") {
            assert!(OFFERS.contains(&item));
            assert!(!head.contains('£') || !head.chars().any(|c| c.is_ascii_digit()));
            assert!(!p.contains("Past selection"));
            *seen.entry(item.to_owned()).or_insert(0) += 1;
        }
        Ok(json!({"stop":false}))
    })?;
    assert_eq!(seen.len(), 16);
    assert!(seen.values().all(|&x| x == 2));
    assert_eq!(v["scores"][0]["judgement"]["coverage"], 0);
    assert_eq!(v["scores"][0]["identity"]["pass"], false);
    Ok(())
}

#[test]
fn arbitrary_steering_cannot_pass_identity() {
    let a = [[Some(0); 4]; 2];
    let b = [[Some(1); 4]; 2];
    let src = Record {
        base: [a; 3],
        ..Record::default()
    };
    let mut dst = Record {
        base: [b; 3],
        guided: [a, b, [SYN; 2]],
        ..Record::default()
    };
    assert_eq!(identity(&src, &dst)["hits"], 4);
    assert_eq!(identity(&src, &dst)["pass"], false);
    dst.guided[2] = b;
    assert_eq!(identity(&src, &dst)["pass"], true);
    dst.base[2] = a;
    assert_eq!(identity(&src, &dst)["distinct"], 0);
}
