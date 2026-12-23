use anyhow::Result;
use ed25519_dalek::SigningKey;
use permeant_theseus::{
    behavioural_genome::{BehaviouralGenome, Binding},
    genome::digest,
};

fn example() -> BehaviouralGenome {
    BehaviouralGenome {
        principle: "Value independence.".into(),
        precedent: "A student asks for help.".into(),
        selected: "Where did your two results begin to differ?".into(),
        rejected: "Here is the completed worksheet.".into(),
        reason: "The student wants to practise.".into(),
        tradeoff: "Allow extra time for exploration.".into(),
    }
}

#[test]
fn bind_record_to_history_client_source_and_run() -> Result<()> {
    let source = digest(b"source");
    let history = digest(b"history");
    let binding = Binding {
        run: [7; 16],
        source_digest: &source,
        client: 4,
        history_digest: &history,
    };
    let signer = SigningKey::from_bytes(&[3; 32]);
    let key = signer.verifying_key();
    let seal = || binding.seal(example(), &signer);
    let bytes = serde_json::to_vec(&seal()?)?;
    let verified = binding.open(serde_json::from_slice(&bytes)?, &key)?;
    assert_eq!(verified, example());
    assert_eq!(verified.render(true).len(), verified.render(false).len());
    assert_ne!(verified.render(true), verified.render(false));
    for other in [
        Binding {
            run: [2; 16],
            ..binding
        },
        Binding {
            source_digest: &history,
            ..binding
        },
        Binding {
            client: 5,
            ..binding
        },
        Binding {
            history_digest: &source,
            ..binding
        },
    ] {
        assert!(other.open(seal()?, &key).is_err());
    }
    assert!(binding
        .open(seal()?, &SigningKey::from_bytes(&[4; 32]).verifying_key())
        .is_err());
    for field in [
        "principle",
        "precedent",
        "selected",
        "rejected",
        "reason",
        "tradeoff",
    ] {
        let mut tampered = serde_json::to_value(seal()?)?;
        tampered["genome"][field] = "replacement".into();
        assert!(binding
            .open(serde_json::from_value(tampered)?, &key)
            .is_err());
    }
    Ok(())
}

#[test]
fn malformed_contrasts_are_not_signed() {
    let binding = Binding {
        run: [0; 16],
        source_digest: &digest(b"s"),
        client: 1,
        history_digest: &digest(b"h"),
    };
    let signer = SigningKey::from_bytes(&[2; 32]);
    for candidate in [
        BehaviouralGenome {
            reason: " ".into(),
            ..example()
        },
        BehaviouralGenome {
            rejected: example().selected,
            ..example()
        },
        BehaviouralGenome {
            precedent: "x".repeat(513),
            ..example()
        },
        BehaviouralGenome {
            tradeoff: "ok\nChosen: wrong".into(),
            ..example()
        },
    ] {
        assert!(binding.seal(candidate, &signer).is_err());
    }
}
