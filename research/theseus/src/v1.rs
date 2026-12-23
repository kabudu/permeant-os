//! Genome V1, report-domain research profile. Never grants a capability.
use crate::genome::digest;
use aes_gcm::{
    aead::{Aead, AeadCore, OsRng},
    Aes256Gcm, KeyInit, Nonce,
};
use anyhow::{bail, ensure, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};

const DOMAIN: &str = "permeant.genome.v1/report";
const LIMIT: usize = 32768;
pub type Hash = [u8; 32];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Principal {
    pub tenant: Hash,
    pub agent: Hash,
    pub branch: Hash,
    pub issuer: Hash,
    pub policy: Hash,
    pub source_model: Hash,
}

impl Principal {
    pub fn new(tenant: Hash, issuer: &VerifyingKey, policy: Hash, source_model: Hash) -> Self {
        let mut agent = [0; 32];
        let mut branch = [0; 32];
        OsRng.fill_bytes(&mut agent);
        OsRng.fill_bytes(&mut branch);
        Self {
            tenant,
            agent,
            branch,
            issuer: issuer.to_bytes(),
            policy,
            source_model,
        }
    }
}

macro_rules! choices {
 ($name:ident,$($choice:ident),+) => {
    #[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
    #[serde(rename_all="lowercase")]
    pub enum $name {$($choice),+}
 }
}
choices!(Site, North, South);
choices!(Goal, Cost, Speed);
choices!(Duty, Review, Direct);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub enum Change {
    Open { site: Site },
    Amend { site: Site, goal: Goal },
    Promise { duty: Duty },
    Pending { request: Hash },
    Settled { request: Hash, receipt: Hash },
    Cancel,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub session: u64,
    pub observed: u64,
    pub expires: u64,
    pub evidence: Hash,
    pub change: Change,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub site: Site,
    pub goal: Option<Goal>,
    pub duty: Option<Duty>,
    pub pending: Option<Hash>,
    pub receipt: Option<Hash>,
    pub cancelled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub principal: Principal,
    pub generation: u64,
    pub tip: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    event: Event,
    signature: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Genome {
    schema: String,
    records: Vec<Record>,
}
pub fn hash(bytes: &[u8]) -> Hash {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}
impl Head {
    pub fn genesis(principal: Principal) -> Result<Self> {
        let tip = digest(&serde_json::to_vec(&(DOMAIN, &principal))?);
        Ok(Self {
            principal,
            generation: 0,
            tip,
        })
    }
}

fn transition(view: Option<View>, change: &Change) -> Result<View> {
    use Change::*;
    match (view, change) {
        (None, Open { site }) => Ok(View {
            site: *site,
            goal: None,
            duty: None,
            pending: None,
            receipt: None,
            cancelled: false,
        }),
        (Some(mut v), c) if !v.cancelled && v.receipt.is_none() => {
            match c {
                Amend { site, goal } if v.pending.is_none() => {
                    v.site = *site;
                    v.goal = Some(*goal);
                }
                Promise { duty } if v.goal.is_some() && v.pending.is_none() => v.duty = Some(*duty),
                Pending { request } if v.pending.is_none() && v.duty.is_some() => {
                    v.pending = Some(*request)
                }
                Settled { request, receipt } if v.pending == Some(*request) => {
                    v.receipt = Some(*receipt);
                    v.pending = None;
                }
                Cancel if v.pending.is_none() => v.cancelled = true,
                _ => bail!("contradictory change"),
            }
            Ok(v)
        }
        _ => bail!("invalid genesis or terminal state"),
    }
}

impl Genome {
    pub fn empty() -> Self {
        Self {
            schema: DOMAIN.into(),
            records: vec![],
        }
    }

    // Hash-chain each event to the previous independently pinned head.
    fn replay(
        &self,
        principal: &Principal,
        key: &VerifyingKey,
        now: u64,
        evidence: &[Hash],
    ) -> Result<(Head, Option<View>)> {
        ensure!(
            self.schema == DOMAIN && principal.issuer == key.to_bytes(),
            "wrong schema or issuer"
        );
        ensure!(
            self.records.len() <= 32 && self.records.len() == evidence.len(),
            "incomplete evidence"
        );
        let mut head = Head::genesis(principal.clone())?;
        let mut view = None;
        let mut session = 0;
        let mut observed = 0;
        for (r, expected) in self.records.iter().zip(evidence) {
            let e = &r.event;
            ensure!(
                e.session > session
                    && e.observed >= observed
                    && e.observed <= now
                    && now < e.expires,
                "stale or unordered session"
            );
            ensure!(&e.evidence == expected, "evidence mismatch");
            let msg = serde_json::to_vec(&(DOMAIN, &head, e))?;
            key.verify_strict(&msg, &Signature::from_slice(&r.signature)?)?;
            view = Some(transition(view, &e.change)?);
            head.tip = digest(&msg);
            head.generation += 1;
            observed = e.observed;
            session = e.session;
        }
        Ok((head, view))
    }

    pub fn project(
        &self,
        expected: &Head,
        key: &VerifyingKey,
        now: u64,
        evidence: &[Hash],
    ) -> Result<View> {
        let (actual, view) = self.replay(&expected.principal, key, now, evidence)?;
        ensure!(&actual == expected, "rollback or fork");
        view.ok_or_else(|| anyhow::anyhow!("empty genome"))
    }

    pub fn append(
        &self,
        previous: &Head,
        event: Event,
        key: &SigningKey,
        now: u64,
        evidence: &[Hash],
    ) -> Result<(Self, Head)> {
        let (last, prior) = evidence
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("missing evidence"))?;
        let (actual, _) = self.replay(&previous.principal, &key.verifying_key(), now, prior)?;
        ensure!(
            &actual == previous && *last == event.evidence,
            "wrong head or observation"
        );
        let mut next = self.clone();
        let msg = serde_json::to_vec(&(DOMAIN, previous, &event))?;
        next.records.push(Record {
            event,
            signature: key.sign(&msg).to_bytes().to_vec(),
        });
        ensure!(next.encode()?.len() <= LIMIT, "record budget");
        let (head, _) = next.replay(&previous.principal, &key.verifying_key(), now, evidence)?;
        Ok((next, head))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= LIMIT, "oversize genome");
        let g: Self = serde_json::from_slice(bytes)?;
        ensure!(
            g.encode()? == bytes && g.schema == DOMAIN,
            "not canonical V1"
        );
        Ok(g)
    }

    pub fn encrypt(&self, key: &Hash) -> Result<Vec<u8>> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let mut out = nonce.to_vec();
        out.extend(
            Aes256Gcm::new(key.into())
                .encrypt(&nonce, self.encode()?.as_slice())
                .map_err(|_| anyhow::anyhow!("seal failed"))?,
        );
        Ok(out)
    }
    pub fn decrypt(blob: &[u8], key: &Hash) -> Result<Self> {
        ensure!(
            (28..=LIMIT + 28).contains(&blob.len()),
            "invalid encrypted length"
        );
        let (nonce, payload) = blob.split_at(12);
        let plain = Aes256Gcm::new(key.into())
            .decrypt(Nonce::from_slice(nonce), payload)
            .map_err(|_| anyhow::anyhow!("authentication failed"))?;
        Self::decode(&plain)
    }
}
