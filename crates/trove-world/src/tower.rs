//! The Shadow Tower: six floors, one Titan each, and a floor's plan of rooms (WIKI: three
//! dungeons, then the Titan's room, the Pinnacle). data/shadow_tower.yaml holds what no install
//! file holds ([`TowerData`]); floor_sets.binfab each floor's flux, levels and world tags by
//! difficulty ([`FloorSets`]). The rooms are the owner's kits: the dungeons a pool of them, each
//! Pinnacle and the lobby a folder of pieces read rooted at one
//! ([`trove_content::dungeon::load_rooted`]). A plan's draws are ours.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use serde::Deserialize;
use trove_content::dungeon::Kit;
use trove_content::tables::{FloorLevel, FloorSets};

use crate::data::DataError;
use crate::dungeons::{Kits, Layout, PieceSource, Spot, assemble};
use crate::error::WorldError;
use crate::objects::ObjectSpec;
use crate::pads::Pads;
use crate::worldgen::mix;

/// The lobby's name in the store (ours).
pub const LOBBY_NAME: &str = "shadowtower_lobby";

/// How many seeds a plan assembles a room's kit with before it passes the kit over (ours).
pub const ROOM_DRAWS: u32 = 64;

/// A floor's difficulty, in floor_sets' order, which the data's lists follow (`as usize`).
#[allow(missing_docs)] // the client's names
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Difficulty {
    Normal,
    Hard,
    Ultra,
}

/// A floor type: the first skulls' waves, each prefab with its count.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloorType {
    pub mobs: BTreeMap<String, u8>,
    pub mini_bosses: BTreeMap<String, u8>,
}

impl FloorType {
    /// Its two waves' prefabs ([`crate::skulls`]), its mobs' then its mini bosses', each as many
    /// times as its count.
    #[must_use]
    pub fn waves(&self) -> [Vec<String>; 2] {
        [&self.mobs, &self.mini_bosses].map(|mobs| {
            let mobs = mobs.iter();
            let mobs = mobs.flat_map(|(mob, &count)| std::iter::repeat_n(mob, count.into()));
            mobs.cloned().collect()
        })
    }
}

/// A room's next portal: the closed prefab it stands as until the room's clear, and the open one.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Next {
    pub closed: String,
    pub open: String,
}

/// A kit folder without a `.dungeon` file and its root piece: a Titan's room, the lobby.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rooted {
    pub kit: String,
    pub root: String,
}

/// A floor: its floor set, its Titan, its Pinnacle, its vault's items and weekly souls by
/// difficulty, and the health percentages its Titan's phases start below.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Floor {
    pub set: String,
    pub titan: String,
    pub pinnacle: Rooted,
    pub loot: [String; 3],
    pub souls: BTreeMap<String, [u32; 3]>,
    pub phases: Vec<u8>,
}

/// data/shadow_tower.yaml, read and checked.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerData {
    pub rooms: usize,
    /// Seconds a run's world stays after its last player leaves.
    pub linger: u64,
    /// Most players in a run.
    pub party: usize,
    /// Seconds after a run opened that a player at a portal of its difficulty joins it.
    pub party_window: u64,
    /// What opening a run costs, floor_sets' count of it.
    pub flux: String,
    /// How far around its Cursed Skulls a wave's mobs stand ([`crate::skulls`]).
    pub wave_reach: i32,
    pub lobby: Rooted,
    /// The lobby's floor portals, by difficulty.
    pub portals: [String; 3],
    pub next: Next,
    /// The prefabs of the objects a room's kit places that its world leaves out.
    pub left_out: Vec<String>,
    /// By kit, the piece whose teleporter end its rooms start beside ([`crate::pads::RoomRun`]).
    pub starts: BTreeMap<String, String>,
    pub kits: Vec<String>,
    pub floor_types: Vec<FloorType>,
    pub dream_monster: String,
    pub floors: Vec<Floor>,
}

const TOWER_YAML: &str = include_str!("../../../data/shadow_tower.yaml");

impl TowerData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the tower's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<TowerData> =
            LazyLock::new(|| TowerData::parse(TOWER_YAML).expect("built-in tower data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`]: a text that does not parse, a `linger` of 0, or no floor type or one
    /// without mobs.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let refused = |what: String| DataError(format!("shadow_tower.yaml: {what}"));
        let data: Self =
            serde_norway::from_str(text).map_err(|error| refused(error.to_string()))?;
        if data.linger == 0 {
            // The run watch would end a run before its opener got there.
            return Err(refused("linger is 0".to_owned()));
        }
        let types = &data.floor_types;
        if types.is_empty() || types.iter().any(|kind| kind.mobs.is_empty()) {
            return Err(refused(
                "a floor type has no mobs, or there is none".to_owned(),
            ));
        }
        Ok(data)
    }

    /// Every prefab it names: the mobs, the Titans, the vaults' items, the souls, the flux, the
    /// portals and those left out.
    pub fn prefabs(&self) -> impl Iterator<Item = &str> {
        let mobs = self
            .floor_types
            .iter()
            .flat_map(|kind| kind.mobs.keys().chain(kind.mini_bosses.keys()));
        let floors = self.floors.iter().flat_map(|floor| {
            std::iter::once(&floor.titan)
                .chain(&floor.loot)
                .chain(floor.souls.keys())
        });
        mobs.chain(floors)
            .chain([&self.dream_monster, &self.flux])
            .chain(&self.portals)
            .chain([&self.next.closed, &self.next.open])
            .chain(&self.left_out)
            .map(String::as_str)
    }
}

