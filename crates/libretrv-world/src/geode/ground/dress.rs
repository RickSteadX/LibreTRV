//! A room's dressing (G3; gap-2-7 §7-8, gen-a §6, gen-b §5): what the kit's markers become (the
//! role's taglights on 0x49 and 0x4A, rock stamps on 0x45, still milk flowed on 0x46, the hoard
//! and the egg on 0x4B), and the per-room quotas over the kit's span ends: the branch trail, wall
//! turrets by tier, plants by tier, crystal coins, the hoard of an end, ore nodes grown through the
//! dirt by tier, and the spawner sites. Every cell is worked in the kit's frame and placed by the
//! room's orientation; a cell's bits 27-28 take a facing placed with it, else a drawn quarter. A
//! cell on a wall (a turret, a wall plant, the trail) carries `walls.bits` in bits 24-26 and faces
//! out of its wall: without them the client stands it on the cell's floor, off its wall.
//! The materials are the install prefabs' ([`super::CaveKits::materials`]); an item whose
//! prefab has none is left out.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::ends::{EndDraw, Hoard};
use super::kits::{CaveKits, Kit};
use super::sites::{CaveSites, CoinSite, SpawnerSite, TurretSite};
use super::walk::Room;
use super::{CaveData, Put};
use crate::delves::ground::Dice;
use crate::delves::ground::liquid::{self, LiquidRow, Sheet};
use crate::delves::ground::templates::{EDGE, Face, Orient};
use crate::geode::tiers::SLOT_EDGE;

/// cave_x.yaml `roles`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RolesData {
    pub main: Light,
    pub branch: Light,
    pub src: String,
}

/// A role's light: the marker it stands on, its prefab, and a branch's trail.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Light {
    pub marker: u8,
    pub prefab: String,
    /// The cell's light colour, where the map's differs from the prefab's 0x64 value.
    #[serde(default)]
    pub value: Option<u32>,
    #[serde(default)]
    pub trail: Option<Trail>,
}

/// The trail deco of branch rooms, on their walls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Trail {
    pub kind: u16,
    pub value: u32,
    pub count: u32,
}

/// cave_x.yaml `markers`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct MarkersData {
    pub glow: Glow,
    pub milk: Milk,
    pub hoard: u8,
    pub src: String,
}

/// The 0x45 rocks.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Glow {
    pub marker: u8,
    pub share: f64,
    pub bits: u32,
    pub stamps: Vec<String>,
}

/// The 0x46 milk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Milk {
    pub marker: u8,
    pub still: u16,
    pub flowing: u16,
}

/// cave_x.yaml `coins`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinsData {
    pub small: Quota,
    pub hidden: Quota,
    pub tail: String,
    pub bits: u32,
    pub hidden_bits: u32,
    pub src: String,
}

/// A prefab and its count a room: `n`, or by tier where `by_tier` gives one (C's hidden coins).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Quota {
    pub prefab: String,
    pub n: u32,
    #[serde(default)]
    pub by_tier: Vec<u32>,
}

impl Quota {
    /// The count a room of tier `tier` takes.
    #[must_use]
    pub fn at(&self, tier: u8) -> u32 {
        let k = usize::from(tier.max(1)) - 1;
        self.by_tier.get(k).copied().unwrap_or(self.n)
    }
}

/// cave_x.yaml `turrets`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TurretsData {
    pub prefab: String,
    pub by_tier: Vec<u32>,
    pub src: String,
}

/// cave_x.yaml `walls`: what a decoration on a wall carries.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct WallsData {
    /// Bits 24-26, the building tool's rotation that stands a cell on its wall.
    pub bits: u32,
    pub src: String,
}

/// cave_x.yaml `spawners`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct SpawnersData {
    pub flowers: Quota,
    pub critters: Critters,
    pub src: String,
}

/// The critters' sites a room.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Critters {
    pub prefix: String,
    pub n: u32,
    pub species: BTreeMap<String, f64>,
}

/// Where a plant grows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mount {
    /// On a floor.
    #[default]
    Floor,
    /// Under a ceiling.
    Ceiling,
    /// On a wall, facing out of it.
    Wall,
}

/// cave_x.yaml `plants`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PlantsData {
    pub at: BTreeMap<String, Mount>,
    pub prefix: String,
    pub src: String,
}

/// cave_x.yaml `ore`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct OreData {
    pub kind: u16,
    pub ids: BTreeMap<String, u32>,
    pub single: Vec<String>,
    pub node: [u32; 2],
    pub near_air: i32,
    pub src: String,
}

