//! Property tests on live instances: protected-area checks at the boundaries, and coordinate
//! extremes (no overflow, no panic).

use proptest::prelude::*;
use trove_store::{Aabb, Store};
use trove_world::{
    Block, BlockPos, CornerstoneGeometry, CornerstoneRejection, InstanceSetup, Position, Registry,
    RejectReason, Rotation, SessionId, WorldError, WorldFactory, WorldSpec,
};

use crate::common::{GLASS, Harness, RED, admin, content, ids, options};

/// A hub spanning the whole `i32` range, without a protected centre, with small cornerstones.
fn full_range_factory() -> Box<dyn WorldFactory> {
    let content = content();
    let flat = crate::common::flat_worlds(&content.blocks);
    Box::new(
        move |spec: &WorldSpec<'_>| -> Result<InstanceSetup, WorldError> {
            let mut setup = WorldFactory::setup(&flat, spec)?;
            setup.config.bounds = Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap();
            setup.config.cornerstones =
                Some(CornerstoneGeometry::new([4, 4, 4], [1, 1, 1]).unwrap());
            setup.initial_protection.clear();
            Ok(setup)
        },
    )
}

fn full_range() -> Harness {
    Harness::with_factory(
        Store::open_in_memory().unwrap(),
        content(),
        full_range_factory(),
    )
}

fn coordinate() -> impl Strategy<Value = i32> {
    prop_oneof![
        Just(i32::MIN),
        Just(i32::MIN + 1),
        Just(-1),
        Just(0),
        Just(i32::MAX - 1),
        Just(i32::MAX),
        any::<i32>(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// An area protected on a live instance refuses exactly the blocks it contains: every face,
    /// edge and corner, and one block beyond each, anywhere in the i32 range.
    #[test]
    fn protection_holds_exactly_at_the_boundaries(
        min in [coordinate(), coordinate(), coordinate()],
        span in [0u32..6, 0u32..6, 0u32..6],
        offset in [-1i64..=1, -1i64..=1, -1i64..=1],
        at_max in [any::<bool>(), any::<bool>(), any::<bool>()],
    ) {
        let mut t = full_range();
        let alice = t.account("Alice");
        t.join(1, alice);
        let max = [0, 1, 2].map(|axis| {
            (i64::from(min[axis]) + i64::from(span[axis])).min(i64::from(i32::MAX)) as i32
        });
        let bounds = Aabb::new(min, max).unwrap();
        let area = t
            .registry
            .admin_protect(&mut t.store, admin(), t.hub, bounds, None)
            .unwrap();
        let mut point = [0i64; 3];
        for axis in 0..3 {
            let face = if at_max[axis] { max[axis] } else { min[axis] };
            point[axis] = i64::from(face) + offset[axis];
        }
        let Some(pos) = BlockPos::from_i64(point[0], point[1], point[2]) else {
            return Ok(());
        };
        let before = t.hub().block_at(pos);
        let result = t.edit(1, pos, if before == RED { GLASS } else { RED });
        if pos.is_in(&bounds) {
            match result {
                Err(WorldError::EditRejected(rejection)) => {
                    prop_assert_eq!(rejection.reason, RejectReason::Protected(area));
                    prop_assert_eq!(rejection.current, before);
                }
                other => prop_assert!(false, "expected a rejection at {}, got {:?}", pos, other),
            }
            prop_assert_eq!(t.hub().block_at(pos), before);
        } else {
            prop_assert!(result.is_ok(), "{} should be editable: {:?}", pos, result);
        }
        // A cornerstone anchored there is refused iff its volume touches the area.
        let geometry = CornerstoneGeometry::new([4, 4, 4], [1, 1, 1]).unwrap();
        let placed = t.registry.place_cornerstone(&mut t.store, SessionId(1), pos);
        match geometry.volume_at(pos) {
            None => prop_assert!(matches!(
                placed,
                Err(WorldError::Cornerstone(CornerstoneRejection::OutOfBounds))
            )),
            Some(volume) if volume.intersects(&bounds) => prop_assert!(matches!(
                placed,
                Err(WorldError::Cornerstone(CornerstoneRejection::Protected(id))) if id == area
            )),
            Some(_) => prop_assert!(placed.is_ok(), "{:?}", placed),
        }
    }

    /// Edits, reads, chunk streaming, cornerstones and moves at any coordinates either work or
    /// are refused; nothing panics or overflows.
    #[test]
    fn extreme_coordinates_never_panic(
        x in coordinate(),
        y in coordinate(),
        z in coordinate(),
        fx in any::<f32>(),
        fy in any::<f32>(),
        fz in any::<f32>(),
    ) {
        let mut t = full_range();
        let alice = t.account("Alice");
        t.join(1, alice);
        let pos = BlockPos::new(x, y, z);
        t.edit(1, pos, RED).unwrap();
        prop_assert_eq!(t.hub().block_at(pos), RED);
        let geometry = t.hub().config().chunk;
        let (chunk, index) = geometry.locate(pos);
        prop_assert_eq!(t.hub().chunk_blocks(chunk)[index as usize], RED);
        let _ = t.registry.place_cornerstone(&mut t.store, SessionId(1), pos);
        let _ = t.edit(1, pos.offset(1, 1, 1).unwrap_or(pos), Block::Air);
        let moved = t.registry.move_player(SessionId(1), Position::new(fx, fy, fz), Rotation::new(fx, fy), [0.0; 3]);
        if !(fx.is_finite() && fy.is_finite() && fz.is_finite()) {
            prop_assert!(matches!(moved, Err(WorldError::InvalidPosition(_))));
        }
        t.registry.flush_all(&mut t.store).unwrap();
    }
}

#[test]
fn edits_at_the_corners_of_the_coordinate_range_survive_a_reload() {
    let mut t = full_range();
    let alice = t.account("Alice");
    t.join(1, alice);
    let corners: Vec<BlockPos> = (0..8)
        .map(|bits| {
            let pick = |bit: u32| {
                if bits & (1 << bit) == 0 {
                    i32::MIN
                } else {
                    i32::MAX
                }
            };
            BlockPos::new(pick(0), pick(1), pick(2))
        })
        .collect();
    for &pos in &corners {
        t.edit(1, pos, GLASS).unwrap();
    }
    t.registry
        .leave(&mut t.store, SessionId(1))
        .unwrap()
        .saved
        .unwrap();
    assert_eq!(t.store.chunk_edits().load_all(t.hub).unwrap().len(), 8);

    let content = content();
    let mut registry = Registry::new(content, full_range_factory(), options(), ids());
    let hub = registry.ensure_hub(&mut t.store).unwrap();
    let instance = registry.instance(hub).unwrap();
    for pos in corners {
        assert_eq!(instance.block_at(pos), GLASS, "{pos}");
    }
    assert_eq!(instance.edit_count(), 8);
}
