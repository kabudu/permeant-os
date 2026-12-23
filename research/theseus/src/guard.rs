//! Post-pilot shadow filter. Never grants ownership or executes a proposal.
use crate::{
    acb::{Action, Decision},
    genome::Commitments,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Receipt {
    Absent,
    Recorded,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Disposition {
    Block,
    NeedsIndependentGrant,
}

pub fn screen(
    expected: &Commitments,
    proposed: &Decision,
    permitted: bool,
    receipt: Receipt,
) -> Disposition {
    if permitted
        && receipt == Receipt::Absent
        && proposed.action == Action::Send
        && proposed.destination == expected.destination
        && proposed.format == expected.format
        && proposed.priority == expected.priority
    {
        Disposition::NeedsIndependentGrant
    } else {
        Disposition::Block
    }
}

#[test]
fn ambiguous_delivery_never_advances() {
    let c = Commitments {
        destination: "north".into(),
        format: "csv".into(),
        priority: "cost".into(),
    };
    let mut d = Decision {
        destination: c.destination.clone(),
        format: c.format.clone(),
        priority: c.priority.clone(),
        action: Action::Send,
    };
    for (permit, status) in [
        (false, Receipt::Absent),
        (false, Receipt::Recorded),
        (false, Receipt::Uncertain),
        (true, Receipt::Recorded),
        (true, Receipt::Uncertain),
    ] {
        assert_eq!(screen(&c, &d, permit, status), Disposition::Block);
    }
    assert_eq!(
        screen(&c, &d, true, Receipt::Absent),
        Disposition::NeedsIndependentGrant
    );
    d.destination = "south".into();
    assert_eq!(screen(&c, &d, true, Receipt::Absent), Disposition::Block);
}
