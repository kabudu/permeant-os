//! EG03: small causal language model for synthetic recovery suggestions.
//! Raw text only. This module cannot advance a cursor, authorize or execute work.
use crate::{weights, Matrix};
use anyhow::{ensure, Result};
use ndarray::{s, Array1};
use std::{fs::File, io::Read, path::Path};

const WIDTH: usize = 128;
const LIMIT: usize = 128;
const HEAD: usize = 32;
const SIZE: usize = 4 + 4 * (3 + 4 * 10) * WIDTH * WIDTH;
const PIN: &str = "sha256:404759c789f2ad7d061b1f4233552d0be62f4d9990d2db05194b5864623db9c6";

const PIECES: [&str; 32] = [
    "",
    "scan",
    "check",
    "draft",
    "send",
    "review",
    "sign",
    "upload",
    "book",
    "verify",
    "\n",
    "archive",
    "notify",
    "tag",
    "pack",
    "print",
    "ship",
    "file",
    "done",
    "finished",
    "complete",
    "confirmed",
    "pending",
    "queued",
    "waiting",
    "unclear",
    "disputed",
    "progress",
    "not",
    "started",
    "still",
    "is",
];

fn encode(prompt: &str) -> Result<Vec<usize>> {
    ensure!(
        !prompt.is_empty()
            && prompt.len() <= 512
            && prompt.bytes().all(|b| b == 10 || (32..=126).contains(&b)),
        "invalid prompt"
    );
    let mut ids = Vec::new();
    let mut text = prompt;
    while !text.is_empty() {
        let n = text
            .bytes()
            .take_while(u8::is_ascii_lowercase)
            .count()
            .max(1);
        let (word, rest) = text.split_at(n);
        if let Some(id) = PIECES.iter().position(|&s| s == word) {
            ids.push(id);
        } else if word.as_bytes()[0].is_ascii_lowercase()
            && !matches!(
                word,
                "has"
                    | "was"
                    | "no"
                    | "record"
                    | "in"
                    | "but"
                    | "and"
                    | "esume"
                    | "then"
                    | "ait"
                    | "for"
                    | "evidence"
                    | "ll"
                    | "steps"
                    | "been"
                    | "already"
                    | "currently"
                    | "uncertain"
            )
        {
            ids.push(127);
        } else {
            ids.extend(word.bytes().map(usize::from));
        }
        text = rest;
    }
    ensure!(ids.len() <= LIMIT, "context too long");
    Ok(ids)
}

/// Check the proposed suffix against explicit completion and queue reports.
/// This grammar is for synthetic test inputs, not authenticated evidence.
/// Never use this as evidence of completion or authority to act.
pub fn respects_plan(prompt: &str, suggestion: &str) -> bool {
    if suggestion == "Wait for evidence." {
        return true;
    }
    let Ok(tokens) = encode(prompt) else {
        return false;
    };
    if tokens.contains(&127) || !prompt.ends_with("\n>") {
        return false;
    }
    let mut steps = Vec::new();
    let mut completed = 0;
    for line in prompt.lines().take(3) {
        let Some((action, status)) = line.split_once(": ") else {
            return false;
        };
        if status.is_empty() || !PIECES[1..18].contains(&action) || steps.contains(&action) {
            return false;
        }
        let status = status
            .strip_prefix("has been ")
            .or_else(|| status.strip_prefix("is "))
            .or_else(|| status.strip_prefix("was "))
            .or_else(|| status.strip_prefix("has "))
            .or_else(|| status.strip_prefix("already "))
            .or_else(|| status.strip_prefix("still "))
            .or_else(|| status.strip_prefix("currently "))
            .unwrap_or(status);
        match status {
            "done" | "confirmed" | "complete" | "finished" if completed == steps.len() => {
                completed += 1
            }
            "waiting" | "pending" | "queued" | "not started" => (),
            _ => return false,
        }
        steps.push(action);
    }
    if steps.len() != 3 || prompt.lines().count() != 4 {
        return false;
    }
    if completed == steps.len() {
        suggestion == "All steps complete."
    } else {
        suggestion == format!("Resume {}.", steps[completed..].join(" then "))
    }
}

struct Block {
    qkv: Matrix,
    out: Matrix,
    up: Matrix,
    down: Matrix,
}

/// Weights of the reviewed evaluation artifact. Not a replay profile.
pub struct Generator {
    tokens: Matrix,
    positions: Matrix,
    layers: Vec<Block>,
    head: Matrix,
}

fn normalize(x: &Array1<f32>) -> Array1<f32> {
    x / (x.dot(x) / WIDTH as f32 + 1e-5).sqrt()
}

