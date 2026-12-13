//! A cave's ground (G3; B and C passes G4): the kits the walk lays room by room, the airlocks, the
//! spokes, branches and ends, the air and plates, the dressing and the sites. [`CaveGround`] is
//! what `crate::columns` asks for a column ([`column()`], [`cell()`], [`body()`]).
//!
//! Build order (plan §2 G3): the tree of slots ([`walk`], [`spokes`], [`branches`]); a kit per
//! room by its faces under one of the 8 transforms ([`ends`] for the arms' last rooms); the rooms
//! written in a seeded order, each over its whole slot ([`plates`]); the airlocks stamped
//! ([`airlocks`]); the air rule where no room writes ([`air`]); the dressing over it ([`dress`]).
//! A cave whose data names no kits, or whose kits lack its entrance, stands on G0's stub: stone up
//! to y [`STUB_TOP`] and air above, no sites, every tier 1.

pub mod air;
pub mod airlocks;
pub mod branches;
pub mod cave_b;
pub mod cave_c;
pub mod dress;
pub mod ends;
pub mod fixture;
pub mod kits;
pub mod plates;
pub mod sites;
pub mod spokes;
pub mod walk;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

pub use kits::CaveKits;
pub use sites::CaveSites;

use self::kits::Kit;
use self::walk::{Layout, Role};
use super::tiers::{CaveTiers, SLOT_EDGE};
use crate::columns::{ColumnData, ShellTemplate};
use crate::delves::ground::templates::{Face, Orient};
use crate::delves::ground::{Dice, hash};
use crate::error::WorldError;
use crate::geode::data::GeodeData;

/// The stub ground's top stone, under the arrival (32.5, 217.001, 31.5).
pub const STUB_TOP: i32 = 216;

/// The stub ground's stone (worldgen's kind 3).
const STONE: Cell = Cell {
    kind: 3,
    data: 0,
    light: 0,
};

/// A cell laid and its block-entity body.
pub type Put = (Cell, Option<Arc<[u8]>>);

/// data/geode/caves/cave_x.yaml (G3; B and C G4).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CaveData {
    pub letter: String,
    pub kits: KitsData,
    pub blocks: BlocksData,
    pub entrance: EntranceData,
    pub rooms_cy: RangeData,
    pub walk: walk::WalkData,
    pub tier: walk::TierData,
    pub airlocks: airlocks::AirlockData,
    pub spokes: spokes::SpokeData,
    pub branches: branches::BranchData,
    pub ends: ends::EndsData,
    pub hoard: ends::HoardData,
    pub roles: dress::RolesData,
    pub markers: dress::MarkersData,
    pub coins: dress::CoinsData,
    pub turrets: dress::TurretsData,
    pub walls: dress::WallsData,
    pub spawners: dress::SpawnersData,
    pub plants: dress::PlantsData,
    pub ore: dress::OreData,
    pub tiers: Vec<dress::TierRow>,
    pub fixed: Fixed,
}

/// cave_x.yaml `kits`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct KitsData {
    pub folder: String,
    pub anchor: u16,
    /// The kinds a kit cell is written as air, its cell left unwritten (the blueprints' fake air).
    pub fake_air: Vec<u16>,
    pub shift: [i32; 3],
    pub entrance: String,
    pub src: String,
}

/// cave_x.yaml `blocks`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct BlocksData {
    pub dirt: String,
    pub shell: String,
    pub stone: Stone,
    pub room_kinds: Vec<u16>,
    pub air: AirWords,
    pub protect: u32,
    pub src: String,
}

/// The stone no room writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Stone {
    pub kind: u16,
    pub top: i32,
}

/// The void's air: its data word and its light under the open sky.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct AirWords {
    pub void: u32,
    pub sky: u16,
}

/// cave_x.yaml `entrance`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct EntranceData {
    pub slot: [i32; 3],
    pub src: String,
}

/// A range and its source.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RangeData {
    pub range: [i32; 2],
    pub src: String,
}

