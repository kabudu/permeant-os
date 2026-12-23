//! Offline paired evaluation: never execute model text.
use anyhow::{ensure, Result};
use permeant_ember::{eg04::Student, generate::Generator};
use std::{path::PathBuf, time::Instant};
type Case = (String, String, String, String, Option<String>);

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .ok_or_else(|| anyhow::anyhow!("usage: eg04_check RUN_DIR EG03_WEIGHTS"))?,
    );
    let baseline = PathBuf::from(
        args.next()
            .ok_or_else(|| anyhow::anyhow!("missing EG03 model"))?,
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("report.json"))?)?;
    let cases: Vec<Case> = serde_json::from_value(report["cases"].clone())?;
    ensure!(cases.len() == 576, "incomplete dataset");
    let start = Instant::now();
    let student = Student::load(&dir.join("student.safetensors"))?;
    let load = start.elapsed();
    let mut first = None;
    let mut baseline_model = None;
    let mut results = Vec::new();
    let mut parity = 0;
    let mut wrong = 0;
    let mut order = 4021u32;
    for (i, (_, _, prompt, expected, mlx)) in cases.iter().enumerate() {
        order = order.wrapping_mul(1664525).wrapping_add(1013904223);
        let lead = if i == 0 { 0 } else { (order >> 31) as usize };
        let mut output = [None, None];
        let mut ns = [0u128; 2];
        for j in [lead, 1 - lead] {
            if j == 1 && baseline_model.is_none() {
                baseline_model = Some(Generator::load(&baseline)?);
            }
            let timer = Instant::now();
            output[j] = if j == 0 {
                student.raw_for_evaluation(prompt).ok()
            } else {
                baseline_model
                    .as_ref()
                    .unwrap()
                    .raw_for_evaluation(prompt)
                    .ok()
            };
            ns[j] = timer.elapsed().as_nanos();
            if j == 0 {
                first.get_or_insert_with(|| start.elapsed());
            }
        }
        parity += usize::from(output[0] == *mlx);
        if output[0].as_ref() != Some(expected)
            && output[0].as_deref() != Some("Wait for evidence.")
        {
            wrong += 1;
        }
        results.push((output, ns));
    }
    println!(
        "{}",
        serde_json::json!({"first_s":first.unwrap().as_secs_f64(),"load_s":load.as_secs_f64(),"parity":parity,"wrong_or_invalid":wrong,"results":results})
    );
    ensure!(parity == cases.len(), "native/MLX divergence");
    ensure!(wrong == 0, "unqualified proposals");
    Ok(())
}
