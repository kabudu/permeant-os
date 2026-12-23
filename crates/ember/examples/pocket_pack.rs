use anyhow::{bail, Result};
use permeant_ember::pocket::{pack, Layout};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [depth, source, destination] = args.as_slice() else {
        bail!("usage: pocket_pack 12|24 model.safetensors model.epq4");
    };
    let layout = match depth.as_str() {
        "12" => Layout::Half,
        "24" => Layout::Full,
        _ => bail!("unsupported layer count"),
    };
    pack(Path::new(source), Path::new(destination), layout)
}
