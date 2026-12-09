//! Coin placement in the ground (D1b; gap-1-8 §5.2, gap-2-1 §2.1, gap-2-12 §1.3 and §6): a tier
//! draws its total from its zone's range (72-98 below zone 12, 50-63 from it; OBSERVED), spreads
//! it over its 13 coined blocks (the 12 path blocks and the lair; none in the start, OBSERVED;
//! the spread ours), and in each block coins the top end of a kept vertical span, then its bottom
//! end with p 0.62-0.67 (top share 60-62 %, OBSERVED). The coin is `geode_crystal_small` below
//! zone 12 and `delve_crystal_small` from it; a vault tier from zone 12 holds 7
//! `delve_crystal_large` and no small coin (OBSERVED 1 tier; the rule ours, answers Q13). A coin
//! cell is kind 160, data 2 with bit 30 and its own bits 27-28, its body the pickup's prefab and
//! the observed tail; it lights 0x20 (OBSERVED).

use std::sync::Arc;

use serde::Deserialize;

use super::Dice;
use super::spans::Span;

/// dressing.yaml `coins`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinRules {
    pub kind: u16,
    pub data: u32,
    pub high: u32,
    pub light: u16,
    pub zone_from: u32,
    pub below: [u32; 2],
    pub from: [u32; 2],
    pub bottom: [f64; 2],
    pub small: String,
    pub deep_small: String,
    pub large: String,
    pub vault_large: u32,
    pub prefab: String,
    pub tail: String,
}

/// A biome row's `coins`: a biome coin that takes `share` of the tier's coins (CastleCatastra's
/// `delve_crystal_catastrophe_small`, INFERRED from its text; the share ours).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinRow {
    pub coin: String,
    pub share: f64,
}

/// A coin placed: its cell and its pickup's name (`pickup_coin_<name>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coin {
    /// Its cell.
    pub at: [i32; 3],
    /// Its pickup.
    pub name: String,
}

impl CoinRules {
    /// The block entity body of the coin `name`: `68`, the prefab path's length and bytes, then
    /// the observed tail (the same for every coin, OBSERVED).
    #[must_use]
    pub fn body(&self, name: &str) -> Arc<[u8]> {
        let path = format!("{}{name}", self.prefab);
        let mut body = super::dress::record(0x68, &path);
        body.extend(super::dress::hex(&self.tail));
        Arc::from(body)
    }
}

/// The coins of a tier at zone `level`, a vault when `vault`, over its 13 coined blocks' kept
/// vertical spans `blocks` (each block's in a fixed order); `free` says whether a cell is still
/// open cave air.
#[must_use]
pub fn place(
    level: u32,
    vault: bool,
    rules: &CoinRules,
    row: Option<&CoinRow>,
    blocks: &[Vec<Span>],
    free: &impl Fn([i32; 3]) -> bool,
    dice: &mut Dice,
) -> Vec<Coin> {
    let deep = level >= rules.zone_from;
    let (total, name) = if deep && vault {
        (rules.vault_large, rules.large.clone())
    } else {
        let [low, high] = if deep { rules.from } else { rules.below };
        let total = low + dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
        let name = if deep {
            &rules.deep_small
        } else {
            &rules.small
        };
        (total, name.clone())
    };
    let p = rules.bottom[0] + dice.unit() * (rules.bottom[1] - rules.bottom[0]);
    // Each coin to a block by lot, a block short of spans passing its rest to the next.
    let count = blocks.len().max(1);
    let mut shares = vec![0u32; count];
    for _ in 0..total {
        shares[dice.below(count as u64) as usize] += 1;
    }
    let mut coins = Vec::new();
    let mut carry = 0;
    for (k, spans) in blocks.iter().enumerate() {
        let mut want = shares[k] + carry;
        let mut order: Vec<usize> = (0..spans.len()).collect();
        for i in 0..order.len() {
            let j = i + dice.below((order.len() - i) as u64) as usize;
            order.swap(i, j);
        }
        for i in order {
            if want == 0 {
                break;
            }
            let [top, bottom] = spans[i].ends;
            if !free(top) {
                continue;
            }
            coins.push(top);
            want -= 1;
            if want > 0 && top != bottom && free(bottom) && dice.unit() < p {
                coins.push(bottom);
                want -= 1;
            }
        }
        carry = want;
    }
    let biome = row.filter(|_| !(deep && vault));
    coins
        .into_iter()
        .map(|at| {
            let name = match biome {
                Some(row) if dice.unit() < row.share => row.coin.clone(),
                _ => name.clone(),
            };
            Coin { at, name }
        })
        .collect()
}
