//! The event calendar in a world host (`crate::world::content::Calendar`). What it has on is
//! brought up to date at each 11:00 UTC (the tick, [`WorldHost::follow_calendar`]). It sets
//! the registry's bonuses (Double Ore, Double Piñata, the free listing fee) and the event
//! item cleanup. A joining player gets the season's, the events', the visits', the day's and
//! the featured biome's effects. These are the install's prefabs, which the content reads for
//! the calendar ([`crate::world::tables::of_install`]). The players online get them anew when
//! the day's turn changes them. An Elite or higher adventure world made while an invasion is
//! on runs it. An Uber world made while none is on runs the standard one, its Shadow Giant
//! ([`WorldHost::invade`]).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_store::WorldId;
use libretrv_world::invasions::Invasion;
use libretrv_world::inventory::Expired;
use libretrv_world::worlds::TierWorld;
use libretrv_world::{Bonuses, SessionId};
use tracing::{debug, info};

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::Bonus;

const DAY_MS: i64 = 86_400_000;

/// The Shadow Tower's keys' cleanup, which the restored tower keeps out.
const TOWER_KEYS_CLEANUP: &str = "post_delve_shadow_key_cleanup";

impl WorldHost {
    /// What the calendar has on, brought up to `now` when its day ended (or the clock went back):
    /// the registry's bonuses and its event item cleanup with it.
    pub(crate) fn follow_calendar(&mut self, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let until = self.today.until;
        if wall < until && wall >= until - DAY_MS {
            return;
        }
        let worn = std::mem::take(&mut self.today.effects);
        self.today = self.calendar.today(wall);
        if self.today.effects != worn {
            self.renew_calendar_effects(now);
        }
        let since = *self.calendar_since.get_or_insert(wall);
        let on = |bonus| self.today.bonuses.contains(&bonus);
        self.registry.set_bonuses(Bonuses {
            double_ore: on(Bonus::DoubleOre),
            every_day: on(Bonus::BonusWeek),
            double_pinata: on(Bonus::DoublePinata),
            free_listing: on(Bonus::FreeListing),
            bonus_xp: on(Bonus::BonusXp),
        });
        self.registry.set_holiday_loot(self.today.loot.clone());
        let expired = self.expired_items(wall, since);
        self.registry.set_expired(Arc::new(expired));
        self.follow_chaos_week(wall);
        debug!(
            bonuses = ?self.today.bonuses,
            events = ?self.today.events,
            visits = ?self.today.visits,
            invasion = ?self.today.invasion,
            "the calendar's day"
        );
    }

    /// Whether the calendar or the config has `bonus` on now.
    pub(crate) fn bonus_on(&self, bonus: Bonus) -> bool {
        self.today.bonuses.contains(&bonus)
    }

    /// What the cleanup takes at `wall`, the host following the calendar since `since` (module
    /// docs).
    fn expired_items(&self, wall: i64, since: i64) -> Expired {
        let Some(schedule) = self
            .live_events
            .as_deref()
            .filter(|_| self.calendar.is_on())
        else {
            return Expired::default();
        };
        let events = schedule.at(wall);
        let towered = self.tower.is_some();
        let lists = events.expiring().iter();
        let lists = lists.filter(|(id, at, _)| {
            (since..=wall).contains(at) && !(towered && id.eq_ignore_ascii_case(TOWER_KEYS_CLEANUP))
        });
        let prefabs: BTreeSet<String> = lists
            .flat_map(|(_, _, prefabs)| prefabs.iter().cloned())
            .collect();
        Expired {
            prefabs,
            events: events.ended(),
        }
    }

    /// Puts the calendar's effects on `session`'s joining player (the season's, the events', the
    /// day's and the featured biome's), for its world.
    pub(super) fn calendar_effects(
        &mut self,
        session: SessionId,
        now: Instant,
    ) -> Vec<super::Direct> {
        let effects = self.today.effects.clone();
        if effects.is_empty() {
            return Vec::new();
        }
        let put = self.registry.put_on_calendar(session, &effects, now);
        self.route(put, Some(session))
    }

