//! The mobs of an adventure world's open ground (docs/worlds-plan.md steps W12 and W13b): each
//! map column gets its residents once, when it is first made for the world, and keeps them while
//! the world is loaded. The owner's rule of 2026-10-27, which replaced W12's density around each
//! player.
//!
//! - **Population.** A map column ([`crate::columns::COLUMN_EDGE`] blocks square) is populated the
//!   first time it lies in a living player's stream circle ([`crate::stream::within_reach`], the
//!   world's stream radius or [`crate::stream::STREAM_RADIUS`]): the moment troved streams it, or
//!   would. Its residents ([`populate`]) are drawn from the world's seed and the column alone, so
//!   the same world holds the same mobs in the same places whatever the order players come: a
//!   [`GROUP_SHARE`] of its land columns hold a group of one to [`GROUP_MAX`] of the biome's mobs
//!   ([`kinds`]) on the ground's top, never on water, in a cave's mouth, in a dungeon or within
//!   [`SPAWN_CLEAR`] of the world's spawn. The caves hold none (the owner's rule of 2026-10-27).
//! - **No repopulation.** A populated column stays populated; a mob killed is gone for good,
//!   across troved's restarts too: the store keeps the killed residents' homes (trove-store's
//!   `dead_residents`, written with the block edits and at shutdown), and a column populated
//!   again after a restart, the same residents by the rule above, has them dead. Which columns
//!   are populated is not stored: it follows from the seed. A `world reset` brings the dead back
//!   (the world's fresh state, the owner's rule of 2026-10-27), and a `world regen` makes a new
//!   world and discards the dead, so its columns populate anew. A wounded resident's health is not kept: a
//!   resident wakes whole (ours, the owner's choice of 2026-10-27).
//! - **Awake and asleep.** A resident is a mob of the world ([`crate::mobs`]) only while a living
//!   player is within [`WAKE_RADIUS`] of its home: it is born then, and goes back to sleep at its
//!   home ([`crate::WorldEvent::MobRemoved`], not a death) once no living player has been within
//!   [`SLEEP_RADIUS`] for [`SLEEP_AFTER`]. A sleeping resident wakes again as itself, so the
//!   world's far mobs cost nothing and the rule holds: what leaves is what comes back. At most
//!   [`AWAKE_CAP`] are awake, within [`crate::mobs::MAX_WORLD_MOBS`].
//!
//! The official worlds (counts of six adventure connections of three goldens, OBSERVED): spawner
//! entities (kind 0x50 with the server's component 0x8C naming the mob, docs/research/
//! s7-spawn-and-chat.md section 2.3) stood one cell above the ground's top in 2 to 6 % of the
//! columns (14 % in a candy world), one or two to a column, with about one mob each, and as many
//! mobs again lived away from any spawner (their source UNKNOWN). Mobs lived on the server out of
//! view: the client was shown them at 76 to 100 blocks and they left its view at about 90, the
//! same mob coming back later; new ones were born 48 to 64 blocks from the player; no spawner
//! bore a second mob within the sessions, so no respawn time shows. The client holds none of the
//! spawner's rules: the exe's metadata of "a component that spawns prefabs" names the prefab, the
//! spawn type, the rank and what the spawn inherits, and no count or respawn time (FACT, the help
//! texts at `0x14113a650` on). troved's columns keep residents in place of spawners, at the
//! official density; the kinds per biome are ours.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::columns::COLUMN_EDGE;
use crate::events::EntityId;
use crate::worlds::Biome;

/// How often the players are looked at (ours).
pub const SPAWN_CHECK: Duration = Duration::from_secs(2);

/// The share of a world's land columns that hold a group of mobs. Ours, from the official worlds:
/// spawners stood in 2 to 6 % of their columns, one or two to a column, and about as many mobs
/// again lived away from any spawner, about 0.08 to 0.12 mobs a column in all (OBSERVED, six
/// adventure connections of three goldens, worlds-plan W13b).
pub const GROUP_SHARE: f32 = 0.06;

/// The most mobs of one group (OBSERVED: one or two spawners to a column, one mob to a spawner).
pub const GROUP_MAX: u32 = 2;

/// A sleeping resident wakes when a living player comes this near its home on the ground plane,
/// in blocks (OBSERVED: the official worlds' new mobs were born 48 to 64 blocks from the player,
/// median 54 to 57).
pub const WAKE_RADIUS: f32 = 56.0;

