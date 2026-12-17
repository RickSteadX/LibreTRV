//! A gem world's dungeons: the adventure2 kit rules (notes/sky/plan.md U3) and the Drowned World's
//! structures (notes/water/plan.md D10), for a world whose file has a `placement` block
//! ([`GemRules`]). Its zones' lists say what stands ([`KitList::of`]):
//!
//! - **Larges.** A hex holds one where [`holds_large`] says, its plug on its site's 128-square's
//!   centre ([`square_centre`]) at the median top of the square, the sea's where it covers it, + 1,
//!   within the file's `large_plug` range; its root's turn drawn; placed whole, its record at its
//!   union box's centre (OBSERVED, notes/water/gap-1-4.md section 5, notes/sky/gap-1-1.md
//!   sections 3-4).
//! - **Lairs.** The biome row's count, each a kit of the zone's lair layers (f9) on a ring anchor
//!   ([`ring_anchor`]) inside the hex's straight cell, off a Large's square, its plug at the median
//!   top 2 blocks around it + 1 and its record its quest spot, records `spacing` apart, a land
//!   lair's ring at most `wet_ring` sea (OBSERVED, gap-1-4 section 6).
//! - **Outposts.** The flood pad on a ring anchor whose ring is mostly sea, near land, a Poisson
//!   count of the zone's rate a hex (gap-1-4 section 8).
//! - **Dragon lairs.** A `lair` list's one piece alone in each hex of its zone, on the site's
//!   square's centre, buried at the median natural floor around it + 1 (water/plan.md D10).
//! - **Trader ships.** A `ships` layer's kits ([`ShipRules`]) in a share of its zone's hexes but
//!   the odd/odd ones, at most one a 128-square about the site, each on its square's ring
//!   anchor, its plug at the median top 2 blocks around it + 1, apart from the hex's other ships
//!   and its lairs' records; no map record and no mob, its merchants its blueprints' objects
//!   (OBSERVED, notes/water/gap-2-5.md section 3, ships-traders.md section 3; water/plan.md D13b).
//! - **Props.** The UGC blueprints of a zone's props layers ([`PropRules`]), a Poisson count a
//!   hex, more in an alternate ground's (a shallow hex), each on a ring anchor its origin, its
//!   ring 2 mostly dry, apart from the hex's records, clear of what stands; its lowest layer on
//!   the median top 2 blocks around it; no map record and no mob (OBSERVED, notes/water/gap-2-5.md
//!   section 6; water/plan.md D13a).
//!
//! No neighbour's draw weighs on a hex's: its lairs, ships and props keep inside its cell.
//!
//! An island world (the Cursed Skylands, notes/sky/plan.md U9) reads its sky's land in place of a
//! sea: a Large's plug on its slab's natural top at its square's centre, within `large_plug`, none
//! over the void; a lair layer with a row of its own ([`LayerLairs`]) its own count a hex and
//! height rule; a lair's plug on the median, over the block columns 1 to 2 around it, of the top of
//! the natural segment nearest its anchor's natural top ([`nearest_top`]), + 1; its anchor on land
//! and its ring at least `land_ring` land; an `air` layer's record at a height its deciles draw,
//! the lair refused where a block column of it holds natural ground from its lowest cell to its
//! highest or touching them, so that no island is cut and no portal lands in its stone (OBSERVED,
//! notes/sky/gen-radiant.md sections 16 and 19: the captured lair whose box overlaps an island
//! touches no natural cell; the touch INFERRED).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use libretrv_content::dungeon::{Kit, KitLimits, load_poi};
use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::{ASSEMBLY_TRIES, Drawn, LARGE_SQUARE, site_count, unit};
use crate::adventure::AdventureGround;
use crate::dungeons::{KitClass, Layout, Placed, PlacedDungeon, assemble, turn};
use crate::worldgen::mix;
use crate::worlds::official::KitList;
use crate::worlds::{Realm, ZoneRecipe, ZoneRole};
use crate::zones::{Hex, Placement};

/// A gem world's file's `placement` block: where its kits stand (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemRules {
    /// Its lairs'.
    pub lairs: LairRules,
    /// Its Larges' plug heights.
    pub large_plug: PlugRange,
    /// Its outposts', where its zones list them.
    #[serde(default)]
    pub outposts: Option<OutpostRules>,
    /// Its trader ships', where its zones list a ships layer ([`KitList::Ships`]).
    #[serde(default)]
    pub ships: Option<ShipRules>,
    /// Its cornerstone lots' ([`crate::adventure::lots`]), else the adventure worlds' rules.
    #[serde(default)]
    pub lots: Option<crate::adventure::lots::LotRules>,
    /// Its UGC props', where its zones list a props layer.
    #[serde(default)]
    pub props: Option<PropRules>,
    /// An island world's cornerstone lots ([`crate::adventure::lots::IslandLots`]).
    #[serde(default)]
    pub island_lots: Option<crate::adventure::lots::IslandLots>,
}

/// Where a gem world's UGC props stand (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropRules {
    /// Their origins' anchors, as lairs' are ([`ring_anchor`]): the ring, the inset in the hex's
    /// straight cell, `spacing` from the hex's records, `large_clear` from a Large's square's
    /// centre, and the anchors a prop draws.
    pub anchors: LairRules,
    /// The mean count a hex, a Poisson draw.
    pub per_hex: HexRates,
    /// The most share of a prop's ring under the sea.
    pub wet_ring: f64,
    /// The props of each f9 layer, by its path: each pad's path (data/kits.yaml
    /// `spawn_shrines.pads`) and its weight.
    pub layers: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(rename = "src")]
    _src: String,
}

