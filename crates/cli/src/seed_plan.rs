use anyhow::{ensure, Context, Result};
use permeant_orchestrator::adaptive::{choose, Budget, Estimate};
use serde::Deserialize;
use std::io::{self, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    candidates: [Estimate; 3],
    budget: Budget,
}

pub fn run() -> Result<()> {
    let mut raw = Vec::new();
    io::stdin().take(4097).read_to_end(&mut raw)?;
    ensure!(raw.len() <= 4096, "oversized plan");
    let req: Request =
        serde_json::from_slice(&raw).map_err(|_| anyhow::anyhow!("invalid planning request"))?;
    let decision = choose(&req.candidates, req.budget).context("no eligible recovery path")?;
    serde_json::to_writer(io::stdout(), &decision)?;
    Ok(())
}
