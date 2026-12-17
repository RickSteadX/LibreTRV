//! The harvest layers' live entities (data/harvest.yaml `live`; the Everdark's bomb plants): the
//! ability engine's entity of the row's prefab, run from that prefab alone, its effects at spawn,
//! its health and its death's spawns. The bomb plant's (FACT, the install): a pulse every 0.5 s
//! whose sphere of radius 3 finds a hostile, then a hit of all its one health, whose death spawns
//! the open bomb at its feet, which blasts 1.5 s later in a capsule of radius 5.7; no brain and
//! no movement, so it never chases.
//!
//! - It is born, the world's own (a trap's spawn cast by no one, its prefab's team), at its harvest
//!   object's cell once a player in play stands within tuning.yaml's `world.mob_view_enter` of it
//!   on the ground plane, and taken away once none is within `world.mob_view_leave` (OBSERVED,
//!   c1101b: 125 full spawns of 53 bomb plants as the player went, none placed as an object).
//! - Every player present is told of its birth, as of a trap's spawn; one who comes later is told
//!   of it once within the enter radius.
//! - A player's hit takes it as a mob's would (`crate::entities`' sided bodies; OWNER 2026-12-15:
//!   "turning such when player approaches or attacks them").
//! - One that died is not born again while the world is loaded (ours, as the wild plants that
//!   never grow back; OBSERVED of the Drowned World's buoys, notes/water/gap-2-2.md: none back
//!   within the visit).
//! - One whose prefab is no body stands with its row's `health` (data/harvest.yaml; a buoy's 1,
//!   FACT its 0x2 f22) on the side the players' hits take, its prefab's rigid body met.
//! - At its death its prefab's loot (0x4E, its tags' rows of data/loot_tags.yaml) falls for each
//!   player within its reach as a mob's (`crate::Registry::settle_deaths`), with no kill and no
//!   experience (OBSERVED: a buoy's one cube of five, 24 of 24 kills,
//!   notes/water/resources-loot.md; no experience ours).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::Prefab;

use crate::ability_entities::EntitySpawn;
use crate::ability_entities::sweep::Body;
use crate::adventure::harvest::{HarvestObject, HarvestTable};
use crate::columns::{COLUMN_EDGE, column_origin};
use crate::combat::{CombatStats, INCOMING_DAMAGE, OUTGOING_DAMAGE};
use crate::effects::NO_CASTER;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, MobDeath, Sim, Vitals};
use crate::stats::{MAX_HEALTH, STAT_COUNT};

/// How often the cells are swept (ours: the bomb plant's pulse, FACT 0.5 s).
const SWEEP: Duration = Duration::from_millis(500);

/// The map columns whose live entities are kept at most before the memo starts anew (ours).
const MEMO: usize = 4096;

/// The live entities a world bore and those spent (module docs).
#[derive(Debug, Default)]
pub(crate) struct LivePlants {
    /// Each one standing, by its cell: its entity and its birth, for a player who comes later.
    born: BTreeMap<[i32; 3], (EntityId, WorldEvent)>,
    /// The cells whose entity died.
    spent: HashSet<[i32; 3]>,
    /// The live entities of each map column looked at, by its origin.
    memo: HashMap<[i32; 2], Arc<[HarvestObject]>>,
    /// When the next sweep is due.
    next: Option<Instant>,
}

impl LivePlants {
    /// The entity standing at `cell`, if one is.
    #[cfg(test)]
    pub(crate) fn at(&self, cell: [i32; 3]) -> Option<EntityId> {
        self.born.get(&cell).map(|(id, _)| *id)
    }
}

