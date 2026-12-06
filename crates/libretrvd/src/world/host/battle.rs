//! What a PvP match pays each player still in at its end ([`Placing`]; data/minigames.yaml
//! `pvp:`'s `xp`, `placement` and `daily`), at the tick after the end:
//!
//! - Battle XP on the PvP track (`super::progress`, Battle Level): a winner the `win` source's
//!   points, twice while the calendar's `pvp_xp` holds, every other player the `loss` source's,
//!   divided by data/tuning.yaml's `mastery.slowdown` as every track's points are;
//! - its place's claim, and to the player of the first kill first blood's, paid at once (the
//!   claims are the install's auto ones): Battle Coins, which move the daily "earn Battle Coins"
//!   adventure (`itemacquired`) and which the coin Boosts double (`super::doublers`);
//! - the day's first match completed and first match won, once each a game day (from 11:00 UTC),
//!   kept under [`PVP_DAILY_KEY`] in the commit of their pay;
//! - its counters: a match played, won, and its seconds of play (`super::tally`).

use std::sync::Arc;
use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::progress::Track;
use serde::{Deserialize, Serialize};
use tracing::debug;

use super::WorldHost;
use super::pvp::Placing;
use super::tally::PvpCount;
use crate::world::content::{Bonus, Claiming};

/// The key of `profile_meta`'s `extra` under which trvd keeps the game day of a player's last
/// PvP match and whether its first completed and first won were paid then.
pub(crate) const PVP_DAILY_KEY: &str = "pvp_daily";

/// A player's PvP day ([`PVP_DAILY_KEY`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PvpDay {
    /// The game day, from 1970-01-01 11:00 UTC.
    day: i64,
    completed: bool,
    won: bool,
}

impl WorldHost {
    /// Pays `placing`'s player its match at `now` (module docs).
    pub(super) fn pay_placing(&mut self, store: &mut Store, placing: &Placing, now: Instant) {
        let Some(data) = self.pvp_data() else {
            return;
        };
        let (session, account, team) = (placing.session, placing.account, placing.team);
        self.count_pvp(session, PvpCount::Played, 1, team);
        if placing.won {
            self.count_pvp(session, PvpCount::Won, 1, team);
        }
        self.count_pvp(session, PvpCount::Seconds, placing.seconds, team);
        let content = Arc::clone(self.registry.content());
        let slowdown = content.data.tuning().mastery.slowdown;
        let (source, by) = if placing.won {
            let doubled = self.bonus_on(Bonus::PvpXp);
            (data.xp.win, if doubled { 2.0 } else { 1.0 })
        } else {
            (data.xp.loss, 1.0)
        };
        let grant = content.pvp_mastery.grant(source, 0, "", by, slowdown);
        self.earn_track(store, session, Track::Pvp, grant.as_slice());
        let placement = &data.placement;
        let mut keys = vec![match placing.place {
            0 => placement.win.clone(),
            1 => placement.second.clone(),
            _ => placement.rest.clone(),
        }];
        if placing.first_blood {
            keys.push(placement.first_blood.clone());
        }
        let today = libretrv_world::crafting::game_day(self.registry.wall_ms(now));
        let stored: PvpDay = self.stored_extra(store, account, PVP_DAILY_KEY);
        let mut day = if stored.day == today {
            stored
        } else {
            PvpDay {
                day: today,
                ..PvpDay::default()
            }
        };
        if !day.completed {
            keys.push(data.daily.complete.clone());
            day.completed = true;
        }
        if placing.won && !day.won {
            keys.push(data.daily.win.clone());
            day.won = true;
        }
        keys.retain(|key| !key.is_empty());
        if keys.is_empty() {
            return;
        }
        let mark = serde_json::to_value(day).unwrap_or_default();
        let marks = [(PVP_DAILY_KEY, &mark)];
        let gave = match self.give_claim(store, account, &keys, Claiming::Items, &marks) {
            Ok(gave) => gave,
            Err(reason) => return debug!(?reason, "a PvP match's claims not paid"),
        };
        let paid = gave.update.is_some();
        self.tell_gave(account, gave);
        // What reached the bag moves the adventures, as loot does.
        let items = keys.iter().filter_map(|key| content.claims.get(key));
        let items: Vec<(String, u32)> = items.flat_map(|claim| claim.items.clone()).collect();
        for (item, count) in items.into_iter().filter(|_| paid) {
            self.adventure_gained(session, &item, count);
        }
    }
}