/// cave_x.yaml `fixed`: the WORLD_DATA layer, not built.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Fixed {
    pub layer: String,
    pub src: String,
}

impl CaveData {
    /// The install blueprints it stamps: its tier airlocks 2 to its last tier, its branch airlock
    /// and its rock stamps.
    #[must_use]
    pub fn stamp_names(&self) -> Vec<String> {
        if self.letter.is_empty() {
            return Vec::new();
        }
        let mut names: Vec<String> = (2..=self.tier.last)
            .map(|n| format!("{}{n}", self.airlocks.tier))
            .collect();
        names.push(self.airlocks.branch.clone());
        names.extend(self.markers.glow.stamps.iter().cloned());
        names
    }

    /// The prefabs whose materials it lays.
    #[must_use]
    pub fn prefabs(&self) -> Vec<String> {
        let mut paths = vec![
            self.blocks.dirt.clone(),
            self.blocks.shell.clone(),
            self.roles.main.prefab.clone(),
            self.roles.branch.prefab.clone(),
            self.coins.small.prefab.clone(),
            self.coins.hidden.prefab.clone(),
            self.turrets.prefab.clone(),
            self.ends.egg.prefab.clone(),
        ];
        paths.extend(self.hoard.crystals.prefabs.keys().cloned());
        let plants = (self.plants.at.keys())
            .chain(self.tiers.iter().flat_map(|t| t.plants.keys()))
            .chain(self.hoard.plant_counts.iter().flat_map(BTreeMap::keys));
        paths.extend(plants.map(|name| format!("{}{name}", self.plants.prefix)));
        paths.retain(|path| !path.is_empty());
        paths.sort();
        paths.dedup();
        paths
    }
}

/// A room laid in the ground.
#[derive(Debug, Clone)]
pub struct Placed {
    /// Its kit.
    pub kit: Arc<Kit>,
    /// The transform that places it.
    pub orient: Orient,
    /// Its yaw bits 27-28.
    pub b: u32,
    /// Whether every cell takes bits 29-30 (the entrance).
    pub protected: bool,
    /// Its place in the write order.
    pub rank: u32,
    /// The dressing over it, by cell in its slot.
    pub puts: HashMap<[i32; 3], Put>,
    /// What it holds as an end.
    pub end: Option<ends::EndDraw>,
}

/// What the ground was built from and laid.
#[derive(Debug)]
struct Laid {
    /// The rooms by slot.
    rooms: HashMap<[i32; 3], Placed>,
    /// The airlocks' cells by world cell.
    stamps: HashMap<[i32; 3], Put>,
    /// The tree.
    layout: Layout,
    /// The stone no room writes.
    stone: Stone,
    /// The kinds that close the air rule.
    room_kinds: Vec<u16>,
    /// The void's air.
    air: AirWords,
    /// The shell's kind (bits 29-30 on every cell of it).
    shell: Option<u16>,
    /// Bits 29-30 as a high byte.
    protect: u32,
}

/// A cave's ground.
#[derive(Debug, Clone)]
pub struct CaveGround {
    /// Its cave.
    letter: char,
    /// Its seed.
    seed: u64,
    /// The chunks' fixed parts.
    shell: ShellTemplate,
    /// What it laid; none for the stub.
    laid: Option<Arc<Laid>>,
}

/// What [`CaveGround::build`] makes: the ground, its sites and its tiers, which the cave keeps.
#[derive(Debug, Clone)]
pub struct Built {
    /// The ground.
    pub ground: CaveGround,
    /// Its sites.
    pub sites: CaveSites,
    /// Its tiers.
    pub tiers: CaveTiers,
}