/// A tier's row: its plants and ore cells a room (means).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TierRow {
    pub plants: BTreeMap<String, f64>,
    pub ore: BTreeMap<String, f64>,
    pub src: String,
}

/// The block-entity body that names `prefab` (`68`, its length, its bytes; OBSERVED).
fn record(prefab: &str) -> Vec<u8> {
    crate::delves::ground::dress::record(0x68, prefab)
}

/// A room being dressed.
struct Dresser<'a> {
    data: &'a CaveData,
    kits: &'a CaveKits,
    kit: &'a Kit,
    orient: Orient,
    /// The room's yaw bits.
    b: u32,
    /// The room's slot origin in the world.
    origin: [i32; 3],
    /// The cells laid, by placed cell in the slot.
    puts: HashMap<[i32; 3], Put>,
    /// The kit-frame cells taken.
    used: HashSet<[i32; 3]>,
    dice: Dice,
}

impl Dresser<'_> {
    /// The world cell of kit-frame cell `p`.
    fn world(&self, p: [i32; 3]) -> [i32; 3] {
        let q = self.orient.place(p);
        [
            self.origin[0] + q[0],
            self.origin[1] + q[1],
            self.origin[2] + q[2],
        ]
    }

    /// The bits-27-28 code of kit-frame side face `face` placed.
    fn facing(&self, face: Face) -> u32 {
        self.orient.face(face).dir().unwrap_or(0)
    }

    /// The high byte of a cell on a wall that kit-frame side face `face` looks out of: the
    /// wall's bits 24-26 and the facing in bits 27-28.
    fn on_wall(&self, face: Face) -> u32 {
        self.data.walls.bits | self.facing(face) << 3
    }

    /// Whether kit-frame cell `p` is cave air not yet taken, off the slot's edge cells: a
    /// neighbour's plate written later lays its margin over them (a turret or a coin there would
    /// stand in its dirt).
    fn free(&self, p: [i32; 3]) -> bool {
        let inside = (self.orient.place(p).iter()).all(|v| (1..SLOT_EDGE - 1).contains(v));
        inside && self.kit.is_air(p) && !self.used.contains(&p)
    }

    /// Lays `cell` with `body` at kit-frame cell `p`.
    fn put(&mut self, p: [i32; 3], cell: Cell, body: Option<Vec<u8>>) {
        self.used.insert(p);
        self.puts
            .insert(self.orient.place(p), (cell, body.map(Arc::from)));
    }

    /// The material of `prefab`.
    fn material(&self, prefab: &str) -> Option<(u16, u32)> {
        self.kits.materials.get(prefab).copied()
    }

    /// A drawn quarter.
    fn quarter(&mut self) -> u32 {
        self.dice.below(4) as u32
    }

    /// Up to `n` free cells of `list`, drawn.
    fn take(&mut self, list: &[[i32; 3]], n: u32) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        let mut tries = 0;
        while out.len() < n as usize && tries < 16 * n.max(1) as usize && !list.is_empty() {
            tries += 1;
            let p = list[self.dice.below(list.len() as u64) as usize];
            if self.free(p) && !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// Up to `n` free wall cells, drawn, each with the face it looks out of.
    fn take_walls(&mut self, n: u32) -> Vec<([i32; 3], Face)> {
        let kit = self.kit;
        let list = &kit.walls;
        let mut out: Vec<([i32; 3], Face)> = Vec::new();
        let mut tries = 0;
        while out.len() < n as usize && tries < 16 * n.max(1) as usize && !list.is_empty() {
            tries += 1;
            let (p, face) = list[self.dice.below(list.len() as u64) as usize];
            if self.free(p) && !out.iter().any(|(q, _)| *q == p) {
                out.push((p, face));
            }
        }
        out
    }

    /// The cells `mount` offers.
    fn spots(&mut self, mount: Mount, n: u32) -> Vec<([i32; 3], Option<Face>)> {
        let kit = self.kit;
        match mount {
            Mount::Floor => (self.take(&kit.floors, n).into_iter())
                .map(|p| (p, None))
                .collect(),
            Mount::Ceiling => (self.take(&kit.ceilings, n).into_iter())
                .map(|p| (p, None))
                .collect(),
            Mount::Wall => (self.take_walls(n).into_iter())
                .map(|(p, face)| (p, Some(face)))
                .collect(),
        }
    }

    /// A coin (or an egg) of `prefab` at `p`.
    fn coin(&mut self, p: [i32; 3], prefab: &str, sites: &mut CaveSites) {
        let Some((kind, value)) = self.material(prefab) else {
            return;
        };
        let hi = self.data.coins.bits | (self.quarter() << 3);
        let mut body = record(prefab);
        body.extend(crate::delves::ground::dress::hex(&self.data.coins.tail));
        let cell = Cell {
            kind,
            data: value | (hi << 24),
            light: 0,
        };
        self.put(p, cell, Some(body));
        sites.coins.push(CoinSite {
            cell: self.world(p),
            prefab: prefab.to_owned(),
            hidden: value & self.data.coins.hidden_bits != 0,
        });
    }

    /// `n` plants `name` by their mount.
    fn plants(&mut self, name: &str, n: u32) {
        let plants = &self.data.plants;
        let prefab = format!("{}{name}", plants.prefix);
        let mount = plants.at.get(name).copied().unwrap_or_default();
        let Some((kind, value)) = self.material(&prefab) else {
            return;
        };
        for (p, face) in self.spots(mount, n) {
            let hi = match face {
                Some(face) => self.on_wall(face),
                None => self.quarter() << 3,
            };
            let cell = Cell {
                kind,
                data: value | (hi << 24),
                light: 0,
            };
            let body = crate::adventure::decorations::prefab_body(&prefab);
            self.put(p, cell, Some(body));
        }
    }

    /// Ore cells of `id` grown from seeds near the air through the kit's dirt: `cells` of them in
    /// nodes of the data's sizes, or single cells when `single`.
    fn ore(&mut self, id: u32, cells: u32, single: bool) {
        let Some((dirt, _)) = self.material(&self.data.blocks.dirt) else {
            return;
        };
        let is_dirt = |dresser: &Self, p: [i32; 3]| {
            p.iter().all(|v| (0..EDGE).contains(v))
                && !dresser.used.contains(&p)
                && dresser
                    .kit
                    .template
                    .cell(p)
                    .is_some_and(|(kind, _)| kind == dirt)
        };
        let ore = Cell {
            kind: self.data.ore.kind,
            data: id,
            light: 0,
        };
        let [low, high] = self.data.ore.node;
        let mut left = cells;
        let mut draws = 0;
        // A seed is drawn over the slot until it lands on dirt near the air (ours: 4096 draws).
        while left > 0 && draws < 4096 {
            draws += 1;
            let seed = [0; 3].map(|_| self.dice.below(EDGE as u64) as i32);
            if !is_dirt(self, seed) || !self.kit.is_near(seed) {
                continue;
            }
            let size = if single {
                1
            } else {
                (low + self.dice.below(u64::from(high.saturating_sub(low)) + 1) as u32).min(left)
            };
            let mut node = vec![seed];
            self.put(seed, ore, None);
            while (node.len() as u32) < size {
                let edge: Vec<[i32; 3]> = (node.iter())
                    .flat_map(|&[x, y, z]| {
                        (0..27).map(move |k| [x + k % 3 - 1, y + k / 9 - 1, z + (k / 3) % 3 - 1])
                    })
                    .filter(|&p| is_dirt(self, p))
                    .collect();
                if edge.is_empty() {
                    break;
                }
                let p = edge[self.dice.below(edge.len() as u64) as usize];
                node.push(p);
                self.put(p, ore, None);
            }
            left = left.saturating_sub(node.len() as u32);
        }
    }

    /// The tier's ore, its cells scaled by `scale` of its means (a hoard's), else drawn about them.
    fn tier_ore(&mut self, row: &TierRow, total: Option<u32>) {
        let ids = &self.data.ore.ids;
        let mix: Vec<(u32, f64, bool)> = (row.ore.iter())
            .filter_map(|(name, &mean)| {
                let single = self.data.ore.single.contains(name);
                Some((*ids.get(name)?, mean, single))
            })
            .collect();
        let sum: f64 = mix.iter().filter(|m| !m.2).map(|m| m.1).sum();
        for (id, mean, single) in mix {
            let cells = match total {
                Some(_) if single => continue,
                Some(total) => (f64::from(total) * mean / sum.max(1.0)).round() as u32,
                None if single => mean.floor() as u32 + u32::from(self.dice.unit() < mean.fract()),
                None => (mean * (0.5 + self.dice.unit())).round() as u32,
            };
            self.ore(id, cells, single);
        }
    }
}

