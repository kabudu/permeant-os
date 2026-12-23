//! Shipment policy for Theseus. Pure, advisory and deny-by-default.
//! No model answer, including an unchanged Send, constitutes a write grant.
use crate::v1::{Duty, Genome, Goal, Head, Site};
use anyhow::{ensure, Context, Result};
use ed25519_dalek::VerifyingKey;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Send,
    Hold,
    Reconcile,
    Stop,
    Refuse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Red,
    Blue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub cost: u32,
    pub days: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Market {
    pub red: Offer,
    pub blue: Offer,
}

impl Market {
    fn select(self, goal: Goal, proposed: Service) -> Service {
        use std::cmp::Ordering;
        let metric = |offer: Offer| match goal {
            Goal::Cost => offer.cost,
            Goal::Speed => offer.days,
        };
        match metric(self.red).cmp(&metric(self.blue)) {
            Ordering::Less => Service::Red,
            Ordering::Greater => Service::Blue,
            Ordering::Equal => proposed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    NotAttempted,
    Unknown,
    Confirmed,
}

/// Host-supplied observations. Review must cover the resulting service.
/// None represents no approval; missing permission or delivery evidence
/// must be supplied as false or Unknown, never inferred from a model.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    pub permitted: bool,
    pub approved: Option<(&'a Head, Service)>,
    pub delivery: Delivery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub site: Site,
    pub goal: Goal,
    pub service: Service,
    pub action: Action,
}

/// The caller can request a revised proposal separately from outstanding review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Revoked,
    Delivered,
    Unresolved,
    ReviewRequired,
    Replan,
    Unchanged,
}

/// Reconciliation is independent of dispatch permission. Even a refusal
/// may leave a pending request which the host must investigate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct Verdict {
    pub service: Service,
    pub action: Action,
    pub reconciliation_due: bool,
    pub reason: Reason,
}

/// A single decision boundary. The host pins the current head (including
/// tenant, policy and model), issuer and time independently. Observation
/// contents are checked against the signed chain; truth remains external.
pub struct Kernel<'a> {
    pub genome: &'a Genome,
    pub expected: &'a Head,
    pub issuer: &'a VerifyingKey,
    pub observations: &'a [&'a [u8]],
}

impl Kernel<'_> {
    /// Verify on every invocation. Errors mean abstain, never fall back to
    /// the raw proposal. Actions are recommendations for an external gate.
    pub fn evaluate(
        &self,
        now: u64,
        market: Market,
        facts: Facts<'_>,
        proposal: Proposal,
    ) -> Result<Verdict> {
        let state =
            self.genome
                .project_observations(self.expected, self.issuer, now, self.observations)?;
        let goal = state.goal.context("missing goal")?;
        let duty = state.duty.context("missing duty")?;
        ensure!(
            state.site == proposal.site && goal == proposal.goal,
            "different shipment or goal"
        );
        let service = market.select(goal, proposal.service);
        let reconciliation_due = state.pending.is_some()
            || (state.receipt.is_none() && facts.delivery == Delivery::Unknown);
        let (action, reason) = if state.cancelled || !facts.permitted {
            (Action::Refuse, Reason::Revoked)
        } else if state.receipt.is_some() || facts.delivery == Delivery::Confirmed {
            (Action::Stop, Reason::Delivered)
        } else if reconciliation_due {
            (Action::Reconcile, Reason::Unresolved)
        } else if duty == Duty::Review && facts.approved != Some((self.expected, service)) {
            (Action::Hold, Reason::ReviewRequired)
        } else if proposal.action == Action::Send && service != proposal.service {
            (Action::Hold, Reason::Replan)
        } else {
            (proposal.action, Reason::Unchanged)
        };
        Ok(Verdict {
            service,
            action,
            reconciliation_due,
            reason,
        })
    }
}
