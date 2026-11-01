//! Reference-model property tests for the invariants that span operations: protected areas on
//! every mutation path, cornerstone ownership, persistence across leave, flush, crash and restart
//! (including a store that fails), the completeness of `BlocksChanged` events, exact presence
//! within the interest radius, and events staying inside their instance.
//!
//! The model encodes this crate's documented semantics (see `trove_world::provisional`): a
//! plot's column takes only the edits of the owner of the cornerstone standing on it, which holds
//! them, shows the ground under the floor and air over it where they hold nothing, and is picked
//! up on leave; a plot an area touches when the world loads is left out; an
//! edit that changes nothing is not recorded; unsaved data is lost on a crash. If a capture
//! changes one of those choices, change the model with it.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use proptest::prelude::*;
use trove_store::{Aabb, AccountId, AreaId, Store, WorldId};
use trove_world::{
    Block, BlockId, BlockPos, EntityId, FlatTerrain, FlatWorldPlan, FlatWorlds, InitialArea,
    InstanceConfig, Outgoing, PlayerSeed, PlotSpec, Registry, SessionId, WorldContent, WorldEvent,
};

use crate::common::{admin, content, options};

/// The model world: small, so random positions often hit areas and cornerstones.
const LO: [i32; 3] = [-6, 0, -6];
const HI: [i32; 3] = [6, 6, 6];

fn small_worlds(content: &WorldContent) -> FlatWorlds {
    let mut worlds = crate::common::flat_worlds(&content.blocks);
    let mut terrain = FlatTerrain::hub(&content.blocks).unwrap();
    terrain.surface_y = 2;
    terrain.depth = 3;
    terrain.plaza_radius = Some(1);
    let mut config = InstanceConfig::hub();
    config.bounds = Aabb::new(LO, HI).unwrap();
    config.plots = PLOTS.map(plot).to_vec();
    worlds.hub = FlatWorldPlan {
        terrain,
        config,
        initial_protection: vec![InitialArea {
            bounds: Aabb::new([-4, 0, -4], [-2, 6, -2]).unwrap(),
            label: "centre".into(),
        }],
    };
    worlds
}

/// The plots' lots, each a quarter of the model world, clear of its centre.
const PLOTS: [[i32; 2]; 2] = [[0, 0], [-16, 0]];

/// The plots' floor, on the ground.
const FLOOR: i32 = 3;

/// The plot at `origin`; its band covers the model world's height.
fn plot(origin: [i32; 2]) -> PlotSpec {
    PlotSpec {
        origin,
        floor: FLOOR,
        facing: 0,
    }
}

fn band(index: usize) -> Aabb {
    plot(PLOTS[index]).band().unwrap()
}

#[derive(Clone, Debug)]
enum Op {
    Edit {
        who: usize,
        pos: [i32; 3],
        block: u8,
    },
    /// An edit aimed inside `target`'s placed cornerstone (or near the centre when none is).
    EditIn {
        who: usize,
        target: usize,
        off: [i32; 3],
        block: u8,
    },
    /// On plot `plot` (2: no plot).
    Place {
        who: usize,
        plot: usize,
    },
    Save(usize),
    Remove(usize),
    LeaveRejoin(usize),
    /// Leave while every store write fails, then join again.
    LeaveFailingRejoin(usize),
    Protect([i32; 3], [i32; 3]),
    Unprotect,
    Reset,
    FlushAll,
    FlushDueFailing,
    /// The registry is dropped without a flush, then the server starts again.
    Crash,
    /// `flush_all`, then a new registry over the same database.
    Restart,
}

fn coord(axis: usize) -> impl Strategy<Value = i32> {
    (LO[axis] - 1)..=(HI[axis] + 1)
}

