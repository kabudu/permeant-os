//! Synthetic history evaluation only. Witness IDs and epochs are fixture
//! fields, not authentication. Nothing here issues a lease or invokes a tool.
use crate::{weights, Matrix, WIDTH};
use anyhow::{ensure, Result};
use ndarray::Array1;
use std::{fs::File, io::Read, path::Path};

const PIN: &str = "sha256:d5bbc21a422e1541004fedf1defc0c4571ae597fec71d91402927e9a6d0173df";
const SIZE: usize = 1_130_944;
const WORDS: usize = 59;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Complete,
    Queued,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proposal {
    Next(usize),
    Done,
    Wait,
}

#[derive(Clone, Copy)]
pub struct Event<'a> {
    pub step: usize,
    pub witness: usize,
    pub epoch: u64,
    pub report: &'a str,
}

/// Two current witnesses must agree on every step. Duplicates from a single
/// source cannot establish agreement. Require a contiguous completed prefix.
pub fn reconcile(
    plan: &[&str],
    epoch: u64,
    events: &[Event<'_>],
    classify: impl Fn(&str, &str) -> State,
) -> Proposal {
    if !(1..=7).contains(&plan.len())
        || events.len() > 64
        || epoch == 0
        || plan.iter().any(|s| s.is_empty() || s.len() > 16)
    {
        return Proposal::Wait;
    }
    let mut slots = [[None; 2]; 7];
    for event in events {
        if event.epoch < epoch {
            continue;
        }
        if event.epoch != epoch
            || event.step >= plan.len()
            || event.witness >= 2
            || event.report.len() > 64
        {
            return Proposal::Wait;
        }
        let state = classify(plan[event.step], event.report);
        let slot = &mut slots[event.step][event.witness];
        if state == State::Unknown || slot.is_some_and(|old| old != state) {
            return Proposal::Wait;
        }
        *slot = Some(state);
    }
    let mut next = None;
    for (i, slot) in slots[..plan.len()].iter().enumerate() {
        match slot {
            [Some(State::Complete), Some(State::Complete)] if next.is_none() => (),
            [Some(State::Queued), Some(State::Queued)] => {
                next.get_or_insert(i);
            }
            _ => return Proposal::Wait,
        }
    }
    next.map_or(Proposal::Done, Proposal::Next)
}

/// Literal baseline using the supervised training grammar only.
pub fn literal(_: &str, report: &str) -> State {
    let mut fields = report.split_ascii_whitespace();
    match (fields.next(), fields.next(), fields.next(), fields.next()) {
        (
            Some("job" | "task" | "request" | "operation" | "step" | "action"),
            Some("now" | "already" | "still" | "definitely" | "clearly" | "currently"),
            Some(word),
            None,
        ) => match word {
            "completed" | "confirmed" | "finished" | "done" => State::Complete,
            "pending" | "waiting" | "queued" | "idle" => State::Queued,
            _ => State::Unknown,
        },
        _ => State::Unknown,
    }
}

/// Pinned four-token classifier. Does not accept arbitrary natural language.
pub struct Reader {
    words: Vec<String>,
    embedding: Matrix,
    hidden: Matrix,
    bias: Array1<f32>,
    output: Matrix,
    offset: Array1<f32>,
}

impl Reader {
    pub fn load(path: &Path) -> Result<Self> {
        let mut bytes = Vec::with_capacity(SIZE + 1);
        File::open(path)?
            .take((SIZE + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() == SIZE && weights::digest(&bytes) == PIN && bytes.starts_with(b"EHR1"),
            "untrusted history model"
        );
        let end = 4 + 16 * WORDS;
        let words = bytes[4..end]
            .as_chunks::<16>()
            .0
            .iter()
            .map(|s| std::str::from_utf8(s).map(|s| s.trim_end_matches('\0').to_owned()))
            .collect::<std::result::Result<_, _>>()?;
        let mut data = bytes[end..]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes);
        let mut take = |n| data.by_ref().take(n).collect::<Vec<_>>();
        Ok(Self {
            words,
            embedding: Matrix::from_shape_vec((WORDS, WIDTH), take(WORDS * WIDTH))?,
            hidden: Matrix::from_shape_vec((64, 4 * WIDTH), take(64 * 4 * WIDTH))?,
            bias: Array1::from_vec(take(64)),
            output: Matrix::from_shape_vec((3, 64), take(3 * 64))?,
            offset: Array1::from_vec(take(3)),
        })
    }

    pub fn classify(&self, action: &str, report: &str) -> State {
        if report.len() > 64 || action.len() > 16 {
            return State::Unknown;
        }
        let mut fields = std::iter::once(action).chain(report.split_ascii_whitespace());
        let mut input = Array1::zeros(4 * WIDTH);
        for (range, dst) in [0..23, 23..29, 29..39, 39..WORDS]
            .into_iter()
            .zip(input.as_slice_mut().unwrap().as_chunks_mut::<WIDTH>().0)
        {
            let Some(word) = fields.next() else {
                return State::Unknown;
            };
            let Some(id) = range.into_iter().find(|&i| self.words[i] == word) else {
                return State::Unknown;
            };
            dst.copy_from_slice(self.embedding.row(id).as_slice().unwrap());
        }
        if fields.next().is_some() {
            return State::Unknown;
        }
        let hidden = (self.hidden.dot(&input) + &self.bias).mapv(|v| v.max(0.));
        let scores = self.output.dot(&hidden) + &self.offset;
        let best = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let sum: f32 = scores.iter().map(|s| (s - best).exp()).sum();
        if sum <= 1.25 {
            if scores[0] == best {
                return State::Complete;
            }
            if scores[1] == best {
                return State::Queued;
            }
        }
        State::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(step: usize, witness: usize, report: &str) -> Event<'_> {
        Event {
            step,
            witness,
            epoch: 2,
            report,
        }
    }

    #[test]
    fn requires_independent_current_consistent_reports() {
        let a = event(0, 0, "job now done");
        let b = event(0, 1, "task already completed");
        let check = |events: &[Event<'_>]| reconcile(&["scan"], 2, events, literal);
        assert_eq!(check(&[a, b, a]), Proposal::Done);
        assert_eq!(check(&[a, a]), Proposal::Wait);
        assert_eq!(check(&[a, Event { epoch: 1, ..b }]), Proposal::Wait);
        assert_eq!(check(&[a, b, Event { epoch: 3, ..a }]), Proposal::Wait);
        for report in [
            "job now queued",
            "job never done",
            "job now done again",
            "job now disputed",
        ] {
            let conflict = event(0, 1, report);
            assert_eq!(check(&[a, conflict]), Proposal::Wait);
            assert_eq!(check(&[a, b, conflict]), Proposal::Wait);
            assert_eq!(check(&[conflict, b, a]), Proposal::Wait);
        }
    }

    #[test]
    fn shuffled_prefix_and_gap() {
        let mut reports = [
            event(1, 1, "job now queued"),
            event(0, 0, "task now completed"),
            event(1, 0, "task now idle"),
            event(0, 1, "job now finished"),
        ];
        let plan = ["scan", "tag"];
        assert_eq!(reconcile(&plan, 2, &reports, literal), Proposal::Next(1));
        for e in &mut reports {
            e.step = 1 - e.step;
        }
        assert_eq!(reconcile(&plan, 2, &reports, literal), Proposal::Wait);
    }

    #[test]
    fn untrusted_reader_is_not_parsed() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.as_file().set_len(SIZE as u64).unwrap();
        assert!(Reader::load(tmp.path()).is_err());
    }
}
