//! Gardening. A player gardens on its own cornerstone, in a hub or adventure plot, nowhere else. A
//! seed is a block item ([`crate::BlockCatalog::with_plants`]); planted, it stands as a sprout
//! (kind 62) whose cell carries the seed's body ([`crate::Instance::body_at`]). The cornerstone
//! keeps a [`GardenEntry`] per planted cell and saves it in its fixtures column. A sprout grows on
//! the wall clock (`grow`), swept every tuning.yaml `gardening.sweep_ms`; a model cell carries the
//! empty body [`PLANT_BODY`] (FACT, the chunk reader `FUN_14094f170`; OBSERVED, every model cell of
//! the official columns). A garden plant (kind 64) keeps its [`Tending`], its state in its cell's
//! data word ([`Tending::word`]); a watering reaches the plants its [`Reach`] meets, and the client
//! works every timer out itself. A club's world keeps a garden of its own (crate::club_garden).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use libretrv_content::binfab::{self, Field, Object};
use libretrv_content::tables::{
    GardenPlant, Outcome, Period, PlaceableItems, PlacementMaterial, Plants, Sprout, prefab_key,
};
use libretrv_content::varint::zigzag;
use libretrv_store::AccountId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ability_entities::cells::turned;
use crate::adventure::PLANT_BODY;
use crate::block::{Block, BlockCatalog, BlockId, BlockKey};
use crate::block_kinds;
use crate::columns::block_cell;
use crate::content::WorldContent;
use crate::cornerstone::{BAND_BELOW, LOT_DIMS, fixture_id};
use crate::events::EntityId;
use crate::gear::Dice;
use crate::geom::{BlockPos, linear_index};
use crate::objects::ObjectView;

/// The key of a garden element in a cornerstone's fixtures column.
const GARDEN_KEY: &str = "garden";

/// 0x64 s1 f4 bit 2: the client refuses the item in a public world (FACT `FUN_14080cc40`), which
/// every world trvd serves is.
pub(crate) const REFUSED_IN_PUBLIC_WORLDS: i64 = 2;

/// The resource plants' block kind (FACT, `prefabs/blocks/plants`).
pub(crate) const RESOURCE_PLANT_KIND: i64 = 63;

/// The garden plants' block kind (FACT, `prefabs/blocks/gardening`), which lets the sky through.
pub(crate) const GARDEN_PLANT_KIND: i64 = 64;

/// A garden plant's cell data word holds its state from bit 16, its again flag in bit 20 and its
/// facing from bit 27, and has bit 23 set (OBSERVED, 586 plants; the state FACT `FUN_14055c030`).
const STATE_SHIFT: u32 = 16;
const AGAIN_BIT: u32 = 1 << 20;
const PLAYER_PLANT_BIT: u32 = 1 << 23;
const FACING_SHIFT: u32 = 27;

/// The states (FACT writes `FUN_14055ab40`, the withered test `FUN_14055b9d0`): growing (not fully
/// watered, or just harvested), fully watered and waiting for its period, a tag rolled (ready),
/// withered.
const GROWING: u32 = 0;
const WATERED: u32 = 1;
const READY: u32 = 2;
const WITHERED: u32 = 3;

/// A new plant's stamp is its period's start less this, in ms (OBSERVED, 327 bodies).
const STAMP_LEAD: i64 = 1000;

/// The sunlight of a cell under open sky, the most a light bound names.
pub(crate) const OPEN_SKY: u32 = 15;

/// The facing whose upkeep entity stands unturned (OBSERVED, 702 spawns; [`upkeep_view`]): a
/// saved plant's when its save names none.
const UNTURNED: u32 = 2;

/// A planted cell of a cornerstone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GardenEntry {
    /// Its cell in the lot's frame.
    pub cell: [u32; 3],
    /// The seed planted there, which stands as a sprout.
    pub seed: String,
    /// When it was planted, Unix ms.
    pub planted: i64,
    /// What it grew into: the outcome's resource plant, whose break gives its loot, or its
    /// garden plant or decoration, or for a small plant's cell its seed. `None` while a sprout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grown: Option<String>,
    /// A garden plant's upkeep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tending: Option<Tending>,
}

