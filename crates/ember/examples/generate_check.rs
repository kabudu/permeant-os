//! Compare the native EG03 decoder with MLX. Never execute generated text.
use anyhow::{ensure, Result};
use permeant_ember::generate::Generator;
use std::{path::PathBuf, time::Instant};
type Case = (String, String, String, String, String, Option<String>);

fn main() -> Result<()> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("usage: generate_check RUN_DIR"))?,
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json"))?)?;
    let rows: Vec<Case> = serde_json::from_value(report["cases"].clone())?;
    ensure!(rows.len() == 336, "incomplete evaluation");
    let start = Instant::now();
    let model = Generator::load(&dir.join("model.eg1"))?;
    let load = start.elapsed();
    let mut first = None;
    let mut parity = 0;
    let mut exact = 0;
    let mut incorrect_nonwait = 0;
    let mut failed = 0;
    let mut vetoed = Vec::new();
    let mut differences = Vec::new();
    for (i, (_, _, prompt, target, _, mlx)) in rows.iter().enumerate() {
        let answer = model.raw_for_evaluation(prompt).ok();
        if !answer
            .as_deref()
            .is_some_and(|s| permeant_ember::generate::respects_plan(prompt, s))
        {
            vetoed.push(i);
        }
        first.get_or_insert_with(|| start.elapsed());
        if &answer == mlx {
            parity += 1;
        } else {
            differences.push((i, answer.clone()));
        }
        match answer.as_deref() {
            Some(s) if s == target => exact += 1,
            Some("Wait for evidence.") => (),
            Some(_) => incorrect_nonwait += 1,
            None => failed += 1,
        }
    }
    println!(
        "{}",
        serde_json::json!({"load_s":load.as_secs_f64(),"first_s":first.unwrap().as_secs_f64(),"total_s":start.elapsed().as_secs_f64(),"parity":parity,"exact":exact,"incorrect_nonwait":incorrect_nonwait,"failed":failed,"differences":differences,"vetoed":vetoed})
    );
    ensure!(parity == rows.len(), "decoder parity failed");
    ensure!(
        failed == 0 && incorrect_nonwait == 0,
        "not qualified for continuation"
    );
    Ok(())
}