/// A mean count a hex: in a hex of its zone's own ground, and in one of an alternate ground.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HexRates {
    /// In its zone's own ground.
    pub plain: f64,
    /// In an alternate ground (a shallow hex of the Drowned World).
    pub shallow: f64,
}

/// Where a gem world's trader ships stand (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShipRules {
    /// Their plugs' anchors, as lairs' are ([`ring_anchor`]): the ring, the inset in the hex's
    /// straight cell, `spacing` from the hex's other ships, `large_clear` from a Large's square's
    /// centre, and the anchors a square draws.
    pub anchors: LairRules,
    /// How far from a lair's record a plug lies at least, in x and z.
    pub lair_clear: i32,
    /// The share of a zone's hexes that hold ships.
    pub hexes: f64,
    /// The chance a 128-square of such a hex holds one.
    pub square: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// Where a gem world's lairs stand.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LairRules {
    /// The ring their anchors lie on.
    pub ring: Ring,
    /// How far inside its hex's straight cell an anchor lies at least.
    pub inset: f64,
    /// How far apart their records stand at least, in x and z.
    pub spacing: i32,
    /// How far from a Large's square's centre an anchor lies at least, the larger of x and z.
    pub large_clear: i32,
    /// The anchors a site draws.
    pub tries: u32,
    /// The most share of a lair's ring 2 under the sea, where set, but for the kits of
    /// `sea_layers`: a land lair stands on land.
    #[serde(default)]
    pub wet_ring: Option<f64>,
    /// The lair layers (f9) whose kits stand on the sea.
    #[serde(default)]
    pub sea_layers: Vec<String>,
    /// How far apart their anchors stand at least, the larger of x and z (0 for no bound).
    #[serde(default)]
    pub anchor_spacing: i32,
    /// In an island world, the least share of a lair's ring over land, its anchor on land.
    #[serde(default)]
    pub land_ring: Option<f64>,
    /// The lair layers (f9) with a count and height rule of their own, by path.
    #[serde(default)]
    pub layers: BTreeMap<String, LayerLairs>,
    #[serde(rename = "src")]
    _src: String,
}

/// A lair layer's own rule ([`LairRules::layers`]): its count a hex, drawn evenly from its least to
/// its most, and where its lairs' records stand.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerLairs {
    /// In a hex of its zone's own ground.
    pub per_hex: [u64; 2],
    /// In a hex of an alternate ground, where it differs.
    #[serde(default)]
    pub alt: Option<[u64; 2]>,
    /// The record's height in the air by deciles, where its lairs stand in the air.
    #[serde(default)]
    pub air: Option<[f64; 11]>,
    #[serde(rename = "src")]
    _src: String,
}

/// The ring of a 128-square anchors lie on: `radius` from its centre the larger of x and z, up to
/// `slack` off it, the other axis within `span` of the square.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ring {
    /// Its distance from the square's centre.
    pub radius: i32,
    /// How far off it an anchor may lie.
    pub slack: i32,
    /// The free axis's range in the square.
    pub span: [i32; 2],
}

/// The range a Large's plug height keeps within.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlugRange {
    /// Its least.
    pub least: i32,
    /// Its most.
    pub most: i32,
    #[serde(rename = "src")]
    _src: String,
}

/// Where a gem world's outposts stand.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutpostRules {
    /// The share of its ring under the sea, least and most.
    pub wet_ring: [f64; 2],
    /// How far from dry land it stands, least and most.
    pub land_distance: [i32; 2],
    /// How far from another outpost it stands at least.
    pub spacing: i32,
    /// The mean count a hex, by its zone's biome.
    pub rate: BTreeMap<String, f64>,
    /// The anchors an outpost draws.
    pub tries: u32,
    #[serde(rename = "src")]
    _src: String,
}

/// The zone f22 of a zone whose odd hexes hold Larges (OBSERVED, both gem worlds: the weighted
/// zones of f22 2 hold them, those of f22 1 none; notes/sky/layout.md section 3).
pub const LARGE_F22: i32 = 2;

/// What the Large rule reads of a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LargeFlags {
    /// Its placement is weighted (mode 2).
    pub weighted: bool,
    /// Its f22.
    pub f22: i32,
    /// Its dungeon list (f8) has a Large row ([`KitList::Large`]).
    pub listed: bool,
}

impl LargeFlags {
    /// `zone`'s flags, `listed` whether its list has a Large row.
    #[must_use]
    pub fn of(zone: &ZoneRecipe, listed: bool) -> Self {
        Self {
            weighted: zone.rule.placement == Placement::Weighted,
            f22: zone.official.map_or(0, |official| official.f22),
            listed,
        }
    }
}