impl GardenEntry {
    /// What it is as `garden.list` counts it: the plant, and its state.
    pub fn counted(&self) -> (&str, &'static str) {
        let state = |tending: &Tending| match tending.state {
            WATERED => "watered",
            READY => "ready",
            WITHERED => "withered",
            _ => "growing",
        };
        match (&self.grown, &self.tending) {
            (Some(plant), Some(tending)) => (plant, state(tending)),
            (Some(plant), None) => (plant, "grown"),
            (None, _) => (&self.seed, "sprout"),
        }
    }

    /// Its element of the fixtures column.
    pub(crate) fn element(&self) -> Value {
        json!({ GARDEN_KEY: self })
    }

    /// The entry an element of the fixtures column holds; `None` for any other element.
    pub(crate) fn of_element(element: &Value) -> Option<Self> {
        Self::deserialize(element.get(GARDEN_KEY)?).ok()
    }
}

/// A garden plant's upkeep: what its cell's body holds but its upkeep entity, its state and its
/// facing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tending {
    /// Its grow start, Unix ms: when it sprouted.
    pub grow: i64,
    /// Its stamp, Unix ms: its last water or roll, else a second before the start of the period it
    /// sprouted in.
    pub stamp: i64,
    /// Its water count.
    pub count: i64,
    /// The harvest tag its roll kept, empty until then.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
    /// Whether it was harvested, so needs its row's waterings again (f10).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
    /// Its state.
    #[serde(default)]
    pub state: u32,
    /// Its facing, 0 to 3.
    #[serde(default = "unturned")]
    pub facing: u32,
}

/// [`Tending::facing`]'s default, [`UNTURNED`].
fn unturned() -> u32 {
    UNTURNED
}

impl Tending {
    /// A plant of `row` sprouted at `grow` (Unix ms) facing `facing`: its stamp a second before its
    /// period's start, nothing given or rolled. `None` for a row without a period (Once and Wild:
    /// event and wild plants, which trvd does not grow).
    pub(crate) fn sprouted(row: &GardenPlant, grow: i64, facing: u32) -> Option<Self> {
        let period = row.period.filter(|period| period.length() > 0)?;
        let mut tending = Self {
            grow,
            stamp: period.start(grow) - STAMP_LEAD,
            count: 0,
            tag: String::new(),
            again: false,
            state: GROWING,
            facing,
        };
        tending.settle(row);
        Some(tending)
    }

    /// A player's record of this plant when it is not shared ([`shared`]): its stamp the grow
    /// start (FACT `FUN_140681310`), nothing given or rolled.
    pub(crate) fn record(&self) -> Self {
        Self {
            grow: self.grow,
            stamp: self.grow,
            count: 0,
            tag: String::new(),
            again: false,
            state: GROWING,
            facing: self.facing,
        }
    }

    /// Whether it withered.
    pub fn withered(&self) -> bool {
        self.state == WITHERED
    }

    /// Its cell's data word, each field kept to its bits, so that an edited save spills into no
    /// other.
    pub fn word(&self) -> u32 {
        let again = if self.again { AGAIN_BIT } else { 0 };
        let state = (self.state & 0xF) << STATE_SHIFT;
        PLAYER_PLANT_BIT | state | again | (self.facing & 3) << FACING_SHIFT
    }

    /// The waterings it needs now: f10 once harvested when that is not negative, else f1.
    fn need(&self, row: &GardenPlant) -> i64 {
        if self.again && row.again >= 0 {
            row.again
        } else {
            row.waterings
        }
    }

    /// Its state as its tag and count make it; withered stays withered.
    fn settle(&mut self, row: &GardenPlant) {
        if self.state != WITHERED {
            self.state = match () {
                () if !self.tag.is_empty() => READY,
                () if self.count >= self.need(row) => WATERED,
                () => GROWING,
            };
        }
    }

