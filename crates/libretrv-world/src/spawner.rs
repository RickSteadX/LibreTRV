//! The mobs of an adventure world's open ground: each
//! map column gets its residents once, when it is first made for the world, and keeps them while
//! the world is loaded.
//!
//! A column's residents ([`populate`]) are drawn from the world's seed and the column alone, when
//! it first lies in a living player's stream circle, by the rule of its middle's biome
//! (biomes.yaml's `residents`); a killed one is gone for good, across restarts too
//! (libretrv-store's `dead_residents`), until a `world reset`, unless its rule brings it back
//! `respawn` later. A resident is a mob only while a living player is within `wake_radius` of its
//! home, and sleeps again after `sleep_after` (data/tuning.yaml's `spawner`).
//!
//! The official worlds (OBSERVED, six adventure connections of three goldens): spawner entities
//! (kind 0x50 with component 0x8C, docs/research/s7-spawn-and-chat.md section 2.3) stood in 2 to
//! 6 % of the columns (14 % in a candy world) with about one mob each, and as many mobs again lived
//! away from any spawner (their source UNKNOWN); mobs were shown at 76 to 100 blocks and born 48
//! to 64 blocks from the player. The client holds none of the spawner's rules: the exe's metadata
//! of "a component that spawns prefabs" holds no count or respawn time (FACT, the help texts at
//! `0x14113a650` on); trvd's residents keep the official density.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::columns::COLUMN_EDGE;
use crate::data::{Data, MobId};
use crate::events::EntityId;
use crate::worlds::Biome;

/// No mob lives this near the world's spawn point on the ground plane, in blocks (ours:
/// a roster mob's 0x56 f6 and a margin, so that a player who arrives or respawns there
/// is out of a mob's aggro).
pub const SPAWN_CLEAR: f32 = 20.0;

/// How many spots a group's mob tries in its column before it is left out (ours).
const SPOT_TRIES: usize = 6;

/// One resident of a column: where it lives and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Resident {
    /// Its kind, a mob of the data.
    pub kind: MobId,
    /// Its home: the block it stands in, on the ground's top.
    pub home: [i32; 3],
    /// Which way it faces when it wakes, in radians.
    pub yaw: f32,
    /// How long after its death it comes back; `None`, never.
    pub respawn: Option<Duration>,
}

/// Where a resident is (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// At home, no mob of the world.
    Asleep,
    /// The mob of the world it is.
    Awake(EntityId),
    /// Killed: gone for good.
    Dead,
    /// Killed, back asleep at home at this instant.
    Resting(Instant),
}

/// What [`populate`] needs to know of the world's ground.
pub trait Ground {
    /// The block a mob of the open ground stands in at the block column `(x, z)`, if it may
    /// stand there (dry open ground out of the caves' mouths and `clear` blocks or more from the
    /// dungeons).
    fn floor(&self, x: i32, z: i32, clear: i32) -> Option<i32>;
    /// The biome at the block column `(x, z)`.
    fn biome(&self, x: i32, z: i32) -> Biome;
}

/// The residents of the column at `origin` of the world whose seed is `seed` (module docs):
/// the kinds `known` keeps of the open ground of the biome where each stands (`data`), none
/// within [`SPAWN_CLEAR`] of `spawn` on the ground plane. The same for the same world and column,
/// every time.
#[must_use]
pub fn populate(
    seed: u64,
    origin: [i32; 2],
    ground: &dyn Ground,
    spawn: [f32; 3],
    data: &Data,
    known: &dyn Fn(MobId) -> bool,
) -> Vec<Resident> {
    let mut draws = Draws::of_column(seed, origin);
    let middle = ground.biome(origin[0] + COLUMN_EDGE / 2, origin[1] + COLUMN_EDGE / 2);
    let rule = &data.biome(middle).residents;
    if draws.unit() >= rule.share {
        return Vec::new();
    }
    // The group's count, then where it gathers: a spot of the column with room around it.
    let most = rule.most;
    let count = 1 + ((draws.unit() * most as f32) as u32).min(most - 1);
    let edge = COLUMN_EDGE;
    let mut residents = Vec::new();
    for _ in 0..count {
        let spot = (0..SPOT_TRIES).find_map(|_| {
            let x = origin[0] + draws.below(edge);
            let z = origin[1] + draws.below(edge);
            let y = ground.floor(x, z, rule.clear)?;
            let away = (x as f32 + 0.5 - spawn[0]).hypot(z as f32 + 0.5 - spawn[2]);
            let free = !residents
                .iter()
                .any(|other: &Resident| other.home[0] == x && other.home[2] == z);
            (away >= SPAWN_CLEAR && free).then_some([x, y, z])
        });
        let Some(home) = spot else {
            continue;
        };
        let choices: Vec<MobId> = data
            .biome(ground.biome(home[0], home[2]))
            .open_ground
            .iter()
            .copied()
            .filter(|kind| known(*kind))
            .collect();
        if choices.is_empty() {
            continue;
        }
        let kind = choices[((draws.unit() * choices.len() as f32) as usize).min(choices.len() - 1)];
        let yaw = draws.unit() * std::f32::consts::TAU - std::f32::consts::PI;
        let respawn = rule.respawn;
        residents.push(Resident {
            kind,
            home,
            yaw,
            respawn,
        });
    }
    residents
}

