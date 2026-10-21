//! The checks every block change goes through.
//!
//! An instance's persisted edit layer and a cornerstone's blocks can only be changed with a permit,
//! and the only way to get one is through this module: [`authorize_block`] for a single block
//! (inside the world's bounds, outside every protected area, and inside a placed cornerstone only
//! for its owner), [`authorize_stamp`] for each block of an admin's blueprint stamp (the same, with
//! every cornerstone refused) and [`authorize_volume`] for placing a cornerstone (the whole volume
//! inside the bounds, overlapping no protected area and no other player's cornerstone). The permit
//! types have private fields, so no other module can make one. Placed objects pass the same checks
//! ([`authorize_object`]) before they are placed or taken away.
//!
//! Three writes need no permit, because none places a new block: restoring persisted edits when
//! an instance loads (they passed the checks when they were made; an area protected later stops
//! new edits and leaves old ones, just as trove-store's `world.protect` leaves stored edits alone),
//! an admin reset, which only reverts positions to the generated terrain, and taking a stamp back
//! where it reverts a position to the generated terrain.

use std::collections::BTreeMap;

use trove_store::{Aabb, AccountId, AreaId};

use crate::cornerstone::PlacedCornerstone;
use crate::error::{CornerstoneRejection, RejectReason};
use crate::geom::{BlockPos, box_size, box_within};

/// A protected, non-editable box of a live instance (mirrors a trove-store protected area).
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

/// What the checks look at.
pub(crate) struct Rules<'a> {
    pub(crate) bounds: &'a Aabb,
    pub(crate) areas: &'a [Protection],
    pub(crate) cornerstones: &'a BTreeMap<AccountId, PlacedCornerstone>,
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

/// Checks that `editor` may change the block at `pos`.
pub(crate) fn authorize_block(
    rules: &Rules<'_>,
    editor: AccountId,
    pos: BlockPos,
) -> Result<BlockPermit, RejectReason> {
    if !pos.is_in(rules.bounds) {
        return Err(RejectReason::OutOfBounds);
    }
    if let Some(area) = rules.areas.iter().find(|area| pos.is_in(&area.bounds)) {
        return Err(RejectReason::Protected(area.id));
    }
    let target = match rules
        .cornerstones
        .values()
        .find(|cornerstone| pos.is_in(&cornerstone.volume()))
    {
        None => EditTarget::World,
        Some(cornerstone) if cornerstone.owner() == editor => EditTarget::Cornerstone(editor),
        Some(cornerstone) => return Err(RejectReason::ForeignCornerstone(cornerstone.owner())),
    };
    Ok(BlockPermit { pos, target })
}

/// Checks that an admin stamp may change the block at `pos`: the checks of [`authorize_block`]
/// for an editor who owns no cornerstone, so every placed cornerstone is refused and the permit
/// always aims at the world's own edits.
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
    if let Some(cornerstone) = rules
        .cornerstones
        .values()
        .find(|cornerstone| pos.is_in(&cornerstone.volume()))
    {
        return Err(RejectReason::ForeignCornerstone(cornerstone.owner()));
    }
    Ok(BlockPermit {
        pos,
        target: EditTarget::World,
    })
}

/// Checks that a placed object may stand at, or be taken from, `pos`: for a player the checks of
/// [`authorize_block`] (an object inside the player's own cornerstone stays a world object), for
/// the server (`None`, an admin's stamp or command) those of [`authorize_stamp`]. Objects are
/// written to the store directly, so no permit is issued; whether the cell is free is the
/// instance's check.
pub(crate) fn authorize_object(
    rules: &Rules<'_>,
    editor: Option<AccountId>,
    pos: BlockPos,
) -> Result<(), RejectReason> {
    match editor {
        Some(editor) => authorize_block(rules, editor, pos).map(|_| ()),
        None => authorize_stamp(rules, pos).map(|_| ()),
    }
}

/// Proof that a cornerstone volume passed [`authorize_volume`] for its owner.
#[derive(Debug)]
pub(crate) struct VolumePermit {
    owner: AccountId,
    volume: Aabb,
    size: [u32; 3],
}