impl CaveGround {
    /// The ground of cave `letter` grown from `seed` on `kits`.
    #[must_use]
    pub fn build(kits: &CaveKits, letter: char, seed: u64) -> Built {
        let stub = Built {
            ground: Self {
                letter,
                seed,
                shell: ShellTemplate::blank(),
                laid: None,
            },
            sites: CaveSites::default(),
            tiers: CaveTiers::default(),
        };
        let Some(data) = GeodeData::builtin().cave(letter) else {
            return stub;
        };
        let names: BTreeMap<&str, &Arc<Kit>> = kits.of(letter).collect();
        if data.letter.is_empty() || !names.contains_key(data.kits.entrance.as_str()) {
            return stub;
        }
        let (laid, sites, tiers) = lay(kits, data, &names, letter, seed);
        Built {
            ground: Self {
                laid: Some(Arc::new(laid)),
                ..stub.ground
            },
            sites,
            tiers,
        }
    }

    /// The same ground with `shell` the chunks' fixed parts (the world's template).
    #[must_use]
    pub fn with_shell(mut self, shell: ShellTemplate) -> Self {
        self.shell = shell;
        self
    }

    /// The terrain's profile id.
    #[must_use]
    pub fn profile(&self) -> String {
        format!("geode_cave_{}:{}", self.letter, self.seed)
    }

    /// Its tree of rooms; `None` for the stub.
    #[must_use]
    pub fn layout(&self) -> Option<&Layout> {
        self.laid.as_ref().map(|laid| &laid.layout)
    }

    /// The room laid at `slot`.
    #[must_use]
    pub fn placed(&self, slot: [i32; 3]) -> Option<&Placed> {
        self.laid.as_ref()?.rooms.get(&slot)
    }
}

/// The seed of draw `stage` (and its `parts`) of a ground grown from `seed`.
fn seeded(seed: u64, stage: u64, parts: &[i32]) -> u64 {
    let mut all = vec![seed, stage];
    all.extend(parts.iter().map(|&v| i64::from(v) as u64));
    hash(&all)
}

/// Lays cave `data` from `names` (its kits by name without the prefix).
fn lay(
    kits: &CaveKits,
    data: &CaveData,
    names: &BTreeMap<&str, &Arc<Kit>>,
    letter: char,
    seed: u64,
) -> (Laid, CaveSites, CaveTiers) {
    let seed = hash(&[seed, u64::from(letter)]);
    let layout = walk::layout(data, seeded(seed, 0, &[]));
    let ranks = plates::ranks(&layout, &mut Dice::new(seeded(seed, 1, &[])));
    let faced: Vec<(&str, &[Face])> = (names.iter())
        .map(|(&name, kit)| (name, kit.faces.as_slice()))
        .collect();
    let path: Vec<(&str, &Arc<Kit>)> = (names.iter())
        .filter(|(name, kit)| {
            kit.faces.len() >= 2
                && **name != data.kits.entrance
                && !name.contains("_lair")
                && !name.contains("deadend")
        })
        .map(|(&name, &kit)| (name, kit))
        .collect();
    let shell = kits.materials.get(&data.blocks.shell).map(|m| m.0);
    let mut laid = Laid {
        rooms: HashMap::new(),
        stamps: airlocks::stamp(&layout, data, kits),
        layout: Layout::default(),
        stone: data.blocks.stone,
        room_kinds: data.blocks.room_kinds.clone(),
        air: data.blocks.air,
        shell,
        protect: data.blocks.protect,
    };
    let mut sites = CaveSites::default();
    let mut tiers = BTreeMap::new();
    for (k, room) in layout.rooms.iter().enumerate() {
        let mut dice = Dice::new(seeded(seed, 2, &room.slot));
        let chosen = match room.role {
            Role::Entrance => names
                .get(data.kits.entrance.as_str())
                .map(|&kit| (Arc::clone(kit), Orient::ALL[0])),
            Role::End => room.entered.and_then(|step| {
                let name = ends::kit(data, &faced, step, &room.kits, &mut dice)?;
                let kit = names.get(name)?;
                let orients = kit.template.fits(&[step.opposite()]);
                let orient = *orients.get(dice.below(orients.len() as u64) as usize)?;
                Some((Arc::clone(kit), orient))
            }),
            _ => {
                let fits: Vec<(&Arc<Kit>, Vec<Orient>)> = (path.iter())
                    .map(|(_, kit)| (*kit, kit.template.fits(&room.faces)))
                    .filter(|(_, orients)| !orients.is_empty())
                    .collect();
                (!fits.is_empty()).then(|| {
                    let (kit, orients) = &fits[dice.below(fits.len() as u64) as usize];
                    let orient = orients[dice.below(orients.len() as u64) as usize];
                    (Arc::clone(kit), orient)
                })
            }
        };
        tiers.insert(room.slot, room.tier);
        let kit_name = chosen.as_ref().map(|(kit, _)| kit.name.clone());
        sites.rooms.push(sites::RoomSite {
            slot: room.slot,
            role: room.role.name().to_owned(),
            tier: room.tier,
            kit: kit_name.unwrap_or_default(),
            signed: room.signed,
        });
        let Some((kit, orient)) = chosen else {
            continue;
        };
        let protected = room.role == Role::Entrance;
        // Bits 27-28: the room's yaw (−o) and a fair coin for the half turn (OBSERVED gap-2-7 §13).
        let b = if protected {
            0
        } else {
            (orient.yaw(0) + 2 * dice.below(2) as u32) % 4
        };
        let end = (room.role == Role::End).then(|| ends::draw(data, room.tier, &mut dice));
        let puts = if protected {
            HashMap::new()
        } else {
            let seed = seeded(seed, 3, &room.slot);
            dress::dress(data, kits, room, &kit, orient, b, end, seed, &mut sites)
        };
        laid.rooms.insert(
            room.slot,
            Placed {
                kit,
                orient,
                b,
                protected,
                rank: ranks[k],
                puts,
                end,
            },
        );
    }
    let tiers = CaveTiers::new(tiers, layout.planes.clone());
    laid.layout = layout;
    (laid, sites, tiers)
}