/// A world's residents (module docs): the populated columns, and which residents are awake.
#[derive(Debug, Default)]
pub(crate) struct Spawner {
    pub(crate) next_check: Option<Instant>,
    /// Every populated column, by origin, with its residents and where each is (none for a
    /// column that holds none).
    pub(crate) columns: HashMap<[i32; 2], Vec<(Resident, State)>>,
    /// The awake residents' mobs: their column, their index there, and since when no living
    /// player has been within tuning.yaml's `spawner.sleep_radius`.
    pub(crate) awake: BTreeMap<EntityId, ([i32; 2], usize, Option<Instant>)>,
    /// The homes of every resident killed, the stored ones (libretrv-store's `dead_residents`)
    /// and those since: a column populated after a restart has them dead from the start.
    pub(crate) buried: HashSet<[i32; 3]>,
    /// The homes of the residents killed since the last write ([`Spawner::unsaved`]).
    unsaved: Vec<[i32; 3]>,
}

impl Spawner {
    /// A world's spawner, with the residents killed before (by their homes).
    pub(crate) fn with_buried(buried: impl IntoIterator<Item = [i32; 3]>) -> Self {
        Self {
            buried: buried.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The column at `origin` populated with `residents`, those killed before dead.
    pub(crate) fn settle_column(&mut self, origin: [i32; 2], residents: Vec<Resident>) {
        let column = residents
            .into_iter()
            .map(|resident| {
                let state = if self.buried.contains(&resident.home) {
                    State::Dead
                } else {
                    State::Asleep
                };
                (resident, state)
            })
            .collect();
        self.columns.insert(origin, column);
    }

    /// The resident of the mob `entity`, awake, killed at `now`: dead, or resting until its
    /// respawn.
    pub(crate) fn killed(&mut self, entity: EntityId, now: Instant) {
        let column = self.awake.get(&entity);
        let slot = column.and_then(|&(origin, index, _)| self.columns.get(&origin)?.get(index));
        let state = match slot.and_then(|(resident, _)| resident.respawn) {
            Some(respawn) => State::Resting(now + respawn),
            None => State::Dead,
        };
        self.settle(entity, state);
    }

    /// The residents resting whose respawn is due by `now` are asleep at home again.
    pub(crate) fn rested(&mut self, now: Instant) {
        for (_, state) in self.columns.values_mut().flatten() {
            if matches!(*state, State::Resting(due) if due <= now) {
                *state = State::Asleep;
            }
        }
    }

    /// The resident of the mob `entity`, awake, set to `state`.
    pub(crate) fn settle(&mut self, entity: EntityId, state: State) {
        if let Some((origin, index, _)) = self.awake.remove(&entity)
            && let Some(slot) = self
                .columns
                .get_mut(&origin)
                .and_then(|column| column.get_mut(index))
        {
            slot.1 = state;
            if state == State::Dead && self.buried.insert(slot.0.home) {
                self.unsaved.push(slot.0.home);
            }
        }
    }

    /// Every resident killed lives again, asleep at home (a world's reset, which restores its
    /// fresh state); the kills not yet written are forgotten.
    pub(crate) fn revive(&mut self) {
        self.buried.clear();
        self.unsaved.clear();
        for (_, state) in self.columns.values_mut().flatten() {
            if matches!(*state, State::Dead | State::Resting(_)) {
                *state = State::Asleep;
            }
        }
    }

    /// The homes of the residents killed since the last write, for the store.
    pub(crate) fn unsaved(&self) -> &[[i32; 3]] {
        &self.unsaved
    }

    /// The first `count` of [`Spawner::unsaved`] are written.
    pub(crate) fn saved(&mut self, count: usize) {
        self.unsaved.drain(..count.min(self.unsaved.len()));
    }
}

/// The open ground of an adventure world as [`populate`] reads it.
pub struct OpenGround<'a> {
    /// The ground.
    pub ground: &'a crate::AdventureGround,
    /// The world's bounds.
    pub bounds: &'a libretrv_store::Aabb,
}

impl Ground for OpenGround<'_> {
    /// On the ground's top, above the sea, out of a cave's mouth, `clear` blocks or more from the
    /// dungeons and the spawn shrines and inside the world's bounds; in the Sky Realm on an island's grass or dirt with
    /// nothing over it.
    fn floor(&self, x: i32, z: i32, clear: i32) -> Option<i32> {
        let height = self.ground.height(x, z);
        let ground = match self.ground.sky() {
            Some(sky) => sky.land().natural_top(x, z) == Some((height, true)),
            None => height > crate::adventure::SEA_LEVEL && !self.ground.open(x, z),
        };
        (ground
            && self.ground.dungeons_covering(x, z, clear).is_empty()
            && !self.ground.near_shrine(x, z, clear)
            && self.bounds.contains(x, height + 1, z))
        .then_some(height + 1)
    }

