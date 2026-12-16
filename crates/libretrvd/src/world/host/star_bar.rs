//! A player's Star Bar: the stars its quests give it each game
//! day, from 11:00 UTC by the registry's wall clock, kept in its profile's `extra`
//! ([`STAR_BAR_KEY`]) and cached on its member from the join. A quest's end gives each player it
//! credits (`libretrv_world::WorldEvent::QuestCompleted`) data/rewards.yaml's stars for the role
//! of the chest it left, in its `QuestRewardsGranted` frame, not at the chest's break (OBSERVED:
//! a lair +6, a room +2, a large dungeon's boss +10, 36 of 36 ends, water/gap-2-9 §2), up to a
//! group's daily cap where its row has one, none once the day's fills are done; a delve tier's
//! end gives its own. Each 50 stars fill it, paying its tier, the day's last data/rewards.yaml's
//! `star_bar` credits instead (the owner's 50, a Patron's `patron_times` that, twice in a Double
//! Star Bar week), in the commit that keeps the bar, with no receipt: the Claims window lists only
//! install claims and items, and no install claim gives 50 credits (FACT, 103-475's 22 claim
//! files: those of credits give 100). The HUD's next reward, 0x148 f5, names an install claim,
//! whose amount and icon the client reads from its own files (INFERRED, `FUN_14058b3d0` looks it
//! up in the claims' registry; `FUN_1403655b0`), so before the last fill the HUD still shows that
//! tier's own reward (cubits, a piñata and a Diamond Dragonite), not the credits. The same cap
//! holds the charge the chest gives the tome on the bar (the `tomes` module), with nothing past
//! it. A gain alone is written (`Profiles::set_extras`, the tome bars with it) and told in
//! one own update of 0x148 and 0x66, nothing else (OBSERVED: an update at every gain, none
//! without). A day that ends while its player is in a world starts anew at the tick, told and
//! not written (ours). On the day the shop's older daily claim paid, the bar has done one fill,
//! so tier 1 is not paid twice.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::StarBarTiers;
use libretrv_entity::Delta;
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::SessionId;
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::worlds::Biome;
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::claims::Gave;
use super::tomes::{OnBar, TOMES_KEY, TomeFill};
use super::wallet::GiveError;
use super::{Delivery, WorldHost, wallet};
use crate::protocol::{self, LoginDays, STAR_BAR_FILLS, STAR_BAR_GOAL, StarBarShown, Tomes};
use crate::world::content::{Bonus, Claiming, Cost, Product, RewardsData};

/// A dungeon chest broken, for the rewards of play: who broke it, its role, where it stood and
/// its dungeon's biome ([`libretrv_world::WorldEvent::ChestBroken`]).
pub(super) type BrokenChest = (SessionId, ChestRole, [f32; 3], Option<Biome>);

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's Star Bar.
pub(super) const STAR_BAR_KEY: &str = "star_bar";

/// The key under which the shop's older daily claim kept the end of the day it paid, read only
/// for that day.
const DAILY_CLAIM_PAID_KEY: &str = "daily_claim";

/// The ledger's product of the credits the day's last fill pays (ours).
const LAST_FILL_PRODUCT: &str = "star_bar_last_fill";

/// A player's Star Bar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StarBar {
    /// When its game day ends, Unix ms.
    pub(crate) day_ends: i64,
    pub(crate) stars: u32,
    /// The fills done today.
    pub(crate) fills: u32,
    /// What each cap group's chests gave today, by group.
    #[serde(flatten)]
    used: BTreeMap<String, Used>,
}

/// What a cap group's chests gave today.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Used {
    stars: u32,
    #[serde(default)]
    charge: u32,
}

impl StarBar {
    /// This bar on the day that ends at `ends`: an empty one once its own day has ended, and one
    /// fill done on the day the older daily claim `paid`.
    fn on(self, ends: i64, paid: Option<i64>) -> Self {
        let mut bar = if self.day_ends == ends {
            self
        } else {
            Self {
                day_ends: ends,
                ..Self::default()
            }
        };
        if paid == Some(ends) {
            bar.fills = bar.fills.max(1);
        }
        bar
    }

