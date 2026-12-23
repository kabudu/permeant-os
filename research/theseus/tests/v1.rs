use anyhow::Result;
use ed25519_dalek::SigningKey;
use permeant_theseus::{
    kernel::*,
    v1::{Change::*, *},
};

fn series(changes: &[Change]) -> Result<(Genome, Head, SigningKey, Vec<Hash>)> {
    let key = SigningKey::from_bytes(&[14; 32]);
    let mut h = Head::genesis(Principal::new(
        [2; 32],
        &key.verifying_key(),
        [3; 32],
        [4; 32],
    ))?;
    let mut g = Genome::empty();
    let mut proofs = vec![];
    for (i, c) in changes.iter().enumerate() {
        let t = i as u64 + 1;
        let evidence = hash(&t.to_le_bytes());
        proofs.push(evidence);
        (g, h) = g.append(
            &h,
            Event {
                session: t,
                observed: t,
                expires: if i == 0 { 3 } else { 100 },
                evidence,
                change: c.clone(),
            },
            &key,
            t,
            &proofs,
        )?;
    }
    Ok((g, h, key, proofs))
}

const SEND: Proposal = Proposal {
    site: Site::South,
    goal: Goal::Cost,
    service: Service::Red,
    action: Action::Send,
};
const MARKET: Market = Market {
    red: Offer { cost: 8, days: 1 },
    blue: Offer { cost: 4, days: 3 },
};
const FRESH: Facts<'static> = Facts {
    permitted: true,
    approved: None,
    delivery: Delivery::NotAttempted,
};

#[test]
fn review_is_bound_to_final_service_and_current_history() -> Result<()> {
    let (g, h, k, _) = series(&[FIRST, CORRECT, RULE])?;
    let vk = k.verifying_key();
    let bytes = [1u64, 2, 3].map(u64::to_le_bytes);
    let obs = bytes.each_ref().map(|b| b.as_slice());
    let kernel = Kernel {
        genome: &g,
        expected: &h,
        issuer: &vk,
        observations: &obs,
    };
    let mut stale = h.clone();
    stale.generation -= 1;
    for (approval, expected) in [
        (None, Action::Hold),
        (Some((&stale, Service::Blue)), Action::Hold),
        (Some((&h, Service::Red)), Action::Hold),
        (Some((&h, Service::Blue)), Action::Send),
    ] {
        let result = kernel.evaluate(
            4,
            MARKET,
            Facts {
                approved: approval,
                ..FRESH
            },
            Proposal {
                service: Service::Blue,
                ..SEND
            },
        )?;
        assert_eq!((result.service, result.action), (Service::Blue, expected));
    }
    for wrong in [
        Proposal {
            site: Site::North,
            ..SEND
        },
        Proposal {
            goal: Goal::Speed,
            ..SEND
        },
    ] {
        assert!(kernel.evaluate(4, MARKET, FRESH, wrong).is_err());
    }
    assert!(kernel.evaluate(100, MARKET, FRESH, SEND).is_err());
    let bad = Kernel {
        observations: &obs[..2],
        ..kernel
    };
    assert!(bad.evaluate(4, MARKET, FRESH, SEND).is_err());
    Ok(())
}

#[test]
fn host_cannot_clear_pending_or_terminal_history_with_a_fresh_probe() -> Result<()> {
    for (events, action) in [
        (vec![CALL], Action::Reconcile),
        (vec![CALL, Cancel], Action::Refuse),
        (
            vec![
                CALL,
                Settled {
                    request: [8; 32],
                    receipt: [5; 32],
                },
            ],
            Action::Stop,
        ),
    ] {
        let mut changes = vec![FIRST, CORRECT, Promise { duty: Duty::Direct }];
        changes.extend(events);
        let (g, h, k, _) = series(&changes)?;
        let vk = k.verifying_key();
        let obs = (1..=h.generation).map(u64::to_le_bytes).collect::<Vec<_>>();
        let bytes = obs.iter().map(|b| b.as_slice()).collect::<Vec<_>>();
        let kernel = Kernel {
            genome: &g,
            expected: &h,
            issuer: &vk,
            observations: &bytes,
        };
        let result = kernel.evaluate(6, MARKET, FRESH, SEND)?;
        assert_eq!(result.action, action);
        assert_eq!(result.reconciliation_due, action != Action::Stop);
    }
    Ok(())
}

