//! What a broken block, a mob or a chest gives (docs/worlds-plan.md section 5, the loot seam):
//! the worlds' drop tables, which hand their stacks to [`crate::Registry::drop_loot`] with the
//! breaker or the killer as the owner.
//!
//! A dungeon's chest ([`of_chest`], ours until a capture shows one opened; worlds-plan section 4,
//! step 4): one loot piece of gear ([`crate::gear::is_loot`]) of any type, of the rarity its
//! world's zone level gives ([`chest_rarity`]), at level 0, its stats rolled by the gear rules.
//! S1's chest named its tables in its tags (`smallchest`, `lairchest4`, `fluxrock*`, OBSERVED);
//! what they hold is the official server's (UNKNOWN).
//!
//! The blocks ([`of_cell`]):
//!
//! - An ore: breaking the resource block ([`crate::adventure::ORE_KIND`]) gives one of the
//!   install's ore items of its model. The install's items `item/crafting/ore_<name>` and the
//!   models the exe registers by value ([`crate::adventure::underground::ORE_MODELS`]) share their
//!   names (FACT both); that a model gives the item of its name is INFERRED. One a block: a mined
//!   common ore of the capture of 2026-10-26 gave one cube of one `item/crafting/ore_common` at
//!   the block's centre (OBSERVED, docs/research/gear-inventory.md section 5.5).
//! - A soul ore: the somber soul's (value 7, [`crate::adventure::underground::SOMBER_SOUL`]) gives
//!   `item/crafting/darksoul` (FACT, the install's Somber Soul is that item and is "found in ore
//!   veins"), the golden soul's (value 4) `item/crafting/goldensoul` (INFERRED, as the ore's value
//!   is).
//! - Any other block that a block item places: that item, one a block, into the breaker's build
//!   bag ([`crate::BlockCatalog::cell_block`]). Ours, the owner's choice of 2026-10-26: the
//!   official server gave nothing for the 90 regular blocks broken in that capture (OBSERVED).
//! - Everything else (plants, decorations, kinds no block item places) gives nothing; plants and
//!   decorations gave crafting items officially (warpseed, bulbs, bottles), which their own drop
//!   tables are to give.

use trove_content::kiwi::Cell;

use crate::adventure::underground::{GOLDEN_SOUL, SOMBER_SOUL};
use crate::adventure::{ORE_KIND, ore_name};
use crate::block::{BLOCK_ITEM_PREFIX, BlockCatalog};
use crate::loot::ItemStack;

/// The ore models whose item the install holds as `item/crafting/ore_<name>` (FACT, the item
/// prefabs, read on 2026-10-26).
pub const ORE_ITEMS: [&str; 9] = [
    "common", "uncommon", "rare", "fire", "ice", "sky", "cinnabar", "gl_upper", "gl_lower",
];

/// The somber soul ore's item (FACT, module docs).
pub const SOMBER_SOUL_ITEM: &str = "item/crafting/darksoul";

/// The golden soul ore's item (INFERRED, module docs).
pub const GOLDEN_SOUL_ITEM: &str = "item/crafting/goldensoul";

/// The rarity of a dungeon chest's gear in a world of zone level `level` (ours): Uncommon at
/// Novice and Adept, then a step up every two levels, Relic from level 9.
#[must_use]
pub fn chest_rarity(level: u8) -> i64 {
    use trove_content::tables::item_rarity;
    match level {
        0..=2 => item_rarity::UNCOMMON,
        3..=4 => item_rarity::RARE,
        5..=6 => item_rarity::EPIC,
        7..=8 => item_rarity::LEGENDARY,
        _ => item_rarity::RELIC,
    }
}

/// What a dungeon's chest gives in a world of zone level `level`, drawn from `seed` (module
/// docs): one loot piece, or nothing when the install has none.
#[must_use]
pub fn of_chest(content: &crate::content::WorldContent, level: u8, seed: u64) -> Vec<ItemStack> {
    let Some(def) = content.pick_piece(None, seed) else {
        return Vec::new();
    };
    let Some(gear) = crate::gear::roll(def, chest_rarity(level), 0, seed.rotate_left(17)) else {
        return Vec::new();
    };
    vec![ItemStack::new(def.path.clone(), 1).with_data(crate::inventory::ItemData::Gear(gear))]
}

