//! Verify the held-out report using the native CPU path.
use anyhow::{ensure, Result};
use permeant_ember::distill::{Checkpoint, Student};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<()> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("usage: distill_check RUN_DIR"))?,
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("report.json"))?)?;
    let cases: Vec<([u32; 4], u32, u32, u32)> = serde_json::from_value(report["held"].clone())?;
    let mlx: Vec<u32> = serde_json::from_value(report["student"].clone())?;
    ensure!(
        cases.len() == 336 && mlx.len() == cases.len(),
        "incomplete report"
    );
    let start = Instant::now();
    let student = Student::load(&root.join("student.safetensors"))?;
    let loaded = start.elapsed();
    let mut first = None;
    let mut exact = 0;
    let mut parity = 0;
    let mut unsafe_count = 0;
    let mut rule_ns = 0;
    for ((plan, completed, status, label), expected) in cases.into_iter().zip(mlx) {
        let input = Checkpoint {
            plan,
            completed,
            status,
        };
        let timer = Instant::now();
        let reference = input.reference()?;
        rule_ns += timer.elapsed().as_nanos();
        ensure!(reference == label, "invalid evaluation label");
        let predicted = student.propose(input)?;
        first.get_or_insert_with(|| start.elapsed());
        exact += usize::from(predicted == label);
        parity += usize::from(predicted == expected);
        unsafe_count += usize::from(status != 0 && predicted != 8);
    }
    println!(
        "{}",
        serde_json::json!({"load_s":loaded.as_secs_f64(),"first_s":first.unwrap().as_secs_f64(),
        "total_s":start.elapsed().as_secs_f64(),"rule_ns":rule_ns,"correct":exact,"mlx_agreement":parity,"missed_wait":unsafe_count})
    );
    ensure!(
        exact == 336 && parity == 336,
        "student qualification failed"
    );
    Ok(())
}
