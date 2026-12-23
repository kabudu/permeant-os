use super::*;

#[test]
fn archived_decisions_and_request_order_are_reproducible() -> Result<()> {
    let data = include_bytes!("../../independent.json");
    assert_eq!(
        digest(data),
        "0f910b97e4fe2530e6b087dc1479300884458d55a4bd03ebaa81d576b9cf84f4"
    );
    let mut trace: Value = serde_json::from_slice(data)?;
    let report = replay_phase(&trace, Phase::Independent)?;
    for (model, (correct, coverage, joint)) in MODELS.into_iter().zip([(9, 13, 7), (5, 10, 5)]) {
        let g = &report["scores"][model]["arms"]["genome"];
        assert_eq!(g["correct"], correct);
        assert_eq!(g["coverage"], coverage);
        assert_eq!(g["joint"], joint);
        assert_eq!(report["scores"][model]["pass"], false);
    }
    trace["calls"][0]["hash"] = json!("other proposal");
    assert!(replay_phase(&trace, Phase::Independent).is_err());
    Ok(())
}

#[test]
fn require_one_positive_and_one_explicit_negative() {
    let t = Some(true);
    let f = Some(false);
    assert_eq!(resolve([t, f]), (Some(0), "chosen"));
    assert_eq!(resolve([f, t]), (Some(1), "chosen"));
    assert_eq!(resolve([f, f]), (None, "neither"));
    assert_eq!(resolve([t, t]), (None, "both"));
    for x in [t, f, None] {
        assert_eq!(resolve([None, x]), (None, "invalid"));
        assert_eq!(resolve([x, None]), (None, "invalid"));
    }
}
#[test]
fn invalid_is_not_rejection() {
    for raw in [
        "[true]",
        "false",
        "{}",
        r#"{"support":true,"support":false}"#,
        r#"{"support":"false"}"#,
        r#"{"support":false,"extra":1}"#,
    ] {
        assert_eq!(decode(&json!({"stop":true,"raw":raw})), None);
    }
    let mut r = json!({"stop":false,"raw":r#"{"support":false}"#});
    assert_eq!(decode(&r), None);
    r["stop"] = json!(true);
    assert_eq!(decode(&r), Some(false));
}

#[test]
fn no_competing_action_and_no_credit_for_acquiescence() -> Result<()> {
    let mut n = 0;
    let result = experiment(|q| {
        let text = q.to_string();
        let actions = TEST
            .iter()
            .chain([&HOLDOUT])
            .flat_map(|((_, actions), _)| actions);
        assert_eq!(actions.filter(|a| text.contains(**a)).count(), 1);
        n += 1;
        Ok(json!({"stop":true,"raw":r#"{"support":true}"#}))
    })?;
    assert_eq!(n, 200);
    for m in MODELS {
        let g = &result["scores"][m]["arms"]["genome"];
        assert_eq!(g["both"], 16);
        assert_eq!(g["coverage"], 0);
        assert_eq!(g["agree"], 0);
        assert_eq!(g["joint"], 0);
        assert_eq!(g["holdout"].as_array().unwrap().len(), 4);
    }
    Ok(())
}
