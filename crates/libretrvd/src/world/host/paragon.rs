//! What a class's Paragon levels pay (U02): each Paragon level gained past level 30 pays the
//! class's claims of its level modulo the rollover ([`ParagonRewards::claims_at`], data/rewards.yaml
//! `paragon`): a Trovian Loop at every level and the class's Primal Loop at a prime one (FACT the
//! claims, `prefabs/claim/levelup`). The claims are paid at once (FACT, their f11) and each level
//! once: `profile_meta`'s `extra` keeps the levels paid by class ([`PARAGON_KEY`]), and a class
//! that held Paragon levels before its first gain is paid only those it gains (ours).
//!
//! A claim's item that its use spends at once (`item/consumable/prestige_*_level`: FACT 0x62 f23,
//! 0x10E) is given as what its use effects give: an effect's drop item (a Primal Paragon Piñata, a
//! Patron's second one by the effect's 0x1DE `patron`; FACT, WIKI "with an additional one for
//! active Patrons"), else the rolls of its tag (data/lootboxes.yaml `rolls`). While Prime Time is on
//! (data/events.yaml `prime_time`) each level rolls a loop of the active class too, a Mystic Loop
//! in a world of zone level 15.
//!
//! The class's past-service claims (field 26) wait in the Claims window as its experience reaches
//! each: WIKI one grant at the patch that brought Paragon levels; ours that a class earns them as
//! it gets there.

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_content::tables::{Condition, EffectDetail, ParagonRewards};
use libretrv_store::{AccountId, Store};
use libretrv_world::progress::{MAX_LEVEL, PARAGON_XP, Progress};
use libretrv_world::{ClassId, ItemStack, SessionId, WorldContent};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::WorldHost;
use super::claims::Reward;
use crate::world::content::{Bonus, Claiming, RewardsData, splitmix64};

/// `profile_meta`'s `extra` key of the Paragon rewards paid, by class key ([`Paid`]).
pub(crate) const PARAGON_KEY: &str = "paragon_paid";

/// What a class's Paragon levels have paid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Paid {
    /// The highest Paragon level paid, counted from level 30 on, past the rollover too.
    #[serde(default)]
    levels: u32,
    /// The experience of the highest past-service claim given.
    #[serde(default)]
    service: u64,
}

/// The Paragon level a class at `after` was at `amount` experience before.
pub(super) fn paragon_before(after: Progress, amount: u32) -> u32 {
    let base = Progress::stored(i64::from(MAX_LEVEL), 0, 0).total();
    let before = after.total().saturating_sub(u64::from(amount));
    let levels = before.saturating_sub(base) / u64::from(PARAGON_XP);
    u32::try_from(levels).unwrap_or(u32::MAX)
}

/// Whether a claim's item `item` is spent at once by its use: it has use effects, each a drop.
fn spent_at_once(content: &WorldContent, item: &str) -> bool {
    let Some(def) = content.items.get(item) else {
        return false;
    };
    let drop = |effect: &String| {
        let prefab = content.prefabs.get(effect);
        let detail = prefab.and_then(|prefab| prefab.effect.as_ref());
        matches!(
            detail.map(|effect| &effect.detail),
            Some(EffectDetail::Drop(_))
        )
    };
    !def.use_effects.is_empty() && def.use_effects.iter().all(drop)
}

/// Who a use's effects are for: whether a Patron, the active class's key, the seed of the rolls.
struct User<'a> {
    patron: bool,
    class: Option<&'a str>,
    seed: u64,
}

/// What a use of `item` gives `user` (module docs): each effect's drop item whose requirements it
/// meets, else its tags' rolls.
fn use_gives(content: &WorldContent, item: &str, user: &User<'_>) -> Vec<ItemStack> {
    let Some(def) = content.items.get(item) else {
        return Vec::new();
    };
    let holds = |condition: &Condition| match condition {
        Condition::Always => true,
        Condition::Other(name) => name.eq_ignore_ascii_case("patron") && user.patron,
        _ => false,
    };
    let mut given = Vec::new();
    for (turn, effect) in (0_u64..).zip(&def.use_effects) {
        let Some(prefab) = content.prefabs.get(effect) else {
            continue;
        };
        let met = prefab.requirements.as_ref();
        if !met.is_none_or(|met| met.conditions.iter().all(holds)) {
            continue;
        }
        let Some(EffectDetail::Drop(drop)) = prefab.effect.as_ref().map(|effect| &effect.detail)
        else {
            continue;
        };
        if !drop.item.is_empty() {
            given.push(ItemStack::new(drop.item.clone(), drop.count.max(1)));
            continue;
        }
        let seed = splitmix64(user.seed ^ turn);
        let rolled = prefab.tags.iter().flat_map(|tag| {
            let tagged = splitmix64(seed ^ tag.len() as u64);
            content.lootboxes.roll_tag(content, tag, user.class, tagged)
        });
        given.extend(rolled.collect::<Vec<_>>());
    }
    given
}

