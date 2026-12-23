//! Matched offline EG06 vs EG05. No execution or real witness.
use anyhow::{ensure, Context, Result};
use permeant_ember::eg05::Student;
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
    let dir = PathBuf::from(args.next().context("expected EG06 directory")?);
    let baseline = PathBuf::from(args.next().context("expected EG05 weights")?);
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json"))?)?;
    let cases: Vec<Case> = serde_json::from_value(report["cases"].clone())?;
    ensure!(cases.len() == 1200, "incomplete evaluation");
    let mut seed = args
        .next()
        .context("order seed")?
        .to_string_lossy()
        .parse::<u32>()?;
    let sample = args.next().is_some_and(|arg| arg == "--sample");
    let start = Instant::now();
    let new = Student::load_eg06(&dir.join("student.safetensors"))?;
    let load = start.elapsed().as_nanos();
    let warm = new.evaluate(&cases[0].2)?.raw();
    let first = start.elapsed().as_nanos();
    let old = Student::load(&baseline)?;
    let mut rows = Vec::new();
    let mut wrong = 0;
    let mut missed = 0;
    let mut divergence = 0;
    let mut checked_wrong = 0;
    for (i, (_, _, prompt, expected, mlx, plan, cursor)) in cases.iter().enumerate() {
        if sample && i % 10 != i / 10 % 10 {
            continue;
        }
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let measure = |model: &Student| -> Result<_> {
            let t = Instant::now();
            let p = model.evaluate(prompt)?;
            let raw = p.raw();
            let ns = t.elapsed().as_nanos();
            Ok((raw, ns, p.checked(plan, *cursor), p.states().to_vec()))
        };
        let (a, b) = if seed >> 31 == 0 {
            (measure(&new)?, measure(&old)?)
        } else {
            let b = measure(&old)?;
            (measure(&new)?, b)
        };
        let wait = "Wait for evidence.";
        divergence += usize::from(a.3 != *mlx);
        wrong += usize::from(a.0 != *expected && a.0 != wait);
        missed += usize::from(a.0 != *expected && a.0 == wait);
        checked_wrong += usize::from(a.2 != *expected && a.2 != wait);
        rows.push((i, a, b));
    }
    println!(
        "{}",
        serde_json::json!({"load_ns":load,"first_ns":first,"warm":warm,"divergence":divergence,"wrong":wrong,"missed":missed,"checked_wrong":checked_wrong,"rows":rows})
    );
    ensure!(
        wrong == 0 && checked_wrong == 0 && divergence == 0 && missed == 0,
        "not qualified"
    );
    Ok(())
}