    /// The stars of a chest of `role` added, as `data` gives them (module docs); returns the
    /// charge it gives the tome on the bar, none unless it `takes` it, counted against the same cap.
    fn gain(&mut self, role: ChestRole, data: &RewardsData, takes: bool) -> u32 {
        let Some(row) = data.chests.get(&role) else {
            return 0;
        };
        let stars = if self.fills >= STAR_BAR_FILLS {
            0
        } else {
            row.stars
        };
        let mut gain = Used {
            stars,
            charge: if takes { row.charge } else { 0 },
        };
        if let Some(group) = &row.group {
            let cap = data.caps.get(group);
            let used = self.used.get(group).copied().unwrap_or_default();
            let stars_left = cap.map_or(0, |cap| cap.stars.saturating_sub(used.stars));
            let charge_left = cap.map_or(0, |cap| cap.charge.saturating_sub(used.charge));
            let past_cap = cap.map_or(0, |cap| cap.after);
            gain.stars = gain
                .stars
                .min(if stars_left > 0 { stars_left } else { past_cap });
            gain.charge = gain.charge.min(charge_left);
            if gain != Used::default() {
                let used = Used {
                    stars: used.stars + gain.stars,
                    charge: used.charge + gain.charge,
                };
                self.used.insert(group.clone(), used);
            }
        }
        self.stars += gain.stars;
        gain.charge
    }

    /// The claim of this bar's next fill, a `patron`'s own, and the bar after it, once its stars
    /// reach the goal and fills remain (FACT, `FUN_14082a860`: the goal's stars go, all of them
    /// with the last fill).
    fn filled(&self, tiers: &StarBarTiers, patron: bool) -> Option<(String, Self)> {
        if self.stars < STAR_BAR_GOAL || self.fills >= STAR_BAR_FILLS {
            return None;
        }
        let (claim, patrons) = tiers.tiers.get(usize::try_from(self.fills).ok()?)?;
        let fills = self.fills + 1;
        let stars = if fills == STAR_BAR_FILLS {
            0
        } else {
            self.stars - STAR_BAR_GOAL
        };
        let bar = Self {
            stars,
            fills,
            ..self.clone()
        };
        Some((if patron { patrons } else { claim }.clone(), bar))
    }
}

/// What a chest gave a player: its Star Bar and tome bars after it, and the fills of its tome
/// and its auto-use item.
struct Gained {
    bar: StarBar,
    tomes: Option<Tomes>,
    fills: Vec<TomeFill>,
}

/// What an admin's `daily.set` sets.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DailySet {
    pub(crate) stars: Option<u32>,
    pub(crate) fills: Option<u32>,
    /// Whether the day starts anew first.
    pub(crate) new_day: bool,
    /// Its New Player day ([`WorldHost::set_login_day`]).
    pub(crate) login_day: Option<u32>,
}

impl WorldHost {
    /// When the game day now ends, by the registry's wall clock.
    pub(super) fn star_day(&self) -> Option<i64> {
        let now = self.registry.wall_ms(Instant::now());
        libretrv_world::crafting::next_reset(wallet::DAILY, now)
    }