/// The sweep at `now` (module docs): the dead spent, the far taken away, the near born, the
/// newcomers told.
pub(crate) fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    if instance.live_plants.next.is_some_and(|next| now < next) {
        return Vec::new();
    }
    instance.live_plants.next = Some(now + SWEEP);
    let Some(ground) = instance.adventure_ground() else {
        return Vec::new();
    };
    let world = instance.content().data.tuning().world;
    let enter = world.mob_view_enter;
    let leave = world.mob_view_leave.max(enter);
    let players: Vec<(SessionId, [f32; 3])> = (instance.sim.players.iter())
        .filter(|(_, player)| player.in_play())
        .map(|(&session, player)| (session, player.position.to_array()))
        .collect();
    let near = |cell: [i32; 3], radius: f32| {
        let at = [cell[0] as f32 + 0.5, cell[2] as f32 + 0.5];
        let flat = move |feet: &[f32; 3]| (feet[0] - at[0]).hypot(feet[2] - at[1]);
        players.iter().filter(move |(_, feet)| flat(feet) <= radius)
    };
    let mut events = Vec::new();
    // The dead are spent, the far taken away.
    let plants = &mut instance.live_plants;
    let sim = &instance.sim;
    let spent: Vec<[i32; 3]> = (plants.born.iter())
        .filter(|(_, (id, _))| !sim.is_body(*id))
        .map(|(cell, _)| *cell)
        .collect();
    for cell in spent {
        if let Some((id, birth)) = instance.live_plants.born.remove(&cell) {
            let death = loot_of(instance.content().prefabs.get(prefab_of(&birth)), id, cell);
            instance.sim.mob_deaths.extend(death);
        }
        instance.live_plants.spent.insert(cell);
    }
    let plants = &mut instance.live_plants;
    let far: Vec<[i32; 3]> = (plants.born.keys().copied())
        .filter(|&cell| near(cell, leave).next().is_none())
        .collect();
    for cell in far {
        if let Some((id, _)) = instance.live_plants.born.remove(&cell) {
            events.extend(instance.sim.despawn(id));
        }
    }
    // The near are born.
    if instance.live_plants.memo.len() > MEMO {
        instance.live_plants.memo.clear();
    }
    let reach = enter.ceil() as i32;
    let mut due = BTreeMap::new();
    for (_, [x, _, z]) in &players {
        let (x, z) = (x.floor() as i32, z.floor() as i32);
        let low = column_origin(x - reach, z - reach);
        let high = column_origin(x + reach, z + reach);
        for ox in (low[0]..=high[0]).step_by(COLUMN_EDGE as usize) {
            for oz in (low[1]..=high[1]).step_by(COLUMN_EDGE as usize) {
                let memo = &mut instance.live_plants.memo;
                let objects = memo.entry([ox, oz]).or_insert_with(|| {
                    let objects = ground.harvest_objects([ox, oz]).into_iter();
                    objects.filter(|object| object.live).collect()
                });
                for object in objects.iter() {
                    due.entry(object.cell).or_insert_with(|| object.clone());
                }
            }
        }
    }
    let plants = &instance.live_plants;
    let unborn = |cell: &[i32; 3]| !plants.born.contains_key(cell) && !plants.spent.contains(cell);
    let births: Vec<HarvestObject> = (due.into_values())
        .filter(|object| unborn(&object.cell) && near(object.cell, enter).next().is_some())
        .collect();
    for object in births {
        events.extend(bear(instance, &object, now));
    }
    // The newcomers near one are told of it.
    let mut told = Vec::new();
    for (&cell, (id, birth)) in &instance.live_plants.born {
        let known = instance.sim.ents.told.get(id);
        for &(session, _) in near(cell, enter) {
            if known.is_none_or(|known| !known.contains(&session)) {
                told.push((*id, session, birth.clone()));
            }
        }
    }
    for (id, session, birth) in told {
        instance.sim.ents.told.entry(id).or_default().push(session);
        events.push(Outgoing::new(session, birth));
    }
    // Those told who left are told anew if they come back.
    let present = &instance.sim.players;
    for (id, _) in instance.live_plants.born.values() {
        if let Some(known) = instance.sim.ents.told.get_mut(id) {
            known.retain(|session| present.contains_key(session));
        }
    }
    events
}

