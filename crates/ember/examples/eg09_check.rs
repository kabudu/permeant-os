//! Offline signed fixtures. Public test keys only; never execute proposals.
use anyhow::{ensure, Context, Result};
use permeant_ember::eg05::{
    eg08::{self, Router},
    eg09::{self, Method},
};
use std::{path::PathBuf, time::Instant};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary, ReplayPair, ReplayRecord},
    compute_sha256, SigningKey,
};

type Case = (String, String, String, Vec<String>, Option<usize>);

fn pair(prompt: &str, cursor: usize, operation: &str) -> Result<ReplayPair> {
    let key = [17; 32];
    let signer = SigningKey::from_bytes(&[21; 32]);
    let record = |generation, predecessor, tokens: Vec<u32>| -> Result<ReplayRecord> {
        let digest = compute_sha256(
            &tokens
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let seed = AgentSeedV1 {
            boundary: Boundary {
                agent: "fixture".into(),
                session: "eg09".into(),
                generation,
                predecessor,
                issued: 100,
                expires: 200,
                epoch: 1,
                profile: compute_sha256(b"synthetic"),
                policy: eg09::policy_digest(),
                memory: eg09::report_digest(prompt)?,
                witness: digest.clone(),
                objective: "continue".into(),
                cursor: cursor.try_into()?,
                operation: operation.into(),
                request: compute_sha256(operation.as_bytes()),
                input_count: 2,
                evaluated_count: 2,
            },
            tokens,
        };
        let wire = seed.seal(&key, &signer)?;
        Ok(ReplayRecord {
            pin: compute_sha256(&wire),
            wire,
            expected: seed.boundary,
            tokens_sha256: digest,
        })
    };
    let first = record(1, None, vec![4, 5])?;
    let last = record(2, Some(first.pin.clone()), vec![4, 5, 6])?;
    Ok(ReplayPair {
        key,
        signer: signer.verifying_key().to_bytes(),
        fenced_epoch: 2,
        records: [first, last],
    })
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut router = Router::new(&PathBuf::from(
        args.next().context("expected EG06 weights")?,
    ));
    let cases: Vec<Case> =
        serde_json::from_slice(&std::fs::read(args.next().context("expected fixture")?)?)?;
    ensure!(cases.len() == 1901, "incomplete fixture");
    let mut seed = args
        .next()
        .context("order seed")?
        .to_string_lossy()
        .parse::<u32>()?;
    let mut rows = Vec::new();
    let mut errors = [0; 2];
    for (_, prompt, target, plan, cursor) in cases {
        let signed = cursor
            .filter(|&c| c < plan.len())
            .map(|c| pair(&prompt, c, &plan[c]))
            .transpose()?;
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut outputs = Vec::new();
        for neural in [seed >> 31 == 0, seed >> 31 != 0] {
            let t = Instant::now();
            let trial = if neural {
                router.evaluate(&prompt)?
            } else {
                eg08::rules_only(&prompt)?
            };
            let raw = trial.proposal.raw();
            let ns = t.elapsed().as_nanos();
            let verified = if let Some(ref signed) = signed {
                let t = Instant::now();
                let method = if neural {
                    Method::Neural(&mut router)
                } else {
                    Method::Rules
                };
                let advice = eg09::confirmed_next(signed, &prompt, method, || 120)?;
                let elapsed = t.elapsed().as_nanos();
                ensure!(
                    advice == if raw == target { cursor } else { None },
                    "unexpected signed decision"
                );
                Some((advice, elapsed))
            } else {
                None
            };
            errors[neural as usize] += usize::from(raw != target);
            outputs.push((neural, raw, ns, trial.inferred_steps, verified));
        }
        rows.push(outputs);
    }
    println!("{}", serde_json::json!({"errors":errors,"rows":rows}));
    ensure!(errors == [0, 0], "not qualified");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const PROMPT: &str = "scan: done\nfile: pending\n>";

    #[test]
    fn signer_chain_report_and_fence() -> Result<()> {
        let fixture = || pair(PROMPT, 1, "file");
        let check = |p: &ReplayPair| eg09::confirmed_next(p, PROMPT, Method::Rules, || 110);
        assert_eq!(check(&fixture()?)?, Some(1));
        for i in 0..2 {
            let mut p = fixture()?;
            p.records[i].wire[40] ^= 1;
            assert!(check(&p).is_err());
        }
        let mut p = fixture()?;
        p.signer = SigningKey::from_bytes(&[42; 32]).verifying_key().to_bytes();
        assert!(check(&p).is_err());
        let mut p = fixture()?;
        p.fenced_epoch = 1;
        assert!(check(&p).is_err());
        assert!(check(&pair("scan: done\nfile: waiting\n>", 1, "file")?).is_err());
        assert!(check(&pair(PROMPT, 1, "send")?).is_err());
        assert_eq!(check(&pair(PROMPT, 0, "scan")?)?, None);
        Ok(())
    }

    #[test]
    fn expiration_and_rollback() -> Result<()> {
        let p = pair(PROMPT, 1, "file")?;
        for times in [[100, 200], [150, 149], [99, 101]] {
            let mut clock = times.into_iter();
            assert!(
                eg09::confirmed_next(&p, PROMPT, Method::Rules, || clock.next().unwrap()).is_err()
            );
        }
        Ok(())
    }
}