    /// Tends it at `now`: watered and untagged, it rolls its harvest once its period has started
    /// since its stamp, each of `row`'s entries kept by its chance and one kept drawn with `dice`,
    /// its stamp now; past its lifetime it withers (the extra seconds 0). Returns when it is next
    /// due (`i64::MAX` for never).
    pub(crate) fn tend(&mut self, row: &GardenPlant, now: i64, dice: &mut Dice) -> i64 {
        let period = row.period.filter(|period| period.length() > 0);
        let Some(period) = period.filter(|_| self.state != WITHERED) else {
            return i64::MAX;
        };
        let rolls = |tending: &Self| tending.tag.is_empty() && tending.count >= tending.need(row);
        if rolls(self) && period.start(now) > self.stamp {
            let kept: Vec<&String> = (row.harvest.iter())
                .filter(|(_, chance)| dice.unit() < *chance)
                .map(|(tag, _)| tag)
                .collect();
            let tag = dice.pick(&kept).map(|tag| tag.as_str());
            self.tag = tag.unwrap_or_default().to_owned();
            self.stamp = now;
        }
        let withers = self.withers(row, period);
        if withers < now {
            self.state = WITHERED;
            return i64::MAX;
        }
        self.settle(row);
        let rolls_at = if rolls(self) {
            period.start(self.stamp) + period.length()
        } else {
            i64::MAX
        };
        rolls_at.min(withers.saturating_add(1))
    }

    /// When it withers (the extra seconds 0).
    fn withers(&self, row: &GardenPlant, period: Period) -> i64 {
        let lifetime = period.length() as f64 * f64::from(row.lifetime);
        self.grow.saturating_add(lifetime as i64)
    }

    /// Waters it at `now` with `give`: refused (`false`) when it is withered or has the waterings
    /// it needs, or, unless `give` fills, when its stamp is not before the start of the period
    /// holding `now`. Else its stamp becomes now if a period started since it, and its count grows
    /// by the amount or to its need (the roll the exe runs first needs a full count, which a plant
    /// that takes water never has).
    pub(crate) fn water(&mut self, row: &GardenPlant, give: Give, now: i64) -> bool {
        let Some(period) = row.period.filter(|period| period.length() > 0) else {
            return false;
        };
        let need = self.need(row);
        let withered = self.state == WITHERED || self.withers(row, period) < now;
        let waited = period.start(now) > self.stamp;
        if withered || self.count >= need || !(waited || give == Give::Fill) {
            return false;
        }
        if waited {
            self.stamp = now;
        }
        self.count = match give {
            Give::Amount(amount) => self.count.saturating_add(amount),
            Give::Fill => need,
        };
        self.settle(row);
        true
    }

    /// Harvests it at `now`: refused (`None`) unless a tag was rolled and it has not withered. A
    /// one-harvest plant (f6) withers, its grow start cleared; any other needs its waterings again
    /// (f10) from count 0, its stamp a second before the start of the period holding `now`, so it
    /// takes water at once, or now when it needs none (its roll's own stamp; ours: the second's
    /// lead was seen only on plants that need water), so it rolls again once the next period
    /// starts, not at the next sweep. Returns the tag, which it gives up.
    pub(crate) fn harvest(&mut self, row: &GardenPlant, now: i64) -> Option<String> {
        let period = row.period.filter(|period| period.length() > 0)?;
        let withered = self.state == WITHERED || self.withers(row, period) < now;
        if withered || self.tag.is_empty() {
            return None;
        }
        let tag = std::mem::take(&mut self.tag);
        if row.single {
            (self.state, self.grow) = (WITHERED, 0);
        } else {
            (self.count, self.again) = (0, true);
            self.stamp = if self.need(row) > 0 {
                period.start(now) - STAMP_LEAD
            } else {
                now
            };
            self.settle(row);
        }
        Some(tag)
    }
}

/// A garden plant harvested ([`Tending::harvest`]).
#[derive(Debug)]
pub(crate) struct Harvested {
    /// Its cell.
    pub(crate) pos: BlockPos,
    /// Its plant, whose item's tags (0xD4) give loot too.
    pub(crate) plant: String,
    /// The tag it gave.
    pub(crate) tag: String,
    /// Its state since.
    pub(crate) state: u32,
}

/// What a watering gives a garden plant: waterings, or its need in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Give {
    Amount(i64),
    Fill,
}

