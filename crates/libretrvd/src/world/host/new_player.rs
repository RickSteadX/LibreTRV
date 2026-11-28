//! A player's New Player Rewards: its days of the install's
//! `newplayer` schedule, kept in its profile's `extra` ([`NEW_PLAYER_KEY`]), cached on its member
//! from the join and shown in its own 0x350 ([`protocol::LoginDays`]), by the shared code's rules
//! (FACT). At the join, as the component starts, and at `RefreshDailyRewards` the next day unlocks
//! once a game day began, at 11:00 UTC, since the last unlock or claim and every day unlocked was
//! claimed. At `NotifyOpenedUI`, which the window sends once it shows, every day unlocked is
//! claimed, and for a Patron the last day's Patron claim, through [`WorldHost::give_claim`] with
//! the days as its mark. Every account gets the seven days once. A schedule the
//! install lacks, or one that does not run, leaves 0x350 at the client's defaults: no window.

use std::time::Instant;

use libretrv_content::tables::LoginSchedule;
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, Store, StoreError, WorldId, WorldKind};
use libretrv_world::{SessionId, new_start};
use tracing::warn;

use super::{Delivery, WorldHost, wallet};
use crate::protocol::{self, LoginDays};
use crate::world::content::Claiming;

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's New Player Rewards.
pub(super) const NEW_PLAYER_KEY: &str = "new_player";

const DAY_MS: i64 = 24 * 3_600_000;

impl WorldHost {
    /// The schedule, when the install holds one that runs.
    fn new_player_schedule(&self) -> Option<LoginSchedule> {
        let schedule = self.registry.content().new_player.as_ref();
        schedule.filter(|schedule| schedule.enabled).cloned()
    }

    /// `days` of `schedule` refreshed at the registry's wall clock: whether a day unlocked.
    fn refresh_login(&self, days: &mut LoginDays, schedule: &LoginSchedule) -> bool {
        let now = self.registry.wall_ms(Instant::now());
        let next = libretrv_world::crafting::next_reset(wallet::DAILY, now);
        let began = next.map_or(i64::MIN, |next| next - DAY_MS);
        days.refresh(schedule.days.len(), began, now)
    }

    /// `account`'s days for its player entering `world`, a day unlocked and stored if one is due;
    /// `None`, its window then shut, when the schedule does not run or the stored days do not read.
    pub(super) fn new_player_at_join(
        &self,
        store: &mut Store,
        account: AccountId,
        world: WorldId,
    ) -> Option<LoginDays> {
        let schedule = self.new_player_schedule()?;
        let days: Option<LoginDays> = self.read_extra(store, account, NEW_PLAYER_KEY);
        if days.is_none() {
            warn!("a player's New Player Rewards did not read; its window stays shut");
        }
        let stored = days?;
        let mut days = stored;
        if self.rewards_wait(store, account, world, &days) {
            return Some(days);
        }
        if self.refresh_login(&mut days, &schedule) {
            let value = serde_json::to_value(days).unwrap_or_default();
            let set = store
                .profile()
                .set_extras(account, &[(NEW_PLAYER_KEY, &value)]);
            if let Err(error) = set {
                warn!(%error, "a player's New Player day not stored");
                return Some(stored);
            }
        }
        Some(days)
    }

    /// Whether `account`'s `days`, in `world`, wait for its first hub entry: an account on the
    /// new-account start ([`new_start`]) begins them there, not in the tutorial or a world it
    /// was sent to first (OBSERVED: day 1 unlocked at the new account's first hub entry, the
    /// tutorial's entry not started).
    fn rewards_wait(
        &self,
        store: &mut Store,
        account: AccountId,
        world: WorldId,
        days: &LoginDays,
    ) -> bool {
        if *days != LoginDays::default() {
            return false;
        }
        let kind = store
            .worlds()
            .get(world)
            .ok()
            .flatten()
            .map(|world| world.kind);
        kind != Some(WorldKind::Hub) && new_start::is_new_start(store, account).unwrap_or_default()
    }

