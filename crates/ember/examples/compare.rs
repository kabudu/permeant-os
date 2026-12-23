//! Compare fixed-length greedy continuations, without a tokenizer or server.
use anyhow::Result;
use permeant_ember::{Ember, Precision};
use std::path::Path;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (Some(src), Some(packed), None) = (args.next(), args.next(), args.next()) else {
        anyhow::bail!("usage: compare model.safetensors model.eq8");
    };
    let ids: &[&[u32]] = &[
        &[3889, 2660, 517],
        &[785, 6722, 315, 9625, 374],
        &[17, 488, 220, 17, 284],
        &[785, 3974, 13876, 38835, 34208, 916],
        &[750, 912, 2877, 11, 293, 982, 262, 470],
        &[785, 14002, 315, 4017, 374],
        &[27473, 311, 15154, 25, 23811],
        &[2507, 25, 220, 16, 11, 220, 17, 11, 220, 18, 11],
        &[28253, 93377, 518],
    ];
    let run = |path: &Path, mode| -> Result<Vec<Vec<u32>>> {
        let model = Ember::load_as(path, mode)?;
        ids.iter()
            .map(|prompt| Ok(model.greedy(prompt, 8)?.tokens))
            .collect()
    };
    let baseline = run(src.as_ref(), Precision::F32)?;
    let candidate = run(packed.as_ref(), Precision::Int8)?;
    let mixed = run(src.as_ref(), Precision::Mixed)?;
    println!(
        "{}",
        serde_json::json!({"inputs":ids,"f32":baseline,"int8":candidate,"mixed":mixed})
    );
    anyhow::ensure!(baseline == mixed, "mixed continuation mismatch");
    Ok(())
}
