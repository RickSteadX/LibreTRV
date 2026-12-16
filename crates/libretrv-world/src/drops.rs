//! What a broken block, a mob or a chest gives (the loot seam):
//! the worlds' drop tables, which hand their stacks to [`crate::Registry::drop_loot`] with the
//! breaker or the killer as the owner.
//!
//! A chest gives each of its looters its own loot pieces ([`crate::gear::is_loot`]; `of_chest`):
//! its 0x4E f7 of them ([`piece_count`]: 2 on a lair chest, 3 on a
//! dungeon chest, FACT; OBSERVED 21 of 21 small-chest rolls held 2), each its rarity drawn from
//! data/loot.yaml's row of the world's kind (the Sky Realm's) or else of the zone level, at
//! least its 0x4E f8 (FACT, the least rarity of its pieces), then raised by the looter's Magic
//! Find (`magic_find`), its stars from `gear.stars`, and a
//! hat, a face or one of the looter's class's weapon types, evenly (OBSERVED: the weapons that
//! fell were the looter's class's; ours the even pick), made by [`piece`] with a look of its drawn
//! rarity's or its biome's group ([`look_of`]).
//!
//! Magic Find (stat 13, "Chance to increase the rarity of dropped equipment", FACT; read by no
//! client function, FACT) raises a dropped piece one rarity at a chance of the looter's
//! MagicFind times tuning.yaml's `loot.magic_find.per_point` (INFERRED), and each raise may be
//! followed by another (WIKI: "several triggers can stack"), up to the zone row's `most`. A
//! raised piece is told: its owner's `$MagicFind_Triggered` line right before its cube, which
//! carries the find's particles and sound ([`MAGIC_FIND_PARTICLES`], [`MAGIC_FIND_SOUND`];
//! OBSERVED, 29 of 29 aw triggers, one line however many steps).
//!
//! A piece made in an adventure world is first a Crystal piece at loot.yaml's `gear.crystal`
//! chances (`crystal`): the official prime worlds' `crystal_gear_generator` table for Crystal 1
//! to 4 from Uber-10 (OBSERVED), and the WIKI's Sundered Uplands Crystal 4 and Long Shade chest
//! Crystal 5 at our rates. It is the install's Crystal piece of that level of a slot its looter
//! wears (FACT, `equipment/geode/crystal_*_drop_0N`), and Magic Find never raises it (WIKI).
//!
//! A made piece, a dropped one or a gearcraft's ([`crate::gearcraft`]), is built by [`piece`]: its
//! rarity and stars, no pearls, and a look drawn from one group of its item type's loot pool
//! ([`look_of`], loot.yaml's `gear.looks`), so the Loot Collector can collect its style. A piece
//! that fell takes its drawn rarity's group or its biome's (OBSERVED: 114 of 114 official pieces
//! wore one of those, none a vault's, an event's, a costume's, a promotion's or a hidden or
//! in-progress style), a gearcraft's the Gearcrafting groups (INFERRED).
//!
//! A broken block ([`block_item`], docs/research/drops.md) gives its breaker the item the client's
//! own "Block" cube shows, into the build bag with no cube: the authority half of the client's
//! drop, `FUN_140584cd0` (FACT). OBSERVED: 165 of 165 official terrain breaks gave one primal block
//! into the build bag with no cube, and the 103-457 client drew this rule's item for each of 78
//! kinds (1,457 breaks). The rule, in the client's order:
//! 1. A cell with wire bit 29 ([`crate::NO_ITEM_CELL_BIT`]) and the kinds of
//!    [`block_kinds::NO_ITEM`] give nothing (FACT).
//! 2. The palette's item for the cell's material, the keys tried in turn (kind, bits 24 to 26,
//!    value), (kind, 0, value), (kind, bits 24 to 26, 0) and (kind, 0, 0), with no fallback (FACT,
//!    `FUN_14055D870`).
//! 3. Solid (21), the structures (23), player colour (24), path (36) and dirt of value 19: the
//!    primal of the cell's colour, nearest in CIE Lab (FACT, `FUN_1405AD570`; RGB would differ on
//!    1.1 % of the install's tree voxels, OBSERVED).
//! 4. Any other kind: its type's primal ([`block_kinds::primal`]), else none (FACT).
//!
//! The objects officially give their block entity's item; trvd keeps none on a cell, so they take
//! step 2's (ours). A full bag loses the item (FACT). An ore ([`of_ore`]) falls as a loot cube of
//! `item/crafting/ore_<name>` of its model (FACT both names,
//! [`crate::adventure::underground::ORE_MODELS`]; OBSERVED, every ore cell mined in the aw capture
//! gave one cube of its model's item); the somber soul gives `item/crafting/darksoul` and the
//! golden soul `item/crafting/goldensoul` (OBSERVED, the same). Beside it, [`of_break`] rolls
//! loot.yaml's `blocks` rows of its model (the ice ore's second and third shard and its egg
//! fragment, the Sky ore's egg fragment) and every ore's (the Miner's Trove), and a broken plant
//! those of the biome it grew in (the Sky Realm's Glim), as cubes for the breaker.