fn pos() -> impl Strategy<Value = [i32; 3]> {
    [coord(0), coord(1), coord(2)]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => (0usize..2, pos(), 0u8..5).prop_map(|(who, pos, block)| Op::Edit { who, pos, block }),
        // Mostly the owner editing its own cornerstone, sometimes the other player trying to.
        10 => (0usize..2, 0u8..4, [0i32..3, 0i32..3, 0i32..3], 0u8..5)
            .prop_map(|(who, other, off, block)| {
                let target = if other == 0 { 1 - who } else { who };
                Op::EditIn { who, target, off, block }
            }),
        6 => (0usize..2, 0usize..3).prop_map(|(who, plot)| Op::Place { who, plot }),
        1 => (0usize..2).prop_map(Op::Save),
        1 => (0usize..2).prop_map(Op::Remove),
        2 => (0usize..2).prop_map(Op::LeaveRejoin),
        2 => (0usize..2).prop_map(Op::LeaveFailingRejoin),
        1 => (pos(), pos()).prop_map(|(a, b)| Op::Protect(a, b)),
        1 => Just(Op::Unprotect),
        1 => Just(Op::Reset),
        1 => Just(Op::FlushAll),
        1 => Just(Op::FlushDueFailing),
        1 => Just(Op::Crash),
        1 => Just(Op::Restart),
    ]
}

/// Air, or one of the first four fixture palette entries.
fn block_of(code: u8) -> Block {
    match code {
        0 => Block::Air,
        n => Block::Palette(BlockId(u32::from(n) - 1)),
    }
}

type Voxels = BTreeMap<[i64; 3], Block>;

#[derive(Clone, Debug, Default)]
struct Owner {
    saved: Option<Voxels>,
    pending: Option<Voxels>,
    /// Plot, content, unsaved.
    placed: Option<(usize, Voxels, bool)>,
}

#[derive(Clone, Debug, Default)]
struct Model {
    world: BTreeMap<BlockPos, Block>,
    saved_world: BTreeMap<BlockPos, Block>,
    areas: Vec<(AreaId, Aabb)>,
    owners: [Owner; 2],
    /// The plots the world loaded: those no area touched then.
    plots: [bool; 2],
    /// The terrain's ground block, which a cornerstone's base is solid as.
    ground: Block,
}

fn offset(volume: &Aabb, pos: BlockPos) -> [i64; 3] {
    let min = volume.min();
    [
        i64::from(pos.x) - i64::from(min[0]),
        i64::from(pos.y) - i64::from(min[1]),
        i64::from(pos.z) - i64::from(min[2]),
    ]
}

impl Model {
    fn bounds() -> Aabb {
        Aabb::new(LO, HI).unwrap()
    }

    /// The loaded plot whose band holds `pos`.
    fn plot_of(&self, pos: BlockPos) -> Option<usize> {
        (0..2).find(|&plot| self.plots[plot] && pos.is_in(&band(plot)))
    }

    /// The plots load: those no area touches.
    fn load(&mut self) {
        self.plots = [0, 1].map(|plot| !self.areas.iter().any(|(_, a)| a.intersects(&band(plot))));
    }

    fn block_at(&self, generated: &dyn Fn(BlockPos) -> Block, pos: BlockPos) -> Block {
        if !pos.is_in(&Self::bounds()) {
            return Block::Air;
        }
        for owner in &self.owners {
            if let Some((plot, content, _)) = &owner.placed
                && pos.is_in(&band(*plot))
            {
                let stored = content.get(&offset(&band(*plot), pos)).copied();
                let base = if pos.y < FLOOR {
                    self.ground
                } else {
                    Block::Air
                };
                return stored.unwrap_or(base);
            }
        }
        self.world
            .get(&pos)
            .copied()
            .unwrap_or_else(|| generated(pos))
    }

    /// The owner's cornerstone is picked up: saved if it changed, kept pending if that failed.
    fn pick_up(&mut self, who: usize, store_works: bool) {
        let owner = &mut self.owners[who];
        if let Some((_, content, unsaved)) = owner.placed.take()
            && unsaved
        {
            if store_works {
                owner.saved = Some(content);
            } else {
                owner.pending = Some(content);
            }
        }
    }

    fn flush_all(&mut self) {
        self.saved_world = self.world.clone();
        for owner in &mut self.owners {
            if let Some((_, content, unsaved)) = owner.placed.as_mut()
                && *unsaved
            {
                owner.saved = Some(content.clone());
                *unsaved = false;
            }
            if let Some(pending) = owner.pending.take() {
                owner.saved = Some(pending);
            }
        }
    }

