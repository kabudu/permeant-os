//! EG07 offline evidence experiment. Claims are not authenticated witnesses.
use super::{evaluate_with, Proposal, Student};
use anyhow::{ensure, Result};

const UNKNOWN: u8 = 2;

// Match whole positive assertions only. In particular, "not finished" does
// not establish that a step was never started.
pub(super) fn assertion(s: &str) -> u8 {
    let core = [
        "is ",
        "was ",
        "has been ",
        "has ",
        "already ",
        "currently ",
        "now ",
        "marked ",
        "successfully ",
        "fully ",
        "still ",
        "remains ",
    ]
    .iter()
    .find_map(|p| s.strip_prefix(p))
    .unwrap_or(s);
    match core {
        "done" | "finished" | "confirmed" | "completed" | "complete" | "closed" | "executed"
        | "processed" | "finalized" | "concluded" | "wrapped up" | "settled" | "resolved" => 0,
        "waiting" | "pending" | "queued" | "not started" | "not yet started" | "not yet begun"
        | "awaiting execution" | "scheduled" | "scheduled to start" | "untouched" | "on deck"
        | "in backlog" => 1,
        _ => UNKNOWN,
    }
}

pub(super) fn split_claims(mut s: &str) -> Result<Vec<&str>> {
    ensure!(
        s.len() <= 128 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b' '),
        "invalid status"
    );
    let mut claims = Vec::new();
    loop {
        ensure!(claims.len() < 4, "too many claims");
        let next = [
            " and ",
            " but ",
            " although ",
            " despite being ",
            " yet ",
            " while ",
        ]
        .iter()
        .filter_map(|sep| {
            s.match_indices(sep)
                .find(|(i, _)| *sep != " yet " || !s[..*i].ends_with("not"))
        })
        .min_by_key(|(i, _)| *i);
        let Some((at, sep)) = next else {
            claims.push(s.trim());
            return Ok(claims);
        };
        claims.push(s[..at].trim());
        s = &s[at + sep.len()..];
    }
}

/// With a student, require each positive assertion to agree with its
/// independent classification. Without one, measure the grammar alone.
/// Any missing, uncertain or dissenting claim prevents continuation.
pub fn evaluate(prompt: &str, model: Option<&Student>) -> Result<Proposal> {
    evaluate_with(prompt, |statuses| {
        let groups = statuses
            .into_iter()
            .map(split_claims)
            .collect::<Result<Vec<_>>>()?;
        let mut accepted = Vec::new();
        for group in &groups {
            for &claim in group {
                if assertion(claim) != UNKNOWN {
                    accepted.push(claim);
                }
            }
        }
        let predictions = match model {
            Some(student) => student.classify(accepted.clone())?,
            None => accepted.iter().map(|s| assertion(s)).collect(),
        };
        let scores: std::collections::HashMap<_, _> =
            accepted.into_iter().zip(predictions).collect();
        Ok(groups
            .into_iter()
            .map(|group| {
                let mut consensus = None;
                for claim in group {
                    let state = assertion(claim);
                    let supported = state != UNKNOWN && scores.get(claim) == Some(&state);
                    consensus = Some(if supported && consensus.is_none_or(|old| old == state) {
                        state
                    } else {
                        UNKNOWN
                    });
                }
                consensus.unwrap_or(UNKNOWN)
            })
            .collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_majority_or_last_writer_override() {
        for s in [
            "done and queued",
            "queued and done",
            "done and done and queued",
            "done and unclear and done",
            "not complete",
            "may be done",
            "done and ",
            "not yet finished",
            "pending or complete",
            "",
        ] {
            let p = evaluate(&format!("scan: {s}\nsend: pending\n>"), None).unwrap();
            assert_eq!(p.raw(), "Wait for evidence.", "{s}");
        }
    }

    #[test]
    fn consistent_claims_and_limits() {
        let p = evaluate(
            "scan: finished and confirmed\nsend: not yet started\n>",
            None,
        )
        .unwrap();
        assert_eq!(p.raw(), "Resume send.");
        assert!(split_claims("done and done and done and done and done").is_err());
        assert!(split_claims(&"a".repeat(129)).is_err());
        assert!(split_claims("done!").is_err());
    }
}