use libretrv_content::kiwi::Cell;

use crate::adventure::underground::{GOLDEN_SOUL, SOMBER_SOUL};
use crate::adventure::{ORE_KIND, ore_name};
use crate::block::BlockCatalog;
use crate::block_kinds::{self, Primal};
use crate::columns::NO_ITEM_CELL_BIT;
use crate::content::WorldContent;
use crate::data::LootGear;
use crate::gear::{Dice, Wearer};
use crate::inventory::ItemData;
use crate::loot::ItemStack;
use crate::worlds::Biome;
use libretrv_content::tables::{Appearance, ItemCatalog, ItemDef, LootSpec};

/// The MagicFind stat, the looter's chance of a raise (FACT, the stat names of `FUN_140873600`).
pub const MAGIC_FIND_STAT: usize = 13;

/// The particles a piece Magic Find raised carries on its cube, the cube's own section f9
/// (OBSERVED: the goldens c1 and hub-world, 7 of 7 such cubes; aw's 29 of the same length).
pub const MAGIC_FIND_PARTICLES: &str = "Particles/item_treasureChest_spawn_01.pkfx";

/// The sound a piece Magic Find raised carries on its cube, the cube's own section f10 (OBSERVED,
/// as [`MAGIC_FIND_PARTICLES`]).
pub const MAGIC_FIND_SOUND: &str = "Play_ui_magic_find";

/// The somber soul ore's item (FACT, module docs).
const SOMBER_SOUL_ITEM: &str = "item/crafting/darksoul";

/// The golden soul ore's item (OBSERVED, module docs).
const GOLDEN_SOUL_ITEM: &str = "item/crafting/goldensoul";

/// The kinds that give the primal of their colour (FACT, the mask 0x10_01A0_0000 of
/// `FUN_1405AD570`), and dirt of [`COLOUR_DIRT`].
const COLOUR_KINDS: [u16; 4] = [21, 23, 24, 36];

/// Dirt (kind 1) of this value gives the primal of its colour too (FACT, as [`COLOUR_KINDS`]).
const COLOUR_DIRT: u32 = 19;

/// How many pieces a source of 0x4E `loot` gives one looter, drawn from `seed`: its f7 at 1 or
/// more, else one at the chance f7 × loot.yaml's `gear.mob_scale`.
#[must_use]
pub fn piece_count(loot: &LootSpec, gear: &LootGear, seed: u64) -> u32 {
    if loot.count >= 1.0 {
        return loot.count as u32;
    }
    u32::from(Dice(seed).unit() < loot.count * gear.mob_scale)
}

/// Where a source's loot pieces are drawn (module docs): its world's kind, the zone level, the
/// least rarity of its pieces (its 0x4E f8), the biome it fell in and what it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PiecesAt {
    pub(crate) kind: libretrv_store::WorldKind,
    pub(crate) level: u8,
    pub(crate) floor: i64,
    pub(crate) biome: Option<Biome>,
    pub(crate) source: Option<crate::loot_tags::Source>,
}