/// The birth of the live entity `object` at `now` (module docs), noted as standing.
fn bear(instance: &mut Instance, object: &HarvestObject, now: Instant) -> Vec<Outgoing> {
    let [x, y, z] = object.cell;
    let team = (instance.content().prefabs.get(&object.path)).and_then(|prefab| prefab.team);
    let spawn = EntitySpawn {
        yaw: Some(f32::from(object.rotation) * FRAC_PI_2),
        team,
        trap: true,
        ..EntitySpawn::new(
            &object.path,
            [x as f32 + 0.5, y as f32, z as f32 + 0.5],
            NO_CASTER,
        )
    };
    let prefab = spawn.prefab.clone();
    let (sim, blocks) = instance.sim_and_blocks();
    let events = sim.spawn_at(&blocks, spawn, now, 0);
    let birth = events.iter().find_map(|out| match &out.event {
        WorldEvent::AbilityEntitySpawned(view) if view.prefab == prefab => {
            Some((view.entity, out.event.clone()))
        }
        _ => None,
    });
    match birth {
        Some(birth) => {
            let prefab = instance.content().prefabs.get(&object.path).cloned();
            let row = HarvestTable::builtin().plant(&object.path);
            if let Some((prefab, health)) = prefab.zip(row.and_then(|row| row.health)) {
                instance.sim.stand_hittable(birth.0, &prefab, health);
            }
            instance.live_plants.born.insert(object.cell, birth);
        }
        // A prefab the content lacks or a pool full: tried again at the next sweep.
        None => tracing::debug!(prefab = %object.path, "a live entity not born"),
    }
    events
}

/// The prefab a live entity's `birth` names.
fn prefab_of(birth: &WorldEvent) -> &str {
    match birth {
        WorldEvent::AbilityEntitySpawned(view) => &view.prefab,
        _ => "",
    }
}

/// The death of the live entity `id` of `prefab` at `cell`, for its loot alone (module docs);
/// `None` for one whose prefab holds none.
fn loot_of(prefab: Option<&Prefab>, id: EntityId, cell: [i32; 3]) -> Option<MobDeath> {
    let prefab = prefab.filter(|prefab| prefab.loot.is_some())?;
    let mut tags = prefab.tags.clone();
    tags.push(crate::delves::rooms::NO_KILL_CREDIT.to_owned());
    Some(MobDeath {
        mob: id,
        prefab: prefab.path.clone(),
        tags,
        at: [cell[0] as f32 + 0.5, cell[1] as f32, cell[2] as f32 + 0.5],
        killer: None,
        boss: None,
        pinata: false,
    })
}

