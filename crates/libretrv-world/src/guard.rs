//! The checks every block change goes through.
//!
//! An instance's persisted edit layer and a cornerstone's blocks can only be changed with a permit,
//! and the only way to get one is through this module: [`authorize_block`] for a single block
//! (inside the world's bounds, outside every protected area, outside an adventure world's
//! unmodifiable zones, [`crate::AdventureGround::unmodifiable`], in a plot's column only as the
//! client's policy lets it, [`plot_allows`], and in a club's world only as its ranks and zones let
//! it, [`ClubAccess`]), [`authorize_stamp`] for each block of an admin's blueprint stamp (the same,
//! with every plot's column refused) and [`authorize_plot`] for claiming a plot (a free plot whose
//! band overlaps no protected area). The permit types have private fields, so no other module can
//! make one. Placed objects pass the same checks ([`authorize_object`]) before they are placed or
//! taken away.
//!
//! Three writes need no permit, because none places a new block: restoring persisted edits when
//! an instance loads (they passed the checks when they were made; an area protected later stops
//! new edits and leaves old ones, just as libretrv-store's `world.protect` leaves stored edits alone),
//! an admin reset, which only reverts positions to the generated terrain, and taking a stamp back
//! where it reverts a position to the generated terrain.

use libretrv_content::tables::MINING_DAMAGE_TYPE;
use libretrv_store::{Aabb, AccountId, AreaId};

use crate::club_world::ClubTemplate;
use crate::clubs::{ClubId, SharedClubs};
use crate::zones::ZoneLayout;

use crate::cornerstone::{PlacedCornerstone, Plot, PlotSpec, PlotState, Plots};
use crate::error::{CornerstoneRejection, RejectReason};
use crate::events::EntityId;
use crate::geom::BlockPos;

/// The damage type the client asks a column's policy with for a placement, and whose hits skip
/// the policy (FACT, `FUN_1408cd210`; `FUN_14052ac50` gate 4).
pub const PLACE_DAMAGE_TYPE: i64 = 31;

/// A protected, non-editable box of a live instance (mirrors a libretrv-store protected area).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Protection {
    /// The store's area id.
    pub id: AreaId,
    /// The protected blocks (inclusive).
    pub bounds: Aabb,
    /// Admin label.
    pub label: Option<String>,
}

/// Where an authorised edit is recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditTarget {
    /// The world's persisted edits (`chunk_edits`).
    World,
    /// The cornerstone of this account (saved as a cornerstone revision).
    Cornerstone(AccountId),
}

/// What changes a block, as the client asks a column's policy (FACT, `FUN_140754bb0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCause {
    /// A placement.
    Place,
    /// A hit of this damage type (`DamageParameters` f11): the block tool's is 3 (FACT,
    /// mining.md), an ability's comes from its data.
    Damage(i64),
}

/// What the checks look at.
pub(crate) struct Rules<'a> {
    pub(crate) bounds: &'a Aabb,
    pub(crate) areas: &'a [Protection],
    pub(crate) plots: &'a Plots,
    /// For a club's world, its club's building rights.
    pub(crate) club: Option<ClubAccess<'a>>,
    /// For an adventure world, its ground, whose file may make zones unmodifiable.
    pub(crate) ground: Option<&'a crate::AdventureGround>,
}

/// A club's world's building rights: the club, trvd's one club book, which holds its ranks'
/// permissions and its zones, the world's template and its zone grid.
#[derive(Clone, Copy)]
pub(crate) struct ClubAccess<'a> {
    pub(crate) club: ClubId,
    pub(crate) book: &'a SharedClubs,
    pub(crate) template: &'a ClubTemplate,
    pub(crate) zones: &'a ZoneLayout,
}