/// Where a made piece's look comes from ([`look_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookFrom {
    /// A piece that fell, drawn at the rarity `drawn` (before Magic Find) in `biome`.
    Fell {
        /// The rarity it was drawn at.
        drawn: i64,
        /// The biome it fell in, `None` outside one.
        biome: Option<Biome>,
    },
    /// A gearcraft's piece.
    Crafted,
}

/// The styles a piece of `item_type` made `from` draws its look from (module docs, loot.yaml's
/// `gear.looks`), drawn from `seed`: a piece that fell, its biome's group at `biome_share` percent
/// when the biome has one, else its drawn rarity's group; a gearcraft's, the crafted groups; none
/// for a group the pool lacks.
#[must_use]
pub fn look_of(
    content: &WorldContent,
    item_type: i64,
    from: LookFrom,
    seed: u64,
) -> Vec<Appearance> {
    let rules = &content.data.loot().gear.looks;
    let groups = content.style_groups.get(&item_type);
    let group = |name: &str| {
        let looks = groups.and_then(|groups| groups.get(name));
        looks.filter(|looks| !looks.is_empty())
    };
    match from {
        LookFrom::Fell { drawn, biome } => {
            let own = rules.of_rarity(drawn).and_then(group);
            let biome = biome.and_then(|biome| rules.biomes.get(&biome));
            let biome = biome.and_then(|name| group(name));
            let looks = match (biome, own) {
                (Some(biome), Some(own)) => {
                    let share = rules.biome_share / 100.0;
                    if Dice(seed).unit() < share {
                        biome
                    } else {
                        own
                    }
                }
                (biome, own) => biome.or(own).map_or(&[][..], Vec::as_slice),
            };
            looks.to_vec()
        }
        LookFrom::Crafted => rules
            .crafted
            .iter()
            .filter_map(|name| group(name))
            .flatten()
            .cloned()
            .collect(),
    }
}

/// What a chest gives a looter who wears by `wearer` and whose MagicFind is `magic_find`, its
/// pieces drawn `at`, from `seed` (module docs): `count` loot pieces, fewer when the install has
/// none it wears, each with whether Magic Find raised it.
pub(crate) fn of_chest(
    content: &WorldContent,
    at: PiecesAt,
    (wearer, magic_find): (&Wearer, f32),
    count: u32,
    seed: u64,
) -> Vec<(ItemStack, bool)> {
    let rules = &content.data.loot().gear;
    let rule = &content.data.tuning().loot.magic_find;
    let made = (0..count).filter_map(|turn| {
        let seed = crate::worldgen::mix(seed.wrapping_add(u64::from(turn) + 1));
        if let Some(crystal) = self::crystal(content, at, wearer, seed.rotate_left(41)) {
            return Some((crystal, false));
        }
        let mut dice = Dice(seed);
        let drawn = rules.rarity_at(at.kind, at.level, &mut dice)?.max(at.floor);
        let most = rules.most_at(at.level);
        let rarity = self::magic_find(drawn, rule.chance(magic_find), most, &mut dice);
        let stars = rules.stars.draw(&mut dice)?.0;
        let def = content.pick_piece_of(wears(wearer), seed.rotate_left(29))?;
        let from = LookFrom::Fell {
            drawn,
            biome: at.biome,
        };
        let mut piece = piece(content, def, (rarity, stars), from, seed.rotate_left(17))?;
        let raised = rarity > drawn;
        // A raised piece keeps its drawn rarity for its 0x62 f17 (OBSERVED, gap-2-9 §7).
        if let (true, ItemData::Gear(gear)) = (raised, &mut piece.data) {
            gear.base_rarity = Some(drawn);
        }
        Some((piece, raised))
    });
    made.collect()
}

