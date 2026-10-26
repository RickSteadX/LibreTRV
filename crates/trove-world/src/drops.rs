//! What a broken block, a mob or a chest gives (docs/worlds-plan.md section 5, the loot seam):
//! the worlds' drop tables, which hand their stacks to [`crate::Registry::drop_loot`] with the
//! breaker or the killer as the owner.
//!
//! So far the ore: breaking the resource block ([`crate::adventure::ORE_KIND`]) gives one of the
//! install's ore items of its model. The install's items `item/crafting/ore_<name>` and the
//! models the exe registers by value ([`crate::adventure::underground::ORE_MODELS`]) share their
//! names (FACT both); that a model gives the item of its name is INFERRED. One a block: a mined
//! common ore of the capture of 2026-10-26 gave one cube of one `item/crafting/ore_common` at the
//! block's centre (OBSERVED, docs/research/gear-inventory.md section 5.5). Every other block
//! gives nothing, as officially; plants and decorations gave crafting items there too
//! (warpseed, bulbs, bottles), which their own drop tables are to give.

use trove_content::kiwi::Cell;

use crate::adventure::{ORE_KIND, ore_name};
use crate::loot::ItemStack;

/// The ore models whose item the install holds as `item/crafting/ore_<name>` (FACT, the item
/// prefabs, read on 2026-10-26).
pub const ORE_ITEMS: [&str; 9] = [
    "common", "uncommon", "rare", "fire", "ice", "sky", "cinnabar", "gl_upper", "gl_lower",
];

/// What breaking the block whose cell is `cell` gives: for an ore of a model the install has an
/// item of, one of that item; for anything else nothing.
#[must_use]
pub fn of_cell(cell: Cell) -> Vec<ItemStack> {
    if cell.kind != ORE_KIND {
        return Vec::new();
    }
    match ore_name(cell.data & 0x00FF_FFFF) {
        Some(name) if ORE_ITEMS.contains(&name) => {
            vec![ItemStack::new(format!("item/crafting/ore_{name}"), 1)]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::ore_cell;

    #[test]
    fn an_ore_gives_its_models_item() {
        assert_eq!(
            of_cell(ore_cell(0)),
            [ItemStack::new("item/crafting/ore_common", 1)]
        );
        assert_eq!(
            of_cell(ore_cell(30)),
            [ItemStack::new("item/crafting/ore_gl_lower", 1)]
        );
        // A model without an item, a value without a model and another kind give nothing.
        assert!(of_cell(ore_cell(4)).is_empty());
        assert!(of_cell(ore_cell(7)).is_empty());
        let stone = Cell {
            kind: 3,
            data: 0,
            light: 0,
        };
        assert!(of_cell(stone).is_empty());
    }
}