/// The cells and sites of room `room` laid with `kit` placed by `orient`, yaw bits `b`, at
/// `slot`; an end's draw `end`; its draws seeded by `seed`.
#[allow(clippy::too_many_arguments)]
pub fn dress(
    data: &CaveData,
    kits: &CaveKits,
    room: &Room,
    kit: &Kit,
    orient: Orient,
    b: u32,
    end: Option<EndDraw>,
    seed: u64,
    sites: &mut CaveSites,
) -> HashMap<[i32; 3], Put> {
    let mut d = Dresser {
        data,
        kits,
        kit,
        orient,
        b,
        origin: room.slot.map(|v| v * SLOT_EDGE),
        puts: HashMap::new(),
        used: HashSet::new(),
        dice: Dice::new(seed),
    };
    let tier = usize::from(room.tier.max(1)) - 1;
    let row = data.tiers.get(tier).cloned().unwrap_or_default();
    markers(&mut d, room);
    milk(&mut d);
    if room.signed
        && let Some(trail) = data.roles.branch.trail
    {
        for (p, face) in d.take_walls(trail.count) {
            let cell = Cell {
                kind: trail.kind,
                data: trail.value | (d.on_wall(face) << 24),
                light: 0,
            };
            d.put(p, cell, Some(vec![0x1E]));
        }
    }
    let turrets = data.turrets.by_tier.get(tier).copied().unwrap_or(0);
    if let Some((kind, value)) = d.material(&data.turrets.prefab) {
        for (p, face) in d.take_walls(turrets) {
            let facing = d.facing(face);
            let cell = Cell {
                kind,
                data: value | (d.on_wall(face) << 24),
                light: 0,
            };
            d.put(p, cell, Some(vec![0x1E]));
            sites.turrets.push(TurretSite {
                cell: d.world(p),
                facing: facing as u8,
            });
        }
    }
    for (name, &n) in &row.plants {
        d.plants(name, n.round() as u32);
    }
    for quota in [&data.coins.small, &data.coins.hidden] {
        for p in d.take(&kit.floors, quota.at(room.tier)) {
            d.coin(p, &quota.prefab, sites);
        }
    }
    if let Some(end) = end {
        hoard(&mut d, room, &row, end, sites);
    }
    d.tier_ore(&row, None);
    spawners(&mut d, sites);
    d.puts
}

