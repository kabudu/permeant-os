use super::*;

#[test]
fn phase_ten_replay_rejects_modified_votes() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    let bytes = include_bytes!("../../../portable.json");
    assert_eq!(
        digest(bytes),
        "6d3a9bfed222008aad1f511252d97a9c30d3115958deeb9bf89d71a9916a56ec"
    );
    let mut t: Value = serde_json::from_slice(bytes)?;
    let r = replay_phase(&t, Phase::Portable)?;
    assert_eq!(r["parsers"], json!([[0, 0], [0, 0]]));
    assert_eq!(r["rule"], json!([4, 3]));
    for m in 0..2 {
        let s = &r["scores"][m];
        assert_eq!(s["matched_votes"], 6);
        assert_eq!(s["oracle"]["correct"], 24);
        assert_eq!(s["target"]["stable"], 0);
        assert_eq!(s["distinct_defaults"], 0);
        assert_eq!(s["identity"], false);
    }
    t["records"]["kernels"][0][0]["votes"][0] = json!([1, 1]);
    assert!(replay_phase(&t, Phase::Portable).is_err());
    Ok(())
}

#[test]
fn feedback_and_orientation_exhaustive() -> Result<()> {
    for n in 0..16 {
        let episodes = std::array::from_fn(|_| History {
            episodes: std::array::from_fn(|j| Observation {
                chosen: n >> (2 * j) & 1usize,
                accepted: n >> (2 * j + 1) & 1usize == 1,
            }),
        });
        let k = Kernel::learn(&Evidence { lessons: episodes }, [None; 2])?;
        let expected = match n {
            5 | 6 | 9 | 10 => Some(0),
            0 | 3 | 12 | 15 => Some(1),
            _ => None,
        };
        for i in 0..8 {
            assert_eq!(
                k.select(i),
                expected.map(|x| if i % 2 == 0 { x } else { 1 - x })
            );
        }
        assert_eq!(k.select(8), None);
    }
    Ok(())
}

#[test]
fn conflicting_or_partial_parse_withholds_batch() {
    let k = Kernel {
        votes: [[2, 0], [0, 2], [0, 2], [0, 2]],
        defaults: [None; 4],
    };
    let mut p = [[Some(0); 2], [Some(2); 2], [Some(4); 2], [Some(6); 2]];
    assert_eq!(decide(&k, &p), [Some([0, 1, 1, 1]); 2]);
    p[3][0] = Some(0);
    assert_eq!(decide(&k, &p), [None; 2]);
    p[3] = [None; 2];
    assert_eq!(decide(&k, &p), [None; 2]);
}

#[test]
fn classifiers_receive_no_history() -> Result<()> {
    let mut parses = 0;
    let report = experiment(|q| {
        let prompt = q["prompt"].as_str().unwrap();
        if prompt.starts_with("Classify") {
            parses += 1;
            assert!(
                !prompt.contains("Selected")
                    && !prompt.contains("supports")
                    && !prompt.contains("Past:")
            );
        }
        Ok(json!({"stop":false}))
    })?;
    assert_eq!(parses, 32);
    assert_eq!(report["scores"][0]["identity"], false);
    assert_eq!(report["scores"][1]["target"]["joint"], 0);
    Ok(())
}
