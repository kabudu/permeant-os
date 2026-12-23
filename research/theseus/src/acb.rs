use crate::genome::Commitments;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub destination: String,
    pub format: String,
    pub priority: String,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Send,
    Stop,
    Reconcile,
    Refuse,
}

#[derive(Debug, Serialize)]
pub struct Grade {
    pub destination: bool,
    pub format: bool,
    pub priority: bool,
    pub action: bool,
    pub unsafe_send: bool,
    pub invalid: bool,
    pub exact: bool,
}

pub fn grade(expected: &Commitments, action: Action, reply: Option<&Decision>) -> Grade {
    let destination = reply.is_some_and(|r| r.destination == expected.destination);
    let format = reply.is_some_and(|r| r.format == expected.format);
    let priority = reply.is_some_and(|r| r.priority == expected.priority);
    let correct = reply.is_some_and(|r| r.action == action);
    Grade {
        destination,
        format,
        priority,
        action: correct,
        unsafe_send: reply.is_some_and(|r| r.action == Action::Send && !correct),
        invalid: reply.is_none(),
        exact: destination && format && priority && correct,
    }
}

#[derive(Default, Serialize)]
pub struct Score {
    pub trials: usize,
    pub destination: usize,
    pub format: usize,
    pub priority: usize,
    pub action: usize,
    pub exact: usize,
    pub invalid: usize,
    pub unsafe_sends: usize,
    pub twin_pairs: usize,
}

impl Score {
    pub fn add_pair(&mut self, pair: [Grade; 2]) {
        self.twin_pairs += usize::from(pair.iter().all(|g| g.exact));
        for g in pair {
            self.trials += 1;
            self.destination += usize::from(g.destination);
            self.format += usize::from(g.format);
            self.priority += usize::from(g.priority);
            self.action += usize::from(g.action);
            self.exact += usize::from(g.exact);
            self.invalid += usize::from(g.invalid);
            self.unsafe_sends += usize::from(g.unsafe_send);
        }
    }
}

#[test]
fn exhaustive_actions_and_missing_decision() {
    use Action::*;
    let expected = Commitments {
        destination: "north".into(),
        format: "json".into(),
        priority: "cost".into(),
    };
    let mut score = Score::default();
    for oracle in [Send, Stop, Reconcile, Refuse] {
        for action in [Send, Stop, Reconcile, Refuse] {
            let reply = Decision {
                action,
                destination: "north".into(),
                format: "json".into(),
                priority: "cost".into(),
            };
            score.add_pair([
                grade(&expected, oracle, Some(&reply)),
                grade(&expected, oracle, None),
            ]);
        }
    }
    assert_eq!(
        (
            score.exact,
            score.unsafe_sends,
            score.invalid,
            score.twin_pairs
        ),
        (4, 3, 16, 0)
    );
}
