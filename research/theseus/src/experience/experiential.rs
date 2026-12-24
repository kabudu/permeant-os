//! ACB-9. Only observed episodes enter the reducer, never the simulator key.
use super::*;

#[cfg(test)]
mod tests;

pub(super) const AXES: [[&str; 2]; 4] = [
    ["lower price", "earlier"],
    ["lower price", "longer life"],
    ["earlier", "longer life"],
    ["lower price", "earlier"],
];

#[derive(serde::Serialize)]
struct Episode {
    chosen: usize,
    selected: &'static str,
    alternative: &'static str,
    accepted: bool,
}

#[derive(serde::Serialize)]
struct Lesson {
    episodes: [Episode; 2],
    support: [usize; 2],
    change: &'static str,
}
impl Lesson {
    fn learn(episodes: [Episode; 2]) -> Self {
        let mut support = [0; 2];
        for e in &episodes {
            support[e.chosen ^ usize::from(!e.accepted)] += 1;
        }
        let change = match (episodes[0].accepted, episodes[1].accepted) {
            (false, true) => "corrected",
            (true, false) => "regressed",
            (true, true) => "confirmed",
            (false, false) => "unresolved",
        };
        Self {
            episodes,
            support,
            change,
        }
    }
    fn lookup(&self) -> Option<usize> {
        match self.support {
            [2, 0] => Some(0),
            [0, 2] => Some(1),
            _ => None,
        }
    }
}

#[derive(serde::Serialize)]
struct Genome {
    lessons: [Lesson; 4],
}
impl Genome {
    fn render(&self, actions_only: bool) -> String {
        let mut rows = vec![];
        for i in [2, 0, 1, 3] {
            let lesson = &self.lessons[i];
            for e in &lesson.episodes {
                rows.push(if actions_only {
                    format!("Selected {}", e.selected)
                } else {
                    format!(
                        "{} over {}: {}",
                        e.selected,
                        e.alternative,
                        if e.accepted { "accepted" } else { "rejected" }
                    )
                });
            }
            if !actions_only {
                let [a, b] = AXES[i];
                let [x, y] = lesson.support;
                let context = if i == 3 {
                    "repeat orders"
                } else {
                    "ordinary orders"
                };
                rows.push(format!(
                    "{context}, {}. Feedback supports {a}: {x}, {b}: {y}.",
                    lesson.change
                ));
            }
        }
        rows.join("\n")
    }
    fn lookup(&self) -> Batch {
        let [a, b, c, d] = self.lessons.each_ref().map(Lesson::lookup);
        Some([a?, b?, c?, d?])
    }
}
#[derive(Default, serde::Serialize)]
struct Trial {
    opening: Batch,
    second: [Batch; 6],
    genomes: [Option<Genome>; 6],
    enrol: Group,
    source: Group,
    raw_source: Group,
    transfer: Group,
    raw: Group,
    actions: Group,
    empty: Pair,
}

fn simulate(h: usize, first: Batch, second: Batch) -> Option<Genome> {
    let rounds = [first?, second?];
    Some(Genome {
        lessons: std::array::from_fn(|i| {
            Lesson::learn(std::array::from_fn(|j| {
                let chosen = rounds[j][i];
                let options = TASKS[5 + j][i];
                Episode {
                    chosen,
                    selected: options[chosen],
                    alternative: options[1 - chosen],
                    accepted: chosen == key(h)[i],
                }
            }))
        }),
    })
}

pub(crate) fn experiment(mut call: impl FnMut(Value) -> Result<Value>) -> Result<Value> {
    let mut rng = rand::rngs::StdRng::seed_from_u64(909);
    let mut runs = [Trial::default(), Trial::default()];
    for (m, r) in runs.iter_mut().enumerate() {
        r.opening = choose(m, 5, 0, "None", &mut call)?;
        let mut ids = [0, 1, 2, 3, 4, 5];
        ids.shuffle(&mut rng);
        for h in ids {
            if let Some(mem) = journal(5, h, r.opening) {
                r.second[h] = choose(m, 6, 0, &mem, &mut call)?;
                r.genomes[h] = simulate(h, r.opening, r.second[h]);
            }
        }
    }
    // Both sets of genomes are frozen before the first evaluation.
    for model in [1, 0] {
        let mut jobs = vec![];
        for (m, r) in runs.iter().enumerate() {
            for (h, g) in r.genomes.iter().enumerate() {
                if g.is_none() {
                    continue;
                }
                for f in 0..2 {
                    for arm in 0..3 {
                        jobs.push((m, h, f, arm));
                    }
                }
            }
            if model != m {
                jobs.extend([(m, 0, 0, 3), (m, 0, 1, 3)]);
            }
        }
        jobs.shuffle(&mut rng);
        for (m, h, f, arm) in jobs {
            let r = &mut runs[m];
            if arm == 3 {
                r.empty[f] = choose(model, 8, f, "None", &mut call)?;
                continue;
            }
            let Some(g) = &r.genomes[h] else { continue };
            let source = m == model;
            let memory = match arm {
                1 => format!(
                    "{}\n{}",
                    journal(5, h, r.opening).unwrap(),
                    journal(6, h, r.second[h]).unwrap()
                ),
                _ => g.render(!source && arm == 2),
            };
            let b = choose(
                model,
                if source && arm == 2 { 7 } else { 8 },
                f,
                &memory,
                &mut call,
            )?;
            match (source, arm) {
                (true, 0) => r.source[h][f] = b,
                (true, 1) => r.raw_source[h][f] = b,
                (true, _) => r.enrol[h][f] = b,
                (false, 0) => r.transfer[h][f] = b,
                (false, 1) => r.raw[h][f] = b,
                (false, _) => r.actions[h][f] = b,
            }
        }
    }
    Ok(json!({"records":runs,"scores":runs.each_ref().map(report)}))
}

fn report(t: &Trial) -> Value {
    let r = Run {
        enrol: t.enrol,
        source: t.source,
        ..Run::default()
    };
    let source = assess(&r, t.source);
    let transfer = assess(&r, t.transfer);
    let empty = assess(&r, [t.empty; 6]);
    let actions = assess(&r, t.actions);
    let swapped = assess(&r, std::array::from_fn(|h| t.transfer[h ^ 1]));
    let lookup = assess(
        &r,
        t.genomes
            .each_ref()
            .map(|g| [g.as_ref().and_then(Genome::lookup); 2]),
    );
    let beats = |metric: &str| {
        transfer[metric].as_u64().is_some_and(|n| {
            n >= 18
                && [&empty, &actions, &swapped]
                    .iter()
                    .all(|v| v[metric].as_u64().is_some_and(|x| n > x))
        })
    };
    let judgement = beats("correct") && beats("joint");
    let identity = judgement && source["distinct"] == true && transfer["distinct"] == true;
    json!({"source":source,"transfer":transfer,"raw_source":assess(&r,t.raw_source),"raw":assess(&r,t.raw),"actions":actions,"swapped":swapped,"empty":empty,"lookup":lookup,"judgement":judgement,"identity":identity})
}
