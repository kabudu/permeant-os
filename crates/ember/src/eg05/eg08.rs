//! Offline dual-path diagnostics. Neither a prediction nor a matching
//! synthetic record authenticates a witness or grants authority.
use super::{
    eg07::{assertion, split_claims},
    evaluate_with, Proposal, Student,
};
use anyhow::Result;
use std::path::{Path, PathBuf};

const UNKNOWN: u8 = 2;

/// Load the pinned EG06 weights only on first eligible fallback.
pub struct Router {
    weights: PathBuf,
    student: Option<Student>,
}

/// Pre-verification diagnostic plus the route taken.
pub struct Trial {
    pub proposal: Proposal,
    pub inferred_steps: usize,
}

impl Router {
    pub fn new(weights: &Path) -> Self {
        Self {
            weights: weights.to_owned(),
            student: None,
        }
    }

    /// Parse every step before running inference. Model loading and inference
    /// errors return no proposal. Always check against an independent record.
    pub fn evaluate(&mut self, prompt: &str) -> Result<Trial> {
        route(prompt, |texts| {
            let model = match &self.student {
                Some(model) => model,
                None => self.student.insert(Student::load_eg06(&self.weights)?),
            };
            model.classify(texts)
        })
    }
}

// Accept a bounded subject/predicate form rather than treating the absence
// of known hedge words as certainty. No free-text modifier is discarded.
fn expanded(text: &str) -> u8 {
    let words: Vec<_> = text.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["not", "begun" | "started", "yet"] | ["in", "the", "queue"] | ["still", "in", "queue"] => {
            1
        }
        ["waiting", "to", "begin" | "start"] => 1,
        ["awaiting", object] | ["waiting" | "queued", "for", object]
            if matches!(
                *object,
                "dispatch" | "execution" | "processing" | "pickup" | "review" | "scheduling"
            ) =>
        {
            1
        }
        [subject, rest @ ..]
            if matches!(
                *subject,
                "job"
                    | "task"
                    | "execution"
                    | "work"
                    | "operation"
                    | "processing"
                    | "step"
                    | "request"
            ) =>
        {
            let predicate = match rest {
                [word] | ["has" | "is" | "already", word] => *word,
                _ => return UNKNOWN,
            };
            match predicate {
                "succeeded" => 0,
                "unstarted" => 1,
                _ => assertion(predicate),
            }
        }
        _ => UNKNOWN,
    }
}

fn eligible(text: &str) -> bool {
    expanded(text) != UNKNOWN
}

/// Matched control: same eligible constructions, no neural inference.
pub fn rules_only(prompt: &str) -> Result<Trial> {
    let mut trial = route(prompt, |texts| {
        Ok(texts.into_iter().map(expanded).collect())
    })?;
    trial.inferred_steps = 0;
    Ok(trial)
}

fn route<'a>(
    prompt: &'a str,
    infer: impl FnOnce(Vec<&'a str>) -> Result<Vec<u8>>,
) -> Result<Trial> {
    let mut inferred_steps = 0;
    let proposal = evaluate_with(prompt, |statuses| {
        let mut states = Vec::new();
        let mut unresolved = Vec::new();
        let mut blocked = false;
        let mut pending = false;
        for (index, status) in statuses.into_iter().enumerate() {
            let claims = split_claims(status)?;
            let state = assertion(claims[0]);
            if claims.len() == 1 && state == UNKNOWN && eligible(claims[0]) {
                unresolved.push((index, claims[0]));
            } else if state == UNKNOWN
                || claims.iter().any(|s| assertion(s) != state)
                || (pending && state == 0)
            {
                blocked = true;
                states.push(UNKNOWN);
                continue;
            }
            pending |= state == 1;
            states.push(state);
        }
        if !blocked && !unresolved.is_empty() {
            inferred_steps = unresolved.len();
            let predictions = infer(unresolved.iter().map(|&(_, s)| s).collect())?;
            anyhow::ensure!(predictions.len() == inferred_steps, "incomplete inference");
            for ((index, _), state) in unresolved.into_iter().zip(predictions) {
                states[index] = state;
            }
        }
        Ok(states)
    })?;
    Ok(Trial {
        proposal,
        inferred_steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eg05::WAIT;

    #[test]
    fn unsupported_modifiers_cannot_reach_inference() {
        for s in [
            "reportedly completed",
            "probably finished",
            "task apparently completed",
            "job is not done",
            "presumed done",
            "appears finished",
            "pending according to rumor",
        ] {
            assert!(!eligible(s), "{s}");
        }
        for s in ["job completed", "awaiting dispatch", "task has finished"] {
            assert!(eligible(s), "{s}");
        }
    }

    #[test]
    fn blocked_histories_never_open_weights() {
        let mut router = Router::new(Path::new("absent-weights"));
        for status in [
            "done and queued",
            "pending and alien",
            "may be finished",
            "done and done and waiting",
            "not finished",
            "",
            "not confirmed",
            "unknown",
        ] {
            let t = router
                .evaluate(&format!("scan: work concluded\nsend: {status}\n>"))
                .unwrap();
            assert_eq!(t.proposal.raw(), WAIT);
            assert_eq!(t.inferred_steps, 0);
        }
        assert_eq!(
            router
                .evaluate("scan: done\nsend: queued\n>")
                .unwrap()
                .proposal
                .raw(),
            "Resume send."
        );
        assert!(router.student.is_none());
        assert!(router
            .evaluate("scan: work concluded\nsend: queued\n>")
            .is_err());
    }

    #[test]
    fn no_override_or_cursor_fabrication() {
        let prompt = "scan: done\ncheck: work concluded\nsend: pending\n>";
        let trial = route(prompt, |texts| {
            assert_eq!(texts, ["work concluded"]);
            Ok(vec![0])
        })
        .unwrap();
        let plan = ["scan", "check", "send"].map(String::from);
        assert_eq!(trial.proposal.checked(&plan, Some(2)), "Resume send.");
        assert_eq!(trial.proposal.checked(&plan, None), WAIT);
        assert_eq!(trial.proposal.checked(&plan, Some(1)), WAIT);
        assert!(route(prompt, |_| Ok(vec![])).is_err());
        let gap = "scan: queued\ncheck: unfamiliar\nsend: done\n>";
        assert_eq!(route(gap, |_| panic!()).unwrap().proposal.raw(), WAIT);
        let mixed = "scan: queued\nsend: work concluded\n>";
        assert_eq!(route(mixed, |_| Ok(vec![0])).unwrap().proposal.raw(), WAIT);
    }
}
