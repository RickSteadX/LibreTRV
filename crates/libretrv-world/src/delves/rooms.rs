//! Path rooms, their kill credit and their clears (D3a; gap-1-10 §1, gap-2-12 §4).
//!
//! The official rule (OBSERVED all 4 runs, 30 of 30 clears): a room clears when the last living
//! mob tagged `delveRoom<id>` dies. Those are the room's path mobs, born with it at the tier's
//! start or woken with its monolith; summons, clones and every other `nokillcredit` mob carry no
//! room tag, credit nothing and never hold a room; the boss is no room's.
//! - Each path mob born in a room joins it ([`join`]), where it was born: its home cell in its
//!   block (plan.yaml `birth_rise`), never lifted out of the room.
//! - A death ([`died`], the `on_mob_death` hook, after the kill path's own events) credits its
//!   prefab's first spawn row of its tier that is not full (f0 f3), whoever or whatever killed it.
//! - A member that leaves the world without a death (an admin's despawn, a summon's cap) leaves its
//!   room at the tick's end (`gone`; ours: no capture has one).
//! - The room's last member to go clears it: 0x3ac f10 + 1, f11 − 1 on a monolith room,
//!   f17\[k\].f7 true (flushed at the tick's end), and the god strike in the same tick at the
//!   room's tag-15 cell, or a monolith room's at the monolith's cell; the tier's first clear
//!   activates its checkpoint (`checkpoint::cleared`).

use std::collections::BTreeSet;
use std::time::Instant;

use super::DelveData;
use super::ground::chevrons;
use crate::events::{EntityId, Outgoing};
use crate::instance::Instance;

/// The tag of a mob that gives no kill credit (FACT, `_spawnclone` f18).
pub const NO_KILL_CREDIT: &str = "nokillcredit";

/// A living mob of a room.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// Its tier.
    pub tier: u32,
    /// Its room, k.
    pub room: usize,
    /// Its prefab, which its kill credits.
    pub prefab: String,
}

/// One path room.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomPath {
    /// Its living mobs.
    pub(crate) living: BTreeSet<EntityId>,
    /// Whether it was cleared.
    pub(crate) cleared: bool,
    /// Its room point, the tag-15 cell.
    pub(crate) point: [i32; 3],
    /// Its monolith, on a monolith room.
    pub(crate) monolith: Option<EntityId>,
}

impl RoomPath {
    /// A room whose room point is `point`.
    #[must_use]
    pub(crate) fn at(point: [i32; 3]) -> Self {
        Self {
            point,
            ..Self::default()
        }
    }
}

/// The mob `mob` of prefab `prefab` joins room `room` of tier `tier`, its kill to credit its
/// prefab's row; a `nokillcredit` mob joins none (module docs).
pub fn join(instance: &mut Instance, mob: EntityId, tier: u32, room: usize, prefab: &str) {
    let tags = (instance.sim.ents.brain.get(&mob)).map(|mind| mind.view.tags.clone());
    if (tags.unwrap_or_default().iter()).any(|tag| tag.eq_ignore_ascii_case(NO_KILL_CREDIT)) {
        return;
    }
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let Some(path) = delve.path.tiers.get_mut(&tier) else {
        return;
    };
    let Some(slot) = path.rooms.get_mut(room) else {
        return;
    };
    slot.living.insert(mob);
    let member = Member {
        tier,
        room,
        prefab: prefab.to_owned(),
    };
    delve.path.mobs.insert(mob, member);
}

/// The mob `mob` died at `now` (module docs); nothing for a mob of no room.
pub fn died(instance: &mut Instance, mob: EntityId, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let Some(member) = delve.path.mobs.get(&mob) else {
        return Vec::new();
    };
    let (tier, prefab) = (i64::from(member.tier), member.prefab.clone());
    let state = delve.service_mut().state_mut();
    let open = (state.spawns.iter_mut()).find(|row| {
        row.tier == tier && !row.boss && row.prefab == prefab && row.killed < row.total
    });
    if let Some(row) = open {
        row.killed += 1;
    }
    leave(instance, mob, now)
}