impl ClubAccess<'_> {
    /// The key of the zone `pos` is in: the hex of its block column's centre on the zone grid, as
    /// the client finds it (FACT `FUN_140953170`, the Voronoi cell, and `FUN_14088a4a0`, the key).
    pub(crate) fn zone_of(&self, pos: BlockPos) -> u32 {
        // Block columns, far below 2^24.
        let (x, z) = (pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        self.zones.cell_at(x, z).key()
    }

    /// Whether `editor` may make a change of `cause` at `pos`: never in a zone its template makes
    /// unmodifiable (template 2's sea, [`ClubTemplate::unmodifiable`]), else as its club's rights
    /// say ([`crate::clubs::Book::builds`]). The book is read for this lookup alone.
    pub(crate) fn allows(&self, editor: AccountId, pos: BlockPos, cause: EditCause) -> bool {
        // Block columns, far below 2^24.
        let (x, z) = (pos.x as f32 + 0.5, pos.z as f32 + 0.5);
        if self.template.unmodifiable(self.zones, x, z) {
            return false;
        }
        let damage_type = match cause {
            EditCause::Place => PLACE_DAMAGE_TYPE,
            EditCause::Damage(damage_type) => damage_type,
        };
        let book = self
            .book
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        book.builds(self.club, editor, self.zone_of(pos), damage_type)
    }
}

/// Proof that a block position passed [`authorize_block`] for an editor.
#[derive(Debug)]
pub(crate) struct BlockPermit {
    pos: BlockPos,
    target: EditTarget,
}

impl BlockPermit {
    pub(crate) fn pos(&self) -> BlockPos {
        self.pos
    }

    pub(crate) fn target(&self) -> EditTarget {
        self.target
    }
}

/// The client's policy in `plot`'s column (FACT, `FUN_140754bb0`): a change of `cause` at `pos`
/// passes only when its damage type is 31 (a placement) or 3 (mining), or the cornerstone is
/// damageable, the plot is ready, `is_owner` holds for its cornerstone and `pos` lies in the band.
/// A planted cell takes only the first two, damageable or not (ours, after the wiki: "Bombs,
/// mounts ... cannot destroy plants"; crate::garden). A hit of type 31 skips the policy (FACT,
/// `FUN_14052ac50` gate 4); trvd's hits never have it. Everyone else is refused in the whole
/// column, a free plot's included.
pub(crate) fn plot_allows(
    plot: &Plot,
    is_owner: impl FnOnce(&PlacedCornerstone) -> bool,
    pos: BlockPos,
    cause: EditCause,
) -> bool {
    let damage_type = match cause {
        EditCause::Damage(PLACE_DAMAGE_TYPE) => return true,
        EditCause::Damage(damage_type) => damage_type,
        EditCause::Place => PLACE_DAMAGE_TYPE,
    };
    let typed = |cornerstone: &PlacedCornerstone| {
        matches!(damage_type, PLACE_DAMAGE_TYPE | MINING_DAMAGE_TYPE)
            || (cornerstone.damageable() && cornerstone.garden_at(pos).is_none())
    };
    plot.state() == PlotState::Ready
        && plot.cornerstone.as_ref().is_some_and(|cornerstone| {
            typed(cornerstone) && cornerstone.holds(pos) && is_owner(cornerstone)
        })
}

/// Checks that `editor` may make a change of `cause` to the block at `pos`.
pub(crate) fn authorize_block(
    rules: &Rules<'_>,
    editor: AccountId,
    pos: BlockPos,
    cause: EditCause,
) -> Result<BlockPermit, RejectReason> {
    if !pos.is_in(rules.bounds) {
        return Err(RejectReason::OutOfBounds);
    }
    if let Some(area) = rules.areas.iter().find(|area| pos.is_in(&area.bounds)) {
        return Err(RejectReason::Protected(area.id));
    }
    if rules
        .ground
        .is_some_and(|ground| ground.unmodifiable(pos.x, pos.z))
    {
        return Err(RejectReason::Unmodifiable);
    }
    let target = match rules.plots.at(pos) {
        None if rules
            .club
            .is_some_and(|club| !club.allows(editor, pos, cause)) =>
        {
            return Err(RejectReason::Club);
        }
        None => EditTarget::World,
        Some(plot) if !plot_allows(plot, |c| c.owner() == editor, pos, cause) => {
            return Err(RejectReason::Lot(plot.id));
        }
        // Outside the band only a hit of type 31 passes the policy, and it hits the world's cell.
        Some(plot) => plot
            .cornerstone
            .as_ref()
            .filter(|cornerstone| cornerstone.holds(pos))
            .map_or(EditTarget::World, |cornerstone| {
                EditTarget::Cornerstone(cornerstone.owner())
            }),
    };
    Ok(BlockPermit { pos, target })
}