/// What `source` (a can's item or a riding ability) gives a garden plant whose upkeep interactive
/// is `upkeep`: the amount its 0x3A2 f0 lists for it, when `allowed` names that interactive (its
/// 0x1DE met), or its need when f1 lists it, whatever the period (FACT `FUN_14067f630`,
/// `FUN_14067f730`, `FUN_140680f50`, paths matched without case). `None` otherwise: it does not
/// water that plant.
pub(crate) fn gives(
    upkeep: &str,
    source: &str,
    plants: &Plants,
    allowed: &[String],
) -> Option<Give> {
    let upkeep = plants.upkeep(upkeep)?;
    let source = prefab_key(source);
    if upkeep.fills.contains(&source) {
        return Some(Give::Fill);
    }
    if !allowed.contains(&upkeep.path) {
        return None;
    }
    let amount = upkeep.waters.iter().find(|(path, _)| *path == source);
    amount.map(|&(_, amount)| Give::Amount(amount))
}

/// The upkeep interactive a garden plant's body `template` names (s0 f0).
pub(crate) fn interactive(template: &[u8]) -> Option<String> {
    let doc = binfab::parse_sections(template);
    Some(doc.sections.first()?.str(0)?.to_owned())
}

/// Whether a garden plant whose body is `template` is shared (s1 f1, default true): false keeps
/// each player's upkeep in its own 0x3A0 record, in a world with an owner (FACT `FUN_14055bb00`;
/// the `allyhouse_*` and three `gardentest_*` plants, crate::club_garden).
pub(crate) fn shared(template: &[u8]) -> bool {
    let doc = binfab::parse_sections(template);
    let flag = doc.sections.get(1).and_then(|s1| s1.get(1));
    !matches!(flag, Some(binfab::Value::Varint(0)))
}

/// Where a watering reaches: axis-aligned boxes of one whole size, each about one of its centres,
/// which meet a garden plant when they overlap its cell, taken as its upkeep entity's bounds. The
/// 103-463 water capture supports the cell and the box about the player over the WIKI's "in front":
/// a golden can's box from inside a 2 × 3 patch watered all 6, where centre points would reach 4
/// (OBSERVED once).
#[derive(Clone, Debug, PartialEq)]
pub struct Reach {
    centres: Vec<[f32; 3]>,
    size: [f32; 3],
}

impl Reach {
    /// A box of whole size `size` swept from `from` to `to`, its centre `offset` from them turned
    /// by `yaw` and the box itself not turned, standing every half of its least width, at most
    /// `most` times past its start (tuning.yaml's `gardening.max_sweep_steps`, so that a stalled
    /// client's long way costs no more): a can's box about its user, `from` and `to` the same (FACT
    /// `FUN_140680640`), or a waterer mount's along its way since its last act (INFERRED).
    #[must_use]
    pub fn swept(
        from: [f32; 3],
        to: [f32; 3],
        offset: [f32; 3],
        yaw: f32,
        size: [f32; 3],
        most: u32,
    ) -> Self {
        let offset = turned(offset, yaw);
        let way = [0, 1, 2].map(|axis| to[axis] - from[axis]);
        let length = way.iter().map(|v| v * v).sum::<f32>().sqrt();
        let step = size.iter().copied().fold(f32::INFINITY, f32::min) / 2.0;
        let steps = if length.is_finite() && step > 0.0 {
            (length / step).ceil().min(most as f32) as u32
        } else {
            0
        };
        let at = |k: u32| {
            let share = if steps == 0 {
                1.0
            } else {
                k as f32 / steps as f32
            };
            [0, 1, 2].map(|axis| from[axis] + way[axis] * share + offset[axis])
        };
        Self {
            centres: (0..=steps).map(at).collect(),
            size,
        }
    }

    /// Whether a box of it overlaps the cell at `pos`.
    #[must_use]
    pub fn meets(&self, pos: BlockPos) -> bool {
        let low = [pos.x, pos.y, pos.z].map(|v| v as f32);
        self.centres.iter().any(|centre| {
            (0..3).all(|axis| {
                let half = self.size[axis] / 2.0;
                centre[axis] - half < low[axis] + 1.0 && low[axis] < centre[axis] + half
            })
        })
    }
}

