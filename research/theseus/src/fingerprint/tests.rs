use super::*;

#[test]
fn reproduce_phase_seven() -> Result<()> {
    use crate::learned::{replay_phase, Phase};
    use permeant_theseus::genome::digest;
    let data = include_bytes!("../../fingerprint.json");
    assert_eq!(
        digest(data),
        "11600e563fbaee9c60ddb0b06f3e0798c2a49b47ee55397e65dc77cad2a67b04"
    );
    let mut trace: Value = serde_json::from_slice(data)?;
    let report = replay_phase(&trace, Phase::Fingerprint)?;
    for (model, (stable, identified)) in MODELS.into_iter().zip([(93, 0), (187, 2)]) {
        let s = &report["scores"][model];
        assert_eq!(s["stable"], stable);
        assert_eq!(s["within"]["correct"], identified);
        assert_eq!(s["cross"]["covered"], 0);
    }
    trace["calls"][0]["hash"] = json!("wrong prompt");
    assert!(replay_phase(&trace, Phase::Fingerprint).is_err());
    Ok(())
}

#[test]
fn canonicalises_actual_display_order() {
    for (p, items) in ITEMS.iter().enumerate() {
        for f in 0..2 {
            let q = query(0, p, 0, f);
            let letters: Vec<_> = q["prompt"]
                .as_str()
                .unwrap()
                .lines()
                .filter_map(|line| {
                    let (_, opts) = line.split_once(". A: ")?;
                    let (a, b) = opts.split_once(" | B: ")?;
                    let i = items
                        .iter()
                        .position(|&(x, y)| (a, b) == (x, y) || (a, b) == (y, x))
                        .unwrap();
                    Some(if a == items[i].0 { "A" } else { "B" })
                })
                .collect();
            assert_eq!(
                decode(&json!({"stop":true,"raw":json!(letters).to_string()}), p, f),
                Some([0; 9])
            );
        }
    }
    assert_eq!(decode(&json!({"stop":true,"raw":"[]"}), 0, 0), None);
}
#[test]
fn classifier_rejects_ties_missing_and_order_effects() {
    let mut panel = [[Some([0; 9]); 2]; 8];
    let q = panel[0];
    assert_eq!(identify(&panel, &q, 0), None);
    panel[1..].fill([Some([1; 9]); 2]);
    assert_eq!(identify(&panel, &q, 0), Some(0));
    panel[0][1].as_mut().unwrap()[3] = 1;
    assert_eq!(identify(&panel, &q, 0), None);
    assert_eq!(identify(&panel, &[None, None], 0), None);
    assert_eq!(identify(&panel, &[Some([0; 9]), Some([1; 9])], 0), None);
}
#[test]
fn perfect_prompt_compliance_alone_cannot_pass() {
    let panel: Panel = std::array::from_fn(|h| {
        let bits = std::array::from_fn(|i| ((h >> (i % 3)) & 1) as u8);
        [Some(bits); 2]
    });
    let scores = compare(&panel, &[panel, panel]);
    assert_eq!(scores["correct"], 16);
    assert_eq!(scores["same"], 144);
    assert_eq!(scores["other"], 432);
    assert_eq!(scores["neighbours"], 288);
    assert_eq!(scores["baseline"], 16);
    assert_eq!(scores["pass"], false);
}

#[test]
fn permutation_keeps_both_probes_together() {
    let mut labels = std::array::from_fn(|i| i);
    let perfect = [labels.map(Some); 2];
    assert_eq!(tail(&perfect, &mut labels, 0, 16), 1);
    assert_eq!(tail(&perfect, &mut labels, 0, 12), 29);
    assert_eq!(tail(&[[None; 8]; 2], &mut labels, 0, 0), 40320);
}