    /// `account`'s Star Bar for its player entering a world, on today; `None`, its chests then
    /// giving it nothing, when the stored one does not read.
    pub(super) fn star_bar_at_join(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> Option<StarBar> {
        let paid = self.read_extra(store, account, DAILY_CLAIM_PAID_KEY);
        let bar: Option<StarBar> = self.read_extra(store, account, STAR_BAR_KEY);
        if bar.is_none() {
            warn!("a player's Star Bar did not read; its chests give it no stars");
        }
        Some(match self.star_day() {
            Some(ends) => bar?.on(ends, paid),
            None => bar?,
        })
    }

    /// What `session`'s player's Star Bar shows; `None` when it did not read.
    pub(super) fn star_bar_shown(&self, session: SessionId) -> Option<StarBarShown> {
        let member = self.members.get(&session)?;
        Some(self.shown(member.star_bar.as_ref()?, member.patron.is_some()))
    }

    fn shown(&self, bar: &StarBar, patron: bool) -> StarBarShown {
        let tiers = &self.registry.content().star_bar;
        let fills = usize::try_from(bar.fills).unwrap_or(usize::MAX);
        StarBarShown {
            stars: bar.stars,
            next: tiers.next(fills, patron).map(str::to_owned),
            fills: bar.fills,
            doubled: self.bonus_on(Bonus::DoubleStarBar),
        }
    }

    /// The quest chests broken, each `(breaker, role, where it stood, biome)`, counted for
    /// everyone each credits; their quests paid their stars at their end
    /// ([`WorldHost::quest_reward`]).
    pub(super) fn chest_rewards(&mut self, chests: &[BrokenChest]) {
        for &(by, role, at, _) in chests {
            for session in self.registry.chest_credited(by, at) {
                self.count_chest(session, role);
            }
        }
    }

    /// The rewards of a delve tier's end (`ChestRole::DelveTier`, `super::delves::records`):
    /// counted, then paid as a quest's end ([`WorldHost::quest_reward`]).
    pub(super) fn chest_reward(&mut self, store: &mut Store, session: SessionId, role: ChestRole) {
        self.count_chest(session, role);
        self.quest_reward(store, session, role);
    }

    /// The rewards of a quest that ended for `session`'s player leaving a chest of `role` (module
    /// docs): its stars and their fills, its tome charge and the hidden claims that now fit.
    pub(super) fn quest_reward(&mut self, store: &mut Store, session: SessionId, role: ChestRole) {
        let Some(ends) = self.star_day() else {
            return;
        };
        let week = self.tome_week();
        let data = RewardsData::builtin();
        let bars = [self.tome_on_bar(session), self.auto_use_worn(session)];
        let Some(member) = self.members.get(&session) else {
            return;
        };
        // A bar that did not read gives nothing; a full one fills, if it did not, and so
        // does a full tome or auto-use item.
        let gained = member.star_bar.as_ref().and_then(|before| {
            let mut after = before.clone().on(ends, None);
            let tomes = member.tomes.clone().map(|tomes| tomes.on(week));
            let takes = |bar: &OnBar| tomes.as_ref().is_some_and(|t| bar.takes_charge(t));
            let charge = after.gain(role, data, bars.iter().flatten().any(takes));
            let (charged, fills) = tome_gain(&bars, tomes, charge);
            let full = after.stars >= STAR_BAR_GOAL && after.fills < STAR_BAR_FILLS;
            let changed = after != *before || charged != member.tomes;
            (changed || full || !fills.is_empty()).then_some(Gained {
                bar: after,
                tomes: charged,
                fills,
            })
        });
        let charges = data.chests.get(&role).is_some_and(|row| row.charge > 0);
        let [tome, _] = &bars;
        let nag = charges && tome.as_ref().is_some_and(|tome| tome.asleep);
        if gained.is_some() || member.hidden || nag {
            self.reward_chest(store, session, gained, nag);
        }
    }

    /// `session`'s player's chest: its Star Bar and tome
    /// bars `gained`, each fill it reaches paid ([`WorldHost::give_claim`]), then its hidden
    /// claims, told in one frame; a fill refused but for room commits nothing.
    fn reward_chest(
        &mut self,
        store: &mut Store,
        session: SessionId,
        gained: Option<Gained>,
        nag: bool,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let (patron, hidden) = (member.patron.is_some(), member.hidden);
        let (mut frame, mut goods, mut claims, mut parked) = (vec![], vec![], vec![], false);
        let mut tome_fills = 0;
        let mut doubled = Vec::new();
        let (mut bar, mut tomes) = (None, None);
        if let Some(Gained {
            bar: mut gained,
            tomes: mut charged,
            fills,
        }) = gained
        {
            let content = Arc::clone(self.registry.content());
            let tiers = &content.star_bar;
            let mut kept = false;
            // The tome bars ride a fill as its marks too.
            let charged_mark = charged.as_ref().map(serde_json::to_value);
            let charged_mark = charged_mark.and_then(Result::ok);
            while let Some((key, filled)) = gained.filled(tiers, patron) {
                let mark = serde_json::to_value(&filled).unwrap_or_default();
                let mut marks = vec![(STAR_BAR_KEY, &mark)];
                marks.extend(charged_mark.as_ref().map(|mark| (TOMES_KEY, mark)));
                // A Double Star Bar week pays the fill's claim twice (FACT "DOUBLE STAR BAR";
                // ours, two receipts), the last fill's credits twice.
                let twice = self.bonus_on(Bonus::DoubleStarBar);
                let last = filled.fills == STAR_BAR_FILLS;
                let credits =
                    last.then(|| RewardsData::builtin().star_bar.last_fill(patron, twice));
                let gave = match credits.flatten() {
                    Some(credits) => self.pay_credits(store, account, credits, &marks),
                    None => {
                        let keys = if twice {
                            vec![key.clone(), key]
                        } else {
                            vec![key]
                        };
                        self.give_claim(store, account, &keys, Claiming::Items, &marks)
                    }
                };
                let Ok(gave) = gave else {
                    break;
                };
                frame.push(protocol::star_bar_filled(own));
                // Nothing to tell: its claim may wait hidden.
                parked |= gave.update.is_none() && gave.added.is_none();
                goods.extend(gave.update);
                claims.extend(gave.added);
                doubled.extend(gave.doubled);
                (gained, kept) = (filled, true);
            }
            for fill in fills {
                let mark = serde_json::to_value(&gained).unwrap_or_default();
                let tomes_mark = serde_json::to_value(&fill.after).unwrap_or_default();
                let marks = [(STAR_BAR_KEY, &mark), (TOMES_KEY, &tomes_mark)];
                let gave = match fill.used_up {
                    Some(item) => self.use_up(store, session, &fill.claim, item, &marks),
                    None => {
                        let keys = [fill.claim];
                        let gave = self.give_claim(store, account, &keys, Claiming::Items, &marks);
                        gave.map(|gave| (gave, Vec::new()))
                    }
                };
                // A fill after a refused one waits too: its state holds the first's.
                let Ok((gave, used)) = gave else {
                    break;
                };
                frame.push(protocol::tome_filled(own, fill.used_up.is_some()));
                tome_fills += 1;
                parked |= gave.update.is_none() && gave.added.is_none();
                goods.extend(gave.update.into_iter().chain(used));
                claims.extend(gave.added);
                doubled.extend(gave.doubled);
                (charged, kept) = (Some(fill.after), true);
            }
            let stored = if kept {
                true
            } else {
                store_rewards(store, account, &gained, charged.as_ref())
                    .inspect_err(
                        |error| warn!(%error, "a player's Star Bar and tome bars not stored"),
                    )
                    .is_ok()
            };
            (bar, tomes) = (stored.then_some(gained), charged.filter(|_| stored));
        }
        if nag {
            frame.push(protocol::tome_nag(own));
        }
        if hidden {
            let (paid, more, left) = self.pay_hidden(store, account);
            goods.extend(paid);
            doubled.extend(more);
            parked |= left;
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.hidden = parked;
        }
        frame.extend(goods);
        frame.extend(self.doubled_counts(session, &doubled));
        let charged = tomes.and_then(|tomes| self.keep_tomes(session, tomes));
        let deltas: Vec<_> = charged.into_iter().chain(claims).collect();
        match bar {
            Some(bar) => self.tell_star_bar(session, bar, false, frame, &deltas),
            None if !frame.is_empty() => self.deliver_frame(session, frame, Delivery::Reliable),
            None => {}
        }
        self.end_doubled(session, doubled);
        // Each fill moves the `tomelevel` objectives (`golden_thread`).
        for _ in 0..tome_fills {
            self.adventure_event(session, &libretrv_world::adventures::Event::TomeCharged);
        }
    }

    /// Pays `account` `credits` of play, the day's last fill's, with `marks` in their commit
    /// (module docs).
    fn pay_credits(
        &mut self,
        store: &mut Store,
        account: AccountId,
        credits: u32,
        marks: &[(&str, &serde_json::Value)],
    ) -> Result<Gave, GiveError> {
        let product = Product {
            id: LAST_FILL_PRODUCT.to_owned(),
            gives_credits: credits,
            ..Product::default()
        };
        let given = self.grant_inner(store, account, &product, Cost::Claim, marks, &[])?;
        Ok(Gave {
            update: given.update,
            added: None,
            doubled: given.doubled,
        })
    }

    /// Keeps `bar` as `session`'s player's and tells its client, after `frame`, what changed, or
    /// every field when `whole`, with the deltas `more` (0x66's and 0x2E8's).
    fn tell_star_bar(
        &mut self,
        session: SessionId,
        bar: StarBar,
        whole: bool,
        mut frame: Vec<RawMessage>,
        more: &[Delta],
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let patron = member.patron.is_some();
        let before = member.star_bar.as_ref().filter(|_| !whole);
        let before = before.map(|before| self.shown(before, patron));
        let (after, entity) = (self.shown(&bar, patron), member.entity.0);
        if let Some(member) = self.members.get_mut(&session) {
            member.star_bar = Some(bar);
        }
        match protocol::star_bar_update(entity, before.as_ref(), &after, more) {
            Ok(update) => frame.extend(update),
            Err(error) => warn!(%error, "a Star Bar could not be told"),
        }
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Tells `session`'s player the next reward its Star Bar shows now that its Patron began or
    /// ended, `patron` now: 0x148 f5, the other tier's key.
    pub(super) fn tell_star_bar_patron(&mut self, session: SessionId, patron: bool) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let Some(bar) = member.star_bar.as_ref() else {
            return;
        };
        let (before, after) = (self.shown(bar, !patron), self.shown(bar, patron));
        let update = protocol::star_bar_update(member.entity.0, Some(&before), &after, &[]);
        match update {
            Ok(Some(update)) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Ok(None) => {}
            Err(error) => warn!(%error, "a Star Bar could not be told"),
        }
    }

    /// The Star Bars of the players in a world whose day ended, each started anew and told whole
    /// (module docs).
    pub(super) fn new_star_days(&mut self, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let Some(ends) = libretrv_world::crafting::next_reset(wallet::DAILY, wall) else {
            return;
        };
        let ended = self.members.iter().filter_map(|(session, member)| {
            let bar = member
                .star_bar
                .as_ref()
                .filter(|bar| bar.day_ends <= wall)?;
            Some((*session, bar.clone().on(ends, None)))
        });
        for (session, bar) in ended.collect::<Vec<_>>() {
            self.tell_star_bar(session, bar, true, Vec::new(), &[]);
        }
    }

    /// An admin's `daily.set` of `account`'s Star Bar and New Player day:
    /// `set` applied to them on today, stored and told to its player in a world, under one audit
    /// row; with nothing to set, only read. Returns them, and whether its player is in a world.
    pub(crate) fn set_daily(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        set: DailySet,
    ) -> Result<(StarBar, LoginDays, bool), StoreError> {
        let session = self.session_of_account(account);
        let bar = match session.and_then(|session| self.members.get(&session)) {
            Some(member) => member.star_bar.clone().unwrap_or_default(),
            None => self.stored_extra(store, account, STAR_BAR_KEY),
        };
        let paid = self.read_extra(store, account, DAILY_CLAIM_PAID_KEY);
        let bar = if set.new_day { StarBar::default() } else { bar };
        let mut bar = bar.on(self.star_day().unwrap_or_default(), paid);
        bar.stars = set.stars.unwrap_or(bar.stars);
        bar.fills = set.fills.unwrap_or(bar.fills);
        let bar_set = set.stars.is_some() || set.fills.is_some() || set.new_day;
        if bar_set {
            store_rewards(store, account, &bar, None)?;
            if let Some(session) = session {
                self.tell_star_bar(session, bar.clone(), false, Vec::new(), &[]);
            }
        }
        // A day refused after the bar was stored still audits the bar.
        let days = self.set_login_day(store, account, set.login_day);
        if bar_set || (set.login_day.is_some() && days.is_ok()) {
            super::progress::audit_progress(store, actor, "daily.set", account, "");
        }
        Ok((bar, days?, session.is_some()))
    }
}

/// `tomes` with a chest's `charge` added to each of `bars`, the tome on their bar and the auto-use
/// item, that takes it, and the fills it brings them to, the tome's first, each from the tome bars
/// the one before it left.
fn tome_gain(
    bars: &[Option<OnBar>; 2],
    tomes: Option<Tomes>,
    charge: u32,
) -> (Option<Tomes>, Vec<TomeFill>) {
    let Some(mut tomes) = tomes else {
        return (None, Vec::new());
    };
    for bar in bars.iter().flatten() {
        if bar.takes_charge(&tomes) {
            bar.add(&mut tomes, charge);
        }
    }
    let mut fills: Vec<TomeFill> = Vec::new();
    for bar in bars.iter().flatten() {
        let last = fills.last().map_or(&tomes, |fill| &fill.after);
        fills.extend(bar.filled(last));
    }
    (Some(tomes), fills)
}

/// Writes `bar` and `tomes` as `account`'s, its profile's `profile_meta` row alone.
fn store_rewards(
    store: &mut Store,
    account: AccountId,
    bar: &StarBar,
    tomes: Option<&Tomes>,
) -> Result<(), StoreError> {
    let bar = serde_json::to_value(bar).unwrap_or_default();
    let tomes = tomes.map(|tomes| serde_json::to_value(tomes).unwrap_or_default());
    let mut extras = vec![(STAR_BAR_KEY, &bar)];
    extras.extend(tomes.iter().map(|tomes| (TOMES_KEY, tomes)));
    store.profile().set_extras(account, &extras)
}
