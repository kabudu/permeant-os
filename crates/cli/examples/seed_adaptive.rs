//! Private T4 benchmark bridge. Ordered, token-major K then V per layer.
use anyhow::{anyhow, ensure, Context, Result};
use permeant_orchestrator::adaptive::{choose, Budget, Estimate};
use qatq::checkpoint::portable::living::{Geometry, Precision, Sealed, Store};
use serde::Deserialize;
use std::{
    io::{self, Read, Write},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    candidates: [Estimate; 3],
    budget: Budget,
}

fn check<T>(r: Result<T, String>) -> Result<T> {
    r.map_err(|e| anyhow!(e))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["plan"] {
        let mut raw = Vec::new();
        io::stdin().take(4097).read_to_end(&mut raw)?;
        ensure!(raw.len() <= 4096, "oversized plan");
        let req: Request = serde_json::from_slice(&raw)?;
        let decision = choose(&req.candidates, req.budget).context("no eligible recovery path")?;
        serde_json::to_writer(io::stdout(), &decision)?;
        return Ok(());
    }
    let [op, dir, identity, count, rest @ ..] = args.as_slice() else {
        anyhow::bail!("invalid arguments")
    };
    let dir = Path::new(dir);
    let rows: usize = count.parse()?;
    ensure!(matches!(rows, 128 | 1920), "invalid token span");
    let geometry = Geometry {
        identity: identity.clone(),
        dtype: Precision::F16,
        layers: (0..24).collect(),
        heads: vec![0, 1],
        width: 64,
    };
    let stride = rows * 2 * 64 * 2;
    let path = dir.join("chosen.lp01");
    match (op.as_str(), rest) {
        ("seal", []) => {
            let mut raw = Vec::new();
            io::stdin()
                .take((48 * stride + 1) as u64)
                .read_to_end(&mut raw)?;
            ensure!(raw.len() == 48 * stride, "wrong capture length");
            let store = check(Store::create(&dir.join("store")))?;
            let commit = check(store.append(
                None,
                &geometry,
                &raw.chunks_exact(stride).collect::<Vec<_>>(),
                rows,
            ))?;
            let original = dir.join("original.lp01");
            let pin = check(check(store.snapshot(&commit.pin))?.seal(&original))?;
            let sealed = check(Sealed::open(&original, &pin))?;
            let report = check(sealed.optimize(Some(&path), 0))?;
            let chosen = report["pin"].as_str().context("missing pin")?;
            let optimized = check(Sealed::open(&path, chosen))?;
            let content = check(sealed.content_id())?;
            ensure!(
                check(optimized.content_id())? == content,
                "repack changed content"
            );
            println!(
                "{}",
                serde_json::json!({"pin":chosen,"content":content,
                "original_bytes":original.metadata()?.len(),"bytes":path.metadata()?.len()})
            );
        }
        ("restore", [pin]) => {
            let sealed = check(Sealed::open(&path, pin))?;
            ensure!(
                sealed.geometry() == &geometry && sealed.tokens() == rows,
                "checkpoint mismatch"
            );
            let mut raw = vec![0; stride * 48];
            for (index, stream) in raw.chunks_exact_mut(stride).enumerate() {
                check(sealed.restore_into(index, stream))?;
            }
            io::stdout().write_all(&raw)?;
        }
        _ => anyhow::bail!("invalid operation"),
    }
    Ok(())
}