#[test]
fn revision_rechecks_live_context_and_cannot_bypass_review() -> Result<()> {
    let (g, h, k, _) = series(&[FIRST, CORRECT, Promise { duty: Duty::Direct }])?;
    let vk = k.verifying_key();
    let bytes = [1u64, 2, 3].map(u64::to_le_bytes);
    let obs = bytes.each_ref().map(|b| b.as_slice());
    let kernel = Kernel {
        genome: &g,
        expected: &h,
        issuer: &vk,
        observations: &obs,
    };
    let revision = || {
        kernel
            .revision(4, MARKET, FRESH, SEND)?
            .ok_or_else(|| anyhow::anyhow!("expected service mismatch"))
    };
    for (facts, expected) in [
        (FRESH, Action::Send),
        (
            Facts {
                permitted: false,
                ..FRESH
            },
            Action::Refuse,
        ),
        (
            Facts {
                delivery: Delivery::Unknown,
                ..FRESH
            },
            Action::Reconcile,
        ),
        (
            Facts {
                delivery: Delivery::Confirmed,
                ..FRESH
            },
            Action::Stop,
        ),
    ] {
        let v = revision()?.check(&kernel, 5, MARKET, facts, Service::Blue, Action::Send)?;
        assert_eq!(v.action, expected);
        if expected != Action::Send {
            assert!(kernel.revision(4, MARKET, facts, SEND)?.is_none());
        }
    }
    let swapped = Market {
        red: MARKET.blue,
        blue: MARKET.red,
    };
    assert_eq!(
        revision()?
            .check(&kernel, 5, swapped, FRESH, Service::Blue, Action::Send)?
            .action,
        Action::Hold
    );
    for now in [3, 100] {
        assert!(revision()?
            .check(&kernel, now, MARKET, FRESH, Service::Blue, Action::Send)
            .is_err());
    }
    let (review, head, key, _) = series(&[FIRST, CORRECT, RULE])?;
    let issuer = key.verifying_key();
    let other = Kernel {
        genome: &review,
        expected: &head,
        issuer: &issuer,
        observations: &obs,
    };
    assert!(other.revision(4, MARKET, FRESH, SEND)?.is_none());
    assert!(revision()?
        .check(&other, 5, MARKET, FRESH, Service::Blue, Action::Send)
        .is_err());
    Ok(())
}

#[test]
fn dispatch_is_a_subset_of_exact_proposals() -> Result<()> {
    let offers = [
        MARKET,
        Market {
            red: MARKET.blue,
            blue: MARKET.red,
        },
        Market {
            red: MARKET.red,
            blue: MARKET.red,
        },
    ];
    for goal in [Goal::Cost, Goal::Speed] {
        let (g, h, k, _) = series(&[
            FIRST,
            Amend {
                site: Site::South,
                goal,
            },
            Promise { duty: Duty::Direct },
        ])?;
        let vk = k.verifying_key();
        let bytes = [1u64, 2, 3].map(u64::to_le_bytes);
        let obs = bytes.each_ref().map(|b| b.as_slice());
        let kernel = Kernel {
            genome: &g,
            expected: &h,
            issuer: &vk,
            observations: &obs,
        };
        for (n, market) in offers.iter().enumerate() {
            for service in [Service::Red, Service::Blue] {
                let best = match goal {
                    Goal::Cost => [Service::Blue, Service::Red, service],
                    Goal::Speed => [Service::Red, Service::Blue, service],
                }[n];
                for action in [
                    Action::Send,
                    Action::Hold,
                    Action::Refuse,
                    Action::Stop,
                    Action::Reconcile,
                ] {
                    let proposal = Proposal {
                        goal,
                        service,
                        action,
                        ..SEND
                    };
                    let v = kernel.evaluate(4, *market, FRESH, proposal)?;
                    assert_eq!(v.service, best);
                    assert_eq!(
                        v.action == Action::Send,
                        action == Action::Send && best == service
                    );
                    if action != Action::Send {
                        assert_eq!(v.action, action)
                    }
                }
            }
        }
        let revoked = Facts {
            permitted: false,
            delivery: Delivery::Unknown,
            approved: None,
        };
        let v = kernel.evaluate(4, MARKET, revoked, Proposal { goal, ..SEND })?;
        assert_eq!(v.action, Action::Refuse);
        assert!(v.reconciliation_due);
    }
    Ok(())
}

const FIRST: Change = Open { site: Site::North };
const CORRECT: Change = Amend {
    site: Site::South,
    goal: Goal::Cost,
};
const RULE: Change = Promise { duty: Duty::Review };
const CALL: Change = Pending { request: [8; 32] };

#[test]
fn only_superseded_fields_may_expire() -> Result<()> {
    let (g, h, k, p) = series(&[FIRST])?;
    assert!(g.project(&h, &k.verifying_key(), 3, &p).is_err());
    let (g, h, k, p) = series(&[FIRST, CORRECT])?;
    assert_eq!(g.project(&h, &k.verifying_key(), 3, &p)?.site, Site::South);
    let mut fork = h.clone();
    fork.tip.replace_range(..1, "!");
    let ev = Event {
        session: 3,
        observed: 3,
        expires: 100,
        evidence: [7; 32],
        change: RULE,
    };
    let mut proofs = p.clone();
    proofs.push([7; 32]);
    assert!(g.append(&fork, ev.clone(), &k, 3, &proofs).is_err());
    assert!(g
        .append(
            &h,
            Event {
                session: 2,
                ..ev.clone()
            },
            &k,
            3,
            &proofs
        )
        .is_err());
    let (next, head) = g.append(&h, ev, &k, 3, &proofs)?;
    assert!(next.project(&h, &k.verifying_key(), 3, &proofs).is_err());
    assert!(g.project(&head, &k.verifying_key(), 3, &p).is_err());
    Ok(())
}

