//! Read a JSON token-ID prompt on stdin; emit one greedy token per line.
use anyhow::{ensure, Result};
use permeant_ember::{Ember, Precision};
use std::io::{self, Read, Write};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("expected weights and count"))?;
    let count = args.next().unwrap_or_default().to_string_lossy().parse()?;
    let mut bytes = vec![];
    io::stdin().take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "prompt too large");
    let prompt: Vec<u32> = serde_json::from_slice(&bytes)?;
    let engine = Ember::load_as(path.as_ref(), Precision::Mixed)?;
    engine.stream_greedy(&prompt, count, |token| {
        let mut out = io::stdout().lock();
        writeln!(out, "{token}")?;
        out.flush()?;
        Ok(())
    })?;
    Ok(())
}