/// The members that left the world since the last call without a death, each out of its room
/// at `now` (module docs): the tick's end calls it, after the tick's deaths were settled.
pub(crate) fn gone(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_ref() else {
        return Vec::new();
    };
    let brains = &instance.sim.ents.brain;
    let gone: Vec<EntityId> = (delve.path.mobs.keys())
        .filter(|mob| !brains.contains_key(mob))
        .copied()
        .collect();
    (gone.into_iter())
        .flat_map(|mob| leave(instance, mob, now))
        .collect()
}

/// The member `mob` leaves its room at `now`, clearing it when it was the last (module docs).
fn leave(instance: &mut Instance, mob: EntityId, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let Some(member) = delve.path.mobs.remove(&mob) else {
        return Vec::new();
    };
    let Some(path) = delve.path.tiers.get_mut(&member.tier) else {
        return Vec::new();
    };
    let first = !path.rooms.iter().any(|room| room.cleared);
    let Some(room) = path.rooms.get_mut(member.room) else {
        return Vec::new();
    };
    room.living.remove(&mob);
    if !room.living.is_empty() || room.cleared {
        return Vec::new();
    }
    room.cleared = true;
    let (point, monolith) = (room.point, room.monolith);
    let checkpoint = path.checkpoint;
    let state = delve.service_mut().state_mut();
    if state.scalars.index == i64::from(member.tier) {
        state.scalars.rooms_cleared += 1;
        if monolith.is_some() {
            state.scalars.monoliths_left = (state.scalars.monoliths_left - 1).max(0);
        }
        if let Some(room) = state.rooms.rooms.get_mut(member.room) {
            room.cleared = true;
        }
    }
    let at = monolith
        .and_then(|monolith| instance.sim.ents.place.get(&monolith))
        .map_or(point, |place| chevrons::strike_cell(place.at));
    let mut events = chevrons::god_strike(instance, at, &DelveData::builtin().ground.god_strike);
    if first && let Some(checkpoint) = checkpoint {
        events.extend(super::checkpoint::cleared(instance, checkpoint, now));
    }
    events
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet, VecDeque};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::DamageInfo;
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::columns::{ColumnSet, ColumnTerrain, ShellTemplate};
    use crate::combat::Strike;
    use crate::delves::DelveOrder;
    use crate::delves::ground::templates::Rooms;
    use crate::delves::ground::{DelveGround, DelveRun, GroundIndex, archive, dress};
    use crate::delves::plan::{self, Run};
    use crate::events::SessionId;
    use crate::motion::Terrain;
    use crate::test_rig::{account, flat_hub, registry};
    use crate::{PlayerSeed, Position, Registry, WorldContent, WorldFactory, WorldSpec};

    const ALICE: SessionId = SessionId(1);

    /// A private delve of `depth` and `seed` on the archive's rooms, built as trvd's host builds
    /// it, alice in it and never killed.
    fn world(
        content: &Arc<WorldContent>,
        rooms: &Arc<Rooms>,
        seed: i64,
        depth: u32,
    ) -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let flat = flat_hub(&content.blocks);
        let (blocks, rooms) = (Arc::clone(content), Arc::clone(rooms));
        let factory = move |spec: &WorldSpec<'_>| {
            let data = DelveData::builtin();
            let (order, seed) = (spec.delve.unwrap(), spec.seed.unwrap_or_default());
            let shell = ShellTemplate::blank();
            let ground = DelveGround::new(Arc::clone(&rooms), DelveRun::of(order, seed), &shell)
                .with_marks(plan::marks(&data.plan, Run::of(order, seed)))
                .with_tiers(dress::tiers(&data.plan, Run::of(order, seed)));
            let ground = Arc::new(ground);
            let entry = ground.entry_columns().to_vec();
            let set = ColumnSet::delve(ground, entry, shell)?;
            let mut setup = flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })?;
            setup.config.bounds = order.bounds(&data.world);
            let [x, y, z] = data.world.world.spawn;
            setup.generator = Box::new(ColumnTerrain::from_set_at(
                set,
                &blocks.blocks,
                Position::new(x, y, z),
            )?);
            setup.initial_protection.clear();
            Ok(setup)
        };
        let mut registry = registry(Arc::clone(content), factory);
        let member = account(&mut store, 1);
        let mut order = DelveOrder::private(&DelveData::builtin().world, depth, vec![member]);
        order.forced.clear();
        let world = (registry.open_delve(&mut store, &order, seed, (0.0, 1_000))).unwrap();
        let mut player = PlayerSeed::new(member);
        player.base_stats[crate::stats::MAX_HEALTH] = 1e12;
        registry.join(&mut store, world, ALICE, player).unwrap();
        (store, registry, world)
    }

    /// The cells of tier `index`'s blocks a player walks to from its start: every one no block
    /// fills that joins the start's room point.
    fn cave(registry: &mut Registry, world: WorldId, index: &GroundIndex) -> HashSet<[i32; 3]> {
        let (_, blocks) = registry.instance_mut(world).unwrap().sim_and_blocks();
        let boxes: Vec<_> = (index.blocks.iter().map(|block| block.bounds))
            .chain([index.start.block.bounds, index.lair.block.bounds])
            .collect();
        let inside = |p: [i32; 3]| {
            (boxes.iter()).any(|(lo, hi)| (0..3).all(|i| lo[i] <= p[i] && p[i] <= hi[i]))
        };
        let start = index.start.block.room_point;
        let (mut seen, mut queue) = (HashSet::from([start]), VecDeque::from([start]));
        while let Some(at) = queue.pop_front() {
            for (axis, step) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                let mut p = at;
                p[axis] += step;
                if inside(p) && !blocks.solid(p) && seen.insert(p) {
                    queue.push_back(p);
                }
            }
        }
        seen
    }

    fn alive(registry: &Registry, world: WorldId, mob: EntityId) -> bool {
        let sim = &registry.instance(world).unwrap().sim;
        sim.ents.brain.contains_key(&mob) && !sim.ents.dead(mob)
    }

    /// Where the official rule and trvd part on tier `n`'s rooms, whose members are `members`
    /// (mob → room): a room is cleared once all its members are dead, f10 their count.
    fn parted(
        registry: &Registry,
        world: WorldId,
        n: u32,
        members: &BTreeMap<EntityId, usize>,
    ) -> Vec<String> {
        let delve = registry.delve(world).unwrap();
        let state = delve.service().state();
        let mut parted = Vec::new();
        let mut cleared = 0;
        for (k, room) in delve.path.tiers[&n].rooms.iter().enumerate() {
            let mut ours = members
                .iter()
                .filter(|&(_, &room)| room == k)
                .map(|(&mob, _)| mob);
            let first = ours.next();
            let want = first.is_some()
                && !first
                    .into_iter()
                    .chain(ours)
                    .any(|mob| alive(registry, world, mob));
            let told = (state.rooms.rooms.get(k)).is_some_and(|room| room.cleared);
            if want != told || want != room.cleared {
                parted.push(format!(
                    "tier {n} room {k}: all dead {want}, cleared {told}"
                ));
            }
            cleared += i64::from(want);
        }
        if state.scalars.rooms_cleared != cleared {
            parted.push(format!(
                "tier {n}: f10 {} of {cleared}",
                state.scalars.rooms_cleared
            ));
        }
        parted
    }

    /// The archive's rooms (`TRV_DUNGEON_ARCHIVE`, with `TRV_INSTALL`'s prefabs; skipped
    /// without) cleared as a player clears them, two tiers of six runs, eight biomes and every
    /// objective among them: each path mob is born in its room's block where the cave reaches it
    /// (module docs: never lifted into the rock or another room), and each room clears exactly
    /// when its last member dies, its monolith's pack woken first.
    #[test]
    fn archive_rooms_clear_on_their_last_members_death() {
        let (Some(root), Some(install)) = (
            std::env::var_os("TRV_DUNGEON_ARCHIVE"),
            std::env::var_os("TRV_INSTALL"),
        ) else {
            eprintln!("TRV_DUNGEON_ARCHIVE or TRV_INSTALL is not set: skipped");
            return;
        };
        let data = DelveData::builtin();
        let install = libretrv_content::Install::open(install).unwrap();
        let content = Arc::new(WorldContent::from_install(&install, "en").unwrap());
        let read = archive::read(Path::new(&root), &data.rooms, &data.ground.contract).unwrap();
        let rooms = Arc::new(read.rooms);
        let mut faults = Vec::new();
        for (seed, depth) in [(1, 23), (2, 63), (3, 114), (4, 126), (6, 64), (9, 116)] {
            let (_store, mut registry, world) = world(&content, &rooms, seed, depth);
            let mut now = Instant::now();
            for n in 0..2 {
                let _ = registry.delve_tier_start(world, n, now);
                let instance = registry.instance(world).unwrap();
                let set = instance.column_terrain().and_then(ColumnTerrain::set);
                let index = set
                    .and_then(|set| set.beyond().delve()?.index(n))
                    .unwrap()
                    .clone();
                let cave = cave(&mut registry, world, &index);
                let mut members = BTreeMap::new();
                let instance = registry.instance(world).unwrap();
                for (k, room) in registry.delve(world).unwrap().path.tiers[&n]
                    .rooms
                    .iter()
                    .enumerate()
                {
                    let (lo, hi) = index.blocks[k].bounds;
                    for &mob in &room.living {
                        members.insert(mob, k);
                        let cell = instance.sim.at(mob, now).unwrap().map(|v| v.floor() as i32);
                        if !(0..3).all(|i| lo[i] <= cell[i] && cell[i] <= hi[i])
                            || !cave.contains(&cell)
                        {
                            faults.push(format!(
                                "seed {seed} tier {n} room {k}: mob born at {cell:?}, off its room"
                            ));
                        }
                    }
                }
                for (k, block) in index.blocks.iter().enumerate() {
                    let point = block.room_point.map(|v| v as f32 + 0.5);
                    registry
                        .instance_mut(world)
                        .unwrap()
                        .sim
                        .players
                        .get_mut(&ALICE)
                        .unwrap()
                        .position = Position::new(point[0], point[1], point[2]);
                    if let Some(monolith) =
                        registry.delve(world).unwrap().path.tiers[&n].rooms[k].monolith
                    {
                        let _ = registry.delve_interaction(ALICE, monolith, 1, now);
                        for _ in 0..10 {
                            now += Duration::from_millis(40);
                            let _ = registry.tick(now);
                        }
                        for &mob in &registry.delve(world).unwrap().path.tiers[&n].rooms[k].living {
                            members.insert(mob, k);
                        }
                    }
                    // Alice on each member in turn, a hit of 40 % its health at a time.
                    let ours: Vec<EntityId> = (members.iter())
                        .filter(|&(_, &room)| room == k)
                        .map(|(&mob, _)| mob)
                        .collect();
                    for mob in ours {
                        for _ in 0..40 {
                            if !alive(&registry, world, mob) {
                                break;
                            }
                            let instance = registry.instance_mut(world).unwrap();
                            let at = instance.sim.at(mob, now).unwrap();
                            let max = instance
                                .sim
                                .ents
                                .vitals
                                .get(&mob)
                                .map_or(1.0, |vitals| vitals.max);
                            instance.sim.players.get_mut(&ALICE).unwrap().position =
                                Position::new(at[0], at[1], at[2]);
                            let mut blow = DamageInfo::DEFAULT;
                            blow.flat = (max * 0.4).ceil() as i64;
                            let _ =
                                registry
                                    .strike(ALICE, Strike::Ability, Some(&blow), now, &|_| true);
                            for _ in 0..5 {
                                now += Duration::from_millis(40);
                                let _ = registry.tick(now);
                                let parted = parted(&registry, world, n, &members);
                                faults.extend(
                                    parted.into_iter().map(|line| format!("seed {seed} {line}")),
                                );
                            }
                        }
                        if alive(&registry, world, mob) {
                            faults.push(format!(
                                "seed {seed} tier {n} room {k}: a member 40 hits left alive"
                            ));
                        }
                    }
                }
                let state = registry.delve(world).unwrap().service().state();
                if state.scalars.rooms_cleared != 12 {
                    faults.push(format!(
                        "seed {seed} tier {n}: {} rooms cleared of 12",
                        state.scalars.rooms_cleared
                    ));
                }
            }
        }
        faults.dedup();
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