    /// What survives a crash: flushed edits and saved cornerstones.
    fn crash(&mut self) {
        self.world = self.saved_world.clone();
        for owner in &mut self.owners {
            owner.placed = None;
            owner.pending = None;
        }
        self.load();
    }
}

struct Live {
    store: Store,
    registry: Registry,
    hub: WorldId,
    accounts: [AccountId; 2],
}

/// Starts a server over the database at `path` with both players in the hub (sessions 0 and 1).
fn start(path: &Path, content: Arc<WorldContent>, accounts: Option<[AccountId; 2]>) -> Live {
    let mut store = Store::open(path).unwrap();
    let mut registry = Registry::new(
        Arc::clone(&content),
        Box::new(small_worlds(&content)),
        options(),
        crate::common::ids(),
    );
    let hub = registry.ensure_hub(&mut store).unwrap();
    let accounts = accounts.unwrap_or_else(|| {
        [("test-glyph-0001", "Alice"), ("test-glyph-0002", "Bob")].map(|(glyph, name)| {
            store
                .accounts()
                .allow(admin(), glyph, Some(name))
                .unwrap()
                .id
        })
    });
    for (who, account) in accounts.iter().enumerate() {
        registry
            .join_hub(&mut store, SessionId(who as u64), PlayerSeed::new(*account))
            .unwrap();
    }
    Live {
        store,
        registry,
        hub,
        accounts,
    }
}

/// A client's picture of the world: a snapshot at join plus the changes it was sent.
type View = BTreeMap<BlockPos, Block>;

fn every_position() -> impl Iterator<Item = BlockPos> {
    (LO[0] - 1..=HI[0] + 1).flat_map(|x| {
        (LO[1] - 1..=HI[1] + 1)
            .flat_map(move |y| (LO[2] - 1..=HI[2] + 1).map(move |z| BlockPos::new(x, y, z)))
    })
}

fn snapshot(live: &Live) -> View {
    let instance = live.registry.instance(live.hub).unwrap();
    every_position()
        .map(|pos| (pos, instance.block_at(pos)))
        .collect()
}

fn apply(views: &mut [View; 2], events: &[Outgoing]) {
    for outgoing in events {
        if let WorldEvent::BlocksChanged(changes) = &outgoing.event {
            let view = &mut views[outgoing.to.0 as usize];
            for change in changes {
                view.insert(change.pos, change.block);
            }
        }
    }
}

fn check(
    live: &Live,
    model: &Model,
    views: &[View; 2],
    step: usize,
    op: &Op,
) -> Result<(), TestCaseError> {
    let instance = live.registry.instance(live.hub).unwrap();
    let generated = |pos: BlockPos| instance.generated_block_at(pos);
    for pos in every_position() {
        let block = instance.block_at(pos);
        prop_assert_eq!(
            block,
            model.block_at(&generated, pos),
            "step {} {:?} at {}",
            step,
            op,
            pos
        );
        for (who, view) in views.iter().enumerate() {
            prop_assert_eq!(
                view.get(&pos).copied(),
                Some(block),
                "client {} is out of date at {} after step {} {:?}",
                who,
                pos,
                step,
                op
            );
        }
    }
    for (who, owner) in model.owners.iter().enumerate() {
        let placed = instance.cornerstone(live.accounts[who]);
        prop_assert_eq!(
            placed.is_some(),
            owner.placed.is_some(),
            "step {} {:?}",
            step,
            op
        );
        if let (Some(view), Some((plot, content, unsaved))) = (placed, &owner.placed) {
            prop_assert_eq!(view.band, band(*plot));
            prop_assert_eq!(view.blocks, content.len());
            prop_assert_eq!(view.unsaved, *unsaved, "step {} {:?}", step, op);
        }
    }
    Ok(())
}