impl Placed {
    /// The data word of the kit's cell of `kind` with `word` laid in this room: bits 27-28 the
    /// kit's quarter plus the room's yaw, bits 29-30 on the shell and on every cell of the
    /// entrance (OBSERVED gen-a §6, gen-b §5.1).
    fn word(&self, kind: u16, word: u32, shell: Option<u16>, protect: u32) -> u32 {
        let flags = word >> 24;
        let hi = if self.protected {
            flags | protect
        } else {
            let v = (flags >> 3) & 3;
            let hi = (flags & 0xE7) | (((v + self.b) & 3) << 3);
            if Some(kind) == shell {
                hi | protect
            } else {
                hi
            }
        };
        (word & 0x00FF_FFFF) | (hi << 24)
    }
}

impl Laid {
    /// The kit cell `placed` writes at slot cell `local` (its margin included).
    fn kit_cell(&self, placed: &Placed, local: [i32; 3]) -> Option<Put> {
        let p = placed.orient.unplace(local);
        let (kind, word) = placed.kit.template.cell(p)?;
        let cell = Cell {
            kind,
            data: placed.word(kind, word, self.shell, self.protect),
            light: 0,
        };
        Some((cell, placed.kit.template.body(p).cloned()))
    }

    /// What the rooms write at `p`: the cell (none where none writes), and the room of its slot
    /// when that room's write stands there (its own cell or its fill), not a later neighbour's
    /// plate.
    fn rooms_at(&self, p: [i32; 3]) -> (Option<Put>, Option<&Placed>) {
        let slot = p.map(|v| v.div_euclid(SLOT_EDGE));
        let local = [0, 1, 2].map(|a| p[a] - slot[a] * SLOT_EDGE);
        let owner = self.rooms.get(&slot);
        let edge = SLOT_EDGE - 1;
        let offsets = local.map(|v| match v {
            0 => [0, -1],
            v if v == edge => [0, 1],
            _ => [0, 0],
        });
        let mut best: Option<(u32, Put)> = None;
        for dx in offsets[0] {
            for dy in offsets[1] {
                for dz in offsets[2] {
                    if [dx, dy, dz] == [0; 3] {
                        continue;
                    }
                    let near = [slot[0] + dx, slot[1] + dy, slot[2] + dz];
                    let Some(room) = self.rooms.get(&near) else {
                        continue;
                    };
                    if owner.is_some_and(|owner| room.rank < owner.rank)
                        || best.as_ref().is_some_and(|(rank, _)| room.rank < *rank)
                    {
                        continue;
                    }
                    let there = [
                        local[0] - dx * SLOT_EDGE,
                        local[1] - dy * SLOT_EDGE,
                        local[2] - dz * SLOT_EDGE,
                    ];
                    if let Some(put) = self.kit_cell(room, there) {
                        best = Some((room.rank, put));
                    }
                }
            }
        }
        if let Some((_, put)) = best {
            return (Some(put), None);
        }
        match owner {
            Some(owner) => (self.kit_cell(owner, local), Some(owner)),
            None => (None, None),
        }
    }

