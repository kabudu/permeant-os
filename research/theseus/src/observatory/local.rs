use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
mod report;
mod store;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Actor {
    Agent,
    Human,
    Policy,
    Tool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Success,
    Failure,
    Cancelled,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
struct Scope {
    model: u16,
    policy: u16,
    context: u16,
    options: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Decision {
        id: String,
        session: String,
        scope: Scope,
        choice: u16,
    },
    Correction {
        id: String,
        parent: String,
        actor: Actor,
        choice: u16,
    },
    Outcome {
        id: String,
        parent: String,
        actor: Actor,
        result: Outcome,
    },
    Preference {
        id: String,
        scope: Scope,
        actor: Actor,
        choice: u16,
    },
    Gap {
        id: String,
        missed: u32,
    },
    Enable,
    Pause,
}

fn opaque(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

impl Event {
    fn id(&self) -> Option<&str> {
        match self {
            Self::Decision { id, .. }
            | Self::Correction { id, .. }
            | Self::Outcome { id, .. }
            | Self::Preference { id, .. }
            | Self::Gap { id, .. } => Some(id),
            _ => None,
        }
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.id().is_some_and(opaque),
            "expected a random 32-character lowercase hex id"
        );
        match self {
            Self::Decision { session, .. } => ensure!(opaque(session), "invalid session"),
            Self::Correction { parent, .. } | Self::Outcome { parent, .. } => {
                ensure!(opaque(parent), "invalid parent")
            }
            Self::Gap { missed, .. } => ensure!(*missed > 0, "empty gap"),
            _ => {}
        }

        if let Self::Decision { scope, choice, .. } | Self::Preference { scope, choice, .. } = self
        {
            ensure!(
                (2..=32).contains(&scope.options.len())
                    && scope.options.is_sorted_by(|a, b| a < b)
                    && scope.options.contains(choice),
                "require sorted distinct options including choice"
            );
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    seq: u32,
    received: u64,
    event: Event,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

const HELP: &str = "theseus-observatory COMMAND /absolute/private/store
  init             Create a new, paused store for one agent
  enable | pause   Allow or stop recording
  status           Show state and count
  record           Read one coded JSON event from stdin
  report           Daily UTC summaries, gaps and preference history
  purge DIR --confirm   Remove a paused store's key and database
No automatic collection. See OBSERVATORY.md for event schemas.";

pub(super) fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let cmd = args[0].as_str();
    ensure!(
        if cmd == "purge" {
            args.len() == 3 && args[2] == "--confirm"
        } else {
            args.len() == 2
        },
        "{HELP}"
    );
    let dir = Path::new(&args[1]);
    ensure!(dir.is_absolute(), "use an absolute store path");
    let event = match cmd {
        "record" => {
            let mut input = vec![];
            std::io::stdin().take(4097).read_to_end(&mut input)?;
            ensure!(input.len() <= 4096, "event too large");
            let e: Event = serde_json::from_slice(&input)
                .map_err(|_| anyhow::anyhow!("invalid event schema"))?;
            e.validate()?;
            Some(e)
        }
        "enable" => Some(Event::Enable),
        "pause" => Some(Event::Pause),
        "init" | "status" | "report" | "purge" => None,
        _ => bail!("{HELP}"),
    };
    let reply = store::execute(dir, cmd, event)?;
    println!("{reply}");
    Ok(())
}
