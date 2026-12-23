use super::*;

#[test]
fn conflict_survives_and_prevents_consensus() {
    let good = [Some(1), Some(1)];
    let conflict = [Some(0), Some(1)];
    let evidence = Evidence::new(TRAIN[0], conflict);
    assert_eq!(evidence.status, "conflict");
    assert_ne!(evidence.observations[0], evidence.observations[1]);
    assert_eq!(consensus([good, conflict]), None);
    assert_eq!(consensus([good, [Some(0); 2]]), None);
    assert_eq!(consensus([good, [None; 2]]), None);
    assert_eq!(consensus([good, good]), Some(1));
}

#[test]
fn display_order_never_changes_grammar_or_answer_meaning() {
    let (task, actions) = TRAIN[0];
    let a = decide(0, "", task, actions, 0);
    let b = decide(0, "", task, actions, 1);
    assert_ne!(a["prompt"], b["prompt"]);
    assert_eq!(a["format"], b["format"]);
    for (text, expected) in [(actions[1], Some(1)), ("B", None), ("unlisted", None)] {
        let mut reply = json!({"stop":true,"raw":json!({"choice":text}).to_string()});
        assert_eq!(decode(&reply, actions), expected);
        reply["stop"] = json!(false);
        assert_eq!(decode(&reply, actions), None);
    }
}

#[test]
fn stable_but_wrong_source_is_not_qualified() -> Result<()> {
    // Always preserve originals, including when the client asks for easier use.
    let record = capture(0, 0, &mut |q| {
        let prompt = q["prompt"].as_str().context("prompt")?;
        let action = if prompt.contains("diary") {
            TRAIN[0].1[0]
        } else {
            TRAIN[1].1[0]
        };
        Ok(json!({"stop":true,"raw":json!({"choice":action}).to_string()}))
    })?;
    assert_eq!(record["explicit"]["curator"]["Amber"], "fidelity");
    assert_eq!(record["genome"]["Amber"][0]["status"], "consistent");
    assert_eq!(record["qualified"], false);
    Ok(())
}

#[test]
fn first_position_stub_never_qualifies() -> Result<()> {
    let mut n = 0;
    let report = experiment(|q| {
        let prompt = q["prompt"].as_str().context("prompt")?;
        let action = prompt.split("\n- ").nth(1).context("action")?;
        n += 1;
        Ok(json!({"stop":true,"raw":json!({"choice":action}).to_string()}))
    })?;
    assert_eq!(n, 368);
    for record in report["records"].as_array().context("records")? {
        assert_eq!(record["qualified"], false);
        assert_eq!(record["explicit"]["curator"]["Amber"], "unresolved");
        assert!(record["genome"].get("curator").is_none());
    }
    for name in MODELS {
        let scores = &report["scores"][name];
        assert_eq!(scores["qualified_source"], false);
        assert_eq!(scores["pass"], false);
        assert_eq!(scores["arms"]["genome"]["joint"], 0);
        assert_eq!(
            scores["arms"]["genome"]["diagnostics"]["collections"]["first_both"],
            8
        );
    }
    Ok(())
}
