//! EG09: read-only plan advice bound to a PAS1 replay pair.
//! The authority supplies all ReplayPair fields except the two wire packets.
//! A matching next step is not a lease or permission to execute.
use super::{
    eg08::{self, Router},
    parse_history,
};
use anyhow::{ensure, Result};
use usxf_core::{agent_seed::ReplayPair, compute_sha256};

/// Explicit opt-in to the EG09 advisory policy, not a generic replay profile.
pub fn policy_digest() -> String {
    compute_sha256(b"PermeantOS/EG09/ordered-advice/v1")
}

/// Commit to the exact ordered plan and evidence text for Boundary.memory.
/// Actions are parsed from the report, not an unbound parallel argument.
pub fn report_digest(prompt: &str) -> Result<String> {
    ensure!(prompt.len() <= 2048, "oversized history");
    Ok(compute_sha256(
        &[b"PermeantOS/EG09/report/v1\0".as_slice(), prompt.as_bytes()].concat(),
    ))
}

/// Select the matched control or the lazy pinned classifier.
pub enum Method<'a> {
    Rules,
    Neural(&'a mut Router),
}

/// Return only the index of an independently confirmed unresolved operation.
/// Use a trusted Unix clock and authority-supplied pins and expected boundaries.
/// Reject expired records even if model loading crossed the expiry boundary.
pub fn confirmed_next(
    pair: &ReplayPair,
    prompt: &str,
    method: Method<'_>,
    mut now: impl FnMut() -> u64,
) -> Result<Option<usize>> {
    let start = now();
    let boundary = pair.verify(start)?.boundary;
    ensure!(
        boundary.policy == policy_digest() && boundary.memory == report_digest(prompt)?,
        "unexpected advice policy or report"
    );
    let cursor = boundary.cursor as usize;
    let (plan, _) = parse_history(prompt)?;
    ensure!(
        plan.get(cursor) == Some(&boundary.operation),
        "unexpected unresolved operation"
    );
    let trial = match method {
        Method::Rules => eg08::rules_only(prompt)?,
        Method::Neural(router) => router.evaluate(prompt)?,
    };
    let end = now();
    ensure!(
        end >= start && pair.records.iter().all(|r| end < r.expected.expires),
        "stale advice"
    );
    Ok((trial.proposal.cursor() == Some(cursor)).then_some(cursor))
}