/// The body of the cell of a garden plant `plant` shown with its upkeep entity `entity`: its item's
/// `template` with s0 f1 the entity, f2 the plant, and s1 f0 the grow start, f2 the stamp, f3 the
/// tag and f4 the count of `tending`, in the goldens' forms (the entity and the times eight bytes,
/// the times whole ms, the count a zigzag varint, OBSERVED 586 plants), the template's other fields
/// as it has them. `None` for a template not of two sections.
pub(crate) fn plant_body(
    template: &[u8],
    entity: EntityId,
    plant: &str,
    tending: &Tending,
) -> Option<Arc<[u8]>> {
    let doc = binfab::parse_sections(template);
    let [s0, s1] = &doc.sections[..] else {
        return None;
    };
    use binfab::Value::{Bytes, Fixed64, Varint};
    let ms = |at: i64| Fixed64(at as u64);
    let s0 = with(s0, [(1, Fixed64(entity.0)), (2, Bytes(plant.as_bytes()))]);
    let (grow, stamp) = (ms(tending.grow), ms(tending.stamp));
    let (tag, count) = (Bytes(tending.tag.as_bytes()), Varint(zigzag(tending.count)));
    let s1 = with(s1, [(0, grow), (2, stamp), (3, tag), (4, count)]);
    Some(binfab::encode_sections(&[s0, s1]).into())
}