/// Whether `hex`, of a zone of `flags`, holds a Large: both its coordinates odd, its zone
/// weighted, of f22 [`LARGE_F22`] and listing Larges (OBSERVED: 9 of 9 covered odd-odd hexes of
/// the Skylands' zones 6-10 and 16 of 16 of the Drowned World's zones 1-4 held one, no other hex;
/// a zone's f21 is not in it, notes/sky/gap-1-1.md section 2).
#[must_use]
pub fn holds_large(hex: Hex, flags: LargeFlags) -> bool {
    let odd = |v: i32| v.rem_euclid(2) == 1;
    odd(hex.q) && odd(hex.r) && flags.weighted && flags.f22 == LARGE_F22 && flags.listed
}

/// The centre column of the world-aligned 128-square holding `site` (OBSERVED 10 of 10 Skylands
/// and 16 of 16 Drowned World Larges' plugs, notes/sky/gap-1-1.md section 3).
#[must_use]
pub fn square_centre(site: [f32; 2]) -> [i32; 2] {
    // Within the world: the conversion is exact after the floor.
    site.map(|v| (v.floor() as i32).div_euclid(LARGE_SQUARE) * LARGE_SQUARE + LARGE_SQUARE / 2)
}

/// An anchor on `ring` of the square whose lowest corner is `low`, by the draws `words`: one of
/// its four sides, the free axis within the span, up to the slack off the side.
#[must_use]
pub fn ring_anchor(ring: Ring, low: [i32; 2], words: [u64; 3]) -> [i32; 2] {
    let half = LARGE_SQUARE / 2;
    // At most a few hundred each: the conversions are exact.
    let side = (words[0] % 4) as i32;
    let line = half + if side < 2 { -ring.radius } else { ring.radius };
    let [a, b] = ring.span;
    let free = a + (words[1] % (b - a + 1).unsigned_abs() as u64) as i32;
    let off = (words[2] % (2 * ring.slack + 1).unsigned_abs() as u64) as i32 - ring.slack;
    if side % 2 == 0 {
        [low[0] + line + off, low[1] + free]
    } else {
        [low[0] + free, low[1] + line + off]
    }
}

/// Whether the column `(x, z)` lies on `ring` of its 128-square ([`ring_anchor`]'s).
#[must_use]
pub fn on_ring(ring: Ring, [x, z]: [i32; 2]) -> bool {
    let half = LARGE_SQUARE / 2;
    let [lx, lz] = [x, z].map(|v| v.rem_euclid(LARGE_SQUARE));
    let lines = [half - ring.radius, half + ring.radius];
    let near = |v: i32| lines.iter().any(|line| (v - line).abs() <= ring.slack);
    let within = |v: i32| (ring.span[0]..=ring.span[1]).contains(&v);
    (near(lx) && within(lz)) || (near(lz) && within(lx))
}

/// A Poisson draw of `mean` by the uniform `u` (INFERRED: the outposts' count a hex, 0 to 2 seen).
pub(crate) fn poisson(mean: f64, u: f64) -> u64 {
    let (mut k, mut p) = (0, (-mean).exp());
    let mut sum = p;
    while u > sum && k < 8 {
        k += 1;
        p *= mean / k as f64;
        sum += p;
    }
    k
}

/// The kit of `pool` drawn by `u`, its weights over the kits `named` finds.
fn pool_kit<'a>(
    pool: &[(String, f64)],
    named: impl Fn(&str) -> Option<&'a Arc<Kit>>,
    u: f64,
) -> Option<&'a Arc<Kit>> {
    let known: Vec<(&Arc<Kit>, f64)> = (pool.iter())
        .filter_map(|(name, weight)| Some((named(name)?, *weight)))
        .collect();
    let total: f64 = known.iter().map(|(_, weight)| weight).sum();
    let mut left = u * total;
    for &(kit, weight) in &known {
        if left < weight {
            return Some(kit);
        }
        left -= weight;
    }
    known.last().map(|&(kit, _)| kit)
}

/// The layout of the one-piece `kit` turned `turns`, its plug on its origin.
pub(crate) fn lone_layout(kit: &Kit, turns: u8) -> Option<Layout> {
    let plug = turn(kit.pieces.first()?.shape.plug.pos, turns);
    Some(Layout {
        placed: vec![Placed {
            piece: 0,
            turns,
            offset: plug.map(|v| -v),
        }],
        queries: 0,
    })
}

/// The top of the natural segment of `column` (its cells rising: runs of cells but liquids, the
/// runs touching joined) nearest the height `reference`, the higher of two as near; `None` for a
/// column of none (OBSERVED, notes/sky/gap-1-6.md section 3.3: the lairs' plugs fit the merged
/// segment nearest the plug, rings 1 and 2; the reference the anchor's natural top, ours).
#[must_use]
pub fn nearest_top(column: &[(i32, Cell)], reference: i32) -> Option<i32> {
    let mut best: Option<(i32, i32)> = None;
    let mut run: Option<(i32, i32)> = None;
    let solid = column
        .iter()
        .filter(|(_, cell)| !crate::block_kinds::liquid(cell.kind));
    let mut close = |(low, high): (i32, i32)| {
        let off = (low - reference).max(reference - high).max(0);
        if best.is_none_or(|(near, _)| off <= near) {
            best = Some((off, high));
        }
    };
    for &(y, _) in solid {
        run = match run {
            Some((low, high)) if y == high + 1 => Some((low, y)),
            Some(done) => {
                close(done);
                Some((y, y))
            }
            None => Some((y, y)),
        };
    }
    if let Some(done) = run {
        close(done);
    }
    best.map(|(_, top)| top)
}

