//! A cave's visits (G1): its data (data/geode/world.yaml), where a player arrives, what the cave
//! keeps of each leave, and the exits.
//!
//! A cave is *fresh* to the player it was made for: the first to join it, nobody having left it
//! yet. That player stands on `arrival.fresh` facing yaw 0; every later one on one of
//! `arrival.joined`, facing a yaw of its own (OBSERVED; the pick ours, of the cave's seed and the
//! session). A leave keeps the account's world in [`super::Cave::left_last`]; a death's exit asks
//! the world host for the way back to the geode hub (`DelveEvent::Transfer` to no world, which
//! trvd's host sends a cave's player through to the geode hub).

use std::collections::BTreeMap;
use std::time::Instant;

use serde::Deserialize;

use crate::delves::events::DelveEvent;
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::geom::{Position, Rotation};
use crate::instance::Instance;

use super::events::{CaveEvent, CaveExit};

/// data/geode/world.yaml (G1): the cave worlds' wire, entry, placement and exits.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldData {
    /// The file's sources.
    pub src: String,
    /// The world's numbers on the wire.
    pub wire: Wire,
    /// WORLD_DATA f15 and the respawn rule's point.
    pub respawn_point: [i32; 3],
    /// Where players arrive.
    pub arrival: Arrival,
    /// The scenario, WORLD_DATA f8.
    pub scenario: Scenario,
    /// The world definition's own fields.
    pub world_data: Definition,
    /// The three caves, by letter.
    pub caves: BTreeMap<char, CaveRow>,
    /// The zone's fields every cave shares.
    pub zone: Zone,
    /// The geode hub's services a cave replaces.
    pub services: Services,
    /// CommunityLeaderboardService's 0x804 in a made cave.
    pub leaderboard: Leaderboard,
    /// Pell, the first spawn.
    pub pell: Pell,
    /// Which cave world a player goes to.
    pub placement: Placement,
    /// The hub's own 0x2F0 at a cave portal's begin.
    pub hub_settle: HubSettle,
    /// The way in.
    pub transfer: Transfer,
    /// The ways out.
    pub exits: Exits,
    /// The map data.
    pub map: MapData,
}

/// The world's numbers on the wire.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    /// The world type, `NM_WORLD_INFO` f4 and `WORLD_TRANSFER` f3/f4.
    pub world_type: i64,
    /// `NM_WORLD_INFO` f5 and f7.
    pub info: Info,
    /// `WORLD_TRANSFER` f1 and f2 between the geode hub and a cave.
    pub transfer: TransferFields,
}

/// `NM_WORLD_INFO` f5 and f7.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Info {
    /// f5.
    pub f5: i32,
    /// f7.
    pub f7: u32,
}

/// `WORLD_TRANSFER` f1 and f2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferFields {
    /// f1.
    pub f1: i32,
    /// f2.
    pub f2: i32,
}

/// Where players arrive.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrival {
    /// The player the cave was made for.
    pub fresh: Point,
    /// Every later player: one of these, facing a yaw of its own.
    pub joined: Vec<[f32; 3]>,
}

/// A point and a yaw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    /// Where.
    pub at: [f32; 3],
    /// The yaw, radians.
    pub yaw: f32,
}

/// The scenario, WORLD_DATA f8.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// f0.
    pub name: String,
    /// f1, the world's loot tables in order.
    pub loot: Vec<String>,
    /// f3.
    pub f3: bool,
    /// f5.
    pub hex: [f32; 2],
    /// The respawn service's own name: scenario f6's path end and respawn_controller's.
    pub respawn: String,
    /// f7.
    pub f7: [f32; 2],
    /// f9.
    pub f9: i64,
    /// f12.
    pub f12: f32,
    /// f22.
    pub f22: i64,
    /// f23.
    pub f23: bool,
    /// f24, the cave's tiers.
    pub tiers: Vec<String>,
    /// f26.
    pub f26: [f32; 2],
    /// f27.
    pub f27: [f32; 2],
}

/// The world definition's own fields.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// f1.
    pub f1: i64,
    /// f13.
    pub f13: bool,
    /// f14, the zone level.
    pub f14: i64,
    /// f25.
    pub f25: i64,
    /// f28, the empty rating record.
    pub record: Record,
}

/// WORLD_DATA f28 of a cave: the rating record, empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// f0.
    pub f0: f32,
    /// f2.
    pub f2: i64,
    /// f4.
    pub f4: f32,
    /// f5.
    pub f5: i64,
    /// f6.
    pub f6: i64,
    /// f7.
    pub f7: i64,
    /// f8.
    pub f8: i64,
    /// f9.
    pub f9: i64,
    /// f10.
    pub f10: i64,
}

/// One cave's own strings.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaveRow {
    /// Its portal key: `WORLD_TRANSFER` f6 in, and its worlds' names' stem.
    pub key: String,
    /// The geode hub's portal entity that leads to it.
    pub portal: u64,
    /// The display key: scenario f19, zone f0 and f7.
    pub title: String,
    /// Zone f1.
    pub biome: String,
    /// Zone f5.
    pub music: String,
    /// Zone f6.
    pub lighting: String,
    /// Zone f9, the fixed layer first.
    pub layers: Vec<String>,
    /// Zone f15.
    pub fx: String,
    /// Zone f24.
    pub adventure: String,
    /// Pell's z in it.
    pub pell_z: f32,
}

/// The zone's fields every cave shares.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    /// f10.
    pub loot: Vec<String>,
    /// f3.
    pub f3: [i64; 2],
    /// f4.
    pub f4: i64,
    /// f11.
    pub colour: u32,
    /// f13.
    pub sprite: i64,
    /// f14.
    pub on_map: bool,
    /// f18.
    pub clouds: String,
    /// f19.
    pub f19: i64,
    /// f22.
    pub f22: i64,
}