/// Checks that an admin stamp may change the block at `pos`: the bounds and areas of
/// [`authorize_block`], and every plot's column refused, so the permit always aims at the world's
/// own edits.
pub(crate) fn authorize_stamp(
    rules: &Rules<'_>,
    pos: BlockPos,
) -> Result<BlockPermit, RejectReason> {
    if !pos.is_in(rules.bounds) {
        return Err(RejectReason::OutOfBounds);
    }
    if let Some(area) = rules.areas.iter().find(|area| pos.is_in(&area.bounds)) {
        return Err(RejectReason::Protected(area.id));
    }
    if let Some(plot) = rules.plots.at(pos) {
        return Err(RejectReason::Lot(plot.id));
    }
    Ok(BlockPermit {
        pos,
        target: EditTarget::World,
    })
}

/// Checks that a placed object may stand at, or be taken from, `pos`: for a player the checks of
/// [`authorize_block`] for a placement (an object inside the player's own cornerstone is its
/// fixture, [`crate::cornerstone`]), for the server (`None`, an admin's stamp or command) those of
/// [`authorize_stamp`]. Objects are written to the store directly, so no permit is issued, only
/// where the object goes; whether the cell is free is the instance's check.
pub(crate) fn authorize_object(
    rules: &Rules<'_>,
    editor: Option<AccountId>,
    pos: BlockPos,
) -> Result<EditTarget, RejectReason> {
    let permit = match editor {
        Some(editor) => authorize_block(rules, editor, pos, EditCause::Place),
        None => authorize_stamp(rules, pos),
    };
    permit.map(|permit| permit.target())
}

/// Proof that a plot passed [`authorize_plot`] for a cornerstone's owner.
#[derive(Debug)]
pub(crate) struct PlotPermit {
    owner: AccountId,
    entity: EntityId,
    plot: EntityId,
    lot: PlotSpec,
    band: Aabb,
}

impl PlotPermit {
    pub(crate) fn owner(&self) -> AccountId {
        self.owner
    }

    pub(crate) fn entity(&self) -> EntityId {
        self.entity
    }

    pub(crate) fn plot(&self) -> EntityId {
        self.plot
    }

    pub(crate) fn lot(&self) -> PlotSpec {
        self.lot
    }

    pub(crate) fn band(&self) -> Aabb {
        self.band
    }
}