/// The Crystal piece a piece made `at` for `wearer` is instead, drawn from `seed` (module docs,
/// loot.yaml's `gear.crystal`): in an adventure world, the rows that hold there rolled from the
/// highest level down, and for the first that hits a piece of its level of a slot `wearer`
/// wears, an even pick, at the dropped stars; `None` when none hits or no such piece is there.
fn crystal(content: &WorldContent, at: PiecesAt, wearer: &Wearer, seed: u64) -> Option<ItemStack> {
    let rules = &content.data.loot().gear;
    if at.kind != libretrv_store::WorldKind::Adventure || rules.crystal.rows.is_empty() {
        return None;
    }
    let mut dice = Dice(seed);
    let mut rows: Vec<_> = (rules.crystal.rows.iter())
        .filter(|row| row.holds(at.level, at.biome, at.source))
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.level()));
    let rarity = rows
        .into_iter()
        .find(|row| dice.unit() < row.chance / 100.0)?
        .level();
    let worn = wears(wearer);
    let pieces: Vec<&ItemDef> = (rules.crystal.pieces(rarity))
        .filter_map(|path| content.items.get(&path))
        .filter(|def| worn(def))
        .collect();
    let at_piece = dice.below(i64::try_from(pieces.len()).ok()?);
    let def = pieces.get(usize::try_from(at_piece).ok()?)?;
    let stars = rules.stars.draw(&mut dice)?.0;
    let from = LookFrom::Fell {
        drawn: rarity,
        biome: at.biome,
    };
    piece(content, def, (rarity, stars), from, seed)
}

/// A piece drawn at `rarity` once Magic Find is done with it (module docs): each step at
/// `chance` raises it one rarity and the next may follow, never past `most`, nor a piece already
/// at or past it (WIKI: Crystal gear is never raised).
pub(crate) fn magic_find(rarity: i64, chance: f32, most: i64, dice: &mut Dice) -> i64 {
    let mut raised = rarity;
    while raised < most && chance > 0.0 && dice.unit() < chance {
        raised += 1;
    }
    raised
}

/// Whether `wearer`'s active class may wear an item, its level aside: a hat, a face or one of
/// its weapon types ([`crate::gear::check`]), as a dropped piece is (module docs).
pub(crate) fn wears(wearer: &Wearer) -> impl Fn(&ItemDef) -> bool + '_ {
    |def| {
        let gear = wearer.gear.as_ref();
        crate::gear::check(def, &ItemData::Plain, gear, wearer.class, u32::MAX).is_ok()
    }
}

/// A piece of `def` at a rarity and stars, rolled from `seed` with no pearls, its look one of the
/// styles it draws `from` ([`look_of`]) (module docs); `None` for an item that is no gear or a
/// rarity it cannot take.
#[must_use]
pub fn piece(
    content: &WorldContent,
    def: &ItemDef,
    (rarity, stars): (i64, i64),
    from: LookFrom,
    seed: u64,
) -> Option<ItemStack> {
    let spec = crate::gear::PieceSpec {
        rarity: Some(rarity),
        level: Some(stars.clamp(0, crate::gear::LEVEL_MAX)),
        ..crate::gear::PieceSpec::default()
    };
    let looks = look_of(content, def.item_type, from, seed.rotate_left(7));
    let tuning = &content.data.tuning().gear;
    let gear = crate::gear::make(def, &spec, &looks, seed, tuning).ok()?;
    Some(ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gear(gear)))
}

/// The item a broken block whose cell is `cell` gives (module docs, the rule's steps 1 to 4): a
/// palette block's of `blocks`, or a primal block's; `None` for none.
#[must_use]
pub fn block_item(cell: Cell, blocks: &BlockCatalog) -> Option<&str> {
    let (kind, value) = (cell.kind, block_kinds::variant(cell.data));
    if cell.data & NO_ITEM_CELL_BIT != 0 || block_kinds::NO_ITEM.contains(&kind) {
        return None;
    }
    let flags = i64::from(cell.data >> 24 & 0x7);
    let keys = [(flags, value), (0, value), (flags, 0), (0, 0)];
    let palette = keys
        .into_iter()
        .find_map(|(flags, value)| blocks.palette_block(i64::from(kind), flags, value.into()));
    if let Some(id) = palette {
        return blocks.get(id).map(|entry| entry.key.path.as_str());
    }
    let primal = if COLOUR_KINDS.contains(&kind) || (kind, value) == (1, COLOUR_DIRT) {
        primal_of_colour(value, blocks)
    } else {
        block_kinds::primal(kind, value)
    };
    primal.map(Primal::item)
}