/// The geode hub's services a cave replaces.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Services {
    /// respawn_controller's 0x18E f0.
    pub respawn_rule: i64,
    /// The service whose 0x29C is a cleared map.
    pub linked_portals: String,
    /// The service whose 0xAC is a cleared bigmap.
    pub portals: String,
}

/// CommunityLeaderboardService's 0x804 in a made cave.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaderboard {
    /// The service's entity.
    pub entity: u64,
    /// When the fill begins, world seconds.
    pub fill_at_world_s: f64,
    /// The ranks' steps after the reset, ms.
    pub ranks_after_ms: [u64; 2],
    /// The open step after the ranks, ms.
    pub open_after_ms: [u64; 2],
}

/// Pell, the first spawn.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pell {
    /// Its prefab.
    pub prefab: String,
    /// Its entity.
    pub id: u64,
    /// Its spawn's cell.
    pub cell: [i32; 3],
    /// Its x and y.
    pub at: [f32; 2],
    /// Its y once settled, as the joined entry shows it.
    pub settled_y: f32,
}

/// Which cave world a player goes to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    /// A cave takes joiners this long after its making, seconds.
    pub join_window_s: u64,
    /// Never the cave the account left last.
    pub skip_last_left: bool,
    /// The most players a cave takes.
    pub players: usize,
    /// The own 0x2F0 f0's length.
    pub list_len: usize,
}

/// The hub's own 0x2F0 at a cave portal's begin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubSettle {
    /// f1 f2's stamp after the begin, ms.
    pub stamp_after_ms: [u64; 2],
    /// Its send after the begin, ms.
    pub send_after_ms: [u64; 2],
}

/// The way in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    /// `WORLD_TRANSFER` after the begin, ms.
    pub after_ms: [u64; 2],
    /// A made cave's 0x2F0 f1 f2 before its entry frame, seconds.
    pub touch_before_s: [f64; 2],
}

/// The ways out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exits {
    /// `WORLD_TRANSFER` after the death frame, ms.
    pub death_ms: [u64; 2],
}

/// The map data.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapData {
    /// The manifest's cells, the spiral's first.
    pub manifest_cells: usize,
}

impl WorldData {
    /// The built-in file's.
    #[must_use]
    pub fn builtin() -> &'static Self {
        &super::data::GeodeData::builtin().world
    }

    /// Cave `letter`'s row.
    #[must_use]
    pub fn cave(&self, letter: char) -> Option<&CaveRow> {
        self.caves.get(&letter)
    }

    /// The cave the geode hub's portal entity `portal` leads to.
    #[must_use]
    pub fn cave_of_portal(&self, portal: u64) -> Option<char> {
        (self.caves.iter()).find_map(|(&letter, row)| (row.portal == portal).then_some(letter))
    }
}

/// A value of `span` drawn by `roll`, evenly between its ends.
#[must_use]
pub fn within(span: [u64; 2], roll: u64) -> u64 {
    let [low, high] = span;
    low + roll % high.saturating_sub(low).saturating_add(1)
}

/// splitmix64 of `seed`: the arrival's pick and yaw.
fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Whether the cave of `instance` is fresh to the player who just joined it: nobody left it yet and
/// nobody else is in it.
#[must_use]
pub fn fresh(instance: &Instance) -> bool {
    instance
        .geode()
        .is_some_and(|cave| cave.left_last.is_empty() && instance.player_count() <= 1)
}

/// `session`'s player joined at `now`: where it stands (module docs) and its `Entered`.
pub fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    let data = WorldData::builtin();
    let fresh = fresh(instance);
    let Some(seed) = instance.geode().map(|cave| cave.seed) else {
        return Vec::new();
    };
    let roll = mix(seed ^ session.0.rotate_left(32) ^ instance.player_count() as u64);
    let (at, yaw) = match data.arrival.joined.as_slice() {
        points if !fresh && !points.is_empty() => {
            let at = points[(roll % points.len() as u64) as usize];
            let turn = (mix(roll) >> 11) as f64 / (1u64 << 53) as f64;
            (at, (turn * std::f64::consts::TAU) as f32)
        }
        _ => (data.arrival.fresh.at, data.arrival.fresh.yaw),
    };
    if let Some(player) = instance.player_mut(session) {
        player.position = Position::new(at[0], at[1], at[2]);
        player.rotation = Rotation::new(yaw, 0.0);
    }
    if let Some(cave) = instance.geode_mut() {
        let letter = cave.letter;
        cave.tell(session, CaveEvent::Entered { letter, fresh });
    }
    Vec::new()
}

/// `session`'s player leaves at `now`: the cave keeps the world its account left.
pub fn left(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    let world = instance.world().id;
    let Some(account) = instance.player(session).map(|player| player.account) else {
        return Vec::new();
    };
    if let Some(cave) = instance.geode_mut() {
        cave.left_last.insert(account, world);
    }
    Vec::new()
}

/// `session`'s player leaves the cave by `exit` at `now` (G2a's death, G1's exits): its `Left`,
/// and for a death the way back to the geode hub, which the world host sends 124-142 ms on.
pub fn cave_exit(
    instance: &mut Instance,
    session: SessionId,
    exit: CaveExit,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = now;
    let Some(cave) = instance.geode_mut() else {
        return Vec::new();
    };
    cave.tell(session, CaveEvent::Left { exit });
    match exit {
        CaveExit::Death => vec![Outgoing::new(
            session,
            WorldEvent::Delve(DelveEvent::Transfer { to: None }),
        )],
        CaveExit::Recall | CaveExit::Portal | CaveExit::Disconnect => Vec::new(),
    }
}