impl WorldHost {
    /// `session`'s player's class `class` gained experience from Paragon level `before` to
    /// `after` (module docs): its new levels' claims paid at once, and the past-service claims it
    /// reached left waiting.
    pub(super) fn pay_paragon(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        (before, after): (u32, Progress),
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, patron) = (member.account, member.patron.is_some());
        let content = Arc::clone(self.registry.content());
        let Some(key) = content.classes.get(class).map(|entry| entry.key.clone()) else {
            return;
        };
        let Some(rewards) = content.class_gear.get(&key).map(|gear| &gear.paragon) else {
            return;
        };
        let Some(mut record) =
            self.read_extra::<BTreeMap<String, Paid>>(store, account, PARAGON_KEY)
        else {
            warn!(account = %account, "the Paragon rewards paid do not read; none paid");
            return;
        };
        let paid = record.get(&key).copied().unwrap_or_default();
        let data = &RewardsData::builtin().paragon;
        // At most one rollover's levels at once, each reward once (ours).
        let from = before
            .max(paid.levels)
            .max(after.paragon.saturating_sub(data.rollover));
        if after.paragon > from {
            let done = Paid {
                levels: after.paragon,
                ..paid
            };
            record.insert(key.clone(), done);
            let levels = (from + 1)..=after.paragon;
            let who = (session, account, patron);
            if !self.pay_levels(store, who, rewards, levels, &record) {
                record.insert(key.clone(), paid);
            }
        }
        let total = after.total();
        let reached = rewards.past_service.iter();
        let reached = reached.filter(|(asks, _)| *asks > paid.service && total >= *asks);
        let reached: Vec<(u64, String)> = reached.cloned().collect();
        if let Some(most) = reached.iter().map(|(asks, _)| *asks).max() {
            let done = record.entry(key).or_default();
            done.service = most;
            let keys: Vec<String> = reached.into_iter().map(|(_, claim)| claim).collect();
            let mark = serde_json::to_value(&record).unwrap_or_default();
            let marks = [(PARAGON_KEY, &mark)];
            match self.give_claim(store, account, &keys, Claiming::Items, &marks) {
                Ok(gave) => self.tell_gave(account, gave),
                Err(reason) => debug!(?reason, "no past-service claim given"),
            }
        }
    }

    /// Pays `levels` of `rewards` to `account`'s player of `session`, a Patron or not, at once with
    /// the mark `record` (module docs); whether they were paid.
    fn pay_levels(
        &mut self,
        store: &mut Store,
        (session, account, patron): (SessionId, AccountId, bool),
        rewards: &ParagonRewards,
        levels: std::ops::RangeInclusive<u32>,
        record: &BTreeMap<String, Paid>,
    ) -> bool {
        let content = Arc::clone(self.registry.content());
        let data = &RewardsData::builtin().paragon;
        let active = self.active_class(session);
        let active = active.and_then(|class| content.classes.get(class));
        let class = active.map(|entry| entry.key.as_str());
        let prime_time = self.bonus_on(Bonus::PrimeTime);
        let world = self.registry.world_of(session);
        let world = world.and_then(|world| self.registry.instance(world));
        let zone = world.and_then(|world| world.world().tier);
        let long_shade = zone.is_some_and(|zone| zone >= data.prime_time.zone);
        let tag = match long_shade {
            true => &data.prime_time.long_shade,
            false => &data.prime_time.rolls,
        };
        let seed = crate::admin::roll_seed();
        let (mut keys, mut extra) = (Vec::new(), Vec::new());
        let (first, last) = (*levels.start(), *levels.end());
        for level in levels {
            let seed = splitmix64(seed ^ u64::from(level));
            let user = User {
                patron,
                class,
                seed,
            };
            for claim in rewards.claims_at(u64::from(level % data.rollover)) {
                keys.push(claim.to_owned());
                let template = content.claims.get(claim);
                let items = template.map(|template| template.items.as_slice());
                for (item, count) in items.unwrap_or_default() {
                    if spent_at_once(&content, item) {
                        for _ in 0..*count {
                            extra.extend(use_gives(&content, item, &user));
                        }
                    }
                }
            }
            if prime_time {
                let rolled = content.lootboxes.roll_tag(&content, tag, class, !seed);
                extra.extend(rolled);
            }
        }
        if keys.is_empty() {
            return false;
        }
        let extra: Vec<(String, u32)> = extra.into_iter().map(|s| (s.prefab, s.count)).collect();
        let adjust = |item: &str, count: u32| match spent_at_once(&content, item) {
            true => 0,
            false => count,
        };
        let reward = Reward {
            keys: &keys,
            claiming: Claiming::Items,
            text: None,
            adjust: Some(&adjust),
            extra: &extra,
            adhoc: &[],
        };
        let mark = serde_json::to_value(record).unwrap_or_default();
        let marks = [(PARAGON_KEY, &mark)];
        match self.give_claim_with(store, account, reward, &marks) {
            Ok(gave) => {
                info!(account = %account, first, last, prime_time, "Paragon levels paid");
                self.tell_gave(account, gave);
                true
            }
            Err(reason) => {
                warn!(?reason, account = %account, "Paragon levels not paid");
                false
            }
        }
    }
}
