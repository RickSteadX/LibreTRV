//! The client's placement rules of an item, its 0x64 section 1 field 4
//! (`libretrv_content::tables::ItemDef::placement_rules`), which trvd checks again before it
//! places what the item places (FACT 457 `FUN_14080cc40`, the client's check through
//! `FUN_14077fc20`; the bit names from its `$Placeable*` texts, INFERRED in the order the exe lists
//! them):
//!
//! | Bit | The client refuses the item | trvd |
//! |---:|---|---|
//! | 0x01 | where the cell's plot does not take it (`$PlaceableNotInClubWorldOrGroupAccessLocations`) | off a standing cornerstone's lot, outside a club's world (INFERRED: the plot takes it where a cornerstone stands) |
//! | 0x02 | in a public world, one with neither definition f12 nor f17, its club (`$PlaceableNotOnPublicWorlds`) | outside a club's world (trvd sends no f12) |
//! | 0x04 | in a club's world at its gardening cap (`$PlaceableNotWhenAtMaxGardening`) | in a club's world whose garden is full (crate::club_garden); trvd tells the placer the text, as its count also holds sprouts, which the client's does not (ours) |
//! | 0x08 | on a cornerstone (`$PlaceableNotOnCornerstone`) | on a standing cornerstone's lot |
//! | 0x10 | in a club's world (`$PlaceableNotInClubWorld`) | in a club's world |
//! | 0x20 | off a cornerstone (`$PlaceableNotInGroupAccessLocations`) | off a standing cornerstone's lot |
//! | 0x40 | where the cornerstone's column already holds a cell of the item's block kind | not checked: no item of the 475 install has it |
//!
//! The bits 0x01, 0x08, 0x20 and 0x40 refuse a cell no plot holds at all (FACT); a club's world
//! counts as one plot (INFERRED). The client shows the text and never sends a refused placement,
//! so trvd refuses silently, but for 0x04: the placer gets the cell back (ours).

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
/// The bits that need a plot at the cell (FACT, the client's mask 0x69).
const NEED_A_PLOT: i64 = 0x69;

impl Instance {
    /// The first of the placement rules `rules` that refuses an item at `pos` here (module docs),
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