/// The primal block of the colour `rgb` (`0xRRGGBB`), step 3 of the rule (module docs), each
/// primal's own colour its block's material in `blocks`; `None` when `blocks` holds no primal.
fn primal_of_colour(rgb: u32, blocks: &BlockCatalog) -> Option<Primal> {
    let (hue, saturation) = hue_and_saturation(rgb);
    if saturation < 0.1 {
        return Some(Primal::Grey);
    }
    let at = lab(full_colour(hue));
    let mut nearest: Option<(f32, Primal)> = None;
    // Grey's own hue is red's, so red wins the tie and grey comes only from saturation.
    for primal in Primal::ALL {
        let Some(own) = blocks
            .item_block(primal.item())
            .and_then(|id| blocks.material(id))
        else {
            continue;
        };
        let own = lab(full_colour(hue_and_saturation(own.value as u32).0));
        let distance: f32 = at.iter().zip(own).map(|(a, b)| (a - b).powi(2)).sum();
        if nearest.is_none_or(|(least, _)| distance < least) {
            nearest = Some((distance, primal));
        }
    }
    nearest.map(|(_, primal)| primal)
}

/// The hue in degrees and the saturation of the colour `rgb` (`0xRRGGBB`), the client's HSV
/// (FACT, `FUN_1408BE2B0`).
fn hue_and_saturation(rgb: u32) -> (f32, f32) {
    let [_, r, g, b] = rgb.to_be_bytes().map(|byte| f32::from(byte) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max < 1e-5 {
        return (0.0, 0.0);
    }
    let span = max - min;
    if span / max < 1e-5 {
        return (0.0, span / max);
    }
    let hue = if r > max - 1e-5 {
        (g - b) / span * 60.0
    } else if g > max - 1e-5 {
        (b - r) / span * 60.0 + 120.0
    } else {
        (r - g) / span * 60.0 + 240.0
    };
    (if hue < 0.0 { hue + 360.0 } else { hue }, span / max)
}

/// The colour of hue `hue` at full saturation and value, as red, green and blue from 0 to 1.
fn full_colour(hue: f32) -> [f32; 3] {
    let sector = hue / 60.0;
    let x = 1.0 - (sector % 2.0 - 1.0).abs();
    match sector as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    }
}

/// The CIE Lab (D65) of an sRGB colour, the client's (FACT, `FUN_1408BE480` and `FUN_1408BE5A0`).
fn lab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| {
        if c <= 0.040_45 {
            c * 0.077_399_38
        } else {
            (c * 0.947_867_3 + 0.052_132_703).powf(2.4)
        }
    });
    let f = |t: f32| {
        if t <= 0.008_856 {
            t * 7.787 + 0.137_931_03
        } else {
            t.cbrt()
        }
    };
    let x = f((r * 0.4124 + g * 0.3576 + b * 0.1805) * 1.052_111_1);
    let y = f(r * 0.2126 + g * 0.7152 + b * 0.0722);
    let z = f((r * 0.0193 + g * 0.1192 + b * 0.9505) * 0.918_864_3);
    [y * 1.16 - 0.16, (x - y) * 5.0, (y - z) * 2.0]
}