impl VolumePermit {
    pub(crate) fn owner(&self) -> AccountId {
        self.owner
    }

    pub(crate) fn volume(&self) -> Aabb {
        self.volume
    }

    pub(crate) fn size(&self) -> [u32; 3] {
        self.size
    }
}

/// Checks that `owner` may place a cornerstone over `volume` in this instance. The account must
/// not have one placed here already (the registry enforces one per account across instances).
pub(crate) fn authorize_volume(
    rules: &Rules<'_>,
    owner: AccountId,
    volume: Aabb,
) -> Result<VolumePermit, CornerstoneRejection> {
    if let Some(own) = rules.cornerstones.get(&owner) {
        return Err(CornerstoneRejection::AlreadyPlaced(own.world()));
    }
    let size = box_size(&volume).ok_or(CornerstoneRejection::OutOfBounds)?;
    if !box_within(&volume, rules.bounds) {
        return Err(CornerstoneRejection::OutOfBounds);
    }
    if let Some(area) = rules
        .areas
        .iter()
        .find(|area| area.bounds.intersects(&volume))
    {
        return Err(CornerstoneRejection::Protected(area.id));
    }
    if let Some(other) = rules
        .cornerstones
        .values()
        .find(|cornerstone| cornerstone.volume().intersects(&volume))
    {
        return Err(CornerstoneRejection::Overlaps(other.owner()));
    }
    Ok(VolumePermit {
        owner,
        volume,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use trove_store::WorldId;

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

    fn placed(owner: i64, min: [i32; 3], max: [i32; 3]) -> PlacedCornerstone {
        let rules = Rules {
            bounds: &full(),
            areas: &[],
            cornerstones: &BTreeMap::new(),
        };
        let permit =
            authorize_volume(&rules, AccountId(owner), Aabb::new(min, max).unwrap()).unwrap();
        PlacedCornerstone::new(WorldId(1), permit, BTreeMap::new(), None, false)
    }

    #[test]
    fn checks_bounds_then_areas_then_cornerstones() {
        let bounds = Aabb::new([-10, 0, -10], [10, 20, 10]).unwrap();
        let areas = [area(7, [-2, 0, -2], [2, 20, 2])];
        let cornerstones = BTreeMap::from([(AccountId(5), placed(5, [5, 0, 5], [8, 3, 8]))]);
        let rules = Rules {
            bounds: &bounds,
            areas: &areas,
            cornerstones: &cornerstones,
        };
        let check = |editor: i64, x, y, z| {
            authorize_block(&rules, AccountId(editor), BlockPos::new(x, y, z))
                .map(|permit| permit.target())
        };
        assert_eq!(check(1, 11, 0, 0), Err(RejectReason::OutOfBounds));
        assert_eq!(check(1, 0, -1, 0), Err(RejectReason::OutOfBounds));
        assert_eq!(check(1, 0, 0, 0), Err(RejectReason::Protected(AreaId(7))));
        assert_eq!(check(1, 2, 20, -2), Err(RejectReason::Protected(AreaId(7))));
        assert_eq!(check(1, 3, 20, -2), Ok(EditTarget::World));
        assert_eq!(
            check(1, 5, 0, 5),
            Err(RejectReason::ForeignCornerstone(AccountId(5)))
        );
        assert_eq!(check(5, 8, 3, 8), Ok(EditTarget::Cornerstone(AccountId(5))));
        assert_eq!(check(5, 9, 3, 8), Ok(EditTarget::World));
    }

    #[test]
    fn a_stamp_is_refused_in_every_cornerstone() {
        let bounds = Aabb::new([-10, 0, -10], [10, 20, 10]).unwrap();
        let areas = [area(7, [-2, 0, -2], [2, 20, 2])];
        let cornerstones = BTreeMap::from([(AccountId(5), placed(5, [5, 0, 5], [8, 3, 8]))]);
        let rules = Rules {
            bounds: &bounds,
            areas: &areas,
            cornerstones: &cornerstones,
        };
        let check =
            |x, y, z| authorize_stamp(&rules, BlockPos::new(x, y, z)).map(|permit| permit.target());
        assert_eq!(check(11, 0, 0), Err(RejectReason::OutOfBounds));
        assert_eq!(check(0, 0, 0), Err(RejectReason::Protected(AreaId(7))));
        assert_eq!(
            check(8, 3, 8),
            Err(RejectReason::ForeignCornerstone(AccountId(5)))
        );
        assert_eq!(check(9, 3, 8), Ok(EditTarget::World));
    }

    #[test]
    fn volumes_must_fit_and_avoid_areas_and_other_cornerstones() {
        let bounds = Aabb::new([-10, 0, -10], [10, 20, 10]).unwrap();
        let areas = [area(7, [-2, 0, -2], [2, 20, 2])];
        let cornerstones = BTreeMap::from([(AccountId(5), placed(5, [5, 0, 5], [8, 3, 8]))]);
        let rules = Rules {
            bounds: &bounds,
            areas: &areas,
            cornerstones: &cornerstones,
        };
        let check = |owner: i64, min, max| {
            authorize_volume(&rules, AccountId(owner), Aabb::new(min, max).unwrap())
                .map(|permit| (permit.owner(), permit.size()))
        };
        assert_eq!(
            check(1, [-10, 0, 3], [-3, 5, 10]),
            Ok((AccountId(1), [8, 6, 8]))
        );
        assert_eq!(
            check(1, [-11, 0, 3], [-3, 5, 10]),
            Err(CornerstoneRejection::OutOfBounds)
        );
        assert_eq!(
            check(1, [2, 0, 2], [4, 1, 4]),
            Err(CornerstoneRejection::Protected(AreaId(7)))
        );
        assert_eq!(
            check(1, [8, 3, 8], [9, 4, 9]),
            Err(CornerstoneRejection::Overlaps(AccountId(5)))
        );
        assert_eq!(
            check(5, [-9, 0, 5], [-8, 1, 6]),
            Err(CornerstoneRejection::AlreadyPlaced(WorldId(1)))
        );
        let whole = Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap();
        assert_eq!(
            authorize_volume(&rules, AccountId(1), whole).map(|p| p.size()),
            Err(CornerstoneRejection::OutOfBounds)
        );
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
            let cornerstones = BTreeMap::new();
            let areas = [protected.clone()];
            let rules = Rules { bounds: &bounds, areas: &areas, cornerstones: &cornerstones };
            let result = authorize_block(&rules, AccountId(1), pos).map(|permit| permit.target());
            if protected.bounds.contains(pos.x, pos.y, pos.z) {
                prop_assert_eq!(result, Err(RejectReason::Protected(AreaId(1))));
            } else {
                prop_assert_eq!(result, Ok(EditTarget::World));
            }
        }

        /// A cornerstone volume is refused exactly when it touches the protected box.
        #[test]
        fn volume_refused_iff_it_touches_an_area(
            area_min in [-50i32..50, -50i32..50, -50i32..50],
            area_span in [0u32..10, 0u32..10, 0u32..10],
            volume_min in [-70i32..70, -70i32..70, -70i32..70],
            volume_span in [0u32..10, 0u32..10, 0u32..10],
        ) {
            let area_max = [0, 1, 2].map(|axis| area_min[axis] + area_span[axis] as i32);
            let volume_max = [0, 1, 2].map(|axis| volume_min[axis] + volume_span[axis] as i32);
            let areas = [area(3, area_min, area_max)];
            let volume = Aabb::new(volume_min, volume_max).unwrap();
            let bounds = full();
            let cornerstones = BTreeMap::new();
            let rules = Rules { bounds: &bounds, areas: &areas, cornerstones: &cornerstones };
            let touches = (0..3).all(|axis| {
                volume_min[axis] <= area_max[axis] && area_min[axis] <= volume_max[axis]
            });
            let result = authorize_volume(&rules, AccountId(1), volume).map(|permit| permit.volume());
            if touches {
                prop_assert_eq!(result, Err(CornerstoneRejection::Protected(AreaId(3))));
            } else {
                prop_assert_eq!(result, Ok(volume));
            }
        }
    }
}
