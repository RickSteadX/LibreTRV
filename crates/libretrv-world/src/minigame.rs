//! The coin collection minigame's map: its coins, where its players stand, and the block entity
//! a coin's cell carries (docs/flows.md, the hourly challenge's minigames).
//!
//! A map is a POI blueprint of the dungeon archive stamped unturned ([`crate::pads::Pads::poi`]),
//! lowered where it would leave the column's top ([`fitted_offset`]).
//! A coin is a cell of block type [`COIN_KIND`] whose value says its kind ([`SMALL_COIN`],
//! [`LARGE_COIN`], [`TIME_PICKUP`]; FACT, the `prefabs/placeable/block/gameplay/pickup_coin_*`
//! prefabs), with a block entity naming its prefab and, by player entity, who took it
//! ([`coin_body`]). The client takes a coin it touches for its own player at once and sends
//! nothing (OBSERVED); the server finds the touch from its movement ([`touches`]) and tells every
//! player of the world the cell's new body, so the coin goes for its taker alone and stays for
//! the others (FACT, the block entity's reads `FUN_140557840` and `FUN_140557920`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_content::dungeon::Kit;
use libretrv_content::varint::zigzag;

use crate::columns::{COLUMN_HEIGHT, column_origin, index_in_column};
use crate::dungeons::{Layout, Placed};
use crate::events::EntityId;
use crate::geom::BlockPos;
use crate::pads::Pads;

/// The block type of a coin: 160, "Collision Target" (FACT, the client's block registrations and
/// the pickup prefabs).
pub const COIN_KIND: u16 = 160;

/// The value of a small coin, "worth 1 point" (FACT, its prefab and text).
pub const SMALL_COIN: u32 = 2;

/// The value of a large coin, "worth 5 points" (FACT).
pub const LARGE_COIN: u32 = 3;

/// The value of a time pickup (FACT; no collect map holds one, OBSERVED).
pub const TIME_PICKUP: u32 = 4;

/// The gameplay tag of a player's spawn in a minigame map (OBSERVED: the 10 kind-38 tags of 37 in
/// the FountainIsland map, where the captured game's `TeleportTo`s land).
pub const SPAWN_TAG: u8 = 37;

/// What a player's feet stand above a spawn tag's cell corner (OBSERVED, the captured
/// `TeleportTo`s).
pub const SPAWN_LIFT: [f32; 3] = [0.5, 0.25, 0.5];

/// A coin of a map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coin {
    /// Its cell in the world.
    pub cell: [i32; 3],
    /// Its value ([`SMALL_COIN`], [`LARGE_COIN`], [`TIME_PICKUP`]).
    pub value: u32,
    /// The prefab its block entity names.
    pub prefab: String,
}

/// The value of a pickup cell's data word: its low byte (FACT: the hidden variants set bits 22
/// and 23 over it).
#[must_use]
pub fn pickup_value(data: u32) -> u32 {
    data & 0xFF
}

/// Where the one-piece map `kit` stands for the offset `offset`: there when its top stays under
/// the column's top, else lowered until its top cell is the column's top (ours: the observed
/// offset is that of FountainIsland, 119 cells tall; at its height the archive's greenElevation, 202
/// tall, and Radiant Run, 210, would leave the column, so their worlds could not be made).
#[must_use]
pub fn fitted_offset(kit: &Kit, offset: [i32; 3]) -> [i32; 3] {
    let root = Placed {
        piece: 0,
        turns: 0,
        offset: [0, 0, 0],
    };
    let layout = Layout {
        placed: vec![root],
        queries: 0,
    };
    let (_, high) = layout.bounds(kit);
    let [x, y, z] = offset;
    [x, y.min(COLUMN_HEIGHT - 1 - high[1]), z]
}

/// The prefab a pickup cell's block entity `record` names: its first section's field 6.
#[must_use]
pub fn prefab_of(record: &[u8]) -> Option<String> {
    let doc = binfab::parse_sections(record);
    let prefab = doc.sections.first()?.str(6)?;
    (!prefab.is_empty()).then(|| prefab.to_owned())
}