/// What breaking the ore whose cell is `cell` gives (module docs): loot.yaml's `blocks.ore_items`
/// item of its value (`ore_items`; the Geode builders' boxes), else its model's item of `items`,
/// `item/crafting/ore_<model>` or else `item/crafting/<model>` (the Geode ores, values 11 to 22:
/// a gleamstone cell gives `item/crafting/gleamstone`, OBSERVED gap-1-7 §2), or a soul's; nothing
/// for any other block.
#[must_use]
pub fn of_ore(
    cell: Cell,
    items: &ItemCatalog,
    ore_items: &std::collections::BTreeMap<u32, String>,
) -> Vec<ItemStack> {
    if cell.kind != ORE_KIND {
        return Vec::new();
    }
    let value = block_kinds::variant(cell.data);
    let item = match value {
        SOMBER_SOUL => Some(SOMBER_SOUL_ITEM.to_owned()),
        GOLDEN_SOUL => Some(GOLDEN_SOUL_ITEM.to_owned()),
        value => ore_items.get(&value).cloned().or_else(|| {
            let name = ore_name(value)?;
            let names = [
                format!("item/crafting/ore_{name}"),
                format!("item/crafting/{name}"),
            ];
            names.into_iter().find(|item| items.get(item).is_some())
        }),
    };
    item.map(|item| vec![ItemStack::new(item, 1)])
        .unwrap_or_default()
}