/// The tower: its data, each floor's row of floor_sets and Pinnacle, the pool's kits, where
/// their pieces' cells come from, and the lobby on its pad with the objects it places.
#[derive(Clone)]
pub struct Tower {
    data: TowerData,
    levels: Vec<Vec<FloorLevel>>,
    pinnacles: Vec<Arc<Kit>>,
    pool: Vec<Arc<Kit>>,
    source: Arc<dyn PieceSource>,
    lobby: Arc<Pads>,
    lobby_objects: Vec<ObjectSpec>,
}

impl Tower {
    /// `data`'s tower: each floor's row of `sets` by its boss scenario, its Pinnacle and the lobby
    /// as `read` reads a rooted folder (the lobby assembled by seed 0, so that it stands the same
    /// at every load), and the pool's kits that `kits` holds, their cells all from its source.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a floor that `sets` lacks, or holds with other than three
    /// difficulties, a Pinnacle or lobby that does not read, a lobby that does not assemble, a
    /// floor type's mob or mini boss or the Dream Monster that data/mobs.yaml's roster lacks, or a
    /// pool's kit without the piece its rooms start in.
    pub fn new(
        data: TowerData,
        sets: &FloorSets,
        kits: &Kits,
        read: impl Fn(&Rooted) -> Result<Kit, String>,
    ) -> Result<Self, WorldError> {
        let invalid = |what: String| WorldError::InvalidContent(format!("shadow tower: {what}"));
        let rooted = |rooted: &Rooted| {
            let kit = read(rooted).map_err(|error| invalid(format!("{}: {error}", rooted.kit)));
            kit.map(Arc::new)
        };
        let mut levels = Vec::new();
        let mut pinnacles = Vec::new();
        for floor in &data.floors {
            let set = sets.set(&floor.set).filter(|set| set.levels.len() == 3);
            let set = set.ok_or_else(|| invalid(format!("floor_sets holds no {}", floor.set)))?;
            levels.push(set.levels.clone());
            pinnacles.push(rooted(&floor.pinnacle)?);
        }
        let roster = crate::data::Data::builtin();
        let kinds = data.floor_types.iter();
        let mobs = kinds.flat_map(|kind| kind.mobs.keys().chain(kind.mini_bosses.keys()));
        let mut mobs = mobs.chain(std::iter::once(&data.dream_monster));
        if let Some(mob) = mobs.find(|mob| roster.by_prefab(mob).is_none()) {
            return Err(invalid(format!("data/mobs.yaml's roster holds no {mob}")));
        }
        let named = |kit: &&Arc<Kit>| data.kits.contains(&kit.name);
        let pool: Vec<Arc<Kit>> = kits.list().iter().filter(named).cloned().collect();
        for kit in &pool {
            let Some(start) = data.starts.get(&kit.name) else {
                continue;
            };
            if !kit.pieces.iter().any(|piece| piece.shape.name == *start) {
                return Err(invalid(format!("{} holds no {start}", kit.name)));
            }
        }
        let source = Arc::clone(kits.source());
        let lobby = rooted(&data.lobby)?;
        let layout = assemble(&lobby, 0).ok_or_else(|| invalid("its lobby".into()))?;
        let lobby = Pads::new([(lobby, layout)], source.as_ref())?;
        let lobby_objects = lobby.objects();
        Ok(Self {
            data,
            levels,
            pinnacles,
            pool,
            source,
            lobby: Arc::new(lobby),
            lobby_objects,
        })
    }

    /// The lobby on its pad.
    #[must_use]
    pub fn lobby(&self) -> &Arc<Pads> {
        &self.lobby
    }

    /// The objects the lobby places.
    #[must_use]
    pub fn lobby_objects(&self) -> &[ObjectSpec] {
        &self.lobby_objects
    }

    /// The difficulty of the floor portal `prefab`, if it is one (ASCII case ignored).
    #[must_use]
    pub fn portal(&self, prefab: &str) -> Option<Difficulty> {
        let mut portals = self.data.portals.iter();
        match portals.position(|portal| portal.eq_ignore_ascii_case(prefab))? {
            0 => Some(Difficulty::Normal),
            1 => Some(Difficulty::Hard),
            _ => Some(Difficulty::Ultra),
        }
    }

    /// floor_sets' row of floor `floor` (from 1) at `difficulty`.
    #[must_use]
    pub fn level(&self, floor: usize, difficulty: Difficulty) -> Option<&FloorLevel> {
        let levels = self.levels.get(floor.checked_sub(1)?)?;
        levels.get(difficulty as usize)
    }

