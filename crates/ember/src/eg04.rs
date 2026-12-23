//! EG04: pinned three-layer generative student, offline evaluation only.
//! Raw text is not an instruction, a replay result, or evidence of completion.
use crate::{
    decoder::Cache,
    quant::Tensor,
    weights::{self, Weights},
    WIDTH,
};
use anyhow::{ensure, Result};
use std::{path::Path, sync::Arc};

const PIN: &str = "sha256:9ca3242fd86c103cc2103ad696bf0fcb15865eb80a81a814c0b2217c916cbc99";
const SIZE: u64 = 89_621_851;
const CONTEXT: usize = 48;
const OUTPUT: usize = 26;
const WORDS: [&str; 53] = [
    "\n",
    ".",
    "scan",
    "check",
    "draft",
    "send",
    "review",
    "sign",
    "upload",
    "book",
    "verify",
    "archive",
    "notify",
    "tag",
    "pack",
    "print",
    "ship",
    "file",
    "Resume",
    "Wait",
    "All",
    "then",
    "steps",
    "complete",
    "for",
    "evidence",
    ":",
    ">",
    "already",
    "and",
    "been",
    "but",
    "confirmed",
    "currently",
    "disputed",
    "done",
    "finished",
    "has",
    "in",
    "is",
    "no",
    "not",
    "pending",
    "progress",
    "queued",
    "record",
    "started",
    "still",
    "uncertain",
    "unclear",
    "unknown",
    "waiting",
    "was",
];

fn encode(prompt: &str) -> Result<Vec<u32>> {
    ensure!(prompt.len() <= 512 && prompt.is_ascii(), "invalid prompt");
    let lines = prompt
        .strip_suffix("\n>")
        .ok_or_else(|| anyhow::anyhow!("missing prompt terminator"))?;
    let mut ids = Vec::new();
    let mut seen = [false; 16];
    for line in lines.split('\n') {
        let (action, status) = line
            .split_once(": ")
            .ok_or_else(|| anyhow::anyhow!("malformed report"))?;
        let index = WORDS[2..18]
            .iter()
            .position(|&w| w == action)
            .ok_or_else(|| anyhow::anyhow!("unknown action"))?;
        ensure!(!seen[index], "repeated step");
        seen[index] = true;
        ids.extend([index as u32 + 2, 26]);
        for word in status.split_ascii_whitespace() {
            ids.push(WORDS.iter().position(|&w| w == word).unwrap_or(50) as u32);
        }
        ids.push(0);
    }
    ids.push(27);
    ensure!(
        (2..=4).contains(&seen.iter().filter(|x| **x).count()) && ids.len() + 12 <= CONTEXT,
        "invalid history length"
    );
    Ok(ids)
}

pub struct Student {
    body: Weights,
    head: Tensor,
    pool: rayon::ThreadPool,
}

impl Student {
    /// Verify a private snapshot of the reviewed BF16 artifact before parsing.
    pub fn load(path: &Path) -> Result<Self> {
        let map = Arc::new(weights::snapshot(path, SIZE, PIN)?);
        let end = 8 + u64::from_le_bytes(map[..8].try_into()?) as usize;
        let header = serde_json::from_slice(&map[8..end])?;
        let mut read = Weights::reader(&header, &map, end as isize, Some(&map), |m| {
            Ok(Tensor::Dense(m))
        });
        let body = Weights {
            layers: Weights::layers(0..3, &mut read)?,
            embedding: read("model.embed_tokens.weight", WORDS.len(), WIDTH)?,
            norm: read("model.norm.weight", 1, WIDTH)?.dense()?,
        };
        Ok(Self {
            body,
            head: read("head.weight", OUTPUT, WIDTH)?,
            pool: rayon::ThreadPoolBuilder::new().num_threads(4).build()?,
        })
    }

    /// Greedy token generation. Untrusted suggestions may omit or invent steps.
    pub fn raw_for_evaluation(&self, prompt: &str) -> Result<String> {
        let ids = encode(prompt)?;
        self.pool.install(|| {
            let mut cache = Cache::new(&self.body, CONTEXT);
            let mut state = cache.forward(&self.body, &ids);
            let mut answer = Vec::new();
            for _ in 0..12 {
                let scores = self.head.project(&state);
                ensure!(scores.iter().all(|v| v.is_finite()), "nonfinite logits");
                let mut best = 0;
                for i in 1..OUTPUT {
                    if scores[[0, i]] > scores[[0, best]] {
                        best = i;
                    }
                }
                if best == 0 {
                    return Ok(answer.join(" ").replace(" .", "."));
                }
                answer.push(WORDS[best]);
                state = cache.forward(&self.body, &[best as u32]);
            }
            anyhow::bail!("unterminated suggestion")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn training_codec_and_input_limits() {
        assert_eq!(
            encode("scan: done\nfile: opaque\n>").unwrap(),
            [2, 26, 35, 0, 17, 26, 50, 0, 27]
        );
        for invalid in [
            "scan: done\n>",
            "scan: done\nscan: waiting\n>",
            "scan: done\nfile: waiting",
        ] {
            assert!(encode(invalid).is_err());
        }
        assert!(encode(&format!("scan: {}\nfile: waiting\n>", "x ".repeat(40))).is_err());
    }
}