/// The block entity of a pickup cell of `prefab` that the players of `takers` have taken, in the
/// order they did: `{s0: {6: prefab}, s1: {0: map}}`, s1 f0 a kind-6 map (FACT, the class's
/// visitor `FUN_140557a50`) keyed by each taker's entity id as a zigzag varint, its element
/// `{0: 0, 1: 0}` (OBSERVED, every coin claim of the delve capture, D6b: 76 bytes for one taker
/// of a 3-byte id; the element's two bools are those its constructor `FUN_140557250` lays out
/// after its int64, FACT, which `FUN_140557920` and `FUN_140557840` read). An empty map shows the
/// coin to everyone: 52 bytes for a small coin, the coin game's captured body (OBSERVED). The
/// delve's coins and the coin game share it.
#[must_use]
pub fn coin_body(prefab: &str, takers: &[EntityId]) -> Vec<u8> {
    let zero = |number| Field {
        number,
        value: Value::Varint(0),
    };
    let taken = |taker: &EntityId| {
        let id = zigzag(i64::try_from(taker.0).unwrap_or(i64::MAX));
        let element = Object {
            fields: vec![zero(0), zero(1)],
        };
        (id, Value::Object(element))
    };
    let s0 = Object {
        fields: vec![Field {
            number: 6,
            value: Value::Bytes(prefab.as_bytes()),
        }],
    };
    let s1 = Object {
        fields: vec![Field {
            number: 0,
            value: Value::IntMap {
                entries: takers.iter().map(taken).collect(),
                element: Element::Composite(2),
                header_extra: [0, 0],
            },
        }],
    };
    binfab::encode_sections(&[s0, s1])
}

/// The block entities the server set at cells while the world is loaded, never saved: each taken
/// coin's [`coin_body`], by map column and index in it. Every column sent after carries them
/// over the map's own records ([`crate::Instance::column`]): the client drops a column past its
/// draw distance and is sent it again when the player comes back, and a coin taken there must
/// stay gone for its taker (OBSERVED: coins never come back in a game).
#[derive(Debug, Default)]
pub(crate) struct SetBodies(HashMap<[i32; 2], BTreeMap<u32, Arc<[u8]>>>);

impl SetBodies {
    /// The body set at `pos`, if one is.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<&Arc<[u8]>> {
        let origin = column_origin(pos.x, pos.z);
        self.0.get(&origin)?.get(&index_in_column(origin, pos)?)
    }

    /// The bodies set in the column at `origin`, by index, rising.
    pub(crate) fn in_column(&self, origin: [i32; 2]) -> impl Iterator<Item = (u32, &Arc<[u8]>)> {
        let bodies = self.0.get(&origin).into_iter().flatten();
        bodies.map(|(&index, body)| (index, body))
    }

    pub(crate) fn set(&mut self, pos: BlockPos, body: Arc<[u8]>) {
        let origin = column_origin(pos.x, pos.z);
        if let Some(index) = index_in_column(origin, pos) {
            self.0.entry(origin).or_default().insert(index, body);
        }
    }

    /// Takes the body set at `pos` away, if one is.
    pub(crate) fn remove(&mut self, pos: BlockPos) {
        let origin = column_origin(pos.x, pos.z);
        let index = index_in_column(origin, pos);
        if let (Some(bodies), Some(index)) = (self.0.get_mut(&origin), index) {
            bodies.remove(&index);
            if bodies.is_empty() {
                self.0.remove(&origin);
            }
        }
    }
}

/// A pickup cell's record as a map stands it: a coin's [`coin_body`] taken by nobody, any other
/// record as the blueprint holds it.
#[must_use]
pub fn stand_record(kind: u16, record: &[u8]) -> Vec<u8> {
    match prefab_of(record).filter(|_| kind == COIN_KIND) {
        Some(prefab) => coin_body(&prefab, &[]),
        None => record.to_vec(),
    }
}

/// The coins of `pads`' first room, a minigame map, in cell order.
#[must_use]
pub fn coins(pads: &Pads) -> Vec<Coin> {
    let Some(cells) = pads.cells(0) else {
        return Vec::new();
    };
    let coin = |cell @ [x, y, z]: [i32; 3]| {
        let data = cells.at(x, y, z).flatten()?.data;
        let records = cells.records(x, z);
        let record = records.iter().find(|(at, _)| *at == y)?;
        Some(Coin {
            cell,
            value: pickup_value(data),
            prefab: prefab_of(&record.1)?,
        })
    };
    cells
        .of_kind(COIN_KIND)
        .into_iter()
        .filter_map(coin)
        .collect()
}

