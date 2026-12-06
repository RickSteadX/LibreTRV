//! The hub's critters (data/mobs.yaml `hub_critters`): the ladybugs and shrikes that wander the
//! official hub and never take a target (FACT: `npc/beetle_ladybug_noaggro` and
//! `npc/bat_shrike_noaggro`, meleeBasic with a search, 0x56 f6, of 0). OBSERVED cl and tf, the
//! winter hub of 2026-12-05: the same 7 ladybugs and 5 shrikes in both, 80 to 150 blocks from the
//! spawn. They live in the hub of the data's season: the one whose generated ground follows that
//! row of data/hub_ground.yaml ([`Instance::hub_ground`]); a hub of another terrain has none.
//!
//! Each home bears its critter at zone level 0 as an open ground's resident wakes and sleeps
//! (data/tuning.yaml `spawner`, [`crate::spawner`]): born when a living player comes within
//! `wake_radius` of its home, removed (not killed) once none has been within `sleep_radius` on the
//! ground plane for `sleep_after`. A killed one's home bears none for the data's `respawn_ms`
//! (ours). A home stands on the hub's blocks, on the first floor within [`SETTLE`] blocks of its
//! height; one with no floor there bears none.

use std::sync::Arc;
use std::time::Instant;

use libretrv_store::WorldKind;

use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::mobs::MobRole;

/// How far above or below its height a home looks for its floor, in blocks (ours).
const SETTLE: i32 = 3;

/// One home's state.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Home {
    /// No critter: one may come from then on (`None`: at once).
    Empty(Option<Instant>),
    /// Its critter, awake, and since when no living player has been near it.
    Awake(EntityId, Option<Instant>),
}

/// The critters of one hub instance, by their homes' order in the data.
#[derive(Debug, Default)]
pub(crate) struct Critters {
    homes: Vec<Home>,
}

impl Instance {
    /// The hub's critters' births, sleeps and the ends of their killed ones' waits.
    pub(crate) fn tick_critters(&mut self, now: Instant) -> Vec<Outgoing> {
        if self.kind() != WorldKind::Hub {
            return Vec::new();
        }
        let content = Arc::clone(self.content());
        let table = content.data.hub_critters();
        if self.hub_ground().is_none_or(|row| row.name != table.season) {
            return Vec::new();
        }
        let tuning = content.data.tuning().spawner;
        let max_mobs = content.data.tuning().world.max_mobs;
        if self.critters.homes.len() != table.homes.len() {
            self.critters.homes = vec![Home::Empty(None); table.homes.len()];
        }
        let near: Vec<[f32; 3]> = (self.sim.players.values())
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        let flat = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
        let away = |a: [f32; 3], b: [f32; 3]| flat(a, b).hypot(a[1] - b[1]);
        let mut events = Vec::new();
        for (index, row) in table.homes.iter().enumerate() {
            match self.critters.homes[index] {
                Home::Awake(mob, since) => {
                    let ents = &self.sim.ents;
                    let mind = ents.brain.get(&mob).filter(|_| !ents.dead(mob));
                    let Some(at) = mind.map(|mind| mind.ai.position(now)) else {
                        self.critters.homes[index] = Home::Empty(Some(now + table.respawn));
                        continue;
                    };
                    let watched = near.iter().any(|p| flat(*p, at) <= tuning.sleep_radius);
                    let since = if watched { None } else { since.or(Some(now)) };
                    let slept = since.is_some_and(|since| {
                        now.saturating_duration_since(since) >= tuning.sleep_after
                    });
                    self.critters.homes[index] = if slept {
                        self.sim.remove_mob(mob, now);
                        events.extend(self.to_all(&WorldEvent::MobRemoved { mob, position: at }));
                        Home::Empty(None)
                    } else {
                        Home::Awake(mob, since)
                    };
                }
                Home::Empty(Some(from)) if now < from => {}
                Home::Empty(_) => {
                    let woken = near.iter().any(|p| away(*p, row.at) <= tuning.wake_radius);
                    if !woken || self.sim.mobs_held(false) >= max_mobs {
                        continue;
                    }
                    let (Some(kind), Some(y)) = (content.data.find(&row.mob), self.floor(row.at))
                    else {
                        continue;
                    };
                    let seed = content.mob_seed(kind, 0, MobRole::Normal);
                    let home = [row.at[0].floor() as i32, y, row.at[2].floor() as i32];
                    let at = [row.at[0], y as f32, row.at[2]];
                    let view = self.born(&seed, at, home, 0.0, now);
                    events.extend(self.birth_told(&view, now));
                    self.critters.homes[index] = Home::Awake(view.entity, None);
                }
            }
        }
        events
    }

    /// The height a critter stands at near `at`: the first cell, from [`SETTLE`] above its height
    /// down to as far below, that is air with air above and a block under it.
    fn floor(&self, at: [f32; 3]) -> Option<i32> {
        let [x, y, z] = at.map(|v| v.floor() as i32);
        let air = |y: i32| self.block_at(BlockPos::new(x, y, z)).is_air();
        ((y - SETTLE)..=(y + SETTLE))
            .rev()
            .find(|&y| air(y) && air(y + 1) && !air(y - 1))
    }
}

#[cfg(test)]
mod tests {
    use crate::data::Data;

    /// The data's homes are the twelve seen, each a roster mob that never takes a target, in the
    /// winter hub, a row of data/hub_ground.yaml.
    #[test]
    fn the_hubs_critters_are_the_twelve_seen() {
        let data = Data::builtin();
        let season = &data.hub_critters().season;
        assert!(crate::hub_ground::HubGround::rows().contains_key(season));
        let homes = &data.hub_critters().homes;
        assert_eq!(homes.len(), 12);
        for home in homes {
            let mob = data.mob(data.find(&home.mob).unwrap());
            assert!(mob.prefab.ends_with("_noaggro"), "{}", mob.prefab);
        }
    }
}