    /// A run of floor `floor` at `difficulty`, by the draws of `seed` ([`TowerPlan::of`]), its
    /// rooms on their pads as a run's ([`Pads::with_runs`]) of their floor types, at floor_sets'
    /// level (INFERRED a zone level, equal in every row); their pieces are read now.
    ///
    /// # Errors
    ///
    /// As [`TowerPlan::of`] and [`Pads::new`].
    pub fn run(&self, floor: usize, difficulty: Difficulty, seed: u64) -> Result<Pads, WorldError> {
        let plan = TowerPlan::of(self, floor, difficulty, seed)?;
        let level = u8::try_from(plan.level.levels[0]).unwrap_or(0);
        let kinds = plan.rooms.iter().map(|room| room.floor_type).collect();
        let rooms = plan.rooms.into_iter().map(|room| (room.kit, room.layout));
        let pads = Pads::new(rooms, self.source.as_ref())?;
        Ok(pads.with_runs(level, kinds, &self.data))
    }

    /// Its data.
    #[must_use]
    pub fn data(&self) -> &TowerData {
        &self.data
    }

    /// The pool's kits it found, by name.
    #[must_use]
    pub fn pool(&self) -> &[Arc<Kit>] {
        &self.pool
    }
}

/// A room of a plan: a kit's layout and, for a dungeon, its floor type.
#[derive(Debug, Clone)]
pub struct Room {
    /// The kit.
    pub kit: Arc<Kit>,
    /// Its layout.
    pub layout: Layout,
    /// Its index in [`TowerData::floor_types`]; `None` for the Pinnacle.
    pub floor_type: Option<usize>,
}

/// A floor's run, planned: its difficulty's row of floor_sets and its rooms, the dungeons first,
/// the Pinnacle last.
#[derive(Debug, Clone)]
pub struct TowerPlan {
    /// The floor, from 1.
    pub floor: usize,
    /// Its difficulty.
    pub difficulty: Difficulty,
    /// floor_sets' row.
    pub level: FloorLevel,
    /// The rooms.
    pub rooms: Vec<Room>,
}

impl TowerPlan {
    /// Floor `floor` (from 1) at `difficulty`, by the draws of `seed` (ours): the data's count of
    /// dungeons, different kits of the pool in a drawn order, each with a drawn floor type and the
    /// first drawn seed whose layout holds a tag 3 and one tag 4, so every room has its mini bosses
    /// and its Dream Monster (OBSERVED: some kits' layouts hold no tag 3); then the floor's
    /// Pinnacle, with one tag 4.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a floor the tower lacks, or when too few kits give such
    /// a layout within [`ROOM_DRAWS`] seeds.
    pub fn of(
        tower: &Tower,
        floor: usize,
        difficulty: Difficulty,
        seed: u64,
    ) -> Result<Self, WorldError> {
        let invalid =
            |what: &str| WorldError::InvalidContent(format!("tower floor {floor}: {what}"));
        let at = floor
            .checked_sub(1)
            .filter(|&at| at < tower.pinnacles.len());
        let at = at.ok_or_else(|| invalid("no such floor"))?;
        let mut state = mix(seed);
        let mut draw = || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            mix(state)
        };
        let mut order: Vec<(u64, &Arc<Kit>)> = tower.pool.iter().map(|kit| (draw(), kit)).collect();
        order.sort_unstable_by_key(|(key, _)| *key);
        let types = tower.data.floor_types.len() as u64;
        let mut rooms = Vec::new();
        for (_, kit) in order {
            if rooms.len() == tower.data.rooms {
                break;
            }
            if let Some(layout) = drawn_layout(kit, &mut draw, 1) {
                let floor_type = draw().checked_rem(types).map(|kind| kind as usize);
                rooms.push(Room {
                    kit: Arc::clone(kit),
                    layout,
                    floor_type,
                });
            }
        }
        if rooms.len() < tower.data.rooms {
            return Err(invalid("too few of the pool's kits give a room"));
        }
        let pinnacle = &tower.pinnacles[at];
        let layout = drawn_layout(pinnacle, &mut draw, 0);
        rooms.push(Room {
            kit: Arc::clone(pinnacle),
            layout: layout.ok_or_else(|| invalid("its Pinnacle gives no room"))?,
            floor_type: None,
        });
        Ok(Self {
            floor,
            difficulty,
            level: tower.levels[at][difficulty as usize].clone(),
            rooms,
        })
    }
}

/// The first of [`ROOM_DRAWS`] drawn seeds whose layout of `kit` holds at least `quests` tags 3
/// and exactly one tag 4.
fn drawn_layout(kit: &Kit, draw: &mut impl FnMut() -> u64, quests: usize) -> Option<Layout> {
    (0..ROOM_DRAWS).find_map(|_| {
        let layout = assemble(kit, draw())?;
        let tags = layout.tags(kit);
        let count = |spot| {
            let spots = tags.iter().filter(|(tag, _)| Spot::of(*tag) == Some(spot));
            spots.count()
        };
        (count(Spot::Quest) >= quests && count(Spot::Boss) == 1).then_some(layout)
    })
}
