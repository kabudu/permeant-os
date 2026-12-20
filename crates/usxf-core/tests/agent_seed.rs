use usxf_core::{agent_seed::*, compute_sha256, SigningKey};

fn seed() -> AgentSeedV1 {
    AgentSeedV1 {
        boundary: Boundary {
            agent: "agent".into(),
            session: "one".into(),
            generation: 1,
            predecessor: None,
            epoch: 5,
            issued: 10,
            expires: 20,
            profile: compute_sha256(b"profile"),
            policy: compute_sha256(b"policy"),
            memory: compute_sha256(b"memory"),
            witness: compute_sha256(b"witness"),
            objective: "confirm".into(),
            cursor: 1,
            operation: "reserve".into(),
            request: compute_sha256(b"req"),
            input_count: 2,
            evaluated_count: 2,
        },
        tokens: vec![0, 65536, 3],
    }
}

#[test]
fn pinned_seed_requires_authorised_signer_epoch_and_session() {
    let key = [7; 32];
    let signing = SigningKey::generate(&mut rand::rngs::OsRng);
    let signer = signing.verifying_key();
    let other = SigningKey::generate(&mut rand::rngs::OsRng).verifying_key();
    let original = seed();
    let mut wire = original.seal(&key, &signing).unwrap();
    let digest = compute_sha256(&wire);
    let head = || TrustedHead {
        signer: &signer,
        digest: &digest,
        session: "one",
        generation: 1,
        fenced_epoch: 6,
        now: 10,
    };
    let opened = AgentSeedV1::open(&wire, &key, head()).unwrap();
    assert!(opened.boundary == original.boundary);
    assert_eq!(opened.tokens, original.tokens);
    for invalid in [
        TrustedHead {
            signer: &other,
            ..head()
        },
        TrustedHead {
            session: "two",
            ..head()
        },
        TrustedHead {
            generation: 2,
            ..head()
        },
        TrustedHead {
            fenced_epoch: 5,
            ..head()
        },
        TrustedHead { now: 9, ..head() },
        TrustedHead { now: 20, ..head() },
    ] {
        assert!(AgentSeedV1::open(&wire, &key, invalid).is_err());
    }
    assert!(AgentSeedV1::open(&wire, &[2; 32], head()).is_err());
    let other_wire = original.seal(&key, &signing).unwrap();
    assert!(AgentSeedV1::open(&other_wire, &key, head()).is_err());
    for i in [0, 4, 16, 80, wire.len() - 1] {
        wire[i] ^= 1;
        let changed = compute_sha256(&wire);
        assert!(AgentSeedV1::open(
            &wire,
            &key,
            TrustedHead {
                digest: &changed,
                ..head()
            }
        )
        .is_err());
        wire[i] ^= 1;
    }
    for n in [0, 4, 79, 95, wire.len() - 1] {
        assert!(AgentSeedV1::open(&wire[..n], &key, head()).is_err());
    }
}

#[test]
fn rejects_bad_cursors_dependencies_and_oversized_packets() {
    let signing = SigningKey::generate(&mut rand::rngs::OsRng);
    let rejected = |s: AgentSeedV1| assert!(s.seal(&[1; 32], &signing).is_err());
    let mut s = seed();
    s.tokens.push(3);
    rejected(s);
    let mut s = seed();
    s.boundary.memory.clear();
    rejected(s);
    let mut s = seed();
    s.boundary.generation = 2;
    rejected(s);
    let mut s = seed();
    s.tokens = vec![1; 8192];
    s.boundary.evaluated_count = 8192;
    rejected(s);
}
