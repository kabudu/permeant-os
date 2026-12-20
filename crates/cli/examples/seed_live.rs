//! Private, target-local bridge. The remote source supplies only fixed-size IDs;
//! all boundaries and fence acknowledgements come from the trusted controller.
use anyhow::{ensure, Result};
use permeant_orchestrator::seed::{attest, Observation, SeedSupervisor};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use usxf_core::{agent_seed::Boundary, SigningKey};

fn main() -> Result<()> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or_else(|| anyhow::anyhow!("missing vault"))?,
    );
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let witness = SigningKey::from_bytes(&rand::random());
    let mut supervisor = None;
    let mut history = Vec::with_capacity(1937);
    for count in [1920, 16, 1] {
        let mut metadata = Vec::new();
        input.by_ref().take(4097).read_until(b'\n', &mut metadata)?;
        ensure!(
            metadata.len() <= 4096 && metadata.ends_with(b"\n"),
            "invalid cut"
        );
        let b: Boundary = serde_json::from_slice(&metadata)?;
        if supervisor.is_none() {
            supervisor = Some(SeedSupervisor::create(
                &dir,
                b.session.clone(),
                1,
                rand::random(),
                SigningKey::from_bytes(&rand::random()),
                witness.verifying_key(),
            )?);
        }
        let sig = attest(&b, &witness)?;
        for _ in 0..count {
            let mut word = [0; 4];
            input.read_exact(&mut word)?;
            history.push(u32::from_le_bytes(word));
        }
        let monitor = supervisor.as_mut().expect("initialized above");
        let event = monitor.observe(b, &sig, &history, |epoch| {
            ensure!(epoch == 1, "unexpected source epoch");
            writeln!(output, "fence")?;
            output.flush()?;
            let mut ack = [0; 2];
            input.read_exact(&mut ack)?;
            ensure!(&ack == b"2\n", "missing durable fence");
            Ok(2)
        })?;
        match event {
            Observation::Published { pin, .. } => writeln!(output, "{pin}")?,
            Observation::Recovered(seed) => {
                ensure!(
                    seed.boundary.generation == 2 && seed.tokens.len() == 1936,
                    "unexpected replay"
                );
                for id in seed.tokens {
                    output.write_all(&id.to_le_bytes())?;
                }
                return output.flush().map_err(Into::into);
            }
        }
        output.flush()?;
    }
    anyhow::bail!("no divergence")
}