impl Sim {
    /// `id` of `prefab`, no body, standing with `health` on the side the players' hits take, as
    /// a sided fuse (module docs), its damage factors 1 (ours, as the bomb plant's 0x0E); one
    /// with vitals of its own is left as it is.
    fn stand_hittable(&mut self, id: EntityId, prefab: &Prefab, health: u32) {
        let ents = &mut self.ents;
        if ents.vitals.contains_key(&id) {
            return;
        }
        let mut sheet = [0.0; STAT_COUNT];
        sheet[MAX_HEALTH] = health as f32;
        (sheet[INCOMING_DAMAGE], sheet[OUTGOING_DAMAGE]) = (1.0, 1.0);
        ents.vitals.insert(id, Vitals::full(f64::from(health)));
        ents.stats.insert(id, CombatStats::from_values(sheet));
        ents.sided.insert(id, prefab.clamp);
        let body = prefab.rigid_body.as_ref().and_then(Body::of);
        ents.body.extend(body.map(|body| (id, body)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::tables::Readiness;
    use libretrv_store::{Store, WorldId};

    use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
    use crate::registry::Registry;
    use crate::test_rig::{account, flat_hit, flat_hub, registry};
    use crate::worlds::ZoneLevel;
    use crate::{
        ColumnSet, ColumnTerrain, PlayerSeed, Position, Rotation, ShellTemplate, Strike,
        WorldContent, WorldFactory, WorldSpec,
    };

    /// The captured Everdark's seed (OBSERVED, c1101b conn 8 world f4).
    const SEED: u32 = 1_543_350_857;
    const PLANT: &str = "gameplay/bombplant/bombplant";
    const BOMB: &str = "gameplay/bombplant/bombplant_effect_bomb";
    const BLAST: &str = "gameplay/bombplant/bombplant_effect_explosion";
    const ALICE: SessionId = SessionId(1);

    /// An adventure world of level 12 on the install's content, Alice in it, its clock from `t0`.
    struct Rig {
        registry: Registry,
        world: WorldId,
        t0: Instant,
    }

    impl Rig {
        /// The Everdark of [`SEED`].
        fn new(content: WorldContent) -> Self {
            Self::of(content, crate::worlds::WorldKey::everdark(), SEED)
        }

        /// The world `key` of the raw seed `seed`.
        fn of(content: WorldContent, key: crate::worlds::WorldKey, seed: u32) -> Self {
            let mut store = Store::open_in_memory().unwrap();
            let content = Arc::new(content);
            let flat = flat_hub(&content.blocks);
            let blocks = content.blocks.clone();
            let factory = move |spec: &WorldSpec<'_>| {
                let mut setup = flat.setup(spec)?;
                if let Some(world) = spec.tier {
                    let ground = crate::AdventureGround::new(world, ShellTemplate::blank())?;
                    let spawn = ground.spawn_column();
                    let entry = [crate::column_origin(spawn[0], spawn[1])];
                    let set = ColumnSet::adventure(ground, entry)?;
                    setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
                }
                Ok(setup)
            };
            let mut registry = registry(content, factory);
            let level = ZoneLevel::new(12).unwrap();
            let world = (registry.adventure2_world(&mut store, key, level, 0, seed)).unwrap();
            let mut seed = PlayerSeed::new(account(&mut store, ALICE.0));
            seed.max_health = Some(1e6);
            registry.join(&mut store, world, ALICE, seed).unwrap();
            Self {
                registry,
                world,
                t0: Instant::now(),
            }
        }

        fn at(&self, ms: u64) -> Instant {
            self.t0 + Duration::from_millis(ms)
        }

        /// Alice moves to `at`.
        fn place(&mut self, at: [f32; 3]) {
            let [x, y, z] = at;
            let position = Position::new(x, y, z);
            let moved = self
                .registry
                .move_player(ALICE, position, Rotation::default(), [0.0; 3]);
            moved.unwrap();
        }

        /// The ticks from `from` to `to` ms, 100 apart: what Alice is told, with its time.
        fn run(&mut self, from: u64, to: u64) -> Vec<(u64, WorldEvent)> {
            let mut told = Vec::new();
            for ms in (from..=to).step_by(100) {
                let events: Vec<Outgoing> = self.registry.tick(self.at(ms));
                let alice = events.into_iter().filter(|out| out.to == ALICE);
                told.extend(alice.map(|out| (ms, out.event)));
            }
            told
        }

        fn standing(&self, cell: [i32; 3]) -> Option<EntityId> {
            let instance = self.registry.instance(self.world).unwrap();
            instance.live_plants.at(cell)
        }
    }

    /// The births of `prefab` at the middle of `cell` among `told`: each one's time and entity.
    fn born(told: &[(u64, WorldEvent)], prefab: &str, cell: [i32; 3]) -> Vec<(u64, EntityId)> {
        let middle = [cell[0] as f32 + 0.5, cell[1] as f32, cell[2] as f32 + 0.5];
        let near = |at: [f32; 3]| (0..3).all(|k| (at[k] - middle[k]).abs() < 0.6);
        (told.iter())
            .filter_map(|(ms, event)| match event {
                WorldEvent::AbilityEntitySpawned(view)
                    if view.prefab == prefab && near(view.position) =>
                {
                    Some((*ms, view.entity))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether `entity` is told gone among `told`.
    fn gone(told: &[(u64, WorldEvent)], entity: EntityId) -> bool {
        (told.iter()).any(|(_, event)| {
            matches!(event, WorldEvent::AbilityEntityGone { entity: gone, .. } if *gone == entity)
        })
    }

    /// With the install (`TRV_INSTALL`; skipped without): the Everdark's bomb plants run the
    /// install's chain (crate::live_plants). One stands a plant for a player 20 blocks off, is
    /// born only once a player is within 86 and taken away past 92; a player within its radius of
    /// 3 or a player's shot turns it into the open bomb at its feet, which blasts 1.5 s later and
    /// hurts the player near; a spent one is not born again.
    #[test]
    fn an_everdark_bomb_plant_stands_till_a_player_nears_or_hits_it_then_blasts() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return eprintln!("TRV_INSTALL is not set: skipped");
        };
        let install = libretrv_content::Install::open(root).unwrap();
        let content = WorldContent::from_install(&install, "en").unwrap();
        // The world's content holds the whole chain from the harvest row's prefab.
        assert!(Readiness::of_chain(PLANT, &content.prefabs).chain_ready());
        let mut rig = Rig::new(content);
        let instance = rig.registry.instance(rig.world).unwrap();
        let ground = instance.adventure_ground().unwrap();
        let [sx, sz] = ground.spawn_column();
        let mut plants = Vec::new();
        for i in -30..30 {
            for j in -30..30 {
                let origin = [sx + i * 16, sz + j * 16].map(|v| v.div_euclid(16) * 16);
                let objects = ground.harvest_objects(origin).into_iter();
                plants.extend(
                    objects
                        .filter(|object| object.live)
                        .map(|object| object.cell),
                );
            }
        }
        // Two plants 200 or more apart, nearest the spawn first.
        let flat = |a: [i32; 3], b: [i32; 3]| f64::from(a[0] - b[0]).hypot(f64::from(a[2] - b[2]));
        let spawn = [sx, 0, sz];
        plants.sort_by(|a, b| flat(*a, spawn).total_cmp(&flat(*b, spawn)));
        let a = plants[0];
        let b = *(plants.iter().find(|&&b| flat(a, b) >= 200.0)).expect("two plants apart");
        let beside = |[x, y, z]: [i32; 3], dx: f32| [x as f32 + 0.5 + dx, y as f32, z as f32 + 0.5];

        // A: not born 150 blocks off; born 20 off, where it stands a plant.
        rig.place(beside(a, 150.0));
        let far = rig.run(0, 1000);
        assert!(born(&far, PLANT, a).is_empty() && rig.standing(a).is_none());
        rig.place(beside(a, 20.0));
        let near = rig.run(1100, 4000);
        let plant = born(&near, PLANT, a);
        assert_eq!(plant.len(), 1, "{plant:?}");
        let plant = plant[0].1;
        assert_eq!(rig.standing(a), Some(plant));
        assert!(born(&near, BOMB, a).is_empty() && !gone(&near, plant));
        // Within its radius it turns into the bomb at its feet, which blasts 1.5 s on.
        rig.place(beside(a, 1.5));
        let woke = rig.run(4100, 8000);
        let bomb = born(&woke, BOMB, a);
        assert_eq!(bomb.len(), 1, "{bomb:?}");
        assert!(
            gone(&woke, plant) && (4100..=4700).contains(&bomb[0].0),
            "{bomb:?}"
        );
        let blast = born(&woke, BLAST, a);
        assert_eq!(blast.len(), 1, "{blast:?}");
        assert!(
            (1400..=1700).contains(&(blast[0].0 - bomb[0].0)),
            "{blast:?} {bomb:?}"
        );
        let hurt = (woke.iter()).any(|(ms, event)| {
            *ms >= blast[0].0
                && matches!(event, WorldEvent::PlayerHurt { amount, .. } if *amount > 0.0)
        });
        assert!(hurt);
        // Spent: away past 92 and back, it is not born again.
        rig.place(beside(a, 150.0));
        rig.run(8100, 9000);
        rig.place(beside(a, 20.0));
        let back = rig.run(9100, 10_000);
        assert!(born(&back, PLANT, a).is_empty() && rig.standing(a).is_none());

        // B: born near, taken away past 92, born again near.
        rig.place(beside(b, 6.0));
        let near = rig.run(10_100, 11_000);
        let first = born(&near, PLANT, b);
        assert_eq!(first.len(), 1, "{first:?}");
        rig.place(beside(b, 120.0));
        let left = rig.run(11_100, 12_000);
        assert!(gone(&left, first[0].1) && rig.standing(b).is_none());
        rig.place(beside(b, 6.0));
        let again = rig.run(12_100, 13_000);
        let plant = born(&again, PLANT, b);
        assert_eq!(plant.len(), 1, "{plant:?}");
        // A shot along -x from 6 blocks off turns it into the bomb.
        let from = beside(b, 6.0);
        let shot = Strike::Shot {
            origin: [from[0], from[1] + 0.5, from[2]],
            direction: [-1.0, 0.0, 0.0],
        };
        let now = rig.at(13_050);
        let struck = rig
            .registry
            .strike(ALICE, shot, Some(&flat_hit(100)), now, &|_| true);
        assert_eq!(struck.unwrap().hits, 1);
        let woke = rig.run(13_100, 14_000);
        let bomb = born(&woke, BOMB, b);
        assert_eq!(bomb.len(), 1, "{bomb:?}");
        assert!(gone(&woke, plant[0].1));
    }

    /// D13b test 2 (install, `TRV_INSTALL`; skipped without): a Drowned World buoy stands for a
    /// player near, a player's shot takes its one health, one cube of five of its item falls for
    /// the player, and it is not born again (OBSERVED, notes/water/resources-loot.md, Buoys).
    #[test]
    fn a_drowned_world_buoy_falls_to_a_shot_drops_five_and_stays_gone() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return eprintln!("TRV_INSTALL is not set: skipped");
        };
        let install = libretrv_content::Install::open(root).unwrap();
        let content = WorldContent::from_install(&install, "en").unwrap();
        let drowned = crate::worlds::WorldKey::of("drowned").unwrap();
        // The captured c4 seed (notes/water/gap-2-10.md section 1).
        let mut rig = Rig::of(content, drowned, 2_058_216_969);
        let instance = rig.registry.instance(rig.world).unwrap();
        let ground = instance.adventure_ground().unwrap();
        let [sx, sz] = ground.spawn_column();
        let mut buoys = Vec::new();
        for i in -40..40 {
            for j in -40..40 {
                let origin = [sx + i * 16, sz + j * 16].map(|v| v.div_euclid(16) * 16);
                let objects = ground.harvest_objects(origin).into_iter();
                let buoy = |object: &crate::adventure::harvest::HarvestObject| {
                    object.live && object.path.starts_with("harvesting/buoy_")
                };
                buoys.extend(
                    objects
                        .filter(buoy)
                        .map(|object| (object.cell, object.path)),
                );
            }
        }
        let flat = |a: [i32; 3], b: [i32; 3]| f64::from(a[0] - b[0]).hypot(f64::from(a[2] - b[2]));
        let spawn = [sx, 0, sz];
        buoys.sort_by(|a, b| flat(a.0, spawn).total_cmp(&flat(b.0, spawn)));
        let (cell, path) = buoys.first().cloned().expect("a buoy near the spawn");
        assert_eq!(cell[1], ground.sea_level());
        let item = match path.as_str() {
            "harvesting/buoy_shell" => "item/crafting/seashell",
            "harvesting/buoy_glim" => "item/crafting/warpseed",
            _ => "item/crafting/flux",
        };
        let beside = |[x, y, z]: [i32; 3], dx: f32| [x as f32 + 0.5 + dx, y as f32, z as f32 + 0.5];

        rig.place(beside(cell, 20.0));
        let near = rig.run(0, 1000);
        let buoy = born(&near, &path, cell);
        assert_eq!(buoy.len(), 1, "{buoy:?}");
        // A shot along -x from 6 blocks off takes it, and its five fall.
        let from = beside(cell, 6.0);
        rig.place(from);
        let shot = Strike::Shot {
            origin: [from[0], from[1] + 0.5, from[2]],
            direction: [-1.0, 0.0, 0.0],
        };
        let now = rig.at(1050);
        let struck = rig
            .registry
            .strike(ALICE, shot, Some(&flat_hit(100)), now, &|_| true);
        assert_eq!(struck.unwrap().hits, 1);
        let fell = rig.run(1100, 2000);
        assert!(gone(&fell, buoy[0].1));
        let cubes: Vec<(String, u32)> = (fell.iter())
            .filter_map(|(_, event)| match event {
                WorldEvent::LootSpawned(cube) | WorldEvent::LootCollected(cube) => {
                    Some((cube.prefab.clone(), cube.count))
                }
                _ => None,
            })
            .collect();
        assert_eq!(cubes, [(item.to_owned(), 5)]);
        // Away past the leave radius and back, it is not born again.
        rig.place(beside(cell, 150.0));
        rig.run(2100, 3000);
        rig.place(beside(cell, 20.0));
        let back = rig.run(3100, 4000);
        assert!(born(&back, &path, cell).is_empty() && rig.standing(cell).is_none());
    }
}