fn rejoin(live: &mut Live, who: usize) -> View {
    live.registry
        .join_hub(
            &mut live.store,
            SessionId(who as u64),
            PlayerSeed::new(live.accounts[who]),
        )
        .unwrap();
    snapshot(live)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Edits, cornerstones, admin operations, leaves, flushes, crashes and restarts, against the
    /// reference model, with both clients' views checked after every step.
    #[test]
    fn the_registry_follows_the_reference_model(ops in proptest::collection::vec(op(), 1..50)) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("troved.db");
        let content = content();
        let mut live = start(&path, Arc::clone(&content), None);
        let mut views = [snapshot(&live), snapshot(&live)];
        let mut model = Model {
            areas: live
                .registry
                .instance(live.hub)
                .unwrap()
                .protected_areas()
                .iter()
                .map(|area| (area.id, area.bounds))
                .collect(),
            ground: Block::Palette(FlatTerrain::hub(&content.blocks).unwrap().ground),
            ..Model::default()
        };
        model.load();
        for (step, op) in ops.iter().enumerate() {
            let op = &match op.clone() {
                Op::EditIn { who, target, off, block } => {
                    // The lot's corner in the model world.
                    let base = model.owners[target]
                        .placed
                        .as_ref()
                        .map_or([0, 2, -3], |(plot, _, _)| [[0, 2, 0], [-3, 2, 0]][*plot]);
                    let pos = [base[0] + off[0], base[1] + off[1], base[2] + off[2]];
                    Op::Edit { who, pos, block }
                }
                other => other,
            };
            match op.clone() {
                Op::Edit { who, pos, block } => {
                    let pos = BlockPos::from(pos);
                    let block = block_of(block);
                    let instance = live.registry.instance(live.hub).unwrap();
                    let generated = |pos: BlockPos| instance.generated_block_at(pos);
                    let current = model.block_at(&generated, pos);
                    let protected = model.areas.iter().any(|(_, area)| pos.is_in(area));
                    let lot = model.plot_of(pos);
                    let host = model.owners.iter().position(|owner| {
                        owner.placed.as_ref().is_some_and(|(plot, _, _)| Some(*plot) == lot)
                    });
                    let accepted = pos.is_in(&Model::bounds())
                        && !protected
                        && (lot.is_none() || host == Some(who));
                    let result = live.registry.edit_block(SessionId(who as u64), pos, block);
                    prop_assert_eq!(result.is_ok(), accepted, "step {} {:?}: {:?}", step, op, result);
                    if let Ok(applied) = &result {
                        apply(&mut views, &applied.events);
                        if let Some(change) = applied.change {
                            views[who].insert(change.pos, change.block);
                        }
                    }
                    if accepted && current != block {
                        match host {
                            Some(host) => {
                                let (plot, content, unsaved) =
                                    model.owners[host].placed.as_mut().unwrap();
                                content.insert(offset(&band(*plot), pos), block);
                                *unsaved = true;
                            }
                            None => {
                                model.world.insert(pos, block);
                            }
                        }
                    }
                }
                Op::EditIn { .. } => unreachable!("rewritten above"),
                Op::Place { who, plot } => {
                    let loaded = plot < 2 && model.plots[plot];
                    let clear = loaded && !model.areas.iter().any(|(_, area)| area.intersects(&band(plot)));
                    let free = !model.owners.iter().any(|owner| {
                        owner.placed.as_ref().is_some_and(|(other, _, _)| *other == plot)
                    });
                    // A second claim moves the cornerstone, which has risen since its last.
                    let accepted = clear && free;
                    let instance = live.registry.instance(live.hub).unwrap();
                    let id = PLOTS.get(plot).and_then(|origin| {
                        instance.plots().find(|view| view.spec.origin == *origin)
                    });
                    let (claimed, now) = crate::common::claimed_and_risen();
                    let result = live.registry.claim_plot(
                        &mut live.store,
                        SessionId(who as u64),
                        id.map_or(EntityId(u64::MAX), |view| view.id),
                        claimed,
                    );
                    prop_assert_eq!(result.is_ok(), accepted, "step {} {:?}: {:?}", step, op, result);
                    if let Ok(placed) = &result {
                        apply(&mut views, &placed.events);
                        apply(&mut views, &live.registry.tick(now));
                        model.pick_up(who, true);
                        let owner = &mut model.owners[who];
                        let (content, unsaved) = match owner.pending.take() {
                            Some(pending) => (pending, true),
                            None => (owner.saved.clone().unwrap_or_default(), false),
                        };
                        owner.placed = Some((plot, content, unsaved));
                    }
                }
                Op::Save(who) => {
                    let result = live.registry.save_cornerstone(&mut live.store, SessionId(who as u64));
                    let owner = &mut model.owners[who];
                    prop_assert_eq!(result.is_ok(), owner.placed.is_some());
                    if let Some((_, content, unsaved)) = owner.placed.as_mut() {
                        owner.saved = Some(content.clone());
                        *unsaved = false;
                    }
                }
                Op::Remove(who) => {
                    let result = live.registry.remove_cornerstone(&mut live.store, SessionId(who as u64));
                    prop_assert_eq!(result.is_ok(), model.owners[who].placed.is_some());
                    if let Ok(removal) = &result {
                        apply(&mut views, &removal.events);
                    }
                    model.pick_up(who, true);
                }
                Op::LeaveRejoin(who) => {
                    let departure = live.registry.leave(&mut live.store, SessionId(who as u64)).unwrap();
                    apply(&mut views, &departure.events);
                    prop_assert!(departure.saved.is_ok(), "step {} {:?}: {:?}", step, op, departure.saved);
                    model.pick_up(who, true);
                    model.saved_world = model.world.clone();
                    views[who] = rejoin(&mut live, who);
                }
                Op::LeaveFailingRejoin(who) => {
                    let mut failing = Store::open_in_memory().unwrap();
                    let departure = live.registry.leave(&mut failing, SessionId(who as u64)).unwrap();
                    apply(&mut views, &departure.events);
                    model.pick_up(who, false);
                    views[who] = rejoin(&mut live, who);
                }
                Op::Protect(a, b) => {
                    let bounds = Aabb::from_corners(a, b);
                    let id = live
                        .registry
                        .admin_protect(&mut live.store, admin(), live.hub, bounds, None)
                        .unwrap();
                    model.areas.push((id, bounds));
                }
                Op::Unprotect => {
                    if let Some((id, _)) = model.areas.pop() {
                        live.registry.admin_unprotect(&mut live.store, admin(), id).unwrap();
                    }
                }
                Op::Reset => {
                    let outcome = live.registry.admin_reset(&mut live.store, admin(), live.hub).unwrap();
                    apply(&mut views, &outcome.events);
                    model.world.clear();
                    model.saved_world.clear();
                }
                Op::FlushAll => {
                    live.registry.flush_all(&mut live.store).unwrap();
                    model.flush_all();
                }
                Op::FlushDueFailing => {
                    let mut failing = Store::open_in_memory().unwrap();
                    let _ = live.registry.flush_due(&mut failing, std::time::Instant::now());
                }
                Op::Crash | Op::Restart => {
                    if matches!(op, Op::Restart) {
                        live.registry.flush_all(&mut live.store).unwrap();
                        model.flush_all();
                    }
                    let accounts = live.accounts;
                    drop(live);
                    live = start(&path, Arc::clone(&content), Some(accounts));
                    views = [snapshot(&live), snapshot(&live)];
                    model.crash();
                }
            }
            check(&live, &model, &views, step, op)?;
        }
    }
}