/// An awake resident with no living player this near on the ground plane goes back to sleep
/// after [`SLEEP_AFTER`], in blocks (OBSERVED: the official server took a living mob out of view
/// at a median 80 to 93 blocks, and kept it: the same mob came back into view later).
pub const SLEEP_RADIUS: f32 = 88.0;

/// See [`SLEEP_RADIUS`] (ours).
pub const SLEEP_AFTER: Duration = Duration::from_secs(15);

/// The most residents awake in one world (ours), within [`crate::mobs::MAX_WORLD_MOBS`].
pub const AWAKE_CAP: usize = 40;

/// No mob lives this near the world's spawn point on the ground plane, in blocks (ours:
/// [`crate::mobs::AGGRO_RADIUS`] and a margin, so that a player who arrives or respawns there
/// is out of a mob's aggro; the owner's rule of 2026-10-27).
pub const SPAWN_CLEAR: f32 = 20.0;

/// How many spots a group's mob tries in its column before it is left out (ours).
pub const SPOT_TRIES: usize = 6;

/// The kinds of mob of `biome`, names of troved's mob table (ours: prefabs of the install whose
/// names fit the biome; the highlands' are S1's Medieval Highlands mobs, OBSERVED). The sea has
/// none.
#[must_use]
pub const fn kinds(biome: Biome) -> &'static [&'static str] {
    match biome {
        Biome::Highlands => &["spider", "mushroom", "fae", "skeleton"],
        Biome::Peaceful => &["ladybug", "mushroom", "bee"],
        Biome::Undead => &["skeleton", "skeleton_knight", "skeleton_noble"],
        Biome::Fae => &["wildfae", "wildfae_fighter", "fae_spider"],
        Biome::Frontier => &["scarab", "spider"],
        Biome::Tundra => &["frostfae", "icebeetle", "tundra_bee"],
        Biome::Candy => &["candy_beetle", "candy_bee"],
        Biome::Dragon => &["lava_skeleton", "firebug"],
        Biome::Radiant => &["radiant_fae", "crystal_spider"],
        Biome::Dino => &["trog", "jade_beetle"],
        Biome::Giantlands => &["viking_skeleton", "trog"],
        Biome::Sea => &[],
    }
}

/// Every kind [`kinds`] names.
#[must_use]
pub fn all_kinds() -> std::collections::BTreeSet<&'static str> {
    Biome::ALL
        .into_iter()
        .flat_map(|biome| kinds(biome).iter().copied())
        .collect()
}

/// One resident of a column: where it lives and what it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Resident {
    /// Its kind, a name of troved's mob table.
    pub kind: &'static str,
    /// Its home: the block it stands in, on the ground's top.
    pub home: [i32; 3],
    /// Which way it faces when it wakes, in radians.
    pub yaw: f32,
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
}

/// What [`populate`] needs to know of the world's ground.
pub trait Ground {
    /// The block a mob of the open ground stands in at the block column `(x, z)`, if it may
    /// stand there (dry open ground out of the caves' mouths and the dungeons).
    fn floor(&self, x: i32, z: i32) -> Option<i32>;
    /// The biome at the block column `(x, z)`.
    fn biome(&self, x: i32, z: i32) -> Biome;
}