/// Checks that `owner`, whose player is `entity`, may claim `plot` in this instance: the plot is
/// free, its band overlaps no protected area, and the account's own cornerstone is not under
/// construction (the client asks for none then, FACT). A claim moves a cornerstone placed here
/// already (the registry picks it up).
pub(crate) fn authorize_plot(
    rules: &Rules<'_>,
    owner: AccountId,
    entity: EntityId,
    plot: EntityId,
) -> Result<PlotPermit, CornerstoneRejection> {
    let building = rules.plots.standing().any(|found| {
        found.state() == PlotState::Building
            && found
                .cornerstone
                .as_ref()
                .is_some_and(|c| c.owner() == owner)
    });
    if building {
        return Err(CornerstoneRejection::Building);
    }
    let found = rules
        .plots
        .get(plot)
        .ok_or(CornerstoneRejection::NoPlot(plot))?;
    if let Some(other) = &found.cornerstone {
        return Err(CornerstoneRejection::Taken(other.owner()));
    }
    // Plots off the i32 range never load.
    let band = found
        .spec
        .band()
        .ok_or(CornerstoneRejection::NoPlot(plot))?;
    if let Some(area) = rules
        .areas
        .iter()
        .find(|area| area.bounds.intersects(&band))
    {
        return Err(CornerstoneRejection::Protected(area.id));
    }
    Ok(PlotPermit {
        owner,
        entity,
        plot,
        lot: found.spec,
        band,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn area(id: i64, min: [i32; 3], max: [i32; 3]) -> Protection {
        Protection {
            id: AreaId(id),
            bounds: Aabb::new(min, max).unwrap(),
            label: None,
        }
    }

    fn full() -> Aabb {
        Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap()
    }

    /// notes/water/plan.md D9b test 2: the Drowned World refuses every edit in its Sea of
    /// Regret, whose map columns carry owner 1; an adventure world's Sea of Regret lists the same
    /// layer, unguarded by its file, and takes edits.
    #[test]
    fn a_drowned_worlds_sea_of_regret_refuses_edits_and_an_adventure_worlds_takes_them() {
        use crate::AdventureGround;
        use crate::columns::{ShellTemplate, column_origin};
        use crate::worlds::{TierWorld, WorldKey, ZoneLevel, ZoneRole};
        use crate::zones::Hex;

        let (bounds, plots) = (full(), Plots::default());
        let edit = |g: &AdventureGround, pos: BlockPos, cause: EditCause| {
            let rules = Rules {
                bounds: &bounds,
                areas: &[],
                plots: &plots,
                club: None,
                ground: Some(g),
            };
            authorize_block(&rules, AccountId(1), pos, cause).map(|permit| permit.target())
        };
        // A block of the zone `zone` of `g`: its first hex's site in its ring.
        let block = |g: &AdventureGround, zone: usize| {
            let ring = g.recipe().zones[zone].rule.a.unsigned_abs();
            let hex = (Hex::ORIGIN.ring(ring).into_iter())
                .find(|&hex| g.layout().zone_of(hex) == Some(zone))
                .unwrap();
            // Within a world's coordinates: the conversions are exact.
            let [x, z] = g.layout().site(hex).map(|v| v as i32);
            BlockPos::new(x, 60, z)
        };
        let level = ZoneLevel::new(12).unwrap();
        let drowned = WorldKey::of(crate::worlds::adventure2::DROWNED).unwrap();
        let world = TierWorld::adventure2(drowned, level, 2_832_657_604);
        let g = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        let regret = (g.recipe().zones.iter())
            .position(|zone| {
                zone.official
                    .is_some_and(|o| o.key == "adventure/seaofregret")
            })
            .unwrap();
        let at = block(&g, regret);
        for cause in [EditCause::Place, EditCause::Damage(MINING_DAMAGE_TYPE)] {
            assert_eq!(edit(&g, at, cause), Err(RejectReason::Unmodifiable));
        }
        let header = |g: &AdventureGround, at: BlockPos| {
            let column = g.column(column_origin(at.x, at.z)).unwrap();
            column.to_kiwi(false, &[]).stamp
        };
        assert_eq!(header(&g, at), 1);
        let [sx, sz] = g.spawn_column();
        let start = BlockPos::new(sx, 100, sz);
        assert_eq!(edit(&g, start, EditCause::Place), Ok(EditTarget::World));
        assert_eq!(header(&g, start), 0);

        let g = AdventureGround::new(TierWorld::new(level, 7), ShellTemplate::blank()).unwrap();
        let edge = (g.recipe().zones.iter())
            .position(|zone| zone.role == ZoneRole::Edge)
            .unwrap();
        let layers = &g.recipe().zones[edge].layers;
        assert!(layers.contains(&crate::club_world::UNMODIFIABLE));
        let at = block(&g, edge);
        assert_eq!(edit(&g, at, EditCause::Place), Ok(EditTarget::World));
        assert_eq!(header(&g, at), 0);
    }

    proptest! {
        /// A position is refused as protected exactly when the area contains it, on every face,
        /// edge and corner, anywhere in the i32 range.
        #[test]
        fn protected_iff_contained(
            min in [any::<i32>(), any::<i32>(), any::<i32>()],
            span in [0u32..64, 0u32..64, 0u32..64],
            offset in [-2i64..=2, -2i64..=2, -2i64..=2],
            at_max in [any::<bool>(), any::<bool>(), any::<bool>()],
        ) {
            let max: Vec<i32> = (0..3)
                .map(|axis| i64::from(min[axis]).saturating_add(i64::from(span[axis])).min(i64::from(i32::MAX)) as i32)
                .collect();
            let max = [max[0], max[1], max[2]];
            let protected = area(1, min, max);
            let mut point = [0i64; 3];
            for axis in 0..3 {
                let face = if at_max[axis] { max[axis] } else { min[axis] };
                point[axis] = i64::from(face) + offset[axis];
            }
            let Some(pos) = BlockPos::from_i64(point[0], point[1], point[2]) else {
                return Ok(());
            };
            let bounds = full();
            let plots = Plots::default();
            let areas = [protected.clone()];
            let rules = Rules { bounds: &bounds, areas: &areas, plots: &plots, club: None, ground: None };
            let result = authorize_block(&rules, AccountId(1), pos, EditCause::Place).map(|permit| permit.target());
            if protected.bounds.contains(pos.x, pos.y, pos.z) {
                prop_assert_eq!(result, Err(RejectReason::Protected(AreaId(1))));
            } else {
                prop_assert_eq!(result, Ok(EditTarget::World));
            }
        }
    }
}