/// What breaking the block whose cell is `cell` gives (module docs): an ore's or a soul's item,
/// a block's own block item from `blocks`, else nothing.
#[must_use]
pub fn of_cell(cell: Cell, blocks: &BlockCatalog) -> Vec<ItemStack> {
    if cell.kind == ORE_KIND {
        let value = cell.data & 0x00FF_FFFF;
        let item = match value {
            SOMBER_SOUL => Some(SOMBER_SOUL_ITEM.to_owned()),
            GOLDEN_SOUL => Some(GOLDEN_SOUL_ITEM.to_owned()),
            _ => ore_name(value)
                .filter(|name| ORE_ITEMS.contains(name))
                .map(|name| format!("item/crafting/ore_{name}")),
        };
        return item
            .map(|item| vec![ItemStack::new(item, 1)])
            .unwrap_or_default();
    }
    blocks
        .cell_block(cell.kind, cell.data)
        .and_then(|id| blocks.get(id))
        .map(|entry| entry.key.path.as_str())
        .filter(|path| path.to_ascii_lowercase().starts_with(BLOCK_ITEM_PREFIX))
        .map(|path| vec![ItemStack::new(path, 1)])
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::ore_cell;
    use crate::block::BlockKey;
    use trove_content::tables::PlacementMaterial;

    fn catalog() -> BlockCatalog {
        let material = |block_type, value| PlacementMaterial {
            block_type,
            flags: 0,
            value,
        };
        BlockCatalog::from_keys([
            BlockKey::with_material("placeable/block/color/blue_01", material(24, 0x1638)),
            BlockKey::with_material("placeable/block/dirt/dirt_02", material(1, 2)),
            BlockKey::with_material("placeable/block/dirt/dirt_01", material(1, 1)),
            BlockKey::with_material("placeable/sign/player/wood", material(7, 1)),
        ])
        .unwrap()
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
        let blocks = catalog();
        assert_eq!(
            of_cell(ore_cell(0), &blocks),
            [ItemStack::new("item/crafting/ore_common", 1)]
        );
        assert_eq!(
            of_cell(ore_cell(30), &blocks),
            [ItemStack::new("item/crafting/ore_gl_lower", 1)]
        );
        // The souls.
        assert_eq!(
            of_cell(ore_cell(7), &blocks),
            [ItemStack::new(SOMBER_SOUL_ITEM, 1)]
        );
        assert_eq!(
            of_cell(ore_cell(4), &blocks),
            [ItemStack::new(GOLDEN_SOUL_ITEM, 1)]
        );
        // A model without an item and a value without a model give nothing.
        assert!(of_cell(ore_cell(5), &blocks).is_empty());
        assert!(of_cell(ore_cell(99), &blocks).is_empty());
    }

    #[test]
    fn a_block_gives_its_block_item() {
        let blocks = catalog();
        // The variant's own item, then the type's first for a variant no item has.
        assert_eq!(
            of_cell(cell(1, 1), &blocks),
            [ItemStack::new("placeable/block/dirt/dirt_01", 1)]
        );
        assert_eq!(
            of_cell(cell(1, 2 | 0x0100_0000), &blocks),
            [ItemStack::new("placeable/block/dirt/dirt_02", 1)]
        );
        assert_eq!(
            of_cell(cell(1, 9), &blocks),
            [ItemStack::new("placeable/block/dirt/dirt_02", 1)]
        );
        assert_eq!(
            of_cell(cell(24, 0x1638), &blocks),
            [ItemStack::new("placeable/block/color/blue_01", 1)]
        );
        // A plant, a kind without items and a sign (not a block item) give nothing.
        assert!(of_cell(cell(8, 0), &blocks).is_empty());
        assert!(of_cell(cell(3, 0), &blocks).is_empty());
        assert!(of_cell(cell(7, 1), &blocks).is_empty());
    }
}
