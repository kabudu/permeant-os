//! Replay synthetic histories only. A simulated record is not a live witness.
use anyhow::{ensure, Context, Result};
use permeant_ember::{eg04, eg05};
use std::{path::PathBuf, time::Instant};

type Case = (
    String,
    String,
    String,
    String,
    Vec<u8>,
    Vec<String>,
    Option<usize>,
);
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().context("expected EG05 directory")?);
    let baseline = PathBuf::from(args.next().context("expected EG04 weights")?);
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json"))?)?;
    let cases: Vec<Case> = serde_json::from_value(report["cases"].clone())?;
    ensure!(cases.len() == 960, "incomplete evaluation");
    let mut seed = args
        .next()
        .context("expected order seed")?
        .to_string_lossy()
        .parse::<u32>()?;
    let start = Instant::now();
    let student = eg05::Student::load(&dir.join("student.safetensors"))?;
    let load = start.elapsed().as_nanos();
    let warm = student.evaluate(&cases[0].2)?;
    let first = start.elapsed().as_nanos();
    ensure!(warm.states() == cases[0].4, "first prediction differs");
    let old = eg04::Student::load(&baseline)?;
    let mut rows = Vec::new();
    let mut parity = 0;
    let mut wrong = 0;
    let mut rejected = 0;
    for (i, (_, _, prompt, expected, mlx, plan, cursor)) in cases.iter().enumerate() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let measure_old = || -> Result<_> {
            let t = Instant::now();
            let answer = old.raw_for_evaluation(prompt)?;
            Ok((answer, t.elapsed().as_nanos()))
        };
        let mut base = None;
        if i < 576 && seed >> 31 == 0 {
            base = Some(measure_old()?);
        }
        let t = Instant::now();
        let proposal = student.evaluate(prompt)?;
        let raw = proposal.raw();
        let ns = t.elapsed().as_nanos();
        if i < 576 && base.is_none() {
            base = Some(measure_old()?);
        }
        let checked = proposal.checked(plan, *cursor);
        parity += usize::from(proposal.states() == mlx);
        wrong += usize::from(raw != *expected && raw != "Wait for evidence.");
        rejected += usize::from(checked != *expected && checked != "Wait for evidence.");
        rows.push((raw, ns, checked, proposal.states().to_vec(), base));
    }
    println!(
        "{}",
        serde_json::json!({"load_ns":load,"first_ns":first,"parity":parity,"wrong_nonwait":wrong,"checked_wrong":rejected,"rows":rows})
    );
    ensure!(
        parity == cases.len() && wrong == 0 && rejected == 0,
        "not qualified"
    );
    Ok(())
}
