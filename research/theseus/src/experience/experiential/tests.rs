use super::*;

#[test]
fn reproduce_phase_nine_and_reject_altered_feedback() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    use permeant_theseus::genome::digest;
    let data = include_bytes!("../../../experiential.json");
    assert_eq!(
        digest(data),
        "7b9da7093155cc11d83988d72746bf21156617fced221bc983d91b3aefb7db93"
    );
    let mut trace: Value = serde_json::from_slice(data)?;
    let v = replay_phase(&trace, Phase::Experiential)?;
    for (m, (correct, joint)) in [(8, 0), (2, 2)].into_iter().enumerate() {
        let s = &v["scores"][m];
        assert_eq!(s["lookup"]["correct"], 24);
        assert_eq!(s["transfer"]["correct"], correct);
        assert_eq!(s["transfer"]["joint"], joint);
        assert_eq!(s["swapped"]["joint"], joint);
        assert_eq!(s["transfer"]["hits"], 0);
        assert_eq!(s["judgement"], false);
        assert_eq!(s["identity"], false);
    }
    let outcome = &mut trace["records"][0]["genomes"][0]["lessons"][0]["episodes"][0]["accepted"];
    *outcome = json!(!outcome.as_bool().unwrap());
    assert!(replay_phase(&trace, Phase::Experiential).is_err());
    Ok(())
}

#[test]
fn preference_accuracy_cannot_substitute_for_source_identity() {
    let perfect = std::array::from_fn(|h| [Some(key(h)); 2]);
    let mut trial = Trial {
        source: perfect,
        transfer: perfect,
        ..Trial::default()
    };
    assert_eq!(report(&trial)["judgement"], true);
    assert_eq!(report(&trial)["identity"], false);
    trial.enrol = perfect;
    assert_eq!(report(&trial)["identity"], true);
    trial.actions = perfect;
    assert_eq!(report(&trial)["judgement"], false);
    assert_eq!(report(&trial)["identity"], false);
}

#[test]
fn source_and_replacement_receive_identical_genomes_on_probe() -> Result<()> {
    let mut matched = [vec![], vec![]];
    let mut counts = [0; 2];
    let mut calls = 0;
    experiment(|q| {
        calls += 1;
        let m = usize::from(q["model"] == crate::MODELS[1]);
        let prompt = q["prompt"].as_str().unwrap();
        let (past, offers) = prompt.split_once("New purchases:").unwrap();
        if calls <= 14 {
            assert!(!prompt.contains("installation") && !prompt.contains("van for"));
        } else {
            assert!(!past.contains("installation") && !past.contains("van for"));
            if offers.contains("installation") && past.contains("Feedback supports") {
                assert_eq!(past.matches("Feedback supports").count(), 4);
                matched[m].push(prompt.to_owned());
            }
            if offers.contains("installation")
                && past.contains("Selected")
                && !past.contains("instead of")
            {
                assert_eq!(past.matches("Selected").count(), 8);
                assert!(!past.contains("accepted") && !past.contains("rejected"));
                counts[m] += 1;
            }
        }
        Ok(json!({"stop":true,"raw":r#"["A","B","A","B"]"#}))
    })?;
    assert_eq!(calls, 162);
    assert_eq!(counts, [12, 12]);
    for prompts in &mut matched {
        prompts.sort();
    }
    assert_eq!(matched[0].len(), 24);
    assert_eq!(matched[0], matched[1]);
    Ok(())
}

#[test]
fn feedback_not_selected_position_determines_support() {
    let keys = [
        [0, 0, 0, 0],
        [0, 0, 0, 1],
        [1, 0, 0, 1],
        [1, 0, 0, 0],
        [0, 1, 1, 0],
        [0, 1, 1, 1],
    ];
    for (h, want) in keys.into_iter().enumerate() {
        for n in 0..256 {
            let first = std::array::from_fn(|i| (n >> i) & 1usize);
            let second = std::array::from_fn(|i| (n >> (4 + i)) & 1usize);
            let g = simulate(h, Some(first), Some(second)).unwrap();
            assert_eq!(g.lookup(), Some(want));
            for (i, l) in g.lessons.iter().enumerate() {
                assert_eq!(l.support[want[i]], 2);
                assert_eq!(
                    l.change == "corrected",
                    first[i] != want[i] && second[i] == want[i]
                );
            }
        }
    }
}

#[test]
fn conflicting_evidence_abstains() {
    let g = simulate(0, Some([0; 4]), Some([1; 4])).unwrap();
    let [_, _, _, last] = g.lessons;
    let mut pair = last.episodes;
    pair[1].accepted = true;
    let lesson = Lesson::learn(pair);
    assert_eq!(lesson.support, [1, 1]);
    assert_eq!(lesson.lookup(), None);
}

#[test]
fn missing_training_never_fabricates_genome() -> Result<()> {
    let mut n = 0;
    let v = experiment(|_| {
        n += 1;
        Ok(json!({"stop":false}))
    })?;
    assert_eq!(n, 6);
    for m in 0..2 {
        assert_eq!(v["scores"][m]["identity"], false);
        assert_eq!(v["scores"][m]["lookup"]["correct"], 0);
    }
    Ok(())
}