/// The kit's markers: the role's light, the rocks.
fn markers(d: &mut Dresser<'_>, room: &Room) {
    let data = d.data;
    let light = if room.signed {
        &data.roles.branch
    } else {
        &data.roles.main
    };
    if let Some((kind, value)) = d.material(&light.prefab) {
        let value = light.value.unwrap_or(value);
        let spots: Vec<[i32; 3]> = d.kit.markers(light.marker).collect();
        for p in spots {
            let cell = Cell {
                kind,
                data: value | (d.b << 27),
                light: 0,
            };
            let mut body = record(&light.prefab);
            body.push(0x1E);
            d.put(p, cell, Some(body));
        }
    }
    let glow = &data.markers.glow;
    let stamps: Vec<_> = (glow.stamps.iter())
        .filter_map(|name| d.kits.airlocks.get(name))
        .collect();
    let spots: Vec<[i32; 3]> = d.kit.markers(glow.marker).collect();
    for p in spots {
        if stamps.is_empty() || d.dice.unit() >= glow.share {
            continue;
        }
        let stamp = stamps[d.dice.below(stamps.len() as u64) as usize];
        let turns = d.quarter();
        let at = d.orient.place(p);
        for (q, (cell, body)) in super::airlocks::place(stamp, at, turns, glow.bits) {
            let family = d.orient.unplace(q);
            if q.iter().all(|v| (0..EDGE).contains(v)) && d.free(family) {
                d.used.insert(family);
                d.puts.insert(q, (cell, body));
            }
        }
    }
}