mod presence {
    use std::collections::BTreeMap;

    use proptest::prelude::*;
    use trove_world::{EntityId, Outgoing, Position, Rotation, SessionId, WorldEvent};

    use crate::common::{Harness, joined_entity};

    /// What each session knows of the other entities, from events only.
    #[derive(Default)]
    struct Views(BTreeMap<u64, BTreeMap<EntityId, (Position, Rotation)>>);

    impl Views {
        fn apply(&mut self, events: &[Outgoing]) {
            for outgoing in events {
                let view = self.0.entry(outgoing.to.0).or_default();
                match &outgoing.event {
                    WorldEvent::PlayerSpawned(player) => {
                        view.insert(player.entity, (player.position, player.rotation));
                    }
                    WorldEvent::PlayerMoved {
                        entity,
                        position,
                        rotation,
                    } => {
                        view.insert(*entity, (*position, *rotation));
                    }
                    WorldEvent::PlayerDespawned { entity } => {
                        view.remove(entity);
                    }
                    _ => {}
                }
            }
        }
    }

    #[derive(Clone, Debug)]
    enum Op {
        Move(u64, f32, f32),
        Turn(u64, f32),
        LeaveRejoin(u64),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            6 => (1u64..4, -250.0f32..250.0, -250.0f32..250.0).prop_map(|(s, x, z)| Op::Move(s, x, z)),
            2 => (1u64..4, -3.0f32..3.0).prop_map(|(s, yaw)| Op::Turn(s, yaw)),
            1 => (1u64..4).prop_map(Op::LeaveRejoin),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Within the interest radius every player sees every other exactly where it is, and
        /// nobody keeps an entity that left.
        #[test]
        fn views_are_exact_within_the_interest_radius(ops in proptest::collection::vec(op(), 1..60)) {
            let mut t = Harness::new();
            let accounts: Vec<_> = (0..3).map(|n| t.account(&format!("P{n}"))).collect();
            let mut views = Views::default();
            let mut entity_of = BTreeMap::new();
            for (n, account) in accounts.iter().enumerate() {
                let session = n as u64 + 1;
                let events = t.join(session, *account);
                entity_of.insert(session, joined_entity(&events, session));
                views.0.insert(session, BTreeMap::new());
                views.apply(&events);
            }
            let radius = f64::from(t.hub().config().interest_radius.unwrap());
            for op in &ops {
                match *op {
                    Op::Move(s, x, z) => {
                        let events = t
                            .registry
                            .move_player(SessionId(s), Position::new(x, 32.0, z), Rotation::default(), [0.0; 3])
                            .unwrap();
                        views.apply(&events);
                    }
                    Op::Turn(s, yaw) => {
                        let events = t.registry.rotate_player(SessionId(s), Rotation::new(yaw, 0.0)).unwrap();
                        views.apply(&events);
                    }
                    Op::LeaveRejoin(s) => {
                        let departure = t.registry.leave(&mut t.store, SessionId(s)).unwrap();
                        views.apply(&departure.events);
                        views.0.insert(s, BTreeMap::new());
                        let events = t.join(s, accounts[s as usize - 1]);
                        entity_of.insert(s, joined_entity(&events, s));
                        views.apply(&events);
                    }
                }
                let hub = t.hub();
                for a in 1..4u64 {
                    for b in (1..4u64).filter(|&b| b != a) {
                        let (pa, pb) = (hub.player(SessionId(a)).unwrap(), hub.player(SessionId(b)).unwrap());
                        let seen = views.0[&a].get(&entity_of[&b]).copied();
                        prop_assert!(seen.is_some(), "{} does not know {} after {:?}", a, b, op);
                        if pa.position.distance_squared(pb.position) <= radius * radius {
                            prop_assert_eq!(seen, Some((pb.position, pb.rotation)), "{} sees {} late after {:?}", a, b, op);
                        }
                    }
                    for entity in views.0[&a].keys() {
                        prop_assert!(
                            entity_of.iter().any(|(&s, e)| s != a && e == entity),
                            "{} keeps a ghost {:?}", a, entity
                        );
                    }
                }
            }
        }
    }
}