    /// `session`'s player's `RefreshDailyRewards`, or its `NotifyOpenedUI` when `opened` (module
    /// docs), told in one own frame: the goods' update, then 0x350 and the claims added. A claim
    /// refused but for room commits nothing, and the days wait for the next ask.
    pub(crate) fn login_rewards(&mut self, store: &mut Store, session: SessionId, opened: bool) {
        let Some(schedule) = self.new_player_schedule() else {
            return;
        };
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let Some(before) = member.new_player else {
            return;
        };
        let (account, patron) = (member.account, member.patron.is_some());
        let world = self.registry.world_of(session);
        if world.is_some_and(|world| self.rewards_wait(store, account, world, &before)) {
            return;
        }
        let mut days = before;
        self.refresh_login(&mut days, &schedule);
        let mut keys = Vec::new();
        if opened {
            let now = self.registry.wall_ms(Instant::now());
            let (claimed, extra) = days.open(patron, now);
            let claimed = claimed.into_iter().filter_map(|day| schedule.days.get(day));
            keys.extend(claimed.cloned());
            keys.extend(extra.and_then(|day| schedule.patron.get(day)).cloned());
        }
        if days == before {
            return;
        }
        let mark = serde_json::to_value(days).unwrap_or_default();
        let marks = [(NEW_PLAYER_KEY, &mark)];
        let (goods, added, doubled) = if keys.is_empty() {
            if let Err(error) = store.profile().set_extras(account, &marks) {
                warn!(%error, "a player's New Player days not stored");
                return;
            }
            (None, None, None)
        } else {
            let Ok(gave) = self.give_claim(store, account, &keys, Claiming::Items, &marks) else {
                return;
            };
            // Nothing to tell: its claim waits hidden for the next chest.
            if let Some(member) = self.members.get_mut(&session) {
                member.hidden |= gave.update.is_none() && gave.added.is_none();
            }
            (gave.update, gave.added, gave.doubled)
        };
        let mut frame: Vec<_> = goods.into_iter().collect();
        frame.extend(self.keep_login_days(session, days, &schedule, added.as_slice()));
        self.deliver_doubled(session, frame, doubled.into_iter().collect());
    }

    /// Keeps `days` as `session`'s player's: its own update of 0x350, then the deltas `more`.
    fn keep_login_days(
        &mut self,
        session: SessionId,
        days: LoginDays,
        schedule: &LoginSchedule,
        more: &[libretrv_entity::Delta],
    ) -> Option<libretrv_codec::RawMessage> {
        let member = self.members.get_mut(&session)?;
        member.new_player = Some(days);
        let delta = protocol::login_rewards_delta(&days, schedule.id);
        let delta = delta.inspect_err(|error| warn!(%error, "a player's New Player days not told"));
        let mut update = UpdateBuilder::new();
        update.push_delta(&delta.ok()?);
        for delta in more {
            update.push_delta(delta);
        }
        Some(protocol::entity_update(member.entity.0, &[update.bytes()]))
    }

    /// An admin's `daily.set --login-day` of `account`: with `day` 1 to 7,
    /// at most the schedule's last, that day unlocked and waiting; with 0, the seven days anew.
    pub(super) fn set_login_day(
        &mut self,
        store: &mut Store,
        account: AccountId,
        day: Option<u32>,
    ) -> Result<LoginDays, StoreError> {
        let session = self.session_of_account(account);
        let days = match session.and_then(|session| self.members.get(&session)) {
            Some(member) => member.new_player.unwrap_or_default(),
            None => self.stored_extra(store, account, NEW_PLAYER_KEY),
        };
        let Some(day) = day else {
            return Ok(days);
        };
        let schedule = self.new_player_schedule();
        let last = schedule.as_ref().map(|schedule| schedule.days.len());
        let day = last.map_or(day, |last| day.min(u32::try_from(last).unwrap_or(u32::MAX)));
        let at = i64::from(day) - 1;
        let days = match day {
            0 => LoginDays::default(),
            _ => LoginDays {
                unlocked: at,
                claimed: at - 1,
                patron_claimed: days.patron_claimed.min(at - 1),
                mask: days.mask & ((1 << at.clamp(0, 31)) - 1),
                seen: at - 1,
                stamp: self.registry.wall_ms(Instant::now()),
            },
        };
        let value = serde_json::to_value(days).unwrap_or_default();
        store
            .profile()
            .set_extras(account, &[(NEW_PLAYER_KEY, &value)])?;
        let told = session.zip(schedule.as_ref());
        let told = told.and_then(|(session, schedule)| {
            self.members.get(&session)?.new_player?;
            Some((session, self.keep_login_days(session, days, schedule, &[])?))
        });
        if let Some((session, update)) = told {
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
        Ok(days)
    }
}