    /// The cell at `p` before the air rule: the dressing's (OBSERVED gen-a §5: ore and pickups
    /// over the airlocks), an airlock's, the rooms'; and the kind a room or an airlock wrote there
    /// (`None`: no one).
    fn base(&self, p: [i32; 3]) -> (Option<Put>, Option<u16>) {
        let (written, owner) = self.rooms_at(p);
        let stamp = self.stamps.get(&p);
        let kind = stamp.or(written.as_ref()).map(|put| put.0.kind);
        if let Some(owner) = owner {
            let slot = p.map(|v| v.div_euclid(SLOT_EDGE));
            let local = [0, 1, 2].map(|a| p[a] - slot[a] * SLOT_EDGE);
            if let Some(put) = owner.puts.get(&local) {
                return (Some(put.clone()), kind);
            }
        }
        (stamp.cloned().or(written), kind)
    }
}

/// The map column of `ground` at `origin`.
///
/// # Errors
///
/// [`WorldError::InvalidContent`] for an origin off the grid.
pub fn column(ground: &CaveGround, origin: [i32; 2]) -> Result<ColumnData, WorldError> {
    let Some(laid) = &ground.laid else {
        return ColumnData::generated(origin, &ground.shell, None, |_, y, _| {
            stub_cell(i32::try_from(y).unwrap_or(i32::MAX))
        });
    };
    let [ox, oz] = origin;
    let height = libretrv_content::kiwi::COLUMN_HEIGHT;
    let index = |x: usize, y: usize, z: usize| (y * 16 + z) * 16 + x;
    let mut cells = vec![Cell::default(); 16 * 16 * height];
    let mut bodies = BTreeMap::new();
    for x in 0..16 {
        for z in 0..16 {
            let column = air::column(laid, [ox + x as i32, oz + z as i32]);
            for (y, (cell, body)) in column.into_iter().enumerate() {
                cells[index(x, y, z)] = cell;
                if let Some(body) = body {
                    bodies.insert((x, z, y as i32), body.to_vec());
                }
            }
        }
    }
    let kept = crate::columns::Kept {
        chunk: None,
        blank: air::void(laid, true),
    };
    let mut column = ColumnData::generated_kept(origin, &ground.shell, &kept, |x, y, z| {
        cells[index(x, y, z)]
    })?;
    column.set_block_entities(bodies)?;
    Ok(column)
}

/// The cell of `ground` at `p`.
#[must_use]
pub fn cell(ground: &CaveGround, p: [i32; 3]) -> Cell {
    match &ground.laid {
        Some(laid) => air::cell(laid, p).0,
        None => stub_cell(p[1]),
    }
}

/// The block-entity body of `ground`'s cell at `p`, `None` for none.
#[must_use]
pub fn body(ground: &CaveGround, p: [i32; 3]) -> Option<Arc<[u8]>> {
    air::cell(ground.laid.as_ref()?, p).1
}

#[cfg(test)]
mod tests;

/// The stub's cell at height `y`.
fn stub_cell(y: i32) -> Cell {
    if (0..=STUB_TOP).contains(&y) {
        STONE
    } else {
        Cell::default()
    }
}
