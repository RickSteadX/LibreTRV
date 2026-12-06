//! The Chaos Factor: each day from 11:00 UTC, the first dungeons a player clears each give it a
//! Chaos Chest, up to its Chaos Factor (FACT `$Stat_ChaosFactor_Description`, "Rewards one Chaos
//! Chest for the first dungeons completed each day, up to the current amount of Chaos Factor.
//! Patron rewards an extra Chaos Chests per trigger."; WIKI "Chaos Factor").
//!
//! - **The factor.** Its base, data/store.yaml `chaos_factor.base` (the owner's 1) plus the Chaos
//!   Coins the account used (0xDA f1), plus a Patron's `patron.chaos_factor.add` while it lasts
//!   (0xDA f4, the bonus the stats window adds last, FACT `FUN_140665dc0`; OBSERVED the Patron's
//!   ChaosFactor grant of 4). The window adds f1 and f4 itself, so the base rides f1. Its other
//!   terms (0xA6 f9 / 1000, the Loyalty points; a bonus past 499 of another component's) are 0 in
//!   trvd, which keeps neither.
//! - **A reward.** A dungeon cleared with the player in it, a lair too (OBSERVED aw 1), while the
//!   day's count is below the factor: the claim `bonus_chaos_factor`, the day's last
//!   `bonus_chaos_factor_last_reward` (FACT templates: one bound Chaos Chest each, waiting in the
//!   Claims window a day). A Patron's comes `patron.chaos_factor.times` times (FACT "doubles your
//!   Chaos Factor rewards!"), and twice that while the calendar's `chaos_factor` week is on (FACT
//!   "2x daily Chaos Chests from Chaos Factor!"; ours that the two multiply).
//! - **Its upgrade.** Each chest given rolls `chaos_factor.pouch` once: its `chance` in 100 gives
//!   also an ad-hoc claim of a Credit Pouch, waiting beside the chest with its claim's text, in the
//!   same commit (the owner's 5 %; ours the delivery).
//! - **The notice.** After each reward `$ChaosFactorGrantNag` with the rewards left, after the
//!   last `$ChaosFactorGrantFinal` ([`protocol::chaos_factor_notice`]; OBSERVED the final's, aw 1).
//!   Officially it comes before the dungeon's chest spawns; trvd spawns the chest first.
//! - **The count** is kept in the profile's `extra` ([`CHAOS_FACTOR_KEY`]) in the commit that
//!   gives the claims; it is the day's until the next 11:00 UTC (ours, the game's daily reset).
//! - **A Chaos Coin** used (`Consume` on its own component 0x212, INFERRED: no capture holds one)
//!   is taken and adds one to the base in the same commit: `OnConsumed ()` on that component, the
//!   own 0xDA, then `$ChaosCoinUsedFormat` with the factor (FACT text "Increases your Chaos Factor
//!   by one.", "Your Chaos Factor has increased to {0}!").
//! - **`/chaosfactor`** answers `$ChaosFactorFormat` with the factor, the rewards earned today and
//!   those left (FACT text; ours the arguments' order, the format's).

use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, ItemRow, Store};
use libretrv_world::{EntityId, GrantError, Outgoing, SessionId, WorldEvent};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use super::claims::{AdHoc, Reward};
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{Bonus, ChaosFactorShown, Claiming, splitmix64};

/// The key of `profile_meta`'s `extra` under which trvd keeps an account's Chaos Factor.
pub(super) const CHAOS_FACTOR_KEY: &str = "chaos_factor";

/// The claim of a reward, and of the day's last (FACT, prefabs/claim/bonus), each with its text.
const REWARD: (&str, &str) = ("bonus_chaos_factor", "$Claims_ChaosFactorDescription");
const LAST_REWARD: (&str, &str) = (
    "bonus_chaos_factor_last_reward",
    "$Claims_ChaosFactorDescriptionLastReward",
);

/// `/chaosfactor`'s answer, "Chaos Factor: {0}\nRewards Earned: {1}\nRewards Remaining: {2}"
/// (FACT, ui.binfab).
pub(crate) const CHAOS_FACTOR_FORMAT: &str = "$ChaosFactorFormat";

/// The Chaos Coin's component (FACT, the install's two coins alone hold it).
const CHAOS_COIN_COMPONENT: u64 = 0x212;

const DAY_MS: i64 = 86_400_000;
/// The day turns at 11:00 UTC.
const ROLLOVER_MS: i64 = 11 * 3_600_000;

/// An account's Chaos Factor as the store keeps it ([`CHAOS_FACTOR_KEY`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChaosRecord {
    /// The Chaos Coins used: the factor's base.
    #[serde(default)]
    pub(super) coins: i64,
    /// The day of `earned`, counted from the epoch's, each from 11:00 UTC.
    #[serde(default)]
    pub(super) day: i64,
    /// The rewards given that day.
    #[serde(default)]
    pub(super) earned: i64,
}

impl ChaosRecord {
    /// The rewards given on `day`.
    fn earned_on(&self, day: i64) -> i64 {
        if self.day == day { self.earned } else { 0 }
    }
}