/// `object` with the fields `set` in place of its own of their numbers, or after its fields.
fn with<'a, const N: usize>(object: &Object<'a>, set: [(u64, binfab::Value<'a>); N]) -> Object<'a> {
    let mut object = object.clone();
    for (number, value) in set {
        let field = (object.fields.iter_mut()).find(|field| field.number == number);
        match field {
            Some(field) => field.value = value,
            None => object.fields.push(Field { number, value }),
        }
    }
    object
}

/// The upkeep entity `entity` of `owner`'s garden plant at `cell`, whose item's body names the
/// interactive `upkeep` (s0 f0): that interactive at the cell's centre, turned by its facing
/// (OBSERVED, 702 spawns: facing 2 unturned, 0 a half turn, 1 and 3 a placed object's quarter turns
/// 1 and 3). It travels as a placed object the world does not hold, its id the negative of its
/// entity's as a fixture's, so its cell stays the plant's.
pub(crate) fn upkeep_view(
    upkeep: &str,
    cell: BlockPos,
    tending: &Tending,
    owner: AccountId,
    entity: EntityId,
) -> ObjectView {
    ObjectView {
        id: fixture_id(entity),
        path: upkeep.to_owned(),
        cell,
        rotation: ((6 - tending.facing % 4) % 4) as u8,
        owner: Some(owner),
        entity: Some(entity),
    }
}

/// Whether a plant item whose 0x64 refusals are `refusals` may be planted on a cell, `own_lot` when
/// the cell is in the planter's own lot: only there, and never an item the client refuses in a
/// public world (ours: a lot is trvd's only group-access location).
pub fn plantable(refusals: i64, own_lot: bool) -> bool {
    own_lot && refusals & REFUSED_IN_PUBLIC_WORLDS == 0
}

/// The catalog key of the block `outcome` of `sprout` grows into and the body its cell carries: a
/// resource or garden plant its item's ([`plant_body`]), a small plant or decoration a model cell
/// with [`PLANT_BODY`]; `None` for none.
pub(crate) fn grown_block(
    sprout: &Sprout,
    outcome: &Outcome,
    plants: &Plants,
    items: &PlaceableItems,
) -> Option<(BlockKey, Arc<[u8]>)> {
    let model = || Arc::from(&PLANT_BODY[..]);
    if outcome.path.is_empty() {
        let &[block_type, flags, value] = &outcome.cell[..] else {
            return None;
        };
        let material = PlacementMaterial {
            block_type,
            flags,
            value,
        };
        return Some((BlockKey::with_material(&sprout.seed, material), model()));
    }
    if let Some(plant) = plants.item(&outcome.path) {
        let material = PlacementMaterial {
            block_type: plant.kind,
            flags: 0,
            value: plant.value,
        };
        let key = BlockKey::with_material(&plant.path, material);
        let row = plants.garden(&plant.path).and_then(|row| row.period);
        let tended = plant.kind == GARDEN_PLANT_KIND && row.is_some_and(|row| row.length() > 0);
        let grows = plant.kind == RESOURCE_PLANT_KIND || tended;
        return grows.then(|| (key, Arc::from(&plant.body[..])));
    }
    let material = items.get(&outcome.path)?.material;
    Some((BlockKey::with_material(&sprout.seed, material), model()))
}

/// Whether the sky reaches the lot-frame `cell` of a build holding `voxels`: every cell over it to
/// the band's top lets light through, and over the band is air. A cell the build does not hold is
/// air over the floor and the lot's base under it.
fn open_sky(
    cell: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    blocks: &BlockCatalog,
    see_through: &[u16],
) -> bool {
    let [x, y, z] = cell;
    (y + 1..LOT_DIMS[1]).all(|y| match voxels.get(&linear_index([x, y, z], LOT_DIMS)) {
        Some(&block) => {
            block_cell(blocks, block).is_none_or(|cell| lets_light(cell.kind, see_through))
        }
        None => y >= BAND_BELOW as u32,
    })
}

/// Whether a cell of block kind `kind` lets the sky through: air, a liquid, a plant or a kind of
/// `see_through` (tuning.yaml's `gardening.see_through`).
pub(crate) fn lets_light(kind: u16, see_through: &[u16]) -> bool {
    kind == 0
        || block_kinds::liquid(kind)
        || block_kinds::PLANTS.contains(&kind)
        || i64::from(kind) == GARDEN_PLANT_KIND
        || see_through.contains(&kind)
}

/// The sunlight of the lot-frame `cell` of a build holding `voxels`: 15 under open sky, 0 under a
/// roof ([`open_sky`]; colour bounds are not tested, trvd models no torch light).
fn sun(cell: [u32; 3], voxels: &BTreeMap<u32, Block>, content: &WorldContent) -> u32 {
    let see_through = &content.data.tuning().gardening.see_through;
    if open_sky(cell, voxels, &content.blocks, see_through) {
        OPEN_SKY
    } else {
        0
    }
}

/// The outcomes of `sprout` whose sunlight bounds (their low byte) hold `sun` and that trvd
/// grows ([`BlockCatalog::grown`]), each with its block.
fn fitting<'a>(sprout: &'a Sprout, sun: u32, blocks: &BlockCatalog) -> Vec<(&'a Outcome, BlockId)> {
    let lit = |outcome: &Outcome| {
        let [low, high] = outcome.light.map(|bound| bound & 0xFF);
        (low..=high).contains(&sun)
    };
    (sprout.outcomes.iter().enumerate())
        .filter(|(_, outcome)| lit(outcome))
        .filter_map(|(at, outcome)| Some((outcome, blocks.grown(&sprout.seed, at)?)))
        .collect()
}

/// Whether `sprout` grows into something on a cell of sunlight `sun` ([`fitting`]).
pub(crate) fn fits_sun(sprout: &Sprout, sun: u32, blocks: &BlockCatalog) -> bool {
    !fitting(sprout, sun, blocks).is_empty()
}

/// Whether `sprout` planted at the lot-frame `cell` of a build holding `voxels` grows into
/// something once due: an outcome fits the cell's sunlight ([`grow`]).
pub(crate) fn fits(
    sprout: &Sprout,
    cell: [u32; 3],
    voxels: &BTreeMap<u32, Block>,
    content: &WorldContent,
) -> bool {
    !fitting(sprout, sun(cell, voxels, content), &content.blocks).is_empty()
}

/// The block `sprout` grows into on a cell of sunlight `sun`, and what it is kept as grown
/// ([`GardenEntry::grown`]): an outcome drawn by weight among the [`fitting`] ones.
pub(crate) fn draw(
    sprout: &Sprout,
    sun: u32,
    blocks: &BlockCatalog,
    dice: &mut Dice,
) -> Option<(String, BlockId)> {
    let fitting = fitting(sprout, sun, blocks);
    let total: f32 = fitting.iter().map(|(outcome, _)| outcome.weight).sum();
    let mut roll = dice.unit() * total;
    let at = fitting.iter().position(|(outcome, _)| {
        roll -= outcome.weight;
        roll < 0.0
    });
    let last = fitting.len().checked_sub(1)?;
    let (outcome, block) = fitting[at.unwrap_or(last)];
    // A small plant's cell names no item: it is kept as grown from its seed.
    let grown = if outcome.path.is_empty() {
        &sprout.seed
    } else {
        &outcome.path
    };
    Some((grown.clone(), block))
}

/// What a sweep of a garden changed ([`grow`]), by index in the lot's frame.
#[derive(Debug, Default)]
pub(crate) struct Tended {
    /// The cells that changed, in index order: the sprouts grown.
    pub(crate) cells: Vec<u32>,
    /// The garden plants whose bodies alone changed, each with its state when that changed.
    pub(crate) plants: Vec<(u32, Option<u32>)>,
    /// When the garden is next due, Unix ms: `i64::MAX` for never (a sprout with no fitting
    /// outcome waits until the build changes).
    pub(crate) next: i64,
}

impl Tended {
    /// Whether anything changed.
    pub(crate) fn changed(&self) -> bool {
        !self.cells.is_empty() || !self.plants.is_empty()
    }
}

/// Grows `owner`'s garden, its build `voxels` and their `garden` by index in the lot's frame, to
/// `now`, Unix ms.
pub(crate) fn grow(
    voxels: &mut BTreeMap<u32, Block>,
    garden: &mut BTreeMap<u32, GardenEntry>,
    owner: AccountId,
    now: i64,
    content: &WorldContent,
) -> Tended {
    let tuning = &content.data.tuning().gardening;
    let dice =
        |index: u32, at: i64| Dice((owner.0 as u64).rotate_left(32) ^ u64::from(index) ^ at as u64);
    let mut tended = Tended {
        next: i64::MAX,
        ..Tended::default()
    };
    // The sprouts due, each seed's row looked up once: a garden holds many plants of one seed.
    let (mut rows, mut due) = (HashMap::new(), Vec::new());
    for (&index, entry) in garden.iter().filter(|(_, entry)| entry.grown.is_none()) {
        let row = rows.entry(entry.seed.as_str());
        let Some(sprout) = *row.or_insert_with(|| content.plants.sprout(&entry.seed)) else {
            continue;
        };
        let grows = sprout.seconds.saturating_mul(1000);
        let at = entry.planted.saturating_add(grows);
        if at <= now {
            due.push((index, sprout, at));
        } else {
            tended.next = tended.next.min(at);
        }
    }
    for (index, sprout, at) in due {
        let Some(entry) = garden.get_mut(&index) else {
            continue;
        };
        let sun = sun(entry.cell, voxels, content);
        let mut dice = dice(index, entry.planted);
        let Some((grown, block)) = draw(sprout, sun, &content.blocks, &mut dice) else {
            continue;
        };
        let material = content.blocks.material(block);
        if material.is_some_and(|material| material.block_type == GARDEN_PLANT_KIND) {
            let row = content.plants.garden(&grown);
            entry.tending = row.and_then(|row| Tending::sprouted(row, at, tuning.facing));
        }
        entry.grown = Some(grown);
        voxels.insert(index, Block::Palette(block));
        tended.cells.push(index);
    }
    let mut rows = HashMap::new();
    for (&index, entry) in garden.iter_mut() {
        let GardenEntry {
            grown: Some(plant),
            tending: Some(tending),
            ..
        } = entry
        else {
            continue;
        };
        let row = rows.entry(&**plant);
        let Some(row) = *row.or_insert_with(|| content.plants.garden(plant)) else {
            continue;
        };
        let (was, state) = (tending.clone(), tending.state);
        let next = tending.tend(row, now, &mut dice(index, tending.stamp));
        tended.next = tended.next.min(next);
        // A plant that sprouted now goes out with its cell.
        if *tending != was && tended.cells.binary_search(&index).is_err() {
            let stage = (tending.state != state).then_some(tending.state);
            tended.plants.push((index, stage));
        }
    }
    tended
}
