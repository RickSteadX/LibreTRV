//! What a broken block, a mob or a chest gives (docs/worlds-plan.md section 5, the loot seam):
//! the worlds' drop tables, which hand their stacks to [`crate::Registry::drop_loot`] with the
//! breaker or the killer as the owner.
//!
//! A dungeon's chest ([`of_chest`], ours until a capture shows one opened; worlds-plan section 4,
//! step 4): one loot piece of gear ([`crate::gear::is_loot`]) of any type, of the rarity its
//! world's zone level gives (data/tuning.yaml), at level 0, its stats rolled by the gear rules.
//! S1's chest named its tables in its tags (`smallchest`, `lairchest4`, `fluxrock*`, OBSERVED);
//! what they hold is the official server's (UNKNOWN).
//!
//! A broken block ([`block_item`], docs/research/drops.md) gives its breaker the item the client's
//! own "Block" cube shows, into the build bag with no cube of the server's
//! ([`crate::Registry::break_blocks`]): the authority half of the client's drop, `FUN_140584cd0`,
//! which the client holds compiled (FACT). OBSERVED: 165 of 165 official terrain breaks (the tool,
//! a cannon and a bomb, in the hub and in adventure worlds) gave one primal block into the build
//! bag in the frame of the change, with no cube; on the rig on 2026-10-31 the 103-457 client drew
//! this rule's item for each of the 78 kinds and variants broken (1,457 breaks). The rule, in the
//! client's order:
//!
//! 1. A cell with wire bit 29 ([`crate::NO_ITEM_CELL_BIT`]) and the kinds of
//!    [`block_kinds::NO_ITEM`] give nothing (FACT).
//! 2. The palette's item for the cell's material, the keys tried in turn (kind, wire bits 24 to
//!    26, value), (kind, 0, value), (kind, bits 24 to 26, 0) and (kind, 0, 0), with no fallback
//!    (FACT, `FUN_14055D870`); the block items beyond the palette, the natural blocks among them,
//!    are not in the client's table.
//! 3. Solid (21), the structures (23), player colour (24), path (36) and dirt of value 19: the
//!    primal of the cell's colour (FACT, `FUN_1405AD570`): grey below a saturation of 0.1, else the
//!    colour at full saturation and value nearest in CIE Lab (D65) to a primal block's own colour
//!    made the same way, the first on a tie. A match in RGB would differ on 1.1 % of the install's
//!    tree voxels (OBSERVED).
//! 4. Any other kind: its type's primal ([`block_kinds::primal`]), terrain by variant; none for
//!    the rest (FACT).
//!
//! Officially the objects (5, 61, 77, 177, 180, 181; 89, 94, 160, 174) give their block entity's
//! item, and the music note (90) and the tracks (120 to 122) their own: troved keeps no block
//! entity on a cell and places its objects as entities, so these take step 2's (ours). A hit whose
//! damage flags hold bit 3 gives nothing officially; no ability troved runs sets it (the counts of
//! 2026-10-31). A full bag loses the item, since the authority half has no fallback (FACT).
//!
//! An ore ([`of_ore`]) falls as a loot cube instead:
//!
//! - The resource block ([`crate::adventure::ORE_KIND`]) gives the install's item
//!   `item/crafting/ore_<name>` of its model, if the item catalog holds it (9 of the 34 models).
//!   The items and the models the exe registers by value
//!   ([`crate::adventure::underground::ORE_MODELS`]) share their names (FACT both); that a model
//!   gives the item of its name is INFERRED. One a block: a mined common ore of the capture of
//!   2026-10-26 gave one cube of one `item/crafting/ore_common` at the block's centre (OBSERVED,
//!   docs/research/gear-inventory.md section 5.5).
//! - The somber soul's (value 7, [`crate::adventure::underground::SOMBER_SOUL`]) gives
//!   `item/crafting/darksoul` (FACT, the install's Somber Soul is that item and is "found in ore
//!   veins"), the golden soul's (value 4) `item/crafting/goldensoul` (INFERRED, as the ore's value
//!   is).
//!
//! Plants give nothing yet; officially they gave crafting items (warpseed, bulbs, bottles), which
//! their own drop tables are to give.

use trove_content::kiwi::Cell;

use crate::adventure::underground::{GOLDEN_SOUL, SOMBER_SOUL};
use crate::adventure::{ORE_KIND, ore_name};
use crate::block::BlockCatalog;
use crate::block_kinds::{self, Primal};
use crate::columns::NO_ITEM_CELL_BIT;
use crate::loot::ItemStack;
use trove_content::tables::ItemCatalog;

/// The somber soul ore's item (FACT, module docs).
pub const SOMBER_SOUL_ITEM: &str = "item/crafting/darksoul";

/// The golden soul ore's item (INFERRED, module docs).
pub const GOLDEN_SOUL_ITEM: &str = "item/crafting/goldensoul";

/// The kinds that give the primal of their colour (FACT, the mask 0x10_01A0_0000 of
/// `FUN_1405AD570`), and dirt of [`COLOUR_DIRT`].
const COLOUR_KINDS: [u16; 4] = [21, 23, 24, 36];

/// Dirt (kind 1) of this value gives the primal of its colour too (FACT, as [`COLOUR_KINDS`]).
const COLOUR_DIRT: u32 = 19;

/// What a dungeon's chest gives in a world of zone level `level`, drawn from `seed` (module
/// docs): one loot piece, or nothing when the install has none.
#[must_use]
pub fn of_chest(content: &crate::content::WorldContent, level: u8, seed: u64) -> Vec<ItemStack> {
    let Some(def) = content.pick_piece(None, seed) else {
        return Vec::new();
    };
    let Some(gear) = crate::gear::roll(
        def,
        content.data.chest_rarity(level),
        0,
        seed.rotate_left(17),
        &content.data.tuning().gear,
    ) else {
        return Vec::new();
    };
    vec![ItemStack::new(def.path.clone(), 1).with_data(crate::inventory::ItemData::Gear(gear))]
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

/// What breaking the ore whose cell is `cell` gives (module docs): its model's item of `items`
/// or a soul's; nothing for any other block.
#[must_use]
pub fn of_ore(cell: Cell, items: &ItemCatalog) -> Vec<ItemStack> {
    if cell.kind != ORE_KIND {
        return Vec::new();
    }
    let item = match block_kinds::variant(cell.data) {
        SOMBER_SOUL => Some(SOMBER_SOUL_ITEM.to_owned()),
        GOLDEN_SOUL => Some(GOLDEN_SOUL_ITEM.to_owned()),
        value => ore_name(value)
            .map(|name| format!("item/crafting/ore_{name}"))
            .filter(|item| items.get(item).is_some()),
    };
    item.map(|item| vec![ItemStack::new(item, 1)])
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::ore_cell;
    use crate::block::BlockKey;
    use trove_content::tables::PlacementMaterial;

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
            .map(|ore| trove_content::tables::ItemDef::new(&format!("item/crafting/ore_{ore}")));
        super::of_ore(cell, &ItemCatalog::from_items(items.to_vec()))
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