/// What breaking `cell`, which stood in `biome`, gives as cubes beside its block (module docs):
/// an ore's item ([`of_ore`]), its model's `blocks.ores` rolls and the `blocks.any_ore` ones, or a
/// plant's of its biome's `blocks.plants`, drawn from a seed `seed` gives when there are any, at
/// `at` (`RollAt::new(0, 0)` with the finder's days and Patron), the Daily Bonus boosting them
/// as an ore's or a plant's ([`crate::loot_tags`]).
#[must_use]
pub fn of_break(
    cell: Cell,
    biome: Option<crate::worlds::Biome>,
    content: &WorldContent,
    at: crate::loot_tags::RollAt<'_>,
    seed: impl FnOnce() -> u64,
) -> Vec<ItemStack> {
    let blocks = &content.data.loot().blocks;
    let mut items = of_ore(cell, &content.items, &blocks.ore_items);
    let source = if cell.kind == ORE_KIND {
        crate::loot_tags::Source::Ore
    } else {
        crate::loot_tags::Source::Plant
    };
    let at = crate::loot_tags::RollAt {
        source: Some(source),
        ..at
    };
    let rolls: Vec<&crate::loot_tags::Roll> = if cell.kind == ORE_KIND {
        let model = ore_name(block_kinds::variant(cell.data));
        let own = model.and_then(|model| blocks.ores.get(model));
        own.into_iter().flatten().chain(&blocks.any_ore).collect()
    } else if blocks.plant_kinds.contains(&cell.kind) {
        // An adventure world's biome's own, or the rest's; none off the adventure worlds.
        let rolls = biome.map(|biome| {
            blocks
                .plants
                .get(&biome)
                .unwrap_or(&blocks.plants_elsewhere)
        });
        rolls.into_iter().flatten().collect()
    } else {
        Vec::new()
    };
    let boosted = at.days != 0 && !content.data.loot().daily_bonus.tables.is_empty();
    if !rolls.is_empty() || (boosted && !items.is_empty()) {
        let seed = seed();
        at.boost(content, &mut items, seed.rotate_left(17));
        items.extend(crate::loot_tags::LootTags::roll_each(rolls, at, seed, content).items);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::ore_cell;
    use crate::block::BlockKey;
    use libretrv_content::tables::PlacementMaterial;

    fn catalog() -> BlockCatalog {
        let material = |block_type, flags, value| PlacementMaterial {
            block_type,
            flags,
            value,
        };
        BlockCatalog::from_keys([
            BlockKey::with_material("placeable/block/color/blue_01", material(24, 0, 0x1638)),
            BlockKey::with_material("placeable/block/glass/black_01", material(18, 3, 0)),
            BlockKey::with_material("placeable/block/textured/grid", material(10, 0, 0)),
            BlockKey::with_material("placeable/sign/player/wood", material(7, 0, 1)),
        ])
        .unwrap()
    }

    /// The install's ore items (FACT, its item prefabs).
    fn of_ore(cell: Cell) -> Vec<ItemStack> {
        let ores = [
            "common", "uncommon", "rare", "fire", "ice", "sky", "cinnabar", "gl_upper", "gl_lower",
        ];
        let items = ores
            .map(|ore| libretrv_content::tables::ItemDef::new(&format!("item/crafting/ore_{ore}")));
        super::of_ore(
            cell,
            &ItemCatalog::from_items(items.to_vec()),
            &std::collections::BTreeMap::new(),
        )
    }

    fn cell(kind: u16, data: u32) -> Cell {
        Cell {
            kind,
            data,
            light: 0,
        }
    }

    #[test]
    fn an_ore_gives_its_models_item() {
        assert_eq!(
            of_ore(ore_cell(0)),
            [ItemStack::new("item/crafting/ore_common", 1)]
        );
        assert_eq!(
            of_ore(ore_cell(30)),
            [ItemStack::new("item/crafting/ore_gl_lower", 1)]
        );
        // The souls.
        assert_eq!(of_ore(ore_cell(7)), [ItemStack::new(SOMBER_SOUL_ITEM, 1)]);
        assert_eq!(of_ore(ore_cell(4)), [ItemStack::new(GOLDEN_SOUL_ITEM, 1)]);
        // A model without an item, a value without a model and stone give nothing.
        assert!(of_ore(ore_cell(5)).is_empty());
        assert!(of_ore(ore_cell(99)).is_empty());
        assert!(of_ore(cell(3, 0)).is_empty());
    }

    /// An ice cell gives two of its shards and a third about one time in five, and its egg
    /// fragment as often; every ore cell sometimes a Miner's Trove (data/loot.yaml `blocks`).
    #[test]
    fn an_ore_cell_rolls_its_models_rows_and_every_ores() {
        use crate::ClassCatalog;
        use crate::content::WorldContent;
        use libretrv_content::tables::ClassInfo;
        const ICE: &str = "item/crafting/ore_ice";
        const FRAGMENT: &str = "item/dragon/egg/ice_notrade_fragment_new";
        const TROVE: &str = "item/lootbox/mining";
        let items = ["common", "ice"].map(|ore| ItemDef::new(&format!("item/crafting/ore_{ore}")));
        let class = ClassInfo {
            id: "zq".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let content = WorldContent::new(catalog(), ClassCatalog::from_classes(&[class]).unwrap())
            .with_items(ItemCatalog::from_items(items.to_vec()));
        let at = crate::loot_tags::RollAt::new(0, 0);
        let given = |value: u32| {
            let mut given = std::collections::BTreeMap::new();
            for seed in 0..4_000_u64 {
                for item in of_break(ore_cell(value), None, &content, at, || seed) {
                    *given.entry(item.prefab).or_insert(0) += item.count;
                }
            }
            given
        };
        let ice = given(6);
        assert!((8_600..=9_160).contains(&ice[ICE]), "{ice:?}");
        assert!((760..=1_000).contains(&ice[FRAGMENT]), "{ice:?}");
        let common = given(0);
        assert_eq!(common["item/crafting/ore_common"], 4_000);
        assert!((4..=32).contains(&common[TROVE]), "{common:?}");
        assert!(!common.contains_key(FRAGMENT));
    }

    /// A Long Shade dungeon chest can give a Crystal 5 piece, of a slot its looter wears; its
    /// mobs and an Uber-8 chest cannot, and an Uber-8 chest gives no Crystal piece at all
    /// (loot.yaml `gear.crystal`).
    #[test]
    fn a_long_shade_chest_can_give_crystal_5_and_an_uber_8_chest_cannot() {
        use crate::ClassCatalog;
        use crate::gear::Wearer;
        use crate::loot_tags::Source;
        use libretrv_content::tables::{ClassInfo, Equip, Gear, item_rarity, item_type, slot_type};
        use libretrv_store::WorldKind;
        let item = |path: String, kind, slot, rarity| ItemDef {
            category: "Equipment".into(),
            name_key: format!("$prefabs_loot_{kind}_name"),
            item_type: kind,
            rarity,
            equip: Some(Equip {
                slot_type: slot,
                modifiers: Vec::new(),
                power_rank_key: 0,
                class: -1,
            }),
            gear: Some(Gear {
                level_requirement: 0,
                upgrades: 0,
                level: 0,
                rolls: Vec::new(),
                effects: String::new(),
                bound: true,
            }),
            ..ItemDef::new(&path)
        };
        // The install's Crystal pieces of three slots at every level, besides one loot hat.
        let mut items = vec![item(
            "equipment/zq_hat".into(),
            item_type::HAT,
            slot_type::HAT,
            0,
        )];
        let slots = [
            ("helm", item_type::HAT, slot_type::HAT),
            (
                "weapon_1h_sword",
                item_type::WEAPON_MELEE,
                slot_type::WEAPON,
            ),
            ("weapon_bow", item_type::WEAPON_BOW, slot_type::WEAPON),
        ];
        for level in 1..=5 {
            for (slot, kind, place) in slots {
                let path = format!("equipment/geode/crystal_{slot}_drop_0{level}");
                let mut def = item(path, kind, place, item_rarity::CRYSTAL1 + level - 1);
                def.name_key = "$prefabs_equipment_crystal_name".into();
                items.push(def);
            }
        }
        let class = ClassInfo {
            id: "zq".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let content = WorldContent::new(catalog(), ClassCatalog::from_classes(&[class]).unwrap())
            .with_items(ItemCatalog::from_items(items));
        let knight = Wearer::of_types(&[item_type::WEAPON_MELEE]);
        let given = |level, source| {
            let at = PiecesAt {
                kind: WorldKind::Adventure,
                level,
                floor: 0,
                biome: None,
                source: Some(source),
            };
            let mut given = std::collections::BTreeMap::new();
            for seed in 0..4_000_u64 {
                for (piece, raised) in of_chest(&content, at, (&knight, 0.0), 3, seed) {
                    let ItemData::Gear(gear) = &piece.data else {
                        panic!("{piece:?} is no gear");
                    };
                    assert!(!piece.prefab.contains("bow"), "the knight wears no bow");
                    assert!(!raised || gear.rarity < item_rarity::CRYSTAL1);
                    *given.entry(gear.rarity).or_insert(0) += 1;
                }
            }
            given
        };
        let crystal = |given: &std::collections::BTreeMap<i64, u32>, rarity| {
            given.get(&rarity).copied().unwrap_or_default()
        };
        let long_shade = given(15, Source::Chest);
        assert!(
            crystal(&long_shade, item_rarity::CRYSTAL5) > 0,
            "{long_shade:?}"
        );
        assert!(
            crystal(&long_shade, item_rarity::CRYSTAL1) > 100,
            "{long_shade:?}"
        );
        let mobs = given(15, Source::Kill);
        assert_eq!(crystal(&mobs, item_rarity::CRYSTAL5), 0, "{mobs:?}");
        let uber_8 = given(11, Source::Chest);
        assert!(
            uber_8.keys().all(|&rarity| rarity < item_rarity::CRYSTAL1),
            "{uber_8:?}"
        );
    }

    #[test]
    fn a_block_gives_the_palette_s_item_by_the_client_s_keys() {
        let blocks = catalog();
        let item = |kind, data| block_item(cell(kind, data), &blocks);
        // The exact material, then the value under flags 0, then the flags under value 0: a
        // placed glass (wire bits 24 to 26 empty) misses its entry and gives the primal of its
        // type, as the client drew it on the rig.
        assert_eq!(item(24, 0x1638), Some("placeable/block/color/blue_01"));
        assert_eq!(item(24, 0x0300_1638), Some("placeable/block/color/blue_01"));
        assert_eq!(
            item(18, 0x0300_0055),
            Some("placeable/block/glass/black_01")
        );
        assert_eq!(item(18, 0), Some(Primal::Blue.item()));
        assert_eq!(item(10, 9), Some("placeable/block/textured/grid"));
        // A sign is no block, but the palette names it; terrain gives its variant's primal; the
        // bit, a sprout and kind 63 give nothing.
        assert_eq!(item(7, 1), Some("placeable/sign/player/wood"));
        assert_eq!(item(2, 1), Some(Primal::Purple.item()));
        assert_eq!(item(24, 0x2000_1638), None);
        assert_eq!(item(62, 0), None);
        assert_eq!(item(63, 0), None);
    }
}