impl AdventureGround {
    /// Its file's `placement` where it is a gem world's (module docs).
    #[must_use]
    pub fn gem_rules(&self) -> Option<&'static GemRules> {
        match self.recipe.realm {
            Realm::Adventure2(key) => key.file().placement.as_ref(),
            _ => None,
        }
    }

    /// What stands for `list`, a zone's f8 or f9 path, in this world ([`KitList::of`]).
    pub(crate) fn list_of(&self, list: &str) -> Option<KitList> {
        let own = match self.recipe.realm {
            Realm::Adventure2(key) => Some(&key.file().lists),
            _ => None,
        };
        KitList::of(own, list)
    }

    /// Whether its pads' carves stand as fake air: a gem world's on the sea (UNKNOWN for an island
    /// world's pads; plain air keeps its sky's columns' air, ours).
    pub(crate) fn fake_air(&self) -> bool {
        self.gem_rules().is_some() && self.sky.is_none()
    }

    /// The top of the column `(x, z)`: its natural ground's, the sea's where it covers it.
    pub(crate) fn sea_top(&self, x: i32, z: i32) -> i32 {
        if self.under_sea(x, z) {
            self.sea_level()
        } else {
            self.natural_at(x, z).height
        }
    }

    /// The column of `hex`'s Large's plug in a gem world, where it holds one by the rule
    /// ([`holds_large`], [`square_centre`]), its kits not read.
    #[must_use]
    pub fn gem_large_column(&self, hex: Hex) -> Option<[i32; 2]> {
        self.gem_rules()?;
        let zone = &self.recipe.zones[self.zone_of(hex)?];
        let listed = matches!(self.list_of(zone.dungeon_list), Some(KitList::Large(_)));
        let holds = zone.role == ZoneRole::Biome && holds_large(hex, LargeFlags::of(zone, listed));
        holds.then(|| square_centre(self.layout.site(hex)))
    }

    /// The column of `hex`'s dragon lair's plug in a gem world, where its zone's list stands one
    /// ([`KitList::Lair`]): its site's square's centre.
    #[must_use]
    pub fn gem_dragon_column(&self, hex: Hex) -> Option<[i32; 2]> {
        self.gem_rules()?;
        let zone = &self.recipe.zones[self.zone_of(hex)?];
        let lair = matches!(self.list_of(zone.dungeon_list), Some(KitList::Lair { .. }));
        lair.then(|| square_centre(self.layout.site(hex)))
    }

    /// The draws of `hex`'s gem dungeons.
    fn gem_draw(&self, hex: Hex, salt: u64) -> u64 {
        mix(self.seed ^ mix(0x6E_D000 ^ salt ^ mix(hex.q as u64 ^ mix(hex.r as u64))))
    }

    /// `hex`'s Large in a gem world (module docs).
    pub(super) fn gem_large(&self, hex: Hex) -> Option<PlacedDungeon> {
        let rules = self.gem_rules()?;
        let [x, z] = self.gem_large_column(hex)?;
        let zone = &self.recipe.zones[self.zone_of(hex)?];
        let Some(KitList::Large(pool)) = self.list_of(zone.dungeon_list) else {
            return None;
        };
        let kits = &self.dungeons.kits;
        let kit = pool_kit(&pool, |name| kits.named(name), unit(self.gem_draw(hex, 1)))?;
        let layout = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, self.gem_draw(hex, 3 + n)))?;
        let plug = match self.sky.as_ref() {
            // On its slab's natural top at its anchor, none over the void (INFERRED,
            // notes/sky/gap-1-6.md section 3.7: the rule UNKNOWN, plugs at 82 to 95).
            Some(sky) => sky.land().natural_top(x, z)?.0,
            None => {
                // The square's tops every 8 blocks.
                let low = [x, z].map(|v| v - LARGE_SQUARE / 2);
                let steps = (0..LARGE_SQUARE / 8).map(|k| 8 * k + 4);
                let mut tops: Vec<i32> = (steps.clone())
                    .flat_map(|dx| steps.clone().map(move |dz| [low[0] + dx, low[1] + dz]))
                    .map(|[x, z]| self.sea_top(x, z))
                    .collect();
                tops.sort_unstable();
                tops[tops.len() / 2] + 1
            }
        };
        let plug = plug.clamp(rules.large_plug.least, rules.large_plug.most);
        let placed = PlacedDungeon::new(Arc::clone(kit), layout, [x, 0, z]);
        let placed = placed.with_class(KitClass::Large).on_sea(plug - 1);
        Some(placed.with_whole_spans().with_box_record())
    }

    /// `hex`'s dungeons in a gem world (module docs; [`Drawn`]).
    pub(super) fn gem_dungeons(&self, hex: Hex, rules: &GemRules) -> Drawn {
        let mut drawn = Drawn {
            air: true,
            ..Drawn::default()
        };
        let Some(zone) = self.zone_of(hex) else {
            return drawn;
        };
        let zone = &self.recipe.zones[zone];
        if zone.role != ZoneRole::Biome {
            return drawn;
        }
        if let Some(KitList::Lair { kit, piece }) = self.list_of(zone.dungeon_list) {
            drawn.large = self.dragon_lair(hex, &kit, &piece).map(Arc::new);
            return drawn;
        }
        drawn.large = self.large_of(hex);
        let mut placed: Vec<Arc<PlacedDungeon>> = drawn.large.iter().cloned().collect();
        for outpost in self.gem_outposts(hex, zone, rules, &placed) {
            let outpost = Arc::new(outpost);
            drawn.lairs.push((0, Arc::clone(&outpost)));
            placed.push(outpost);
        }
        // The zone's lair layers' kits, those that stand on the sea, and its layer's own rule.
        let (mut pool, mut on_sea) = (Vec::new(), Vec::new());
        for layer in &zone.layers {
            if let Some(KitList::Lairs(kits)) = self.list_of(layer) {
                if rules.lairs.sea_layers.iter().any(|sea| sea == layer) {
                    on_sea.extend(kits.iter().map(|(name, _)| name.clone()));
                }
                pool.extend(kits);
            }
        }
        let own = (zone.layers.iter()).find_map(|layer| rules.lairs.layers.get(*layer));
        let kits = &self.dungeons.kits;
        let draw = |salt: u64| self.gem_draw(hex, 0x1A1E ^ salt);
        let count = match own {
            Some(own) => {
                let alt = self.ground_of(hex) != self.zone_of(hex);
                let [least, most] = own.alt.filter(|_| alt).unwrap_or(own.per_hex);
                least + draw(0xC0_4E7) % (most.saturating_sub(least) + 1)
            }
            None => site_count(&self.dungeons.rows[&zone.biome], draw),
        };
        let air = own.and_then(|own| own.air.as_ref());
        let mut records: Vec<[i32; 3]> = Vec::new();
        for site in 0..count {
            let draw = |salt: u64| draw(mix(0x517E ^ site) ^ salt);
            let Some(kit) = pool_kit(&pool, |name| kits.named(name), unit(draw(1))) else {
                continue;
            };
            let Some(layout) = (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n))) else {
                continue;
            };
            let wet_most = (!on_sea.contains(&kit.name)).then_some(rules.lairs.wet_ring);
            let lair = (0..u64::from(rules.lairs.tries)).find_map(|n| {
                let words = [0, 1, 2].map(|k| draw(0x100 + 3 * n + k));
                let [x, z] = self.gem_anchor(hex, &rules.lairs, words)?;
                let apart = |other: &Arc<PlacedDungeon>| {
                    let [ox, _, oz] = other.origin;
                    let lair = other.class == KitClass::Lair;
                    !lair || (x - ox).abs().max((z - oz).abs()) >= rules.lairs.anchor_spacing
                };
                if !placed.iter().all(apart) {
                    return None;
                }
                let lair = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z]);
                let lair = lair.with_class(KitClass::Lair).with_quest_record();
                let lair = match (air, self.sky.as_ref()) {
                    // Its record at a height its deciles draw, in the air.
                    (Some(air), _) => {
                        let y = crate::adventure::sky::land::percentile(air, unit(draw(0x200 + n)));
                        let record = lair.record_spot()[1];
                        // Within the world's height: the conversion is exact.
                        lair.at_height(y.round() as i32 - record)
                    }
                    (None, Some(sky)) => {
                        let top = self.island_top(sky, &lair, rules.lairs.land_ring)?;
                        lair.on_sea(top).with_whole_spans()
                    }
                    (None, None) => {
                        let ring = self.rings_of(&lair, &[2]);
                        if let Some(most) = wet_most.flatten() {
                            let wet = ring.iter().filter(|&&[x, z]| self.under_sea(x, z)).count();
                            // A ring of a few hundred columns: the conversions are exact.
                            if wet as f64 > most * ring.len() as f64 {
                                return None;
                            }
                        }
                        let mut tops: Vec<i32> = (ring.into_iter())
                            .map(|[x, z]| self.sea_top(x, z))
                            .collect();
                        tops.sort_unstable();
                        let top = *tops.get(tops.len() / 2)?;
                        lair.on_sea(top).with_whole_spans()
                    }
                };
                self.in_height(&lair).ok()?;
                let [rx, _, rz] = lair.record_spot();
                let spaced = |&[ox, _, oz]: &[i32; 3]| {
                    f64::from(rx - ox).hypot(f64::from(rz - oz)) >= f64::from(rules.lairs.spacing)
                };
                let (low, high) = lair.extent();
                let clear = placed.iter().all(|other| !other.meets(low, high, 1));
                if !(records.iter().all(spaced) && clear) {
                    return None;
                }
                let island_cut = air.is_some()
                    && self
                        .sky
                        .as_ref()
                        .is_some_and(|sky| self.meets_land(sky, &lair));
                (!island_cut).then_some(lair)
            });
            if let Some(lair) = lair.map(Arc::new) {
                records.push(lair.record_spot());
                drawn.lairs.push((0, Arc::clone(&lair)));
                placed.push(lair);
            }
        }
        if let Some(ships) = &rules.ships {
            for ship in self.gem_ships(hex, zone, ships, &placed, &records) {
                let ship = Arc::new(ship);
                drawn.lairs.push((0, Arc::clone(&ship)));
                placed.push(ship);
            }
        }
        if let Some(props) = &rules.props {
            for prop in self.gem_props(hex, props, &placed) {
                drawn.lairs.push((0, Arc::new(prop)));
            }
        }
        drawn
    }

    /// The lowest corner of the `k`th of the nine 128-squares about `hex`'s site's (0 to 8, x
    /// first).
    fn square_about(&self, hex: Hex, k: u64) -> [i32; 2] {
        let [i, j] = square_centre(self.layout.site(hex)).map(|v| v - LARGE_SQUARE / 2);
        // Three squares a side: the conversions are exact.
        let low = [
            i + (k % 3) as i32 * LARGE_SQUARE,
            j + (k / 3 % 3) as i32 * LARGE_SQUARE,
        ];
        low.map(|v| v - LARGE_SQUARE)
    }

    /// The top a lair `lair` stands on in an island world (module docs): the median, over the block
    /// columns 1 to 2 around its footprints, of the top of the natural segment nearest its anchor's
    /// natural top ([`nearest_top`]); `None` where its anchor stands over the void or less than
    /// `land` of those columns hold land.
    fn island_top(
        &self,
        sky: &crate::adventure::sky::SkyGround,
        lair: &PlacedDungeon,
        land: Option<f64>,
    ) -> Option<i32> {
        let [x, _, z] = lair.origin;
        let (reference, _) = sky.land().natural_top(x, z)?;
        let ring = self.rings_of(lair, &[1, 2]);
        let mut tops: Vec<i32> = (ring.iter())
            .filter_map(|&[x, z]| nearest_top(&sky.land().column(x, z), reference))
            .collect();
        // A ring of a few hundred columns: the conversions are exact.
        if (tops.len() as f64) < land.unwrap_or(0.0) * ring.len() as f64 {
            return None;
        }
        tops.sort_unstable();
        tops.get(tops.len() / 2).copied()
    }

    /// Whether a lair in the air, `lair`, meets the natural ground of an island world, its ore
    /// included: a natural cell in one of its block columns from its lowest cell or carve to its
    /// highest, the air its stamp fills between them ([`PlacedDungeon::cells`]), or touching them
    /// over or under (module docs). One whose pieces do not read meets it.
    fn meets_land(&self, sky: &crate::adventure::sky::SkyGround, lair: &PlacedDungeon) -> bool {
        let Ok(cells) = lair.cells(self.dungeons.kits.source().as_ref(), true) else {
            return true;
        };
        cells.spans().any(|((x, z), [low, high])| {
            (sky.natural(x, z).iter()).any(|&(y, _)| (low - 1..=high + 1).contains(&y))
        })
    }

    /// An anchor of `hex` by the draws `words` ([`ring_anchor`]) on a square about its site, where
    /// it lies `rules`' inset inside the hex's straight cell and clear of the Larges' squares near.
    pub(super) fn gem_anchor(
        &self,
        hex: Hex,
        rules: &LairRules,
        words: [u64; 3],
    ) -> Option<[i32; 2]> {
        self.anchor_on(
            hex,
            rules,
            self.square_about(hex, (words[0] >> 8) % 9),
            words,
        )
    }

    /// [`AdventureGround::gem_anchor`] on the square whose lowest corner is `low`.
    pub(super) fn anchor_on(
        &self,
        hex: Hex,
        rules: &LairRules,
        low: [i32; 2],
        words: [u64; 3],
    ) -> Option<[i32; 2]> {
        let [x, z] = ring_anchor(rules.ring, low, words);
        let [px, pz] = [x, z].map(|v| v as f32 + 0.5);
        if self.layout.cell_at(px, pz) != hex
            || self.layout.border_distance(hex, px, pz) < rules.inset
        {
            return None;
        }
        let larges = hex
            .within_two()
            .into_iter()
            .filter_map(|h| self.gem_large_column(h));
        let clear = |[cx, cz]: [i32; 2]| (x - cx).abs().max((z - cz).abs()) >= rules.large_clear;
        larges.into_iter().all(clear).then_some([x, z])
    }

    /// The kit a ships or props layer names `name`: an archive kit, else a lone blueprint read as
    /// a pad ([`KitList::Ships`], [`PropRules::layers`]).
    fn ship_kit(&self, name: &str) -> Option<&Arc<Kit>> {
        let pads = self.shrines.outposts.as_ref();
        (self.dungeons.kits.named(name)).or_else(|| pads?.named(name))
    }

    /// `hex`'s trader ships in a gem world, `placed` what stands in it so far and `records` its
    /// lairs' records (module docs).
    pub(super) fn gem_ships(
        &self,
        hex: Hex,
        zone: &ZoneRecipe,
        rules: &ShipRules,
        placed: &[Arc<PlacedDungeon>],
        records: &[[i32; 3]],
    ) -> Vec<PlacedDungeon> {
        let pool = zone
            .layers
            .iter()
            .find_map(|layer| match self.list_of(layer) {
                Some(KitList::Ships(pool)) => Some(pool),
                _ => None,
            });
        let odd = |v: i32| v.rem_euclid(2) == 1;
        let draw = |salt: u64| self.gem_draw(hex, 0x5_41B5 ^ salt);
        let Some(pool) = pool.filter(|_| !(odd(hex.q) && odd(hex.r))) else {
            return Vec::new();
        };
        if unit(draw(0)) >= rules.hexes {
            return Vec::new();
        }
        let at = &rules.anchors;
        let mut ships: Vec<PlacedDungeon> = Vec::new();
        for k in 0..9 {
            let draw = |salt: u64| draw(mix(0x5C0A ^ k) ^ salt);
            if unit(draw(0)) >= rules.square {
                continue;
            }
            let Some(kit) = pool_kit(&pool, |name| self.ship_kit(name), unit(draw(1))) else {
                continue;
            };
            // A lone blueprint turned any way, its plug on its origin; a kit assembled.
            let layout = match &kit.pieces[..] {
                [_] => lone_layout(kit, (draw(2) % 4) as u8),
                _ => (0..ASSEMBLY_TRIES).find_map(|n| assemble(kit, draw(3 + n))),
            };
            let Some(layout) = layout else {
                continue;
            };
            let low = self.square_about(hex, k);
            let ship = (0..u64::from(at.tries)).find_map(|n| {
                let words = [0, 1, 2].map(|i| draw(0x200 + 3 * n + i));
                let [x, z] = self.anchor_on(hex, at, low, words)?;
                let far = |[ox, oz]: [i32; 2], least: i32| {
                    f64::from(x - ox).hypot(f64::from(z - oz)) >= f64::from(least)
                };
                let apart = ships
                    .iter()
                    .all(|o| far([o.origin[0], o.origin[2]], at.spacing));
                if !apart || !records.iter().all(|r| far([r[0], r[2]], rules.lair_clear)) {
                    return None;
                }
                let ship = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z]);
                let ship = ship.with_class(KitClass::Ship);
                let mut tops: Vec<i32> = (self.rings_of(&ship, &[2]).into_iter())
                    .map(|[x, z]| self.sea_top(x, z))
                    .collect();
                tops.sort_unstable();
                let ship = ship.on_sea(*tops.get(tops.len() / 2)?).with_whole_spans();
                self.in_height(&ship).ok()?;
                let (low, high) = ship.extent();
                let clear = placed.iter().all(|other| !other.meets(low, high, 1));
                clear.then_some(ship)
            });
            ships.extend(ship);
        }
        ships
    }

    /// `hex`'s UGC props in a gem world, `placed` what stands in it so far (module docs).
    fn gem_props(
        &self,
        hex: Hex,
        rules: &PropRules,
        placed: &[Arc<PlacedDungeon>],
    ) -> Vec<PlacedDungeon> {
        let Some(zone) = self.zone_of(hex) else {
            return Vec::new();
        };
        let pool: Vec<(String, f64)> = (self.recipe.zones[zone].layers.iter())
            .filter_map(|layer| rules.layers.get(*layer))
            .flatten()
            .map(|(path, &weight)| (path.clone(), weight))
            .collect();
        let at = &rules.anchors;
        let records: Vec<[i32; 3]> = (placed.iter())
            .filter(|d| !d.class.unmapped())
            .map(|d| d.record_spot())
            .collect();
        let shallow = self.ground_of(hex) != Some(zone);
        let mean = if shallow {
            rules.per_hex.shallow
        } else {
            rules.per_hex.plain
        };
        let draw = |salt: u64| self.gem_draw(hex, 0x09_2095 ^ salt);
        let count = if pool.is_empty() {
            0
        } else {
            poisson(mean, unit(draw(0)))
        };
        let mut props: Vec<PlacedDungeon> = Vec::new();
        for k in 0..count {
            let draw = |salt: u64| draw(mix(0x9209 ^ k) ^ salt);
            let Some(kit) = pool_kit(&pool, |name| self.ship_kit(name), unit(draw(1))) else {
                continue;
            };
            // Two bits: the conversion is exact.
            let Some(layout) = lone_layout(kit, (draw(2) & 3) as u8) else {
                continue;
            };
            let prop = (0..u64::from(at.tries)).find_map(|n| {
                let words = [0, 1, 2].map(|i| draw(0x300 + 3 * n + i));
                let [x, z] = self.gem_anchor(hex, at, words)?;
                let far = |&[ox, _, oz]: &[i32; 3]| {
                    f64::from(x - ox).hypot(f64::from(z - oz)) >= f64::from(at.spacing)
                };
                if !records.iter().all(far) {
                    return None;
                }
                let prop = PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z]);
                let prop = prop.with_class(KitClass::Prop);
                let ring = self.rings_of(&prop, &[2]);
                let wet = ring.iter().filter(|&&[x, z]| self.under_sea(x, z)).count();
                if wet as f64 > rules.wet_ring * ring.len() as f64 {
                    return None;
                }
                let mut tops: Vec<i32> =
                    ring.into_iter().map(|[x, z]| self.sea_top(x, z)).collect();
                tops.sort_unstable();
                let median = *tops.get(tops.len() / 2)?;
                // Its lowest layer on the median: its origin that far over its lowest cell.
                let (low, _) = prop.layout.bounds(&prop.kit);
                let prop = prop.on_sea(median - low[1] - 1).with_whole_spans();
                self.in_height(&prop).ok()?;
                let (low, high) = prop.extent();
                let clear = (placed.iter().map(AsRef::as_ref))
                    .chain(&props)
                    .all(|other| !other.meets(low, high, 1));
                clear.then_some(prop)
            });
            props.extend(prop);
        }
        props
    }

    /// `hex`'s outposts in a gem world, `placed` what stands in it so far (module docs).
    fn gem_outposts(
        &self,
        hex: Hex,
        zone: &ZoneRecipe,
        rules: &GemRules,
        placed: &[Arc<PlacedDungeon>],
    ) -> Vec<PlacedDungeon> {
        let Some(at) = &rules.outposts else {
            return Vec::new();
        };
        let word = zone
            .layers
            .iter()
            .find_map(|layer| match self.list_of(layer) {
                Some(KitList::Outposts(word)) => Some(word),
                _ => None,
            });
        let (Some(word), Some(&rate), Some(kits)) = (
            word,
            at.rate.get(zone.biome.name()),
            self.shrines.outposts.as_ref(),
        ) else {
            return Vec::new();
        };
        let path = crate::data::KitData::builtin().spawn_shrines.pad_of(&word);
        let Some(kit) = kits.named(path) else {
            return Vec::new();
        };
        let draw = |salt: u64| self.gem_draw(hex, 0x0B_9057 ^ salt);
        let mut out: Vec<PlacedDungeon> = Vec::new();
        for k in 0..poisson(rate, unit(draw(0))) {
            let draw = |salt: u64| draw(mix(0x5172 ^ k) ^ salt);
            let outpost = (0..u64::from(at.tries)).find_map(|n| {
                let words = [0, 1, 2].map(|i| draw(0x300 + 3 * n + i));
                let [x, z] = self.gem_anchor(hex, &rules.lairs, words)?;
                // Two bits: the conversion is exact.
                let layout = lone_layout(kit, (draw(0x400 + n) & 3) as u8)?;
                let pad = PlacedDungeon::new(Arc::clone(kit), layout, [x, 0, z]);
                let pad = pad.with_class(KitClass::Outpost).on_sea(self.sea_level());
                let spaced = |other: &PlacedDungeon| {
                    let [ox, _, oz] = other.origin;
                    f64::from(x - ox).hypot(f64::from(z - oz)) >= f64::from(at.spacing)
                };
                let (low, high) = pad.extent();
                let clear = placed.iter().all(|other| !other.meets(low, high, 1));
                if !clear || !out.iter().all(spaced) {
                    return None;
                }
                let ring = self.rings_of(&pad, &[2, 4]);
                let wet = ring.iter().filter(|&&[x, z]| self.under_sea(x, z)).count();
                let share = wet as f64 / ring.len().max(1) as f64;
                let land = self.land_distance([x, z], at.land_distance[1]);
                let near = land.is_some_and(|d| d >= at.land_distance[0]);
                (share >= at.wet_ring[0] && share <= at.wet_ring[1] && near)
                    .then(|| pad.with_fake_air())
            });
            out.extend(outpost);
        }
        out
    }

    /// How far from `(x, z)` the nearest dry column lies, read on rings 4 blocks apart, 32 points
    /// a ring, up to `most`; `None` where none lies within it.
    fn land_distance(&self, [x, z]: [i32; 2], most: i32) -> Option<i32> {
        (1..=most / 4).map(|k| 4 * k).find(|&r| {
            (0..32).any(|n| {
                let angle = f64::from(n) / 32.0 * std::f64::consts::TAU;
                // Within a few hundred blocks: the conversions are exact.
                let px = x + (angle.cos() * f64::from(r)).round() as i32;
                let pz = z + (angle.sin() * f64::from(r)).round() as i32;
                !self.under_sea(px, pz)
            })
        })
    }

    /// `hex`'s dragon lair: the piece of `kit` whose name ends `piece`, alone (module docs).
    fn dragon_lair(&self, hex: Hex, kit: &str, piece: &str) -> Option<PlacedDungeon> {
        let [x, z] = self.gem_dragon_column(hex)?;
        let kit = self.piece_kit(kit, piece)?;
        let layout = assemble(&kit, self.gem_draw(hex, 0xD2A6))?;
        let lair = PlacedDungeon::new(kit, layout, [x, 0, z]).with_class(KitClass::Large);
        let mut floors: Vec<i32> = (self.rings_of(&lair, &[2, 4]).into_iter())
            .map(|[x, z]| self.natural_at(x, z).height)
            .collect();
        floors.sort_unstable();
        let floor = *floors.get(floors.len() / 2)?;
        Some(lair.on_sea(floor).with_whole_spans().with_box_record())
    }

    /// The one-piece kit of `name`'s blueprint whose name ends `piece`, read from the kit's folder
    /// once a ground (OBSERVED: the Drowned World's sea dragon lair is `_base_pinzo`, a blueprint
    /// its manifest does not name).
    fn piece_kit(&self, name: &str, piece: &str) -> Option<Arc<Kit>> {
        let key = (name.to_owned(), piece.to_owned());
        let memo = || (self.dungeons.pieces.lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = memo().get(&key) {
            return found.clone();
        }
        let read = || {
            let kit = self.dungeons.kits.named(name)?;
            let folder = kit.pieces.first()?.shape.path.parent()?;
            let ends = format!("{}.blueprint", piece.to_ascii_lowercase());
            let mut files: Vec<PathBuf> = (std::fs::read_dir(folder).ok()?)
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| {
                    let file = path
                        .file_name()
                        .and_then(|f| f.to_str())
                        .unwrap_or_default();
                    file.to_ascii_lowercase().ends_with(&ends)
                })
                .collect();
            files.sort();
            let mut found = load_poi(files.first()?, &KitLimits::DEFAULT).ok()?;
            found.name.clone_from(&kit.name);
            Some(Arc::new(found))
        };
        let found = read();
        memo().insert(key, found.clone());
        found
    }
}
