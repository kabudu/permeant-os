fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (Some(src), Some(dst), None) = (args.next(), args.next(), args.next()) else {
        anyhow::bail!("usage: pack model.safetensors model.eq8");
    };
    permeant_ember::pack(src.as_ref(), dst.as_ref())
}
