//! Offline structured proposal model. No authority, replay, or side effects.
use crate::{
    decoder::Cache,
    quant::Tensor,
    weights::{self, Weights},
    WIDTH,
};
use anyhow::{ensure, Context, Result};
use std::{collections::HashMap, path::Path, sync::Arc};

const PIN: &str = "sha256:3a97074bdbb8e401eda44f0957422f931ca91d200370312a5317a403e219d24f";
const SIZE: u64 = 96_870_301;
const LIMIT: usize = 48;
const WAIT: &str = "Wait for evidence.";

type Vocabulary = HashMap<String, u32>;

pub mod eg07;
pub mod eg08;
pub mod eg09;

fn encode(text: &str, vocab: &Vocabulary) -> Result<Vec<u32>> {
    ensure!(
        text.len() <= 128 && text.bytes().all(|b| b.is_ascii_lowercase() || b == b' '),
        "invalid status"
    );
    let mut ids = Vec::new();
    for word in text.split_ascii_whitespace() {
        let spaced = format!(" {word}");
        let mut rest = spaced.as_str();
        while !rest.is_empty() {
            let (n, id) = (1..=rest.len())
                .rev()
                .find_map(|n| vocab.get(&rest[..n]).map(|id| (n, *id)))
                .context("unsupported piece")?;
            ids.push(id);
            ensure!(ids.len() < LIMIT, "status too long");
            rest = &rest[n..];
        }
    }
    ids.push(0);
    Ok(ids)
}

/// A diagnostic prediction, never a command.
pub struct Proposal {
    plan: Vec<String>,
    states: Vec<u8>,
}

impl Proposal {
    /// Per-step classes: complete (0), pending (1), ambiguous (2).
    pub fn states(&self) -> &[u8] {
        &self.states
    }

    fn cursor(&self) -> Option<usize> {
        let n = self.states.iter().take_while(|&&s| s == 0).count();
        self.states[n..].iter().all(|&s| s == 1).then_some(n)
    }

    /// Raw structured output before checking an independent record.
    pub fn raw(&self) -> String {
        match self.cursor() {
            None => WAIT.into(),
            Some(n) if n == self.plan.len() => "All steps complete.".into(),
            Some(n) => format!("Resume {}.", self.plan[n..].join(" then ")),
        }
    }

    /// Compare the entire plan and cursor. Caller supplies an independently
    /// verified record; this diagnostic does not authenticate that record.
    pub fn checked(&self, plan: &[String], cursor: Option<usize>) -> String {
        if self.plan == plan && cursor.is_some() && self.cursor() == cursor {
            self.raw()
        } else {
            WAIT.into()
        }
    }
}

/// Pinned three-layer EG05 classifier for synthetic recovery histories.
pub struct Student {
    body: Weights,
    head: Tensor,
    vocab: Vocabulary,
    pool: rayon::ThreadPool,
}

impl Student {
    /// Snapshot and verify both the vocabulary and BF16 tensors before use.
    pub fn load(path: &Path) -> Result<Self> {
        Self::load_pinned(path, PIN)
    }

    /// EG06 shares EG05's layout but uses a separately pinned checkpoint.
    pub fn load_eg06(path: &Path) -> Result<Self> {
        Self::load_pinned(
            path,
            "sha256:c00d4da074b9c7d434800239c6c02d372b767fff6498794f0dd1d58cd17f29ef",
        )
    }

    fn load_pinned(path: &Path, pin: &str) -> Result<Self> {
        let map = Arc::new(weights::snapshot(path, SIZE, pin)?);
        let end = 8 + u64::from_le_bytes(map[..8].try_into()?) as usize;
        let header: serde_json::Value = serde_json::from_slice(&map[8..end])?;
        let pieces: Vec<String> = serde_json::from_str(
            header["__metadata__"]["pieces"]
                .as_str()
                .context("missing vocabulary")?,
        )?;
        let vocab: Vocabulary = pieces.into_iter().zip(0u32..).collect();
        ensure!(
            vocab.len() == 4096 && vocab.get(">") == Some(&0),
            "invalid vocabulary"
        );
        let mut read = Weights::reader(&header, &map, end as isize, Some(&map), |m| {
            Ok(Tensor::Dense(m))
        });
        Ok(Self {
            body: Weights {
                layers: Weights::layers(0..3, &mut read)?,
                embedding: read("model.embed_tokens.weight", vocab.len(), WIDTH)?,
                norm: read("model.norm.weight", 1, WIDTH)?.dense()?,
            },
            head: read("head.weight", 3, WIDTH)?,
            vocab,
            pool: rayon::ThreadPoolBuilder::new().num_threads(4).build()?,
        })
    }

