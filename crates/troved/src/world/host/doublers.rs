//! The Dragon Coin Boosts (challenges design 3.10, step CH6): the shop's
//! `item/consumable/dragoncoin_double_*`, whose use puts on a claim modifier (0x39A,
//! `effects/effect_dragoncoin_double_*`) as a boost ([`trove_world::boosts`]).
//!
//! FACT, the exe (target/agents/notes/challenges/exe-ch6.md, `FUN_1405d4810`, `FUN_14063e540`):
//! each claim paid to the holder runs its held modifiers in their order. For each of a modifier's
//! entries `{item, factor}` the claim's count of that item is multiplied by the factor, the extra
//! at most what is left of the modifier's coins (s1 f1) once what it gave (s1 f2) is taken off;
//! the extra is counted in s1 f2 and the client told by the effect's `SetQuantityGained (float)`.
//! When f2 reaches f1 the effect ends. A modifier of f1 below 1 has no limit. Each multiplies what
//! the ones before it left, so two held compound.
//!
//! Ours:
//! - A claim is every claim paid to a player in a world: a reward of play paid at once, a CLAIM or
//!   CLAIM ALL of the window, a hidden claim paid at the join (`WorldHost::grant_inner`'s
//!   `Cost::Claim` and `Cost::Claimed`). The items of one give are taken together, not claim by
//!   claim, and the extra goes into the same give, into the bag; the receipts keep the template's
//!   counts (G16).
//! - What each modifier gave is kept with the player ([`COIN_DOUBLERS_KEY`]), in the commit of the
//!   give that counted it (its mark), and forgotten at a new use of its boost. One that runs out
//!   ends at once, and its boost's time left goes in the same commit.
//! - The count is told at the end of the give's own frame, an effect RPC on the holder as every
//!   effect RPC the official server sends, and again at the join when one is held (G15: the exe's
//!   sender, the form and the time unseen). A modifier that ran out ends after that frame.
//! - A Boost is put on by its use from the bag, as the potion is, though its text says "Boost is
//!   applied automatically on purchase"; its time runs as a boost's (backlog `chal-doubler`).

use std::collections::BTreeMap;

use tracing::warn;
use trove_codec::RawMessage;
use trove_store::{AccountId, Store};
use trove_world::boosts::HeldModifier;

use super::lootbox::BOOSTS_KEY;
use super::{Delivery, SessionId, WorldHost};
use crate::protocol::challenges::quantity_gained;

/// The key of `profile_meta`'s `extra` under which troved keeps what each of a player's claim
/// modifiers gave: an object from the effect's path to the extra given so far, its s1 f2.
pub(crate) const COIN_DOUBLERS_KEY: &str = "coin_doublers";

