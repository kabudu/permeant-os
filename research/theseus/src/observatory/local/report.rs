use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drift_uses_only_comparable_original_choices() -> Result<()> {
        let mut r = Report::default();
        for (i, (received, policy, choice)) in [
            (10, 1, 1),
            (20, 1, 2),
            (86400, 2, 2),
            (172800, 1, 2),
            (172799, 3, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let seq = i as u32 + 1;
            let scope = Scope {
                model: 1,
                policy,
                context: 1,
                options: vec![1, 2],
            };
            r.push(Entry {
                seq,
                received,
                event: Event::Decision {
                    id: format!("{seq:032x}"),
                    session: "1".repeat(32),
                    scope,
                    choice,
                },
            })?;
        }
        let v = r.finish();
        let windows = &v["windows"];
        assert_eq!(windows[1]["previous"], Value::Null);
        assert_eq!(windows[3]["previous"]["shares"]["1"], 0.5);
        assert_eq!(windows[3]["shares"]["1"], 0.0);
        assert_eq!(v["markers"][0]["kind"], "clock_rollback");
        Ok(())
    }
}
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
struct Window {
    #[serde(skip)]
    sessions: BTreeSet<String>,
    session_count: usize,
    original: BTreeMap<u16, usize>,
    corrections: BTreeMap<Actor, BTreeMap<u16, usize>>,
    outcomes: BTreeMap<u16, BTreeMap<Outcome, usize>>,
}
#[derive(Default)]
pub(super) struct Report {
    seq: u32,
    previous: u64,
    windows: BTreeMap<(u64, Scope), Window>,
    revisions: BTreeMap<String, (Scope, u16, u32)>,
    preferences: Vec<Value>,
    declared: BTreeMap<(Scope, Actor), u16>,
    timeline: Vec<Value>,
    gaps: Vec<Value>,
}
impl Report {
    pub(super) fn push(&mut self, entry: Entry) -> Result<()> {
        let Entry {
            seq,
            received,
            event,
        } = entry;
        ensure!(seq == self.seq + 1, "sequence gap");
        if received < self.previous {
            self.gaps
                .push(json!({"seq":seq,"time":received,"kind":"clock_rollback"}))
        }
        self.seq = seq;
        self.previous = received;
        let day = received / 86400;
        match event {
            Event::Enable | Event::Pause | Event::Gap { .. } => {
                let mut item = serde_json::to_value(event)?;
                item.as_object_mut().context("missing marker")?.remove("id");
                item["time"] = json!(received);
                item["seq"] = json!(seq);
                self.gaps.push(item);
            }
            Event::Preference {
                scope,
                actor,
                choice,
                ..
            } => {
                let prior = self.declared.insert((scope.clone(), actor), choice);
                self.preferences
                    .push(json!({"seq":seq,"time":received,"scope":scope,
                    "actor":actor,"choice":choice,"previous":prior}));
            }
            Event::Decision {
                id,
                session,
                scope,
                choice,
            } => {
                let w = self.windows.entry((day, scope.clone())).or_default();
                w.sessions.insert(session);
                w.session_count = w.sessions.len();
                *w.original.entry(choice).or_default() += 1;
                self.timeline.push(json!({"seq":seq,"time":received,"kind":"decision","scope":scope,"choice":choice}));
                self.revisions.insert(id, (scope, choice, seq));
            }

            Event::Correction {
                id,
                parent,
                actor,
                choice,
            } => {
                let (scope, from, prior) = self
                    .revisions
                    .get(&parent)
                    .context("missing revision")?
                    .clone();
                let w = self.windows.entry((day, scope.clone())).or_default();
                *w.corrections
                    .entry(actor)
                    .or_default()
                    .entry(choice)
                    .or_default() += 1;
                self.timeline.push(json!({"seq":seq,"time":received,"kind":"correction","parent":prior,"from":from,"choice":choice,"actor":actor}));
                self.revisions.insert(id, (scope, choice, seq));
            }
            Event::Outcome {
                parent,
                actor,
                result,
                ..
            } => {
                let (scope, choice, prior) =
                    self.revisions.get(&parent).context("missing revision")?;
                let w = self.windows.entry((day, scope.clone())).or_default();
                *w.outcomes
                    .entry(*choice)
                    .or_default()
                    .entry(result)
                    .or_default() += 1;
                self.timeline.push(json!({"seq":seq,"time":received,"kind":"outcome","parent":prior,"choice":choice,"actor":actor,"result":result}));
            }
        }
        Ok(())
    }
    pub(super) fn finish(self) -> Value {
        let mut last = BTreeMap::new();
        let mut windows = Vec::new();
        for ((day, scope), counts) in self.windows {
            let n: usize = counts.original.values().sum();
            let shares: BTreeMap<_, _> = scope
                .options
                .iter()
                .filter(|_| n > 0)
                .map(|&choice| {
                    let count = counts.original.get(&choice).copied().unwrap_or_default();
                    (choice, count as f64 / n as f64)
                })
                .collect();
            let previous = if n > 0 {
                last.insert(scope.clone(), (day * 86400, shares.clone()))
            } else {
                None
            };
            windows.push(json!({"utc_start":day*86400,"scope":scope,"counts":counts,
                "decisions":n,"shares":shares,"previous":previous.map(|(t,s)|json!({"utc_start":t,"shares":s}))}));
        }
        json!({"schema":1,"seq":self.seq,"windows":windows,"activity":self.timeline,"preferences":self.preferences,"markers":self.gaps})
    }
}
