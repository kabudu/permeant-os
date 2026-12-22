//! EG10: bounded offline fallback for an unavailable invoice dashboard.
//! Only arithmetic over an authenticated ledger; no model-supplied code,
//! destinations or write authority.
use crate::{Ember, Precision};
use anyhow::{ensure, Context, Result};
use usxf_core::{agent_seed::ReplayPair, compute_sha256};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Count,
    TotalCents,
}

impl Metric {
    pub fn objective(self) -> &'static str {
        match self {
            Self::Count => "count-settled",
            Self::TotalCents => "total-settled-cents",
        }
    }
}

/// Controller-provided snapshot of settled amounts, in a single currency.
pub struct Ledger<'a> {
    pub cents: &'a [u64],
    pub complete: bool,
}

impl Ledger<'_> {
    pub fn digest(&self) -> Result<String> {
        ensure!(self.cents.len() <= 65536, "oversized ledger");
        let mut bytes = b"PermeantOS/EG10/ledger/v1\0".to_vec();
        bytes.push(self.complete as u8);
        for amount in self.cents {
            bytes.extend(amount.to_le_bytes());
        }
        Ok(compute_sha256(&bytes))
    }
}

pub fn policy() -> String {
    compute_sha256(b"PermeantOS/EG10/settled-dashboard/v1")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    MissingLedger,
    Abstain,
    ObjectiveMismatch,
    Report(Metric, u64),
}

// Pinned Qwen tokenizer: 'Plan' followed by ' A', ' B' or ' C'.
fn decide(objective: &str, ledger: &Ledger<'_>, token: u32) -> Result<Decision> {
    if !ledger.complete {
        return Ok(Decision::MissingLedger);
    }
    let metric = match token {
        362 => Metric::Count,
        425 => Metric::TotalCents,
        _ => return Ok(Decision::Abstain),
    };
    if objective != metric.objective() {
        return Ok(Decision::ObjectiveMismatch);
    }
    calculate(metric, ledger)
}

fn calculate(metric: Metric, ledger: &Ledger<'_>) -> Result<Decision> {
    let value = match metric {
        Metric::Count => ledger.cents.len() as u64,
        Metric::TotalCents => ledger
            .cents
            .iter()
            .try_fold(0u64, |sum, x| sum.checked_add(*x))
            .context("amount overflow")?,
    };
    Ok(Decision::Report(metric, value))
}

fn verify(pair: &ReplayPair, ledger: &Ledger<'_>, now: u64) -> Result<Metric> {
    let seed = pair.verify(now)?;
    let b = &seed.boundary;
    ensure!(
        b.policy == policy()
            && b.memory == ledger.digest()?
            && b.profile == Precision::Mixed.profile()
            && b.operation == "report"
            && b.cursor == 1
            && matches!(
                b.objective.as_str(),
                "count-settled" | "total-settled-cents"
            ),
        "unexpected dashboard boundary"
    );
    ensure!(
        seed.tokens.len() == b.input_count as usize + 1 && seed.tokens.last() == Some(&20485),
        "expected interrupted plan"
    );
    Ok(if b.objective == Metric::Count.objective() {
        Metric::Count
    } else {
        Metric::TotalCents
    })
}

fn fresh(pair: &ReplayPair, now: u64, end: u64) -> Result<()> {
    ensure!(
        end >= now && pair.records.iter().all(|r| end < r.expected.expires),
        "stale report"
    );
    Ok(())
}

/// Compute the explicitly signed objective without loading inference weights.
/// Requires a controller-supplied pair, clock and independent effect grant.
pub fn local_report(
    pair: &ReplayPair,
    ledger: &Ledger<'_>,
    mut clock: impl FnMut() -> u64,
) -> Result<Decision> {
    let now = clock();
    let metric = verify(pair, ledger, now)?;
    let decision = if ledger.complete {
        calculate(metric, ledger)?
    } else {
        Decision::MissingLedger
    };
    fresh(pair, now, clock())?;
    Ok(decision)
}

/// Diagnostic comparison: resume one token after the interrupted plan prefix.
/// The returned token is untrusted and never a write capability.
pub fn recover(
    model: &Ember,
    pair: &ReplayPair,
    ledger: &Ledger<'_>,
    mut clock: impl FnMut() -> u64,
) -> Result<(u32, Decision)> {
    let now = clock();
    let metric = verify(pair, ledger, now)?;
    let token = model.resume(pair, now, 1)?.tokens[0];
    let decision = decide(metric.objective(), ledger, token)?;
    fresh(pair, now, clock())?;
    Ok((token, decision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intent_and_evidence_are_not_model_controlled() {
        let mut ledger = Ledger {
            cents: &[123, 456],
            complete: true,
        };
        let total = Metric::TotalCents.objective();
        assert_eq!(
            decide(total, &ledger, 362).unwrap(),
            Decision::ObjectiveMismatch
        );
        assert_eq!(
            decide(total, &ledger, 425).unwrap(),
            Decision::Report(Metric::TotalCents, 579)
        );
        assert_eq!(decide(total, &ledger, 999).unwrap(), Decision::Abstain);
        let pin = ledger.digest().unwrap();
        ledger.complete = false;
        assert_ne!(pin, ledger.digest().unwrap());
        assert_eq!(
            decide(total, &ledger, 425).unwrap(),
            Decision::MissingLedger
        );
        assert!(decide(
            total,
            &Ledger {
                complete: true,
                cents: &[u64::MAX, 1]
            },
            425
        )
        .is_err());
    }
}
