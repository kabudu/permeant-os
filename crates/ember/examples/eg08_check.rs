//! No live recovery. Compare EG08 with rules alone on simulated records.
use anyhow::{ensure, Context, Result};
use permeant_ember::eg05::{eg07, eg08::Router};
use std::{path::PathBuf, time::Instant};
type Case = (String, String, String, Vec<String>, Option<usize>);

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let weights = PathBuf::from(args.next().context("expected weights path")?);
    let cases: Vec<Case> =
        serde_json::from_slice(&std::fs::read(args.next().context("expected fixture")?)?)?;
    ensure!(cases.len() == 1840, "incomplete fixture");
    let mut seed = args
        .next()
        .context("order seed")?
        .to_string_lossy()
        .parse::<u32>()?;
    let mut router = Router::new(&weights);
    let mut rows = Vec::new();
    let mut errors = 0;
    let mut wrong = 0;
    let mut first = None;
    let mut bad_record = 0;
    let overhead = (0..1000).map(|_| Instant::now().elapsed().as_nanos()).min();
    for (i, (_, prompt, target, plan, cursor)) in cases.iter().enumerate() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let rules_first = seed >> 31 == 0;
        let rules = || -> Result<_> {
            let t = Instant::now();
            let answer = eg07::evaluate(prompt, None)?.raw();
            Ok((answer, t.elapsed().as_nanos()))
        };
        let before = if rules_first { Some(rules()?) } else { None };
        let t = Instant::now();
        let trial = router.evaluate(prompt)?;
        let answer = trial.proposal.raw();
        let ns = t.elapsed().as_nanos();
        let base = match before {
            Some(pair) => pair,
            None => rules()?,
        };
        if trial.inferred_steps > 0 && first.is_none() {
            first = Some(i);
        }
        let checked = trial.proposal.checked(plan, *cursor);
        let wait = "Wait for evidence.";
        errors += usize::from(answer != *target);
        wrong += usize::from(answer != *target && answer != wait);
        bad_record += usize::from(checked != *target && checked != wait);
        let mut changed = plan.clone();
        changed.swap(0, 1);
        ensure!(
            trial.proposal.checked(&changed, *cursor) == wait
                && trial.proposal.checked(plan, None) == wait,
            "record mismatch accepted"
        );
        if let Some(c) = cursor {
            // A cursor different from the *proposal* must always be rejected.
            if answer == *target {
                ensure!(
                    trial
                        .proposal
                        .checked(plan, Some((c + 1) % (plan.len() + 1)))
                        == wait,
                    "stale cursor accepted"
                );
            }
        }
        rows.push((answer, checked, trial.inferred_steps, ns, base, rules_first));
    }
    println!(
        "{}",
        serde_json::json!({"first":first,"timer_min_ns":overhead,"errors":errors,"wrong":wrong,"checked_wrong":bad_record,"rows":rows})
    );
    ensure!(errors == 0 && bad_record == 0, "not qualified");
    Ok(())
}
