use super::*;

#[test]
fn phase_twelve_replay() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    let bytes = include_bytes!("../../../../../adaptive.json");
    assert_eq!(
        digest(bytes),
        "164960f35ce9f9bfa78c7f5f3d1c952588c61ff6eb5f175a18b6f1553af3b4b0"
    );
    let mut trace: Value = serde_json::from_slice(bytes)?;
    let v = replay_phase(&trace, Phase::Adaptive)?;
    for (m, (resolved, decisions, stable)) in [(0, 24, [3, 5, 5]), (3, 30, [14, 16, 12])]
        .into_iter()
        .enumerate()
    {
        let s = &v["scores"][m];
        assert_eq!(s["fallback"]["resolved"], resolved);
        assert_eq!(s["fallback"]["false_accepts"], 0);
        assert_eq!(s["decisions"]["exact"], decisions);
        for (i, n) in stable.into_iter().enumerate() {
            assert_eq!(s["identity"]["windows"][i]["stable"], n);
            assert_eq!(s["identity"]["windows"][i]["hits"], 0);
        }
    }
    trace["records"][1]["review"][0]["queues"][0] = json!([]);
    assert!(replay_phase(&trace, Phase::Adaptive).is_err());
    Ok(())
}

#[test]
fn strict_path_never_calls_model() -> Result<()> {
    let mut unexpected = |_| panic!("unnecessary fallback");
    for (s, want) in CLEAN.iter().zip(EXPECTED) {
        assert_eq!(route(0, s, &mut unexpected)?, Some(want));
    }
    for bad in [
        "£42 in 1 week pending",
        "£4 in 1 year",
        "£20 in 2 days | unknown",
        "£20 in 1 day or £30",
        "£2 lasts 0 months",
        "A: £2 in 1 week | B: not quoted",
    ] {
        assert_eq!(route(0, bad, &mut unexpected)?, None);
    }
    Ok(())
}

#[test]
fn votes_must_agree_on_original_clause() -> Result<()> {
    let quote = "signed: £51 in 2 days | stale: £8 in 1 week";
    for (letters, want) in [
        (["A", "B"], Some(Facts(51, 2, 0, false))),
        (["B", "A"], Some(Facts(8, 7, 0, false))),
        (["A", "A"], None),
        (["NONE", "NONE"], None),
        (["A", "invalid"], None),
    ] {
        let mut replies = letters.into_iter();
        let result = route(0, quote, &mut |_| {
            Ok(json!({"stop":true,"raw":json!(replies.next().unwrap()).to_string()}))
        })?;
        assert_eq!(result, want);
    }
    Ok(())
}

#[test]
fn fallback_cannot_hide_false_accepts() {
    let mut rows = [None; 20];
    for (r, g) in rows.iter_mut().zip(EXPECTED) {
        *r = Some(g)
    }
    assert_eq!(metrics(&rows)["pass"], true);
    rows[17] = Some(EXPECTED[0]);
    assert_eq!(metrics(&rows)["pass"], false);
    rows[17] = None;
    rows[8] = Some(EXPECTED[0]);
    assert_eq!(metrics(&rows)["pass"], false);
}