/// What the claim modifiers a player holds add to one give ([`WorldHost::doubled`]); its caller
/// tells it after the give's own frame ([`WorldHost::deliver_doubled`]).
#[derive(Debug, Default)]
pub(super) struct Doubled {
    /// The extra count of each item.
    pub(super) extra: BTreeMap<String, u32>,
    /// What to keep in the give's commit: [`COIN_DOUBLERS_KEY`], and [`BOOSTS_KEY`] when one ran out.
    pub(super) marks: Vec<(&'static str, serde_json::Value)>,
    /// Each counting modifier's effect and its s1 f2 after the give.
    told: Vec<(u64, i64)>,
    /// The boosts whose modifiers ran out.
    ended: Vec<String>,
}

/// `count` of an item times `factor` on top of `multiplier`, the extra at most `cap` when one is
/// given: the extra this adds (`FUN_14063e540`, module docs). The exe's lowered factor is
/// `cap / base + 1`; a factor of 1 or less adds nothing (ours: no modifier takes away).
fn multiply(count: u32, multiplier: &mut f32, factor: f32, cap: Option<i64>) -> i64 {
    let total = |multiplier: f32| (count as f32 * multiplier) as i64;
    if factor <= 1.0 {
        return 0;
    }
    let base = total(*multiplier);
    let mut factor = factor;
    if let Some(cap) = cap.filter(|&cap| (cap as f32) < (factor - 1.0) * base as f32) {
        factor = cap as f32 / base as f32 + 1.0;
    }
    *multiplier *= factor;
    total(*multiplier) - base
}

/// What `held`, with what each gave as `gained` keeps it, adds to a give of `items` (module docs):
/// the extra count of each item, and each modifier's gained after it, in `held`'s order.
fn apply(
    held: &[HeldModifier],
    gained: &BTreeMap<String, i64>,
    items: &BTreeMap<&str, u32>,
) -> (BTreeMap<String, u32>, Vec<i64>) {
    let mut multipliers: BTreeMap<&str, f32> = BTreeMap::new();
    let mut after = Vec::new();
    for modifier in held {
        let limit = modifier.modifier.coins;
        let mut given = gained.get(&modifier.path).copied().unwrap_or(0);
        for (item, factor) in &modifier.modifier.items {
            let Some((&item, &count)) = items.get_key_value(item.as_str()) else {
                continue;
            };
            let multiplier = multipliers.entry(item).or_insert(1.0);
            match (limit >= 1).then_some(limit - given) {
                None => _ = multiply(count, multiplier, *factor, None),
                Some(left) if left > 0 => given += multiply(count, multiplier, *factor, Some(left)),
                Some(_) => {}
            }
        }
        after.push(given);
    }
    let extra = multipliers.into_iter().filter_map(|(item, multiplier)| {
        let count = *items.get(item)?;
        let extra = (count as f32 * multiplier) as i64 - i64::from(count);
        Some((
            item.to_owned(),
            u32::try_from(extra).ok().filter(|&n| n > 0)?,
        ))
    });
    (extra.collect(), after)
}

impl WorldHost {
    /// What the claim modifiers `session`'s player holds add to a claim's give of `items` to
    /// `account` (module docs); `None` when they add and count nothing, or what they gave did
    /// not read (nothing is doubled then, and nothing stored is overwritten). What they gave is
    /// kept only when it changed.
    pub(super) fn doubled(
        &self,
        store: &mut Store,
        session: SessionId,
        account: AccountId,
        items: &BTreeMap<&str, u32>,
    ) -> Option<Doubled> {
        let held = self.registry.claim_modifiers(session);
        if held.is_empty() {
            return None;
        }
        let Some(mut gained) =
            self.read_extra::<BTreeMap<String, i64>>(store, account, COIN_DOUBLERS_KEY)
        else {
            warn!("a player's Dragon Coin Boosts did not read; its claims are not doubled");
            return None;
        };
        let (extra, after) = apply(&held, &gained, items);
        let mut doubled = Doubled {
            extra,
            ..Doubled::default()
        };
        for (modifier, given) in held.iter().zip(after) {
            let before = gained.get(&modifier.path).copied().unwrap_or(0);
            let limit = modifier.modifier.coins;
            if given != before {
                doubled.told.push((modifier.effect.0, given));
                gained.insert(modifier.path.clone(), given);
            }
            if limit >= 1 && given >= limit {
                doubled.ended.push(modifier.path.clone());
                gained.remove(&modifier.path);
            }
        }
        let counted = !doubled.told.is_empty() || !doubled.ended.is_empty();
        if doubled.extra.is_empty() && !counted {
            return None;
        }
        if counted {
            let kept = serde_json::json!(gained);
            doubled.marks.push((COIN_DOUBLERS_KEY, kept));
        }
        if !doubled.ended.is_empty() {
            let now = std::time::Instant::now();
            let mut left = self.registry.boosts(session, now).unwrap_or_default();
            left.retain(|path, _| {
                !doubled
                    .ended
                    .iter()
                    .any(|ended| ended.eq_ignore_ascii_case(path))
            });
            doubled.marks.push((BOOSTS_KEY, serde_json::json!(left)));
        }
        Some(doubled)
    }

    /// `frame`, the frame of the gives `doubled` went into, to `session`'s client with their
    /// counts after it, then each modifier that ran out ended (module docs): the give's own update
    /// first, as the exe counts after the claim it multiplied.
    pub(super) fn deliver_doubled(
        &mut self,
        session: SessionId,
        mut frame: Vec<RawMessage>,
        doubled: Vec<Doubled>,
    ) {
        frame.extend(self.doubled_counts(session, &doubled));
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
        self.end_doubled(session, doubled);
    }