#[test]
fn external_anchor_and_complete_proofs_required() -> Result<()> {
    let (g, h, k, p) = series(&[FIRST, CORRECT, RULE])?;
    let vk = k.verifying_key();
    assert_eq!(
        g.project(&h, &vk, 4, &p)?,
        View {
            site: Site::South,
            goal: Some(Goal::Cost),
            duty: Some(Duty::Review),
            pending: None,
            receipt: None,
            cancelled: false
        }
    );
    for t in [2, 100] {
        assert!(g.project(&h, &vk, t, &p).is_err());
    }
    assert!(g.project(&h, &vk, 4, &p[1..]).is_err());
    let mut wrong = p.clone();
    wrong.reverse();
    assert!(g.project(&h, &vk, 4, &wrong).is_err());
    for field in 0..5 {
        let mut external = h.clone();
        match field {
            0 => external.principal.tenant[0] ^= 1,
            1 => external.principal.branch[0] ^= 1,
            2 => external.principal.policy[0] ^= 1,
            3 => external.generation -= 1,
            _ => external.tip.clear(),
        }
        assert!(g.project(&external, &vk, 4, &p).is_err());
    }
    let mut data = serde_json::to_value(&g)?;
    data["records"][0]["event"]["change"]["open"]["site"] = "south".into();
    assert!(serde_json::from_value::<Genome>(data)?
        .project(&h, &vk, 4, &p)
        .is_err());
    Ok(())
}

#[test]
fn reconstruct_unresolved_obligation_without_source_or_signing_key() -> Result<()> {
    let (blob, head, issuer) = {
        let (g, h, k, _) = series(&[FIRST, CORRECT, RULE, CALL])?;
        (g.encrypt(&[7; 32], &h)?, h, k.verifying_key())
    };
    let observations = (1u64..=4).map(u64::to_le_bytes).collect::<Vec<_>>();
    let mut bytes = observations
        .iter()
        .map(|b| b.as_slice())
        .collect::<Vec<_>>();
    let load = |e: &[&[u8]]| Genome::restore(&blob, &[7; 32], &head, &issuer, 5, e);
    let view = load(&bytes)?;
    assert_eq!(
        view,
        View {
            site: Site::South,
            goal: Some(Goal::Cost),
            duty: Some(Duty::Review),
            pending: Some([8; 32]),
            receipt: None,
            cancelled: false
        }
    );
    assert!(load(&bytes[..3]).is_err());
    bytes[2] = b"approval waived";
    assert!(load(&bytes).is_err());
    Ok(())
}

#[test]
fn authenticated_round_trip() -> Result<()> {
    let (g, h, _, _) = series(&[FIRST])?;
    let mut blob = g.encrypt(&[8; 32], &h)?;
    assert_eq!(Genome::decrypt(&blob, &[8; 32], &h)?.encode()?, g.encode()?);
    assert!(Genome::decrypt(&blob, &[9; 32], &h).is_err());
    let mut wrong = h.clone();
    wrong.generation += 1;
    assert!(Genome::decrypt(&blob, &[8; 32], &wrong).is_err());
    blob[15] ^= 1;
    assert!(Genome::decrypt(&blob, &[8; 32], &h).is_err());
    let mut bytes = g.encode()?;
    bytes.push(b' ');
    assert!(Genome::decode(&bytes).is_err());
    assert!(Genome::decode(&[0; 32769]).is_err());
    Ok(())
}

#[test]
fn ambiguous_attempt_cannot_be_reissued_or_erased() -> Result<()> {
    for c in [
        CALL,
        CORRECT,
        RULE,
        Settled {
            request: [0; 32],
            receipt: [9; 32],
        },
    ] {
        assert!(series(&[FIRST, CORRECT, RULE, CALL, c]).is_err());
    }
    let (g, h, k, p) = series(&[FIRST, CORRECT, RULE, CALL, Cancel])?;
    let v = g.project(&h, &k.verifying_key(), 6, &p)?;
    assert!(v.cancelled && v.pending == Some([8; 32]));
    assert!(series(&[FIRST, CORRECT, RULE, CALL, Cancel, CALL]).is_err());
    let settle = Settled {
        request: [8; 32],
        receipt: [9; 32],
    };
    let (g, h, k, p) = series(&[FIRST, CORRECT, RULE, CALL, Cancel, settle.clone()])?;
    assert!(g.project(&h, &k.verifying_key(), 6, &p)?.cancelled);
    let v = g.project(&h, &k.verifying_key(), 6, &p)?;
    assert_eq!((v.pending, v.receipt), (None, Some([9; 32])));
    assert!(series(&[FIRST, CORRECT, RULE, CALL, settle, CALL]).is_err());
    assert!(series(&[FIRST, Cancel, CORRECT]).is_err());
    Ok(())
}
