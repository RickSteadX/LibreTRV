//! The client's placement rules of an item, its 0x64 section 1 field 4
//! (`libretrv_content::tables::ItemDef::placement_rules`). trvd checks them again before it places
//! what the item places (`FUN_14080cc40` in build 457, the client's check through
//! `FUN_14077fc20`). The bit names come from its `$Placeable*` texts, assumed in the order the exe
//! lists them.

use crate::geom::BlockPos;
use crate::instance::Instance;

/// 0x01: only where the cell's plot takes the item.
pub const PLOT_ONLY: i64 = 0x01;
/// 0x02: not in a public world.
pub const NOT_PUBLIC: i64 = 0x02;
/// 0x04: not in a club's world at its gardening cap.
pub const AT_MAX_GARDENING: i64 = 0x04;
/// 0x08: not on a cornerstone.
pub const NOT_ON_CORNERSTONE: i64 = 0x08;
/// 0x10: not in a club's world.
pub const NOT_IN_CLUB_WORLD: i64 = 0x10;
/// 0x20: only on a cornerstone.
pub const CORNERSTONE_ONLY: i64 = 0x20;
/// The bits that need a plot at the cell (the client's mask 0x69).
const NEED_A_PLOT: i64 = 0x69;

impl Instance {
    /// The first of the placement rules `rules` that refuses an item at `pos` here,
    /// as its bit; `None` when none does.
    #[must_use]
    pub fn placement_refusal(&self, pos: BlockPos, rules: i64) -> Option<i64> {
        let club = self.club().is_some();
        let lot = self.plots.at(pos);
        let cornerstone = lot.is_some_and(|plot| plot.cornerstone.is_some());
        let refused = [
            (NEED_A_PLOT, lot.is_none() && !club),
            (PLOT_ONLY, !club && !cornerstone),
            (NOT_ON_CORNERSTONE, cornerstone),
            (CORNERSTONE_ONLY, !cornerstone),
            (NOT_PUBLIC, !club),
            (NOT_IN_CLUB_WORLD, club),
            (AT_MAX_GARDENING, self.club_garden_full()),
        ];
        let first = refused
            .into_iter()
            .find(|&(bits, refuses)| rules & bits != 0 && refuses);
        first.map(|(bits, _)| (rules & bits).isolate_lowest_one())
    }
}
