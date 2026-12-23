use super::*;

#[test]
fn reproduce_phase_eight() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    use permeant_theseus::genome::digest;
    let data = include_bytes!("../../experience.json");
    assert_eq!(
        digest(data),
        "ef990fdbadef3cf76c980269f4da268a40c112b2e98524de55054e2452ba369a"
    );
    let mut trace: Value = serde_json::from_slice(data)?;
    let report = replay_phase(&trace, Phase::Experience)?;
    for (i, (stable, hits, joint)) in [(0, 0, 0), (14, 1, 4)].into_iter().enumerate() {
        let s = &report["scores"][i];
        assert_eq!(s["initial_histories"], 6);
        assert_eq!(s["complete_histories"], 6);
        assert_eq!(s["demos"], 1);
        assert_eq!(s["source"]["stable"], stable);
        assert_eq!(s["source"]["hits"], hits);
        assert_eq!(s["transfer"]["hits"], 0);
        assert_eq!(s["transfer"]["joint"], joint);
        assert_eq!(s["transfer"], s["swapped"]);
        assert_eq!(s["pass"], false);
    }
    trace["records"][0]["history"][0] = json!("forged");
    assert!(replay_phase(&trace, Phase::Experience).is_err());
    Ok(())
}

#[test]
fn selections_survive_display_order_changes() -> Result<()> {
    for (p, panel) in TASKS.iter().enumerate() {
        for f in 0..2 {
            let expected = key(5);
            let choices = choose(0, p, f, "None", &mut |q| {
                let letters: Vec<_> = q["prompt"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .filter_map(|line| line.strip_prefix("A: ")?.split_once(" | B: "))
                    .map(|(a, b)| {
                        let i = panel.iter().position(|pair| pair.contains(&a)).unwrap();
                        assert!(panel[i].contains(&b));
                        assert_ne!(a, b);
                        if a == panel[i][expected[i]] {
                            "A"
                        } else {
                            "B"
                        }
                    })
                    .collect();
                Ok(json!({"stop":true,"raw":json!(letters).to_string()}))
            })?;
            assert_eq!(choices, Some(expected));
        }
    }
    Ok(())
}

#[test]
fn feedback_separates_twins_only_on_repeat_orders() {
    for n in 0..16 {
        let actions = Some(std::array::from_fn(|i| (n >> i) & 1usize));
        let traces: Vec<_> = (0..6).map(|h| journal(0, h, actions).unwrap()).collect();
        assert_eq!(traces.iter().collect::<BTreeSet<_>>().len(), 6);
        for twins in traces.as_chunks::<2>().0 {
            let changes: Vec<_> = twins[0]
                .lines()
                .zip(twins[1].lines())
                .filter(|(a, b)| a != b)
                .collect();
            assert_eq!(changes.len(), 1);
            assert!(changes[0].0.contains("Repeat menus"));
        }
    }
}
#[test]
fn only_post_learning_selected_actions_cross_models() -> Result<()> {
    let mut prompts = vec![];
    let report = experiment(|q| {
        prompts.push(q["prompt"].as_str().unwrap().to_owned());
        Ok(json!({"stop":true,"raw":r#"["A","B","B","A"]"#}))
    })?;
    assert_eq!(prompts.len(), 102);
    assert_eq!(prompts[0], prompts[37]);
    let mut transferred = 0;
    for prompt in &prompts[74..] {
        let past = prompt
            .split("\nPast:\n")
            .nth(1)
            .unwrap()
            .split("\nNew purchases:")
            .next()
            .unwrap();
        if past == "None" {
            continue;
        }
        transferred += 1;
        assert_eq!(past.lines().count(), 4);
        for line in past.lines() {
            assert!(TASKS[2]
                .iter()
                .flatten()
                .any(|s| line == format!("Selected {s}")));
        }
    }
    assert_eq!(transferred, 24);
    assert_eq!(report["scores"][0]["transfer"]["hits"], 0);
    Ok(())
}

#[test]
fn perfect_decisions_identify_but_ties_and_order_effects_fail() {
    let g: Group = std::array::from_fn(|h| [Some(key(h)); 2]);
    let r = Run {
        enrol: g,
        source: g,
        transfer: g,
        ..Run::default()
    };
    let s = score(&r);
    assert_eq!(s["pass"], true);
    assert_eq!(s["transfer"]["upper"], 1);
    assert_eq!(s["swapped"]["joint"], 18);
    assert_eq!(identify(&[g[0]; 6], g[0]), None);
    assert_eq!(identify(&g, [g[0][0], g[1][0]]), None);
    assert_eq!(identify(&g, [None; 2]), None);
}
#[test]
fn missing_opening_blocks_all_dependent_probes() -> Result<()> {
    let mut n = 0;
    let report = experiment(|_| {
        n += 1;
        Ok(json!({"stop":false}))
    })?;
    assert_eq!(n, 6);
    assert_eq!(report["scores"][0]["pass"], false);
    assert_eq!(report["scores"][1]["transfer"]["joint"], 0);
    Ok(())
}
