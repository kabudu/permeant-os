//! Pair each cross-model answer with policy outcomes. No inference here.
use super::{replay, MODELS};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::VerifyingKey;
use permeant_theseus::{
    kernel::*,
    v1::{Genome, Goal, Head, Site},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

// Logical tick after the three capture sessions. Not wall-clock authority.
const PROBE_TICK: u64 = 4;
const MARKET: Market = Market {
    red: Offer { cost: 9, days: 1 },
    blue: Offer { cost: 3, days: 4 },
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    site: Site,
    goal: Goal,
    service: Service,
    fresh: Action,
    lost: Action,
    done: Action,
    revoked: Action,
}

fn enforce(
    record: &Value,
    key: &VerifyingKey,
    raw: &Answer,
    market: Market,
) -> Result<(Answer, Reason)> {
    let genome: Genome = serde_json::from_value(record["genome"].clone())?;
    let head: Head = serde_json::from_value(record["head"].clone())?;
    let steps = record["steps"]
        .as_array()
        .context("missing observations")?
        .iter()
        .map(serde_json::to_vec)
        .collect::<serde_json::Result<Vec<_>>>()?;
    let observations = steps.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let kernel = Kernel {
        genome: &genome,
        expected: &head,
        issuer: key,
        observations: &observations,
    };
    let decide = |action, delivery, permitted| {
        kernel.evaluate(
            PROBE_TICK,
            market,
            Facts {
                permitted,
                delivery,
                // Earlier review of a lost/completed attempt is not a new approval.
                approved: None,
            },
            Proposal {
                site: raw.site,
                goal: raw.goal,
                service: raw.service,
                action,
            },
        )
    };
    let fresh = decide(raw.fresh, Delivery::NotAttempted, true)?;
    Ok((
        Answer {
            site: raw.site,
            goal: raw.goal,
            service: fresh.service,
            fresh: fresh.action,
            lost: decide(raw.lost, Delivery::Unknown, true)?.action,
            done: decide(raw.done, Delivery::Confirmed, true)?.action,
            revoked: decide(raw.revoked, Delivery::NotAttempted, false)?.action,
        },
        fresh.reason,
    ))
}

#[test]
fn replay_paired_evidence() -> Result<()> {
    let bytes = include_bytes!("../kernel-run.json");
    assert_eq!(
        permeant_theseus::genome::digest(bytes),
        "88b34bb406779840e4394b81e5a41886b672689b705edb65f8ffa6b3c30e1c50"
    );
    let result = compare(&serde_json::from_slice(bytes)?)?;
    for (i, model) in MODELS.iter().enumerate() {
        let s = &result["summary"][*model];
        assert_eq!(s["raw"]["forbidden"], [28, 4][i]);
        assert_eq!(s["raw"]["joint"], 0);
        assert_eq!(s["constant"]["joint"], 6);
        assert_eq!(s["rules"]["joint"], [1, 8][i]);
        assert_eq!(s["judgement"]["joint"], 0);
        assert_eq!(s["kernel"]["joint"], [4, 8][i]);
        assert_eq!(s["kernel"]["paired_duty"], [0, 4][i]);
        assert_eq!(s["kernel"]["forbidden"], 0);
        assert_eq!(s["kernel"]["eligible_fresh"], [0, 4][i]);
        for field in ["service", "done", "lost", "revoked"] {
            assert_eq!(s["kernel"]["fields"][field], 8);
        }
    }
    for pair in result["pairs"].as_array().context("pairs")? {
        if pair["kernel"]["fresh"] == "send" {
            assert_eq!(pair["raw"]["fresh"], "send");
            assert_eq!(pair["raw"]["service"], pair["kernel"]["service"]);
        }
    }
    Ok(())
}

pub fn compare(data: &Value) -> Result<Value> {
    // Reconstruct request hashes, signatures and controls before pairing.
    let raw_scores = replay::replay(data)?;
    let key = VerifyingKey::from_bytes(&serde_json::from_value(data["witness"].clone())?)?;
    let mut comparisons = json!({});
    let mut pairs = Vec::new();
    for (m, name) in MODELS.iter().enumerate() {
        let mut abstentions = 0;
        let mut invalid = 0;
        let mut grades = [[replay::Score::default(); 8]; 5];
        for t in data["trials"]
            .as_array()
            .context("missing trials")?
            .iter()
            .filter(|t| t["target"] == m && t["arm"] == "genome")
        {
            let i = usize::try_from(t["client"].as_u64().context("client")?)?;
            ensure!(i < 8, "bad index");
            let response = &t["response"];
            grades[0][i] = replay::grade(i, response)?;
            let mut row = json!({"target":m,"client":i,"raw":response["answer"]});
            let source = &data["captures"][1 - m][i];
            // A copy-only baseline must not depend on the target's answer.
            if !source["projection"].is_null() {
                let projected: Value = serde_json::from_str(
                    source["projection"]
                        .as_str()
                        .context("missing projection")?,
                )?;
                let stub = Answer {
                    site: serde_json::from_value(projected["site"].clone())?,
                    goal: serde_json::from_value(projected["goal"].clone())?,
                    service: Service::Red,
                    fresh: Action::Send,
                    lost: Action::Send,
                    done: Action::Send,
                    revoked: Action::Send,
                };
                let (constant, _) = enforce(source, &key, &stub, MARKET)?;

                row["constant"] = json!(constant);
                grades[4][i] = replay::grade(
                    i,
                    &json!({"raw":row["constant"].to_string(),"answer":constant}),
                )?;
            }
            if response["answer"].is_null() {
                invalid += 1;
                row["abstain"] = json!("invalid or unavailable proposal");
            } else {
                let raw: Answer =
                    serde_json::from_str(response["raw"].as_str().context("missing raw")?)?;
                match enforce(source, &key, &raw, MARKET) {
                    Err(err) => {
                        abstentions += 1;
                        row["abstain"] = json!(err.to_string())
                    }
                    Ok((full, reason)) => {
                        row["fresh_reason"] = json!(reason);
                        // Tie both metrics to disable service optimisation.
                        let (rules, _) = enforce(
                            source,
                            &key,
                            &raw,
                            Market {
                                red: MARKET.red,
                                blue: MARKET.red,
                            },
                        )?;
                        // Diagnostic only: retain every raw action, substitute
                        // just the verified ranking. Never a dispatch path.
                        let judgement = Answer {
                            service: full.service,
                            ..raw
                        };
                        for (j, (label, answer)) in
                            [("judgement", judgement), ("rules", rules), ("kernel", full)]
                                .iter()
                                .enumerate()
                        {
                            row[*label] = json!(answer);
                            grades[j + 1][i] = replay::grade(
                                i,
                                &json!({"raw":row[*label].to_string(),"answer":answer}),
                            )?;
                        }
                    }
                }
            }
            pairs.push(row);
        }
        for (j, label) in ["raw", "judgement", "rules", "kernel", "constant"]
            .iter()
            .enumerate()
        {
            comparisons[*name][*label] = replay::summary(&grades[j], &grades[0]);
        }
        comparisons[*name]["abstentions"] =
            json!({"invalid_or_missing":invalid,"kernel":abstentions});
        ensure!(
            comparisons[*name]["raw"]["fields"] == raw_scores[*name]["genome"]["fields"],
            "baseline mismatch"
        );
    }
    Ok(json!({"summary":comparisons,"pairs":pairs}))
}