    /// The counts of `doubled` for the end of their gives' frame to `session`'s client: one
    /// `SetQuantityGained` on the own entity per modifier that counted (G15).
    pub(super) fn doubled_counts(
        &self,
        session: SessionId,
        doubled: &[Doubled],
    ) -> Vec<RawMessage> {
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return Vec::new();
        };
        let told = doubled.iter().flat_map(|doubled| &doubled.told);
        told.map(|&(effect, gained)| quantity_gained(own, effect, gained))
            .collect()
    }

    /// After the frame that told the counts of `doubled`: each of `session`'s modifiers that ran
    /// out ended.
    pub(super) fn end_doubled(&mut self, session: SessionId, doubled: Vec<Doubled>) {
        for path in doubled.iter().flat_map(|doubled| &doubled.ended) {
            let ended = self.registry.end_boost(session, path);
            self.route(ended, None);
        }
    }

    /// `session`'s player of `account` used a boost of the effect `path`: what a claim modifier
    /// of it gave before is forgotten, so the new one starts from nothing (module docs).
    pub(super) fn doubler_put_on(&self, store: &mut Store, account: AccountId, path: &str) {
        let gained: Option<BTreeMap<String, i64>> =
            self.read_extra(store, account, COIN_DOUBLERS_KEY);
        let Some(mut gained) = gained.filter(|gained| gained.contains_key(path)) else {
            return;
        };
        gained.remove(path);
        if let Err(error) = self.store_extra(store, account, COIN_DOUBLERS_KEY, &gained) {
            warn!(%error, "a player's Dragon Coin Boosts were not stored");
        }
    }

    /// The counts of the claim modifiers `session`'s player of `account` holds at its join, for
    /// those that gave something (G15).
    pub(super) fn doublers_at_join(
        &self,
        store: &mut Store,
        session: SessionId,
        account: AccountId,
    ) -> Vec<RawMessage> {
        let held = self.registry.claim_modifiers(session);
        let own = self.members.get(&session).map(|member| member.entity.0);
        let Some(own) = own.filter(|_| !held.is_empty()) else {
            return Vec::new();
        };
        let gained: BTreeMap<String, i64> = self.stored_extra(store, account, COIN_DOUBLERS_KEY);
        let given = held.iter().filter_map(|modifier| {
            let given = gained.get(&modifier.path).copied().filter(|&n| n > 0)?;
            Some(quantity_gained(own, modifier.effect.0, given))
        });
        given.collect()
    }
}

#[cfg(test)]
mod tests {
    use trove_content::tables::ClaimModifier;
    use trove_world::EntityId;

    use super::*;

    const COIN: &str = "item/crafting/dragoncoin";

    fn doubler(id: u64, coins: i64) -> HeldModifier {
        HeldModifier {
            effect: EntityId(id),
            path: format!("effects/effect_dragoncoin_double_{id}"),
            modifier: ClaimModifier {
                items: vec![(COIN.to_owned(), 2.0)],
                coins,
            },
        }
    }

    /// The exe's arithmetic: doubled up to the count, a lowered factor at its end, none past it,
    /// no limit and no count below 1, and two held compound.
    #[test]
    fn a_claim_modifier_doubles_up_to_its_count() {
        let items = BTreeMap::from([(COIN, 5), ("item/other", 3)]);
        let one = [doubler(1, 50)];
        let gave = |n: i64| BTreeMap::from([(one[0].path.clone(), n)]);
        let extra = |n: u32| BTreeMap::from([(COIN.to_owned(), n)]);
        assert_eq!(apply(&one, &gave(0), &items), (extra(5), vec![5]));
        assert_eq!(apply(&one, &gave(47), &items), (extra(3), vec![50]));
        assert_eq!(apply(&one, &gave(50), &items), (BTreeMap::new(), vec![50]));
        assert_eq!(
            apply(&[doubler(1, 0)], &gave(0), &items),
            (extra(5), vec![0])
        );
        let two = [doubler(1, 50), doubler(2, 50)];
        assert_eq!(apply(&two, &gave(0), &items), (extra(15), vec![5, 10]));
    }
}