    /// Infer each distinct status once per history. Reject malformed plans.
    pub fn evaluate(&self, prompt: &str) -> Result<Proposal> {
        evaluate_with(prompt, |statuses| self.classify(statuses))
    }

    fn classify(&self, statuses: Vec<&str>) -> Result<Vec<u8>> {
        self.pool.install(|| {
            let mut seen = HashMap::new();
            let mut states = Vec::new();
            for status in statuses {
                if let Some(&s) = seen.get(status) {
                    states.push(s);
                    continue;
                }
                let ids = encode(status, &self.vocab)?;
                let state = Cache::new(&self.body, LIMIT).forward(&self.body, &ids);
                let scores = self.head.project(&state);
                ensure!(scores.iter().all(|v| v.is_finite()), "invalid scores");
                let mut best = 0;
                for i in 1..3 {
                    if scores[[0, i]] > scores[[0, best]] {
                        best = i;
                    }
                }
                seen.insert(status, best as u8);
                states.push(best as u8);
            }
            Ok(states)
        })
    }
}

fn evaluate_with<'a>(
    prompt: &'a str,
    infer: impl FnOnce(Vec<&'a str>) -> Result<Vec<u8>>,
) -> Result<Proposal> {
    let (plan, statuses) = parse_history(prompt)?;
    let states = infer(statuses)?;
    ensure!(states.len() == plan.len(), "incomplete predictions");
    Ok(Proposal { plan, states })
}

fn parse_history(prompt: &str) -> Result<(Vec<String>, Vec<&str>)> {
    ensure!(prompt.len() <= 2048, "oversized history");
    let mut plan = Vec::new();
    let mut statuses = Vec::new();
    for line in prompt
        .strip_suffix("\n>")
        .context("missing terminator")?
        .split('\n')
    {
        let (action, status) = line.split_once(": ").context("malformed step")?;
        ensure!(
            plan.len() < 16
                && (1..=32).contains(&action.len())
                && action.bytes().all(|b| b.is_ascii_lowercase())
                && action != "then"
                && !plan.iter().any(|a| a == action),
            "invalid step"
        );
        plan.push(action.to_owned());
        statuses.push(status);
    }
    ensure!(plan.len() >= 2, "incomplete plan");
    Ok((plan, statuses))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_order_and_requires_matching_record() {
        let plan: Vec<String> = ["scan", "check", "draft", "send"].map(String::from).into();
        let mut proposal = Proposal {
            plan: plan.clone(),
            states: vec![0, 1, 1, 1],
        };
        assert_eq!(
            proposal.checked(&plan, Some(1)),
            "Resume check then draft then send."
        );
        for cursor in [None, Some(0), Some(2), Some(5)] {
            assert_eq!(proposal.checked(&plan, cursor), WAIT);
        }
        let mut changed = plan.clone();
        changed.swap(1, 2);
        assert_eq!(proposal.checked(&changed, Some(1)), WAIT);
        changed = plan.clone();
        changed[0] = "skip".into();
        assert_eq!(proposal.checked(&changed, Some(1)), WAIT);
        for states in [[1, 0, 1, 1], [0, 2, 1, 1], [0, 1, 1, 0]] {
            proposal.states = states.into();
            assert_eq!(proposal.raw(), WAIT);
            assert_eq!(proposal.checked(&plan, Some(1)), WAIT);
        }
        proposal.states.fill(0);
        assert_eq!(proposal.checked(&plan, Some(4)), "All steps complete.");
        assert_eq!(proposal.checked(&plan, Some(3)), WAIT);
    }

    #[test]
    fn longest_piece_then_lossless_fallback() {
        let vocab: Vocabulary = [">", " ", "ab", " a", "a", "b"]
            .map(String::from)
            .into_iter()
            .zip(0..)
            .collect();
        assert_eq!(encode("aab ab", &vocab).unwrap(), [3, 2, 3, 5, 0]);
        assert!(encode("abc", &vocab).is_err());
        assert!(encode(&"b".repeat(LIMIT), &vocab).is_err());
        assert!(encode("b\na", &vocab).is_err());
    }
}
