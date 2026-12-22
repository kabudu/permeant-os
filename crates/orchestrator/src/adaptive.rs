//! Rank already authorised plans for one trusted continuation. Never grants a lease.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    Seed,
    Delta,
    Full,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Estimate {
    pub path: Path,
    /// Apply policy before ranking. A cache plan needs verified layout and
    /// lineage; delta additionally requires an exact resident base.
    pub permitted: bool,
    pub cache_verified: bool,
    pub base_verified: bool,
    pub fetch_bytes: u64,
    pub working_bytes: u64,
    /// Includes validation, placement, regeneration and durable completion,
    /// excluding any additional remote fetch.
    pub local_us: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub bytes_per_second: u64,
    pub max_fetch_bytes: u64,
    pub max_working_bytes: u64,
    pub deadline_us: u64,
    pub require_exact_cache: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Decision {
    pub path: Path,
    pub predicted_us: u64,
}

/// Re-rank after invalidating a failed candidate and subtracting spent budgets.
/// None means refuse. No implicit functional fallback or unbounded arithmetic.
pub fn choose(candidates: &[Estimate; 3], budget: Budget) -> Option<Decision> {
    let mut seen = [false; 3];
    for c in candidates {
        if std::mem::replace(&mut seen[c.path as usize], true) {
            return None;
        }
    }
    candidates
        .iter()
        .filter_map(|c| {
            if !c.permitted
                || c.local_us == 0
                || c.fetch_bytes > budget.max_fetch_bytes
                || c.working_bytes > budget.max_working_bytes
                || match c.path {
                    Path::Seed => budget.require_exact_cache,
                    Path::Delta => !c.cache_verified || !c.base_verified,
                    Path::Full => !c.cache_verified,
                }
            {
                return None;
            }
            let transfer = if c.fetch_bytes == 0 {
                0
            } else {
                if budget.bytes_per_second == 0 {
                    return None;
                }
                u64::try_from(
                    (u128::from(c.fetch_bytes) * 1_000_000)
                        .div_ceil(budget.bytes_per_second.into()),
                )
                .ok()?
            };
            let predicted_us = c.local_us.checked_add(transfer)?;
            (predicted_us <= budget.deadline_us).then_some((predicted_us, c.fetch_bytes, c.path))
        })
        .min()
        .map(|(predicted_us, _, path)| Decision { path, predicted_us })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_with_link_and_refuses_untrusted_or_over_budget() {
        let mut candidates = [Path::Seed, Path::Delta, Path::Full].map(|path| Estimate {
            path,
            permitted: true,
            cache_verified: true,
            base_verified: true,
            fetch_bytes: [0, 20, 200][path as usize],
            working_bytes: 10,
            local_us: [100, 50, 10][path as usize],
        });
        let mut b = Budget {
            bytes_per_second: 10_000_000,
            max_fetch_bytes: 200,
            max_working_bytes: 10,
            deadline_us: 100,
            require_exact_cache: false,
        };
        assert_eq!(choose(&candidates, b).unwrap().path, Path::Full);
        b.bytes_per_second = 1_000_000;
        assert_eq!(choose(&candidates, b).unwrap().path, Path::Delta);
        b.bytes_per_second = 0;
        assert_eq!(choose(&candidates, b).unwrap().path, Path::Seed);
        b.require_exact_cache = true;
        assert_eq!(choose(&candidates, b), None);
        b.bytes_per_second = 10_000_000;
        candidates[1].base_verified = false;
        candidates[2].cache_verified = false;
        assert_eq!(choose(&candidates, b), None);
        b.require_exact_cache = false;
        b.deadline_us = 99;
        assert_eq!(choose(&candidates, b), None);
        candidates[2] = candidates[1];
        assert_eq!(choose(&candidates, b), None);
    }
}
