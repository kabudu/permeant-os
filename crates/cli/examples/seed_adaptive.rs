//! Private T4 benchmark bridge. Ordered, token-major K then V per layer.
use anyhow::{anyhow, ensure, Context, Result};
use qatq::checkpoint::portable::living::{Geometry, Precision, Sealed, Store};
use std::{
    io::{self, Read, Write},
    path::Path,
};

#[path = "../src/seed_plan.rs"]
mod seed_plan;

fn check<T>(r: Result<T, String>) -> Result<T> {
    r.map_err(|e| anyhow!(e))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["plan"] {
        return seed_plan::run();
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
        ("window", [pin, start, end]) => {
            let sealed = check(Sealed::open(&path, pin))?;
            ensure!(
                sealed.geometry() == &geometry && sealed.tokens() == rows,
                "checkpoint mismatch"
            );
            let (start, end): (usize, usize) = (start.parse()?, end.parse()?);
            ensure!(start < end && end <= rows, "invalid window");
            // Buffer all touched K/V records before emitting any output.
            // This does not authenticate untouched rows or replace full restore.
            let mut raw = Vec::with_capacity((end - start) * 48 * (stride / rows));
            for index in 0..48 {
                raw.extend(check(sealed.read_window(index, start..end))?);
            }
            io::stdout().write_all(&raw)?;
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