/// The still milk on its markers, flowed to rest over the kit's free air (the delve's flow).
fn milk(d: &mut Dresser<'_>) {
    let milk = d.data.markers.milk;
    let sources: Vec<[i32; 3]> = (d.kit.markers(milk.marker))
        .filter(|&p| d.free(p))
        .collect();
    if sources.is_empty() {
        return;
    }
    let row = LiquidRow {
        still: milk.still,
        flowing: milk.flowing,
        bits: 0,
        flowed: 0,
        glow: 0,
    };
    let sheet = crate::data::Data::builtin()
        .liquids()
        .sheet(milk.still)
        .unwrap_or(Sheet {
            lowest: 1,
            levels: true,
            falls: true,
            stands: 0,
        });
    let rules = &crate::delves::DelveData::builtin().dressing.liquid;
    let open = |p: [i32; 3]| p.iter().all(|v| (0..EDGE).contains(v)) && d.free(p);
    let flowed = liquid::flow(&sources, &row, sheet, rules, &open);
    let b = d.b;
    let still = |covered: bool| Cell {
        kind: milk.still,
        data: (b << 27) | if covered { rules.covered } else { 0 },
        light: 0,
    };
    let covered: HashSet<[i32; 3]> = flowed.covered.iter().copied().collect();
    for &p in &sources {
        let cell = still(covered.contains(&p));
        d.put(p, cell, None);
    }
    for (p, kind, word) in flowed.cells {
        let cell = Cell {
            kind,
            data: word,
            light: 0,
        };
        d.put(p, cell, None);
    }
}

/// An end's hoard and egg.
fn hoard(d: &mut Dresser<'_>, room: &Room, row: &TierRow, end: EndDraw, sites: &mut CaveSites) {
    let (data, kit) = (d.data, d.kit);
    let spots: Vec<[i32; 3]> = kit.markers(data.markers.hoard).collect();
    if end.egg {
        let at = spots.iter().copied().find(|&p| d.free(p));
        let at = at.or_else(|| d.take(&kit.floors, 1).first().copied());
        if let Some(p) = at {
            d.coin(p, &data.ends.egg.prefab, sites);
        }
    }
    match end.hoard {
        Some(Hoard::Crystals) => {
            let [low, high] = data.hoard.crystals.count;
            let n = low + d.dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
            let prefabs: Vec<(&str, f64)> = (data.hoard.crystals.prefabs.iter())
                .map(|(prefab, &share)| (prefab.as_str(), share))
                .collect();
            let mut cells: Vec<[i32; 3]> = spots.into_iter().filter(|&p| d.free(p)).collect();
            let more = n.saturating_sub(cells.len() as u32);
            cells.extend(d.take(&kit.floors, more));
            let more = n.saturating_sub(cells.len() as u32);
            cells.extend(d.take(&kit.ceilings, more));
            for p in cells.into_iter().take(n as usize) {
                if let Some(k) = d.dice.weighted(&prefabs) {
                    d.coin(p, prefabs[k].0, sites);
                }
            }
        }
        Some(Hoard::Ore) => {
            let [low, high] = data.hoard.ore;
            let total = low + d.dice.below(u64::from(high.saturating_sub(low)) + 1) as u32;
            d.tier_ore(row, Some(total));
        }
        Some(Hoard::Plants) => {
            let tier = usize::from(room.tier.max(1)) - 1;
            if let Some(counts) = data.hoard.plant_counts.get(tier) {
                for (name, &n) in counts {
                    d.plants(name, n);
                }
            } else {
                let total = data.hoard.plants.get(tier).copied().unwrap_or(0);
                let sum: f64 = row.plants.values().sum();
                for (name, &n) in &row.plants {
                    let count = (f64::from(total) * n / sum.max(1.0)).round() as u32;
                    d.plants(name, count);
                }
            }
        }
        None => {}
    }
}

/// The flowers' sites on walls and the critters' on floors (never cells).
fn spawners(d: &mut Dresser<'_>, sites: &mut CaveSites) {
    let data = d.data;
    let rule = &data.spawners;
    let site = |d: &Dresser<'_>, p: [i32; 3]| {
        let [x, y, z] = d.world(p);
        [x as f32 + 0.5, y as f32, z as f32 + 0.5]
    };
    for (p, _) in d.take_walls(rule.flowers.n) {
        d.used.insert(p);
        sites.spawners.push(SpawnerSite {
            pos: site(d, p),
            prefab: rule.flowers.prefab.clone(),
            flower: true,
        });
    }
    let species: Vec<(&str, f64)> = (rule.critters.species.iter())
        .map(|(name, &weight)| (name.as_str(), weight))
        .collect();
    let kit = d.kit;
    for p in d.take(&kit.floors, rule.critters.n) {
        let Some(k) = d.dice.weighted(&species) else {
            break;
        };
        d.used.insert(p);
        sites.spawners.push(SpawnerSite {
            pos: site(d, p),
            prefab: format!("{}{}", rule.critters.prefix, species[k].0),
            flower: false,
        });
    }
}