/// Where a player stands at the spawn tag `tag`.
#[must_use]
pub fn spawn_at(tag: [i32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|axis| tag[axis] as f32 + SPAWN_LIFT[axis])
}

/// The gameplay tags of the team spawns of a PvP map, team 0 to 3 (FACT, the
/// `pvptag_pvp_teamspawn_team0..3` prefabs; OBSERVED 16 and 17 in all but one of the archive's 127
/// `e_g_pvp_*` maps). A free-for-all spawn is [`SPAWN_TAG`] (FACT, `pvptag_pvp_ffaspawn`).
pub const TEAM_SPAWN_TAGS: [u8; 4] = [16, 17, 18, 19];

/// The rule tags of a minigame map, each allowing a conveyance kind (`Mount` 0, `Cart` 1,
/// `Wings` 2, `Boat` 3): "Placing this in a minigame map allows mounts / mag riders / wings /
/// boats to be used" (FACT, the `gametag_rule_mount|cart|wings|boat` prefabs and their texts).
pub const RIDE_RULE_TAGS: [u8; 4] = [40, 41, 42, 43];

/// The rule tag that "forces the selected class" (FACT, `gametag_rule_class`): its selection is
/// not in the tag (no archive map holds one, OBSERVED), so a match takes its class elsewhere.
pub const CLASS_RULE_TAG: u8 = 48;

/// Every conveyance kind, a bit each (bit `kind`).
pub const ALL_RIDES: u8 = 0b1111;

/// The conveyance kinds a map with the gameplay tags `tags` bars, a bit by kind: those whose rule
/// tag it lacks (INFERRED from the rule texts: a kind is allowed by its tag, so barred without it).
#[must_use]
pub fn barred_rides(tags: impl IntoIterator<Item = u8>) -> u8 {
    let allowed = tags.into_iter().fold(0, |allowed, tag| {
        let kind = RIDE_RULE_TAGS.iter().position(|&rule| rule == tag);
        kind.map_or(allowed, |kind| allowed | 1 << kind)
    });
    ALL_RIDES & !allowed
}

/// The conveyance kinds the map `pads` bars, a bit by kind ([`barred_rides`] of the rule tags
/// its first room holds): a coin map with none bars all four (WIKI: "no mounts/wings may be
/// used"; OBSERVED: the captured game set all four of the joiner's 0xA2 f6).
#[must_use]
pub fn map_barred_rides(pads: &Pads) -> u8 {
    let room = pads.rooms().first();
    let held = |tag: &u8| room.is_some_and(|room| !room.tagged(*tag).is_empty());
    barred_rides(RIDE_RULE_TAGS.into_iter().filter(held))
}

/// A PvP match's side of a player: its team and where it comes back after a death
/// ([`crate::Registry::set_side`]). Players of one team do not hurt each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    /// The team.
    pub team: i64,
    /// Its spawns, where a respawn takes it: the one farthest from where it died ([`farthest`]).
    pub spawns: Vec<[f32; 3]>,
}

/// Of `spawns`, the one farthest from `from` (ours: a respawn away from the fight); `None` for
/// none.
#[must_use]
pub fn farthest(spawns: &[[f32; 3]], from: [f32; 3]) -> Option<[f32; 3]> {
    let away = |at: &[f32; 3]| {
        (0..3)
            .map(|axis| (at[axis] - from[axis]).powi(2))
            .sum::<f32>()
    };
    spawns
        .iter()
        .copied()
        .max_by(|a, b| away(a).total_cmp(&away(b)))
}

/// How near a player's feet must come to a coin's cell to take it, in blocks.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
    /// From the cell's centre along x and along z.
    pub across: f32,
    /// Below the cell's bottom.
    pub below: f32,
    /// Above the cell's bottom.
    pub above: f32,
}

impl Reach {
    /// Whether feet at `at` touch the cell `cell`.
    #[must_use]
    pub fn holds(&self, at: [f32; 3], cell: [i32; 3]) -> bool {
        let near = |axis: usize| (at[axis] - (cell[axis] as f32 + 0.5)).abs() <= self.across;
        let up = at[1] - cell[1] as f32;
        near(0) && near(2) && (-self.below..=self.above).contains(&up)
    }
}

