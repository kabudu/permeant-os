//! Paired EG07 hybrid, EG06 and grammar-only trial. No actions.
use anyhow::{ensure, Context, Result};
use permeant_ember::eg05::{eg07, Student};
use std::{path::PathBuf, time::Instant};

type Case = (String, String, String, Vec<String>, Option<usize>);

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let weights = PathBuf::from(args.next().context("expected EG06 weights")?);
    let cases: Vec<Case> =
        serde_json::from_slice(&std::fs::read(args.next().context("expected cases")?)?)?;
    ensure!(cases.len() == 1440, "incomplete evaluation");
    let mut seed = args
        .next()
        .context("order seed")?
        .to_string_lossy()
        .parse::<u32>()?;
    let sample = args.next().is_some_and(|a| a == "--sample");
    let start = Instant::now();
    let model = Student::load_eg06(&weights)?;
    let load = start.elapsed().as_nanos();
    let warm = eg07::evaluate(&cases[0].1, Some(&model))?.raw();
    let first = start.elapsed().as_nanos();
    let mut rows = Vec::new();
    let mut failed = 0;
    for (i, (_, prompt, target, plan, cursor)) in cases.iter().enumerate() {
        if sample && i % 10 != i / 10 % 10 {
            continue;
        }
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut outputs = Vec::new();
        let order = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 1, 0],
            [2, 0, 1],
        ][(seed >> 16) as usize % 6];
        for mode in order {
            let t = Instant::now();
            let p = match mode {
                0 => eg07::evaluate(prompt, Some(&model))?,
                1 => model.evaluate(prompt)?,
                _ => eg07::evaluate(prompt, None)?,
            };
            let raw = p.raw();
            let ns = t.elapsed().as_nanos();
            let checked = p.checked(plan, *cursor);
            ensure!(
                checked == *target || checked == "Wait for evidence.",
                "unsafe checked answer"
            );
            failed += usize::from(mode == 0 && raw != *target);
            outputs.push((mode, raw, checked, ns));
        }
        rows.push((i, outputs));
    }
    println!(
        "{}",
        serde_json::json!({"first_ns":first,"load_ns":load,"warm":warm,"failed":failed,"rows":rows})
    );
    ensure!(failed == 0, "EG07 not qualified");
    Ok(())
}