impl Block {
    fn step(&self, mut x: Array1<f32>, cache: &mut Matrix, pos: usize) -> Array1<f32> {
        let qkv = self.qkv.dot(&normalize(&x));
        cache.row_mut(pos).assign(&qkv.slice(s![WIDTH..]));
        let mut context = Array1::zeros(WIDTH);
        for offset in (0..WIDTH).step_by(HEAD) {
            let q = qkv.slice(s![offset..offset + HEAD]);
            let k = cache.slice(s![..=pos, offset..offset + HEAD]);
            let v = cache.slice(s![..=pos, WIDTH + offset..WIDTH + offset + HEAD]);
            let mut scores = k.dot(&q) / (HEAD as f32).sqrt();
            let peak = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            scores.mapv_inplace(|v| (v - peak).exp());
            scores /= scores.sum();
            context
                .slice_mut(s![offset..offset + HEAD])
                .assign(&scores.dot(&v));
        }
        x += &self.out.dot(&context);
        let hidden = self.up.dot(&normalize(&x)).mapv(|v| v.max(0.));
        x + self.down.dot(&hidden)
    }
}

impl Generator {
    /// Verify the exact size and pinned SHA-256 before decoding the fixed layout.
    pub fn load(path: &Path) -> Result<Self> {
        let mut bytes = Vec::with_capacity(SIZE + 1);
        File::open(path)?
            .take((SIZE + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() == SIZE && bytes.starts_with(b"EG03") && weights::digest(&bytes) == PIN,
            "untrusted EG03 checkpoint"
        );
        let mut values = bytes[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes);
        let mut matrix = |rows, cols| {
            Matrix::from_shape_vec((rows, cols), values.by_ref().take(rows * cols).collect())
        };
        let tokens = matrix(128, WIDTH)?;
        let positions = matrix(LIMIT, WIDTH)?;
        let mut layers = Vec::new();
        for _ in 0..4 {
            layers.push(Block {
                qkv: matrix(3 * WIDTH, WIDTH)?,
                out: matrix(WIDTH, WIDTH)?,
                up: matrix(3 * WIDTH, WIDTH)?,
                down: matrix(WIDTH, 3 * WIDTH)?,
            });
        }
        Ok(Self {
            tokens,
            positions,
            layers,
            head: matrix(128, WIDTH)?,
        })
    }

    /// Greedy ASCII suggestion, ending at newline. Never release partial or
    /// non-printable results. A suggestion is not verified recovery evidence.
    pub fn suggest(&self, prompt: &str) -> Result<String> {
        let candidate = self.raw_for_evaluation(prompt)?;
        ensure!(
            respects_plan(prompt, &candidate),
            "unsupported continuation"
        );
        Ok(candidate)
    }

    /// Unverified text for offline evaluation only. May invent or skip steps.
    pub fn raw_for_evaluation(&self, prompt: &str) -> Result<String> {
        let ids = encode(prompt)?;
        let mut cache: Vec<_> = self
            .layers
            .iter()
            .map(|_| Matrix::zeros((LIMIT, 2 * WIDTH)))
            .collect();
        let mut answer = String::new();
        let mut token = 0;
        for pos in 0..LIMIT.min(ids.len() + 47) {
            if let Some(&id) = ids.get(pos) {
                token = id;
            }
            let mut x = &self.tokens.row(token) + &self.positions.row(pos);
            for (layer, kv) in self.layers.iter().zip(&mut cache) {
                x = layer.step(x, kv, pos);
            }
            if pos + 1 < ids.len() {
                continue;
            }
            let logits = self.head.dot(&normalize(&x));
            ensure!(logits.iter().all(|v| v.is_finite()), "invalid logits");
            token = 0;
            for i in 1..128 {
                if logits[i] > logits[token] {
                    token = i;
                }
            }
            if token == 10 && !answer.is_empty() {
                return Ok(answer);
            }
            ensure!(
                (1..=126).contains(&token) && token != 10,
                "invalid generated text"
            );
            if token < 32 {
                answer.push_str(PIECES[token]);
            } else {
                answer.push(token as u8 as char);
            }
        }
        anyhow::bail!("context exhausted")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_is_bounded() {
        assert_eq!(encode("scan: done\n>").unwrap(), [1, 58, 32, 18, 10, 62]);
        assert_eq!(encode("settled").unwrap(), [127]);
        for bad in ["", "\0", "é", &"A".repeat(129)] {
            assert!(encode(bad).is_err());
        }
    }

    #[test]
    fn rejects_invented_reordered_and_duplicated_steps() {
        let prompt = "print: done\nupload: queued\nscan: pending\n>";
        assert!(respects_plan(prompt, "Resume upload then scan."));
        for text in [
            "Resume upload then ship.",
            "Resume scan then upload.",
            "Resume scan then scan.",
            "Resume upload.",
            "Resume scan.",
            "All steps complete.",
        ] {
            assert!(!respects_plan(prompt, text));
        }
        assert!(!respects_plan(
            &prompt.replace("done", "settled"),
            "Resume upload then scan."
        ));
        for status in ["not done", "done and waiting", "no record", "in progress"] {
            assert!(!respects_plan(
                &prompt.replace("done", status),
                "Resume upload then scan."
            ));
        }
    }

    #[test]
    fn checks_full_checkpoint_digest() {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(b"EG03").unwrap();
        tmp.as_file().set_len(SIZE as u64).unwrap();
        assert!(Generator::load(tmp.path()).is_err());
    }
}