/// Whether feet moving from `from` to `to` touch the cell `cell` on the way: the move sampled
/// every half block (ours: a movement update may come a block or more after the last).
#[must_use]
pub fn touches(reach: &Reach, from: [f32; 3], to: [f32; 3], cell: [i32; 3]) -> bool {
    let span = (0..3)
        .map(|axis| (to[axis] - from[axis]).abs())
        .fold(0.0, f32::max);
    // At most 64 steps: a teleport's jump is no walk past the coins between.
    let steps = ((span / 0.5).ceil() as usize).clamp(1, 64);
    (0..=steps).any(|step| {
        let t = step as f32 / steps as f32;
        let at = [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * t);
        reach.holds(at, cell)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body of a coin taken by nobody is the captured map's 52 bytes, and each taker adds the
    /// captured sizes: 10 for the first (the map's element tag grows a byte), 9 for the next.
    #[test]
    fn a_coins_body_grows_by_its_takers() {
        let prefab = "placeable/block/gameplay/pickup_coin_small";
        let none = coin_body(prefab, &[]);
        assert_eq!(none.len(), 52);
        assert_eq!(prefab_of(&none).as_deref(), Some(prefab));
        let (one, two) = ([EntityId(30_001)], [EntityId(30_001), EntityId(20_002)]);
        assert_eq!(coin_body(prefab, &one).len(), 62);
        assert_eq!(coin_body(prefab, &two).len(), 71);
        let body = coin_body(prefab, &one);
        let doc = binfab::parse_sections(&body);
        let Some(Value::IntMap { entries, .. }) = doc.sections[1].get(0) else {
            panic!("s1 f0 is a kind-6 map");
        };
        // The id zigzag, its element {0: 0, 1: 0} (the delve capture's form).
        assert_eq!(entries[0].0, zigzag(30_001));
        let Value::Object(element) = &entries[0].1 else {
            panic!("an object element");
        };
        let fields: Vec<(u64, &Value)> = (element.fields.iter())
            .map(|f| (f.number, &f.value))
            .collect();
        assert_eq!(fields, [(0, &Value::Varint(0)), (1, &Value::Varint(0))]);
    }

    /// A made-up map stamped at an offset keeps its kinds with the no-item and protected bits,
    /// stands its coin with an empty takers' map and finds its spawn tag, the tag no block.
    #[test]
    fn a_map_stands_where_its_offset_puts_it() {
        use libretrv_content::blueprint::{self, Blueprint, BlueprintEntity, Colour, Voxel};
        use libretrv_content::dungeon::{KitLimits, load_poi};

        use crate::columns::{NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT};
        use crate::dungeons::FilePieces;

        let voxel = |pos, block_type, b| Voxel {
            pos,
            block_type,
            colour: Colour { r: 0, g: 0, b },
            flags: 0,
        };
        let mut voxels: Vec<Voxel> = (-2..=2)
            .flat_map(|x| (-2..=2).map(move |z| voxel([x, 0, z], 3, 9)))
            .collect();
        voxels.push(voxel([0, 1, 0], COIN_KIND, 2));
        voxels.push(voxel([1, 1, 1], 38, SPAWN_TAG));
        let prefab = "placeable/block/gameplay/pickup_coin_small";
        let s0 = binfab::Object {
            fields: vec![Field {
                number: 6,
                value: Value::Bytes(prefab.as_bytes()),
            }],
        };
        let record = binfab::encode_sections(&[s0, Object::default()]);
        let entities = vec![BlueprintEntity {
            pos: [0, 1, 0],
            data: record,
        }];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e_g_minigame_collect_zq.blueprint");
        let bytes = blueprint::encode(&Blueprint::from_voxels(voxels, entities)).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let kit = load_poi(&path, &KitLimits::DEFAULT).unwrap();
        let source = FilePieces::new(KitLimits::DEFAULT);
        let pads = Pads::poi(
            std::sync::Arc::new(kit),
            [40, 60, 40],
            &source,
            stand_record,
        )
        .unwrap();
        let floor = pads.cell(38, 60, 42);
        assert_eq!(floor.kind, 3);
        assert_eq!(floor.data, 9 | NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT);
        let coins = coins(&pads);
        let want = Coin {
            cell: [40, 61, 40],
            value: SMALL_COIN,
            prefab: prefab.to_owned(),
        };
        assert_eq!(coins, [want]);
        assert_eq!(pads.rooms()[0].tagged(SPAWN_TAG), [[41, 61, 41]]);
        assert!(!pads.cell(41, 61, 41).is_solid());
        let body = &pads.cells(0).unwrap().records(40, 40)[0].1;
        assert_eq!(body, &coin_body(prefab, &[]));
    }

    /// A map taller than the column leaves above the offset stands lower, its top at the
    /// column's top, and is stamped; a short map keeps the offset.
    #[test]
    fn a_map_too_tall_for_the_offset_stands_lower() {
        use libretrv_content::blueprint::{self, Blueprint, Colour, Voxel};
        use libretrv_content::dungeon::{KitLimits, load_poi};

        use crate::dungeons::FilePieces;

        // A map's file stays while its kit is stamped: its cells are read from it.
        let dir = tempfile::tempdir().unwrap();
        let map = |height: i32| {
            let voxels = (0..height).map(|y| Voxel {
                pos: [0, y, 0],
                block_type: 3,
                colour: Colour { r: 0, g: 0, b: 9 },
                flags: 0,
            });
            let path = dir
                .path()
                .join(format!("e_g_minigame_collect_zq{height}.blueprint"));
            let bytes = Blueprint::from_voxels(voxels, Vec::new());
            std::fs::write(&path, blueprint::encode(&bytes).unwrap()).unwrap();
            load_poi(&path, &KitLimits::DEFAULT).unwrap()
        };
        let offset = [64, 90, 64];
        // greenElevation's 202 cells.
        let tall = map(202);
        let fitted = fitted_offset(&tall, offset);
        assert_eq!(fitted, [64, 54, 64]);
        let source = FilePieces::new(KitLimits::DEFAULT);
        let stamped = |kit, at| Pads::poi(std::sync::Arc::new(kit), at, &source, stand_record);
        assert!(stamped(tall.clone(), offset).is_err());
        let pads = stamped(tall, fitted).unwrap();
        assert!(pads.cell(64, COLUMN_HEIGHT - 1, 64).is_solid());
        assert!(pads.cell(64, 54, 64).is_solid());
        // FountainIsland's 119 cells fit where they were seen.
        assert_eq!(fitted_offset(&map(119), offset), offset);
    }

    /// A map bars the rides its rule tags do not allow, and a respawn goes to the spawn farthest
    /// from the death.
    #[test]
    fn rule_tags_allow_rides_and_respawns_go_far() {
        assert_eq!(barred_rides([SPAWN_TAG, 16, 17]), ALL_RIDES);
        // greenElevation's mount and wings tags: carts and boats barred.
        assert_eq!(barred_rides([40, 42, SPAWN_TAG]), 0b1010);
        assert_eq!(barred_rides(RIDE_RULE_TAGS), 0);
        let spawns = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [3.0, 0.0, 0.0]];
        assert_eq!(farthest(&spawns, [1.0, 0.0, 0.0]), Some([10.0, 0.0, 0.0]));
        assert_eq!(farthest(&spawns, [9.0, 0.0, 0.0]), Some([0.0, 0.0, 0.0]));
        assert_eq!(farthest(&[], [9.0, 0.0, 0.0]), None);
    }

    #[test]
    fn a_run_past_a_coin_takes_it() {
        let reach = Reach {
            across: 1.0,
            below: 1.6,
            above: 1.3,
        };
        let coin = [10, 20, 30];
        assert!(reach.holds([10.5, 20.0, 30.5], coin));
        assert!(!reach.holds([12.0, 20.0, 30.5], coin));
        assert!(!reach.holds([10.5, 22.0, 30.5], coin));
        // Two updates three blocks apart, the coin between them.
        assert!(touches(&reach, [8.5, 20.0, 30.5], [12.5, 20.0, 30.5], coin));
        assert!(!touches(
            &reach,
            [8.5, 25.0, 30.5],
            [12.5, 25.0, 30.5],
            coin
        ));
    }
}
