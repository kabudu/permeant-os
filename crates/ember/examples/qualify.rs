//! Standalone qualification against the original M4 F32 continuations.
//! Never use this public fixture as evidence for private seed replay.
use anyhow::{ensure, Result};
use permeant_ember::pocket::{Layout, Pocket};
use permeant_ember::{Ember, Precision};
use std::path::Path;
use std::time::Instant;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(src) = args.next() else {
        anyhow::bail!("usage: qualify MODEL [mixed|12|24] [bridge]");
    };
    let mode = args.next().unwrap_or_else(|| "mixed".into());
    let task = args.next();
    ensure!(
        args.next().is_none() && task.as_ref().is_none_or(|v| v == "bridge"),
        "invalid arguments"
    );
    // docs/ember-m4-mixed.json, short_greedy.inputs and .f32
    let cases: &[(&[u32], [u32; 8])] = &[
        (
            &[3889, 2660, 517],
            [11, 264, 2813, 429, 45572, 304, 279, 5670],
        ),
        (
            &[785, 6722, 315, 9625, 374],
            [12095, 13, 1084, 374, 279, 7772, 3283, 304],
        ),
        (
            &[17, 488, 220, 17, 284],
            [220, 19, 198, 59, 2533, 4416, 11, 279],
        ),
        (
            &[785, 3974, 13876, 38835, 34208, 916],
            [264, 15678, 5562, 11, 323, 279, 5562, 374],
        ),
        (
            &[750, 912, 2877, 11, 293, 982, 262, 470],
            [264, 488, 293, 271, 750, 32256, 2877, 11],
        ),
        (
            &[785, 14002, 315, 4017, 374],
            [1304, 12148, 32, 13, 23185, 198, 33, 13],
        ),
        (
            &[27473, 311, 15154, 25, 23811],
            [11, 1246, 525, 498, 1939, 61797, 1447, 68012],
        ),
        (
            &[2507, 25, 220, 16, 11, 220, 17, 11, 220, 18, 11],
            [220, 19, 11, 220, 20, 11, 220, 21],
        ),
        (
            &[28253, 93377, 518],
            [220, 15, 12348, 61347, 323, 88955, 518, 220],
        ),
    ];
    let start = Instant::now();
    let (profile, engine, pocket) = if mode == "mixed" {
        (
            Precision::Mixed.profile(),
            Some(Ember::load_as(Path::new(&src), Precision::Mixed)?),
            None,
        )
    } else {
        let layout = if mode == "12" {
            Layout::Half
        } else if mode == "24" {
            Layout::Full
        } else {
            anyhow::bail!("unsupported layout")
        };
        let p = Pocket::load(Path::new(&src), layout)?;
        (p.profile().to_owned(), None, Some(p))
    };
    let greedy = |ids: &[u32], count| match &engine {
        Some(m) => m.greedy(ids, count),
        None => pocket.as_ref().unwrap().greedy(ids, count),
    };
    if task.is_some() {
        let loaded = start.elapsed();
        let period = [
            3889, 2660, 517, 3126, 11906, 2530, 15592, 13, 1096, 9934, 374, 36204, 11504, 311,
            1936, 264, 11924, 3887, 84648, 6500, 624,
        ];
        let ids: Vec<_> = period.into_iter().cycle().take(1936).collect();
        let output = greedy(&ids, 32)?;
        let elapsed = start.elapsed();
        let prefix = output
            .tokens
            .iter()
            .zip(period.iter().cycle().skip(1936))
            .take_while(|(a, b)| a == b)
            .count();
        println!(
            "{}",
            serde_json::json!({"profile":profile,"load_s":loaded.as_secs_f64(),
          "first_generated_s":output.first_token_at.duration_since(start).as_secs_f64(),
          "bridge_s":elapsed.as_secs_f64(),"exact_prefix":prefix,"outputs":output.tokens})
        );
        ensure!(prefix == 32, "bridge differs from reference");
        return Ok(());
    }
    let mut results = Vec::new();
    let mut matches = 0;
    for (input, expected) in cases {
        let ids = greedy(input, expected.len())?.tokens;
        matches += usize::from(ids == *expected);
        results.push(ids);
    }
    println!(
        "{}",
        serde_json::json!({"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"profile":profile,"matches":matches,"outputs":results})
    );
    ensure!(
        matches == cases.len(),
        "continuation differs from pinned F32 reference"
    );
    Ok(())
}