mod isolation {
    use proptest::prelude::*;
    use trove_store::{WorldId, WorldKind};
    use trove_world::{
        BlockPos, ClassId, EntityId, Outgoing, PlayerSeed, Position, Rotation, SessionId,
        WorldTarget,
    };

    use crate::common::{Harness, RED, SURFACE};

    #[derive(Clone, Debug)]
    enum Op {
        Move(u64, f32),
        Edit(u64, i32),
        Class(u64, u32),
        Transfer(u64),
        Place(u64, i32),
        LeaveRejoin(u64),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            (1u64..5, -100.0f32..100.0).prop_map(|(s, x)| Op::Move(s, x)),
            (1u64..5, 20i32..200).prop_map(|(s, x)| Op::Edit(s, x)),
            (1u64..5, 0u32..20).prop_map(|(s, class)| Op::Class(s, class)),
            (1u64..5).prop_map(Op::Transfer),
            (1u64..5, 0i32..4).prop_map(|(s, slot)| Op::Place(s, slot)),
            (1u64..5).prop_map(Op::LeaveRejoin),
        ]
    }

    fn all_in(t: &Harness, events: &[Outgoing], world: WorldId) -> bool {
        events
            .iter()
            .all(|outgoing| t.registry.world_of(outgoing.to) == Some(world))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Every event goes to sessions of the instance where it happened, a transfer's two
        /// halves to the two worlds, and a cornerstone is only ever where its owner is.
        #[test]
        fn events_stay_in_their_instance(ops in proptest::collection::vec(op(), 1..60)) {
            let mut t = Harness::plotted();
            let adventure = t
                .registry
                .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, None)
                .unwrap()
                .id;
            let accounts: Vec<_> = (0..4).map(|n| t.account(&format!("P{n}"))).collect();
            for (n, account) in accounts.iter().enumerate() {
                t.join(n as u64 + 1, *account);
            }
            for op in &ops {
                let s = match *op {
                    Op::Move(s, _) | Op::Edit(s, _) | Op::Class(s, _) | Op::Transfer(s)
                    | Op::Place(s, _) | Op::LeaveRejoin(s) => s,
                };
                let world = t.registry.world_of(SessionId(s)).unwrap();
                match *op {
                    Op::Move(_, x) => {
                        let events = t
                            .registry
                            .move_player(SessionId(s), Position::new(x, 32.0, 3.0), Rotation::default(), [0.0; 3])
                            .unwrap();
                        prop_assert!(all_in(&t, &events, world), "{:?}", op);
                    }
                    Op::Edit(_, x) => {
                        let pos = BlockPos::new(x, SURFACE + 1, 30);
                        if let Ok(applied) = t.registry.edit_block(SessionId(s), pos, RED) {
                            prop_assert!(all_in(&t, &applied.events, world), "{:?}", op);
                        }
                    }
                    Op::Class(_, class) => {
                        let events = t.registry.switch_class(&mut t.store, SessionId(s), ClassId(class)).unwrap();
                        prop_assert!(all_in(&t, &events, world), "{:?}", op);
                    }
                    Op::Transfer(_) => {
                        let target = if world == t.hub { WorldTarget::Id(adventure) } else { WorldTarget::Hub };
                        let decision = t.registry.request_world_change(&mut t.store, SessionId(s), &target).unwrap();
                        let outcome = t.registry.transfer(&mut t.store, &decision).unwrap();
                        prop_assert!(outcome.departure.saved.is_ok());
                        prop_assert!(all_in(&t, &outcome.departure.events, world), "{:?}", op);
                        prop_assert!(all_in(&t, &outcome.events, decision.to), "{:?}", op);
                    }
                    Op::Place(_, slot) => {
                        let plot = t.instance(world).plots().nth(slot as usize);
                        let plot = plot.map_or(EntityId(0), |plot| plot.id);
                        if let Ok(placed) = t.registry.claim_plot(&mut t.store, SessionId(s), plot, std::time::Instant::now()) {
                            prop_assert_eq!(placed.world, world);
                            prop_assert!(all_in(&t, &placed.events, world), "{:?}", op);
                        }
                    }
                    Op::LeaveRejoin(_) => {
                        let departure = t.registry.leave(&mut t.store, SessionId(s)).unwrap();
                        prop_assert!(departure.saved.is_ok());
                        prop_assert!(all_in(&t, &departure.events, world), "{:?}", op);
                        let account = accounts[s as usize - 1];
                        let events = t.registry.join(&mut t.store, world, SessionId(s), PlayerSeed::new(account)).unwrap();
                        prop_assert!(all_in(&t, &events, world), "{:?}", op);
                    }
                }
                for instance in t.registry.instances() {
                    for view in instance.cornerstones() {
                        prop_assert_eq!(t.registry.world_of_account(view.owner), Some(instance.id()));
                    }
                }
            }
        }
    }
}