/// The day of `wall`, Unix ms, each from 11:00 UTC.
fn day_of(wall: i64) -> i64 {
    (wall - ROLLOVER_MS).div_euclid(DAY_MS)
}

/// A player's Chaos Factor now: the factor, the rewards earned today and those left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChaosStatus {
    pub(crate) factor: i64,
    pub(crate) earned: i64,
    pub(crate) left: i64,
}

impl WorldHost {
    /// What a Patron adds to the factor and how many times it gives each reward, for `session`'s
    /// player: (0, 1) when it is no Patron.
    fn patron_chaos_factor(&self, session: SessionId) -> (i64, u32) {
        let patron = self.members.get(&session).and_then(|member| member.patron);
        let catalog = patron.and(self.catalog.as_deref());
        catalog.map_or((0, 1), |catalog| catalog.patron_chaos_factor())
    }

    /// `session`'s player's Chaos Factor as its own 0xDA shows it (module docs).
    pub(super) fn chaos_factor_shown(&self, session: SessionId) -> ChaosFactorShown {
        let coins = self
            .members
            .get(&session)
            .map_or(0, |m| m.chaos_factor.coins);
        let catalog = self.catalog.as_deref();
        let base = catalog.map_or(0, |catalog| catalog.chaos_factor_base()) + coins;
        let (bonus, _) = self.patron_chaos_factor(session);
        ChaosFactorShown { base, bonus }
    }

    /// The Credit Pouches of `chests` daily Chaos Chests, each rolled once (module docs): an
    /// ad-hoc claim of one each, its text `text`; none when the content lacks the item.
    fn chaos_pouches(&self, chests: usize, text: &str) -> Vec<AdHoc> {
        let pouch = self
            .catalog
            .as_deref()
            .and_then(|catalog| catalog.chaos_pouch());
        let Some((item, chance)) = pouch.filter(|(_, chance)| *chance > 0) else {
            return Vec::new();
        };
        if self.registry.content().items.get(item).is_none() {
            debug!(item, "no Chaos Factor pouch in the content; none given");
            return Vec::new();
        }
        let seed = crate::admin::roll_seed();
        let rolls = 0..u64::try_from(chests).unwrap_or(0);
        let hits = rolls.filter(|n| splitmix64(seed ^ n) % 100 < u64::from(chance));
        let pouch = AdHoc {
            items: vec![(item.to_owned(), 1)],
            text: text.to_owned(),
        };
        hits.map(|_| pouch.clone()).collect()
    }

    /// `session`'s player's Chaos Factor and today's rewards at `wall`, Unix ms.
    fn chaos_status(&self, session: SessionId, wall: i64) -> Option<ChaosStatus> {
        let record = self.members.get(&session)?.chaos_factor;
        let shown = self.chaos_factor_shown(session);
        let factor = shown.base + shown.bonus;
        let earned = record.earned_on(day_of(wall));
        Some(ChaosStatus {
            factor,
            earned,
            left: (factor - earned).max(0),
        })
    }

    /// `/chaosfactor`'s answer for `account`'s player here: `$ChaosFactorFormat` with its factor,
    /// the rewards earned today and those left; `None` when it is not here.
    pub(crate) fn chaos_factor_line(&self, account: AccountId) -> Option<RawMessage> {
        let session = self.session_of_account(account)?;
        let wall = self.registry.wall_ms(Instant::now());
        let status = self.chaos_status(session, wall)?;
        let args = [status.factor, status.earned, status.left].map(|n| n.to_string());
        Some(protocol::keyed_world_line(CHAOS_FACTOR_FORMAT, &args))
    }

    /// Pays the Chaos Factor of each player whose dungeon `events` tell cleared (module docs).
    pub(super) fn chaos_factor_rewards(&mut self, store: &mut Store, events: &[Outgoing]) {
        for outgoing in events {
            let WorldEvent::DungeonCompleted { player } = outgoing.event else {
                continue;
            };
            let own = self.members.get(&outgoing.to);
            if own.is_some_and(|member| member.entity == player) {
                self.chaos_factor_reward(store, outgoing.to);
            }
        }
    }

