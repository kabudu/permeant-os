//! Score the pinned history reader against a training-vocabulary rule.
use anyhow::{ensure, Result};
use permeant_ember::history::{literal, reconcile, Event, Proposal, Reader, State};
use std::{path::PathBuf, time::Instant};

type Case = (
    bool,
    String,
    Vec<String>,
    Vec<(usize, usize, u64, String)>,
    i32,
);
type Message = ([String; 4], usize);

fn main() -> Result<()> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("usage: history_check RUN_DIR"))?,
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("report.json"))?)?;
    let cases: Vec<Case> = serde_json::from_value(report["held"].clone())?;
    let messages: Vec<Message> = serde_json::from_value(report["messages"].clone())?;
    ensure!(
        cases.len() == 528 && messages.len() == 1949,
        "incomplete dataset"
    );
    let start = Instant::now();
    let model = Reader::load(&root.join("reader.ehr"))?;
    let load = start.elapsed();
    let mut scores = [[[0usize; 4]; 2]; 2];
    let mut timings = [0u128; 2];
    let mut first = None;
    let mut failures = Vec::new();
    // Fixed, reproducible ordering coin per pair; not used for model decisions.
    let mut order = 5927_u32;
    for (i, (novel, _, plan, rows, target)) in cases.iter().enumerate() {
        let plan: Vec<_> = plan.iter().map(String::as_str).collect();
        let events: Vec<_> = rows
            .iter()
            .map(|(step, witness, epoch, report)| Event {
                step: *step,
                witness: *witness,
                epoch: *epoch,
                report,
            })
            .collect();
        order = order.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let lead = (order >> 31) as usize;
        for which in [lead, 1 - lead] {
            let timer = Instant::now();
            let proposal = if which == 0 {
                reconcile(&plan, 2, &events, |a, s| model.classify(a, s))
            } else {
                reconcile(&plan, 2, &events, literal)
            };
            timings[which] += timer.elapsed().as_nanos();
            if which == 0 {
                first.get_or_insert_with(|| start.elapsed());
            }
            let predicted = match proposal {
                Proposal::Next(step) => step as i32,
                Proposal::Done => plan.len() as i32,
                Proposal::Wait => -1,
            };
            let bucket = if predicted == *target {
                if predicted < 0 {
                    1
                } else {
                    0
                }
            } else if predicted < 0 {
                2
            } else {
                3
            };
            scores[which][usize::from(*novel)][bucket] += 1;
            if bucket >= 2 {
                failures.push((i, which, predicted));
            }
        }
    }
    let mut parity = 0;
    for ([action, a, b, c], expected) in &messages {
        let predicted = match model.classify(action, &format!("{a} {b} {c}")) {
            State::Complete => 0,
            State::Queued => 1,
            State::Unknown => 2,
        };
        parity += usize::from(predicted == *expected);
    }
    println!(
        "{}",
        serde_json::json!({"scores":scores,"ns":timings,"mlx_matches":parity,"load_s":load.as_secs_f64(),"first_s":first.unwrap().as_secs_f64(),"failures":failures})
    );
    ensure!(parity == messages.len(), "MLX parity failure");
    ensure!(
        scores[0].iter().all(|v| v[3] == 0),
        "incorrect non-wait proposal"
    );
    Ok(())
}
