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
    use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::DamageInfo;
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::columns::{ColumnSet, ColumnTerrain, ShellTemplate};
    use crate::combat::Strike;
    use crate::delves::DelveOrder;
    use crate::delves::births::{self, Birth};
    use crate::delves::ground::templates::Rooms;
    use crate::delves::ground::{DelveGround, DelveRun, GroundIndex, archive, dress};
    use crate::delves::plan::{self, Run};
    use crate::delves::types::SpawnForm;
    use crate::events::{SessionId, WorldEvent};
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

    /// A delve's dressing plants break for the item of their name (the owner's "geode plants don't
    /// drop resources"; data/loot_tags.yaml's geode cave rows; `TRV_INSTALL`'s plants and items,
    /// skipped without): every plant a biome places has its tag's row of items the install
    /// holds, but the itemless honeyhex, and one of a tier's broken by alice gives her its item.
    #[test]
    fn dressing_plants_break_for_the_item_of_their_name() {
        let Some(install) = std::env::var_os("TRV_INSTALL") else {
            return eprintln!("TRV_INSTALL is not set: skipped");
        };
        let install = libretrv_content::Install::open(install).unwrap();
        let content = Arc::new(WorldContent::from_install(&install, "en").unwrap());
        let tags = crate::loot_tags::LootTags::builtin();
        let data = DelveData::builtin();
        let placed: BTreeSet<&str> = (data.biomes.iter())
            .flat_map(|row| row.decor.iter().filter_map(|item| item.plant.as_deref()))
            .collect();
        for plant in placed {
            let row = content.plants.plant(&format!("plant/{plant}")).unwrap();
            let rolls = tags.rolls(&row.tag);
            if plant == "geode_cave_honeyhex" {
                assert!(rolls.is_empty(), "{plant}");
                continue;
            }
            let items: Vec<&String> = rolls.iter().flat_map(|roll| roll.items.keys()).collect();
            assert!(!items.is_empty(), "{plant}: {} has no row", row.tag);
            for item in items {
                assert!(content.items.get(item).is_some(), "{plant}: {item}");
            }
        }

        let rooms = crate::delves::ground::fallback::rooms();
        let (_store, mut registry, world) = world(&content, &rooms, 1, 23);
        let instance = registry.instance(world).unwrap();
        let ground = (instance.column_terrain().and_then(ColumnTerrain::set))
            .and_then(|set| set.beyond().delve())
            .unwrap();
        let index = ground.index(0).unwrap();
        let boxes = (index.blocks.iter().map(|block| block.bounds))
            .chain([index.start.block.bounds, index.lair.block.bounds]);
        let (at, plant) = boxes
            .flat_map(|(lo, hi)| {
                (lo[0]..=hi[0]).flat_map(move |x| {
                    (lo[1]..=hi[1]).flat_map(move |y| (lo[2]..=hi[2]).map(move |z| [x, y, z]))
                })
            })
            .find_map(|[x, y, z]| Some(([x, y, z], ground.plant_at(x, y, z)?)))
            .expect("a dressing plant in tier 0");
        let item = format!(
            "item/crafting/{}",
            plant.trim_start_matches("plant/geode_cave_")
        );
        let players = &mut registry.instance_mut(world).unwrap().sim.players;
        let feet = Position::new(at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 1.5);
        players.get_mut(&ALICE).unwrap().position = feet;
        let tool = crate::wear::BlockTool {
            power: 300,
            damage: 100_000,
            damage_type: 3,
        };
        let pos = crate::BlockPos::new(at[0], at[1], at[2]);
        let broken = registry
            .break_block(ALICE, pos, tool, Instant::now())
            .unwrap();
        let given: u32 = (broken.events.iter())
            .filter_map(|out| match &out.event {
                crate::WorldEvent::LootSpawned(cube) | crate::WorldEvent::LootCollected(cube)
                    if cube.prefab == item =>
                {
                    Some(cube.count)
                }
                _ => None,
            })
            .sum();
        assert!((1..=2).contains(&given), "{plant} gave {given} of {item}");
    }

    /// The ticks of each mob's last second: the pace it meant and where it stood.
    type Seconds = BTreeMap<EntityId, VecDeque<(f32, [f32; 3])>>;

    /// What [`ran_into_rock`] counted over a walk: of all mobs' ticks, of their ticks on their
    /// way home, and of one boss's.
    #[derive(Debug, Default)]
    struct Rock {
        ticks: usize,
        stuck: usize,
        home_ticks: usize,
        home_stuck: usize,
    }

    /// The mobs of `world` that ran into the rock at this tick, each counted in `rock` (`boss`'s
    /// apart, in `boss_rock`): those that over their last second meant to walk a block or more
    /// and came less than a quarter of the way, as a block stops a mob's course but not the pace
    /// its client shows.
    fn ran_into_rock(
        registry: &Registry,
        world: WorldId,
        now: Instant,
        seconds: &mut Seconds,
        rock: &mut Rock,
        boss: Option<(EntityId, &mut Rock)>,
    ) {
        let sim = &registry.instance(world).unwrap().sim;
        let mut boss = boss;
        for (&id, mind) in &sim.ents.brain {
            if sim.ents.dead(id) {
                continue;
            }
            let (home, pace) = mind.ai.course();
            let second = seconds.entry(id).or_default();
            second.push_back((pace, mind.ai.position(now)));
            if second.len() > 25 {
                second.pop_front();
            }
            let meant: f32 = second.iter().map(|(pace, _)| pace * 0.04).sum();
            let came = crate::mobs::distance(second[0].1, second[second.len() - 1].1);
            let stuck = second.len() == 25 && meant >= 1.0 && came < 0.25 * meant;
            let rock = match &mut boss {
                Some((boss, rock)) if *boss == id => &mut **rock,
                _ => &mut *rock,
            };
            rock.ticks += 1;
            rock.stuck += usize::from(stuck);
            rock.home_ticks += usize::from(home);
            rock.home_stuck += usize::from(home && stuck);
        }
    }

    /// A walk over tier `index`'s cave from its start through each room point to its lair's
    /// respawn, as the player walks it: its points, room point by room point.
    fn walk(registry: &mut Registry, world: WorldId, index: &GroundIndex) -> Vec<Vec<[f32; 3]>> {
        let (_, blocks) = registry.instance_mut(world).unwrap().sim_and_blocks();
        let mut cells = blocks.class_reader();
        let query = crate::walks::Query {
            limit: 2_000_000,
            up: 2,
            down: 64,
            clearance: 2,
        };
        let stops: Vec<[i32; 3]> = (index.blocks.iter().map(|block| block.room_point))
            .chain([index.lair.respawn])
            .collect();
        let mut from = crate::walks::dropped(&mut cells, index.start.block.room_point);
        let point = |[x, y, z]: [i32; 3]| [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        let mut legs = Vec::new();
        for to in stops {
            let to = crate::walks::dropped(&mut cells, to);
            let path = crate::walks::walk(&mut cells, from, to, query).path;
            legs.push(
                path.unwrap_or_else(|| vec![from, to])
                    .into_iter()
                    .map(point)
                    .collect(),
            );
            from = to;
        }
        legs
    }

    /// The archive's rooms (`TRV_DUNGEON_ARCHIVE`, with `TRV_INSTALL`'s prefabs; skipped
    /// without), on the first tier of three runs: walked through as a player walks them, the
    /// player standing 8 s at each room point, mobs walk home round the rock, not into it, as a
    /// stuck second (told a pace, came under a quarter of it) on fewer than 1 in 20 of their ticks
    /// home (103-475: "mobs de-aggro and keep walking into a wall"); and in the first run's lair
    /// each delve boss, fought by a player who keeps 3 blocks off it, backs off round the rock
    /// and lands its hits from afar (103-475: "I spawned Flakbeard and it just kept running into a
    /// wall").
    #[test]
    fn delve_mobs_walk_round_the_rock() {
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
        let tick = Duration::from_millis(40);
        let mut rock = Rock::default();
        let mut faults = Vec::new();
        for (seed, depth, bosses) in [(2, 63, true), (3, 114, false), (9, 116, false)] {
            let (_store, mut registry, world) = world(&content, &rooms, seed, depth);
            let mut now = Instant::now();
            let _ = registry.delve_tier_start(world, 0, now);
            let instance = registry.instance(world).unwrap();
            let set = instance.column_terrain().and_then(ColumnTerrain::set);
            let index = set
                .and_then(|set| set.beyond().delve()?.index(0))
                .unwrap()
                .clone();
            let mut seconds = Seconds::new();
            let place = |registry: &mut Registry, at: [f32; 3], velocity: [f32; 3]| {
                let sim = &mut registry.instance_mut(world).unwrap().sim;
                let player = sim.players.get_mut(&ALICE).unwrap();
                (player.position, player.velocity) = (Position::new(at[0], at[1], at[2]), velocity);
            };
            for leg in walk(&mut registry, world, &index) {
                let mut at = leg[0];
                for &next in &leg[1..] {
                    while crate::mobs::distance_3d(at, next) > 0.22 {
                        let way = [0, 1, 2].map(|k| next[k] - at[k]);
                        let length = crate::mobs::distance_3d(at, next);
                        at = [0, 1, 2].map(|k| at[k] + way[k] / length * 0.22);
                        place(&mut registry, at, way.map(|v| v / length * 5.5));
                        now += tick;
                        let _ = registry.tick(now);
                        ran_into_rock(&registry, world, now, &mut seconds, &mut rock, None);
                    }
                }
                place(&mut registry, at, [0.0; 3]);
                for _ in 0..200 {
                    now += tick;
                    let _ = registry.tick(now);
                    ran_into_rock(&registry, world, now, &mut seconds, &mut rock, None);
                }
            }
            // Each boss born at its lair's middle P, a player standing 7 blocks off P towards the
            // lair's respawn for 10 s, then for 20 s walking up to 3 blocks off it.
            let p = index.lair.p.map(|v| v as f32);
            let p = [p[0] + 0.5, p[1], p[2] + 0.5];
            let respawn = index.lair.respawn.map(|v| v as f32 + 0.5);
            let (dx, dz) = (respawn[0] - p[0], respawn[2] - p[2]);
            let length = dx.hypot(dz);
            let stand = [p[0] + 7.0 * dx / length, p[1], p[2] + 7.0 * dz / length];
            for row in data.plan.bosses.rows.iter().filter(|_| bosses) {
                let instance = registry.instance_mut(world).unwrap();
                let _ = instance.despawn_mobs(now);
                let mut tier = plan::plan_of(instance, 0).unwrap();
                (tier.boss_prefab, tier.boss_mods) = (row.1.clone(), Vec::new());
                let birth = Birth::boss(&data.plan, &tier);
                let (boss, _) = births::spawn(instance, &birth, p, 0.0, SpawnForm::Asset, now);
                let (mut boss_rock, mut far_hurts) = (Rock::default(), 0);
                let mut at = stand;
                for t in 0..750 {
                    let Some(here) = registry.instance(world).unwrap().sim.at(boss, now) else {
                        break;
                    };
                    let (dx, dz) = (here[0] - at[0], here[2] - at[2]);
                    let length = dx.hypot(dz);
                    let velocity = if t >= 250 && length > 3.0 {
                        let step = (length - 3.0).min(0.22);
                        at = [
                            at[0] + dx / length * step,
                            here[1],
                            at[2] + dz / length * step,
                        ];
                        [dx / length * 5.5, 0.0, dz / length * 5.5]
                    } else {
                        [0.0; 3]
                    };
                    place(&mut registry, at, velocity);
                    now += tick;
                    let events = registry.tick(now);
                    // Its hits from beyond a plain swing's reach (tuning `ai.hit_reach`).
                    let hurt = |out: &&crate::Outgoing| {
                        out.to == ALICE && matches!(out.event, WorldEvent::PlayerHurt { .. })
                    };
                    if length > 4.0 {
                        far_hurts += events.iter().filter(hurt).count();
                    }
                    let ours = Some((boss, &mut boss_rock));
                    ran_into_rock(&registry, world, now, &mut seconds, &mut rock, ours);
                }
                println!(
                    "seed {seed} {}: {boss_rock:?}, {far_hurts} far hurts",
                    row.1
                );
                if boss_rock.stuck > 50 {
                    faults.push(format!(
                        "seed {seed} {}: into the rock {boss_rock:?}",
                        row.1
                    ));
                }
                if row.1 == "dragon_pirate" && far_hurts == 0 {
                    faults.push(format!("seed {seed} {}: no hit from afar", row.1));
                }
            }
        }
        println!("{rock:?}");
        if rock.home_stuck * 20 > rock.home_ticks {
            faults.push(format!("into the rock on the way home: {rock:?}"));
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
