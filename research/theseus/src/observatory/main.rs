#[cfg(not(unix))]
fn main() {
    eprintln!("Observatory requires Unix file permissions");
    std::process::exit(1);
}

#[cfg(unix)]
mod local;
#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    local::run()
}