    fn biome(&self, x: i32, z: i32) -> crate::worlds::Biome {
        self.ground
            .zone_at(x, z)
            .map_or(crate::worlds::Biome::Sea, |zone| {
                self.ground.recipe().zones[zone].biome
            })
    }
}

/// The draws of one column: splitmix64 seeded by the world's seed and the column (ours).
struct Draws(u64);

impl Draws {
    fn of_column(seed: u64, origin: [i32; 2]) -> Self {
        let [x, z] = origin.map(|v| u64::from(v.cast_unsigned()));
        Self(seed ^ x.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ z.wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next draw in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The next draw in `0..n`, for `n` of at least 1.
    fn below(&mut self, n: i32) -> i32 {
        (self.next() % u64::from(n.max(1).cast_unsigned())) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat land at 10 east of x 0, sea west of it; the biome by side.
    struct Flat;

    impl Ground for Flat {
        fn floor(&self, x: i32, _z: i32, _clear: i32) -> Option<i32> {
            (x >= 0).then_some(11)
        }
        fn biome(&self, x: i32, _z: i32) -> Biome {
            if x >= 0 { Biome::Highlands } else { Biome::Sea }
        }
    }

    const FAR: [f32; 3] = [-10_000.0, 0.0, -10_000.0];

    /// The highlands' rule, biomes.yaml's top row's.
    static RULE: std::sync::LazyLock<&crate::data::Residents> =
        std::sync::LazyLock::new(|| &Data::builtin().biome(Biome::Highlands).residents);

    #[test]
    fn a_column_s_residents_are_the_same_every_time_and_stand_in_it() {
        let all = |_: MobId| true;
        let mut groups = 0;
        let mut mobs = 0;
        let columns = 2000;
        for i in 0..columns {
            let origin = [i % 50 * 16, i / 50 * 16];
            let residents = populate(7, origin, &Flat, FAR, Data::builtin(), &all);
            assert_eq!(
                residents,
                populate(7, origin, &Flat, FAR, Data::builtin(), &all)
            );
            assert!(residents.len() <= RULE.most as usize);
            for resident in &residents {
                assert!((origin[0]..origin[0] + 16).contains(&resident.home[0]));
                assert!((origin[1]..origin[1] + 16).contains(&resident.home[2]));
                assert_eq!(resident.home[1], 11);
                let highlands = &Data::builtin().biome(Biome::Highlands).open_ground;
                assert!(highlands.contains(&resident.kind));
            }
            groups += usize::from(!residents.is_empty());
            mobs += residents.len();
        }
        // About the share of columns, about two a group.
        let share = groups as f32 / columns as f32;
        assert!((share - RULE.share).abs() < 0.04, "{share}");
        assert!(
            mobs > groups && mobs < groups * RULE.most as usize,
            "{mobs} {groups}"
        );
        // Another world, other residents.
        let differ = (0..200).any(|i| {
            let origin = [i * 16, 0];
            populate(7, origin, &Flat, FAR, Data::builtin(), &all)
                != populate(8, origin, &Flat, FAR, Data::builtin(), &all)
        });
        assert!(differ);
    }

    #[test]
    fn none_live_at_sea_near_the_spawn_or_of_an_unknown_kind() {
        let all = |_: MobId| true;
        let none = |_: MobId| false;
        for i in 0..400 {
            let at_sea = [-16 - i * 16, 0];
            assert!(populate(3, at_sea, &Flat, FAR, Data::builtin(), &all).is_empty());
            let land = [i % 20 * 16, i / 20 * 16];
            assert!(populate(3, land, &Flat, FAR, Data::builtin(), &none).is_empty());
            // The spawn in the column's middle clears it all.
            let spawn = [land[0] as f32 + 8.0, 11.0, land[1] as f32 + 8.0];
            assert!(populate(3, land, &Flat, spawn, Data::builtin(), &all).is_empty());
        }
    }
}