/// The residents of the column at `origin` of the world whose seed is `seed` (module docs):
/// the kinds `known` keeps of the biome where each stands, none within [`SPAWN_CLEAR`] of
/// `spawn` on the ground plane. The same for the same world and column, every time.
#[must_use]
pub fn populate(
    seed: u64,
    origin: [i32; 2],
    ground: &dyn Ground,
    spawn: [f32; 3],
    known: &dyn Fn(&str) -> bool,
) -> Vec<Resident> {
    let mut draws = Draws::of_column(seed, origin);
    if draws.unit() >= GROUP_SHARE {
        return Vec::new();
    }
    // The group's count, then where it gathers: a spot of the column with room around it.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let count = 1 + ((draws.unit() * GROUP_MAX as f32) as u32).min(GROUP_MAX - 1);
    let edge = COLUMN_EDGE;
    let mut residents = Vec::new();
    for _ in 0..count {
        let spot = (0..SPOT_TRIES).find_map(|_| {
            let x = origin[0] + draws.below(edge);
            let z = origin[1] + draws.below(edge);
            let y = ground.floor(x, z)?;
            #[allow(clippy::cast_precision_loss)]
            let away = (x as f32 + 0.5 - spawn[0]).hypot(z as f32 + 0.5 - spawn[2]);
            let free = !residents
                .iter()
                .any(|other: &Resident| other.home[0] == x && other.home[2] == z);
            (away >= SPAWN_CLEAR && free).then_some([x, y, z])
        });
        let Some(home) = spot else {
            continue;
        };
        let choices: Vec<&'static str> = kinds(ground.biome(home[0], home[2]))
            .iter()
            .copied()
            .filter(|kind| known(kind))
            .collect();
        if choices.is_empty() {
            continue;
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let kind = choices[((draws.unit() * choices.len() as f32) as usize).min(choices.len() - 1)];
        let yaw = draws.unit() * std::f32::consts::TAU - std::f32::consts::PI;
        residents.push(Resident { kind, home, yaw });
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
    /// player has been within [`SLEEP_RADIUS`].
    pub(crate) awake: BTreeMap<EntityId, ([i32; 2], usize, Option<Instant>)>,
    /// The homes of every resident killed, the stored ones (trove-store's `dead_residents`)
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
            if *state == State::Dead {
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
    #[allow(clippy::cast_precision_loss)]
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The next draw in `0..n`, for `n` of at least 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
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
        fn floor(&self, x: i32, _z: i32) -> Option<i32> {
            (x >= 0).then_some(11)
        }
        fn biome(&self, x: i32, _z: i32) -> Biome {
            if x >= 0 { Biome::Highlands } else { Biome::Sea }
        }
    }

    const FAR: [f32; 3] = [-10_000.0, 0.0, -10_000.0];

    #[test]
    fn every_land_biome_has_mobs_and_the_sea_none() {
        for biome in Biome::ALL {
            assert_eq!(kinds(biome).is_empty(), biome == Biome::Sea, "{biome:?}");
        }
        assert!(all_kinds().contains("spider"));
    }

    #[test]
    fn a_column_s_residents_are_the_same_every_time_and_stand_in_it() {
        let all = |_: &str| true;
        let mut groups = 0;
        let mut mobs = 0;
        let columns = 2000;
        for i in 0..columns {
            let origin = [i % 50 * 16, i / 50 * 16];
            let residents = populate(7, origin, &Flat, FAR, &all);
            assert_eq!(residents, populate(7, origin, &Flat, FAR, &all));
            assert!(residents.len() <= GROUP_MAX as usize);
            for resident in &residents {
                assert!((origin[0]..origin[0] + 16).contains(&resident.home[0]));
                assert!((origin[1]..origin[1] + 16).contains(&resident.home[2]));
                assert_eq!(resident.home[1], 11);
                assert!(kinds(Biome::Highlands).contains(&resident.kind));
            }
            groups += usize::from(!residents.is_empty());
            mobs += residents.len();
        }
        // About the share of columns, about two a group.
        #[allow(clippy::cast_precision_loss)]
        let share = groups as f32 / columns as f32;
        assert!((share - GROUP_SHARE).abs() < 0.04, "{share}");
        assert!(
            mobs > groups && mobs < groups * GROUP_MAX as usize,
            "{mobs} {groups}"
        );
        // Another world, other residents.
        let differ = (0..200).any(|i| {
            let origin = [i * 16, 0];
            populate(7, origin, &Flat, FAR, &all) != populate(8, origin, &Flat, FAR, &all)
        });
        assert!(differ);
    }

    #[test]
    fn none_live_at_sea_near_the_spawn_or_of_an_unknown_kind() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        for i in 0..400 {
            let at_sea = [-16 - i * 16, 0];
            assert!(populate(3, at_sea, &Flat, FAR, &all).is_empty());
            let land = [i % 20 * 16, i / 20 * 16];
            assert!(populate(3, land, &Flat, FAR, &none).is_empty());
            // The spawn in the column's middle clears it all.
            #[allow(clippy::cast_precision_loss)]
            let spawn = [land[0] as f32 + 8.0, 11.0, land[1] as f32 + 8.0];
            assert!(populate(3, land, &Flat, spawn, &all).is_empty());
        }
    }
}
