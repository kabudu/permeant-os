//! Local qualification only. No activation or external effects.
use anyhow::{ensure, Context, Result};
use permeant_ember::{Ember, Precision};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

fn main() -> Result<()> {
    let path = PathBuf::from(std::env::args_os().nth(1).context("weights")?);
    let engine = Ember::load_as(&path, Precision::Mixed)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut line = Vec::new();
        if input.by_ref().take(65537).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        ensure!(line.len() <= 65536, "oversize");
        let ids: Vec<u32> = serde_json::from_slice(&line)?;
        let token = engine.greedy(&ids, 1)?.tokens;
        writeln!(output, "{}", serde_json::to_string(&token)?)?;
        output.flush()?;
    }
    Ok(())
}