    /// Puts the calendar's effects on every player in a world at `now`, those it no longer lists
    /// taken off ([`libretrv_world::Registry::put_on_calendar`]). This runs at the day's turn
    /// when they changed, so that a visit's or a season's start and end reach the players
    /// online.
    fn renew_calendar_effects(&mut self, now: Instant) {
        let effects = self.today.effects.clone();
        let sessions: Vec<SessionId> = self.members.keys().copied().collect();
        let mut put = Vec::new();
        for session in sessions {
            put.extend(self.registry.put_on_calendar(session, &effects, now));
        }
        if !put.is_empty() {
            self.route_joined(put);
        }
    }

    /// The invasions of the Elite and higher adventure worlds here (`libretrv_world::invasions`).
    /// A world's is decided at its first tick after its making: the calendar's event's then, else
    /// the standard one, as its entry showed it (`crate::world::adventure_entry`). Then it runs,
    /// each warning told to the world.
    pub(super) fn invade(&mut self, now: Instant) {
        let Some(service) = self.invasion_service else {
            return;
        };
        let worlds: Vec<(WorldId, Option<i64>, Option<u8>)> = (self.registry.instances())
            .map(|instance| {
                let world = instance.world();
                let tier = TierWorld::of_row(world).filter(|_| !world.kind.is_club());
                let level = tier.and_then(|tier| crate::world::invaded_level(&tier));
                (world.id, world.seed, level)
            })
            .collect();
        let made: HashSet<(WorldId, Option<i64>)> = worlds
            .iter()
            .map(|(world, seed, _)| (*world, *seed))
            .collect();
        self.invasions_decided.retain(|key| made.contains(key));
        for (world, seed, level) in worlds {
            if self.invasions_held.contains(&world) {
                continue;
            }
            if self.invasions_decided.insert((world, seed)) {
                let invasion = level.and_then(|level| self.invasion_now(level));
                if let Some(invasion) = invasion {
                    info!(%world, every = ?invasion.every, "an invasion runs in the world");
                }
                self.registry.set_invasion(world, invasion, now);
            }
            if !self.registry.invaded(world) {
                continue;
            }
            let tick = self.registry.tick_invasion(world, now);
            self.route(tick.events, None);
            if tick.warned.is_empty() {
                continue;
            }
            let frame: Vec<_> = (tick.warned.iter())
                .map(|&point| protocol::will_spawn_invader(service, point))
                .collect();
            let players: Vec<SessionId> = (self.registry.instance(world))
                .map(|instance| instance.players().map(|(session, _)| session).collect())
                .unwrap_or_default();
            for player in players {
                self.deliver_frame(player, frame.clone(), Delivery::Reliable);
            }
        }
    }

    /// Keeps invasions out of `world` from now on, its invaders gone at once, or lets them in again,
    /// decided anew as at its making: a load test (`crate::world::bench`) would bring one for each of
    /// its players.
    pub(crate) fn hold_invasions(&mut self, world: WorldId, hold: bool) {
        if !hold {
            self.invasions_held.remove(&world);
            self.invasions_decided
                .retain(|(decided, _)| *decided != world);
        } else if self.invasions_held.insert(world) {
            let gone = self.registry.call_off_invasion(world, Instant::now());
            self.route(gone, None);
        }
    }

    /// The invasion of a world of zone level `level` made now (the calendar's event's, else the
    /// standard one), its invader of the data's roster.
    fn invasion_now(&self, level: u8) -> Option<Invasion> {
        let (name, every) = self.calendar.invader(&self.today, level)?;
        let kind = self.registry.content().data.find(name)?;
        Some(Invasion {
            kind,
            every: std::time::Duration::from_secs_f64(every),
        })
    }
}

#[cfg(test)]
impl WorldHost {
    /// The host's calendar from now on, its day worked out anew at the next tick or join.
    pub(crate) fn set_calendar(&mut self, calendar: Arc<crate::world::content::Calendar>) {
        self.calendar = calendar;
        self.today = crate::world::content::Today::default();
    }
}