    /// One dungeon's reward to `session`'s player while today's count is below its factor: the
    /// claims, the count kept with them, then the notice (module docs).
    fn chaos_factor_reward(&mut self, store: &mut Store, session: SessionId) {
        let wall = self.registry.wall_ms(Instant::now());
        let Some(status) = self.chaos_status(session, wall) else {
            return;
        };
        if status.left == 0 {
            return;
        }
        let left = status.left - 1;
        let (key, text) = if left == 0 { LAST_REWARD } else { REWARD };
        if self.registry.content().claims.get(key).is_none() {
            debug!(key, "no Chaos Factor claim in the content; nothing given");
            return;
        }
        let (_, patron_times) = self.patron_chaos_factor(session);
        let event_times = if self.bonus_on(Bonus::ChaosFactor) {
            2
        } else {
            1
        };
        let times = usize::try_from(patron_times * event_times).unwrap_or(1);
        let keys = vec![key.to_owned(); times];
        let pouches = self.chaos_pouches(times, text);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let after = ChaosRecord {
            day: day_of(wall),
            earned: status.earned + 1,
            ..member.chaos_factor
        };
        let kept = serde_json::to_value(after).unwrap_or_default();
        let marks = [(CHAOS_FACTOR_KEY, &kept)];
        let reward = Reward {
            keys: &keys,
            claiming: Claiming::Items,
            text: None,
            adjust: None,
            extra: &[],
            adhoc: &pouches,
        };
        let gave = match self.give_claim_with(store, account, reward, &marks) {
            Ok(gave) => gave,
            Err(error) => {
                warn!(?error, "a Chaos Factor reward was not given");
                return;
            }
        };
        if let Some(member) = self.members.get_mut(&session) {
            member.chaos_factor = after;
        }
        let notice = u32::try_from(left).unwrap_or(u32::MAX);
        let mut frame = vec![protocol::chaos_factor_notice(notice)];
        frame.extend(gave.update);
        frame.extend(gave.added.map(|added| protocol::delta_update(own, &added)));
        self.deliver_doubled(session, frame, gave.doubled.into_iter().collect());
    }

    /// `session`'s player uses `item`, a Chaos Coin it holds: taken, its base one more in the same
    /// commit, then told (module docs); nothing for an item it does not hold or no coin.
    pub(crate) fn use_chaos_coin(&mut self, store: &mut Store, session: SessionId, item: i64) {
        let content = Arc::clone(self.registry.content());
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.usable(EntityId(id)));
        let Some((kind, at, slot)) = held else {
            debug!(session = %session, "a Chaos Coin's use of an item the player does not hold");
            return;
        };
        let def = content.items.get(&slot.item.prefab);
        if !def.is_some_and(|def| def.components.contains(&CHAOS_COIN_COMPONENT)) {
            debug!(prefab = %slot.item.prefab, "a Chaos Coin's use of no coin");
            return;
        }
        let (Some(member), Some(before)) = (
            self.members.get(&session),
            self.player_profile(store, session),
        ) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let after = ChaosRecord {
            coins: member.chaos_factor.coins + 1,
            ..member.chaos_factor
        };
        let kept = serde_json::to_value(after).unwrap_or_default();
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let extras = [(CHAOS_FACTOR_KEY, &kept)];
            let stored = store
                .profile()
                .set_extras_with_items(account, &extras, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        let taken =
            (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit);
        let change = match taken {
            Ok((change, ())) => change,
            Err(error) => {
                debug!(session = %session, %error, "a Chaos Coin not taken");
                return;
            }
        };
        if let Some(member) = self.members.get_mut(&session) {
            member.chaos_factor = after;
        }
        let used = protocol::chaos_coin_consumed(entity.0, kind.index(), item);
        self.deliver_frame(session, vec![used], Delivery::Reliable);
        if let Some(shown) = self.player_profile(store, session) {
            self.send_changes(session, &before, &self.own_ids(entity), &shown);
        }
        let factor = self.chaos_factor_shown(session);
        let factor = [(factor.base + factor.bonus).to_string()];
        let line = protocol::keyed_world_line(protocol::CHAOS_COIN_USED, &factor);
        self.deliver_frame(session, vec![line], Delivery::Reliable);
        self.route(change.events, None);
    }

    /// The Chaos Chest's featured table as the live week names it (module docs of
    /// `crate::world::content::live_events`): its item while the week is a Chaos Crafter item's,
    /// the file's own (the Mega-Core) otherwise.
    pub(super) fn follow_chaos_week(&mut self, wall: i64) {
        let content = Arc::clone(self.registry.content());
        let week = (self.live_events.as_deref()).and_then(|events| events.at(wall).chaos_week());
        let (week, collectable) = week.unzip();
        let item = collectable.flatten();
        let item = item.and_then(|collectable| featured_item(&content.items, &collectable));
        debug!(?week, ?item, "the Chaos Chest's week");
        self.registry
            .set_featured(item.map(|item| (FEATURED_TABLE.to_owned(), item)));
    }
}

/// The table of the Chaos Chest's "Current Item of the Week" (data/lootboxes.yaml).
const FEATURED_TABLE: &str = "chaos_featured_current";

/// The item a featured week's `collectable` comes as: the one that unlocks it, a tradable one
/// first (ours: a Chaos Chest's goods trade).
fn featured_item(
    items: &libretrv_content::tables::ItemCatalog,
    collectable: &str,
) -> Option<String> {
    let unlocks = |def: &&libretrv_content::tables::ItemDef| {
        def.unlocks
            .iter()
            .any(|unlock| unlock.key.eq_ignore_ascii_case(collectable))
    };
    let mut found: Vec<_> = items.items.iter().filter(unlocks).collect();
    found.sort_by_key(|def| (!def.tradable, def.path.len(), def.path.clone()));
    found.first().map(|def| def.path.clone())
}
