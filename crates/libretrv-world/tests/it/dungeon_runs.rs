//! A dungeon comes alive (`libretrv_world::dungeon_runs`): a player near wakes its boss and mobs,
//! and the boss's death leaves a chest and its quest portals. A dungeon nobody is near sleeps,
//! keeping its portals. A cleared one wakes without its boss. Made-up kits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::blueprint::BoundingBox;
use libretrv_content::dungeon::{Joint, Kit, KitKind, KitPiece, PieceCell, PieceCells, PieceShape};
use libretrv_content::tables::DamageInfo;
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::dungeon_runs::{Prop, stand};
use libretrv_world::dungeons::{KitClass, Kits, MemoryPieces, Spot};
use libretrv_world::stream::StreamSettings;
use libretrv_world::worlds::{Biome, TierWorld, ZoneLevel};
use libretrv_world::{
    AdventureGround, ColumnSet, ColumnTerrain, EntityId, PlayerSeed, Position, Rotation, SessionId,
    ShellTemplate, Strike, WorldEvent, WorldFactory, WorldSpec, mobs::MobView,
};

use crate::common::*;

/// The room's traps, by its edges, with their voxels' data, value and quarter turn (bits 27 and
/// 28). They are a blue line turret, a spike, a barricade and a red mortar. Then a falling trap
/// over the spike turned to +x, a red line turret turned to -z and a blue mortar.
const TRAPS: [([i32; 3], u16, u32); 7] = [
    ([8, 1, 8], 152, 0),
    ([0, 1, 8], 150, 0),
    ([0, 1, 7], 157, 0),
    ([8, 1, 0], 155, 1),
    ([0, 3, 8], 156, 1 << 27),
    ([5, 1, 8], 152, 1 | 2 << 27),
    ([6, 1, 0], 155, 0),
];

/// The room's vanishing block, by its west wall, with no record.
const VANISHING: [i32; 3] = [0, 1, 4];

/// A one-room lair in every biome: a 9 * 9 floor, its boss in the middle, two mobs, two
/// teleporters and its quest portals' spots around it, its [`TRAPS`] with bare records and its
/// [`VANISHING`].
fn kits() -> Kits {
    kits_of(KitKind::Lair)
}

/// [`kits`]' room as a large dungeon.
fn large_kits() -> Kits {
    kits_of(KitKind::Dungeon)
}

/// [`kits`]' room as a kit of type `kind`.
fn kits_of(kind: KitKind) -> Kits {
    kits_tagged(kind, &[])
}

/// [`kits_of`] with the tags `extra` too.
fn kits_tagged(kind: KitKind, extra: &[(u8, [i32; 3])]) -> Kits {
    kits_called("room", kind, extra)
}

/// [`kits_tagged`]'s room under the kit name `name`.
fn kits_called(name: &str, kind: KitKind, extra: &[(u8, [i32; 3])]) -> Kits {
    let path = PathBuf::from("room.blueprint");
    let floor = (0..9)
        .flat_map(|x| (0..9).map(move |z| (x, z)))
        .filter(|&(x, z)| (x, z) != (0, 0))
        .map(|(x, z)| ([x, 0, z], 21, 0x30_4050));
    let cells = floor
        .chain(TRAPS)
        .chain([(VANISHING, 154, 0)])
        .map(|(pos, kind, data)| PieceCell { pos, kind, data });
    let mut source = MemoryPieces::new();
    source.insert(
        path.clone(),
        PieceCells {
            cells: cells.collect(),
            records: TRAPS.map(|(pos, ..)| (pos, vec![0x1E])).into(),
            ..PieceCells::default()
        },
    );
    let tag = |number, pos| Joint {
        number,
        turns: 0,
        pos,
    };
    let shape = PieceShape {
        name: "room".into(),
        path,
        plug: tag(0, [0, 0, 0]),
        sockets: Vec::new(),
        tags: vec![
            tag(4, [4, 1, 4]),
            tag(1, [2, 1, 2]),
            tag(1, [6, 1, 6]),
            tag(8, [4, 1, 7]),
            tag(11, [6, 1, 3]),
            tag(7, [1, 1, 1]),
            tag(7, [7, 1, 1]),
        ]
        .into_iter()
        .chain(extra.iter().map(|&(number, pos)| tag(number, pos)))
        .collect(),
        bounds: BoundingBox {
            min: [0, 0, 0],
            max: [8, 1, 8],
        },
        collisions: Vec::new(),
        cells: 86,
    };
    let kit = Kit {
        name: name.into(),
        kind,
        pieces: vec![KitPiece {
            shape: Arc::new(shape),
            quantity: 1,
            weight: 1.0,
        }],
        bounds: None,
        skipped: Vec::new(),
        folder: String::new(),
        captured: false,
    };
    Kits::with_biomes(vec![(kit, Biome::ALL.to_vec())], Arc::new(source))
}

fn template() -> ShellTemplate {
    crate::worlds::template()
}

fn ground(world: TierWorld) -> AdventureGround {
    ground_of(world, kits())
}

fn ground_of(world: TierWorld, kits: Kits) -> AdventureGround {
    AdventureGround::new(world, template())
        .unwrap()
        .with_dungeons(kits)
}

/// A lair's chest, whatever its biome.
const LAIR_CHEST: Prop = Prop::Chest(Biome::Sea, KitClass::Lair);

/// A lair chest's 0x4E gear rule: 2 pieces for each player within 45 blocks (the install's
/// `chest_quest_standard_small`).
const LAIR_LOOT: libretrv_content::tables::LootSpec = libretrv_content::tables::LootSpec {
    count: 2.0,
    floor: 0,
    reach: 45.0,
};

/// A harness whose adventure worlds stand on their ground with the made-up kits.
fn harness() -> Harness {
    harness_with(Store::open_in_memory().unwrap(), content_with_chest())
}

/// The content with the chest's prefab as the install holds it: its MaxHealth, stat 2, 3.
fn content_with_chest() -> Arc<libretrv_world::WorldContent> {
    let path = libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST);
    let chest = libretrv_content::tables::Prefab {
        path: libretrv_content::tables::prefab_key(path),
        stats: Some(vec![0.0, 0.0, 3.0]),
        ..Default::default()
    };
    let prefabs = libretrv_content::tables::Prefabs::from_prefabs([chest]);
    Arc::new(Arc::unwrap_or_clone(content()).with_prefabs(prefabs))
}

const FIREBALL: &str = "abilities/environment/trap_fireball_bullet";

/// The content with the line turret's fireball as the install holds it: 22 % of its target's most
/// health, a spell.
fn content_with_fireball() -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::{Prefab, Prefabs, Projectile};
    let mut projectile = Projectile::default();
    projectile.hit.hit.health_share = 0.22;
    projectile.hit.hit.damage_type = 1;
    let fireball = Prefab {
        path: FIREBALL.into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(projectile)),
        gravity: Some(0.0),
        ..Default::default()
    };
    let prefabs = Prefabs::from_prefabs([fireball]);
    Arc::new(Arc::unwrap_or_clone(content()).with_prefabs(prefabs))
}

const SHOOTER: &str = "abilities/test/shooter";
/// [`SHOOTER`]'s twin, whose bullet also takes what stands within 3 blocks of what it meets.
const AREA_SHOOTER: &str = "abilities/test/area_shooter";

/// [`content_with_chest`]'s, its chest of `health` most health in a box of `size`, group 8 and
/// mask 209 (every dungeon chest's), with shooters whose bullets deal 100 and a loot hat to
/// drop.
fn content_for_shots(size: f32, health: f32) -> Arc<libretrv_world::WorldContent> {
    use libretrv_content::tables::*;
    let path = libretrv_world::data::Data::builtin().prop_prefab(LAIR_CHEST);
    let chest = Prefab {
        path: prefab_key(path),
        stats: Some(vec![0.0, 0.0, health]),
        loot: Some(LAIR_LOOT),
        rigid_body: Some(RigidBody {
            mask: 209,
            group: 8,
            aabb: Some([size; 3]),
            capsule: None,
            parts: Vec::new(),
        }),
        ..Default::default()
    };
    let mut projectile = Projectile::default();
    (projectile.hit.hit.flat, projectile.hit.hit.damage_type) = (100, 0);
    let bullet = Prefab {
        path: "abilities/test/bullet".into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(projectile)),
        gravity: Some(0.0),
        ..Default::default()
    };
    let mut area = bullet.clone();
    area.path = "abilities/test/area_bullet".into();
    area.projectile.as_mut().unwrap().shape = Some(MeleeShape::Sphere { radius: 3.0 });
    let shooter = |path: &str, bullet: &Prefab| {
        let shooter = Shooter {
            speed: 30.0,
            life: 1.0,
            bullets: vec![bullet.path.clone()],
            ..Shooter::default()
        };
        AbilityUse {
            path: path.into(),
            components: vec![0xBA],
            kind: UseKind::Shooter(shooter),
            ..AbilityUse::default()
        }
    };
    let uses = [shooter(SHOOTER, &bullet), shooter(AREA_SHOOTER, &area)];
    let prefabs = Prefabs::from_prefabs([chest, bullet, area]);
    let uses = AbilityUses::from_uses(uses).with_readiness(&prefabs);
    let rolls = vec![StatRoll {
        stat: 2,
        op: 1,
        boosts: 0,
        value: 0.0,
        top: 0.0,
    }];
    let hat = ItemDef {
        item_type: item_type::HAT,
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls,
            effects: String::new(),
            bound: true,
        }),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new("equipment/zq_hat")
    };
    let content = Arc::unwrap_or_clone(content()).with_prefabs(prefabs);
    let items = ItemCatalog::from_items(vec![hat]);
    Arc::new(content.with_abilities(uses).with_items(items))
}

/// [`harness`] over `store` with `content`: trvd started anew on the same database.
fn harness_with(store: Store, content: Arc<libretrv_world::WorldContent>) -> Harness {
    harness_of(store, content, kits)
}

/// [`harness_with`], its adventure worlds' dungeons of `kits`.
fn harness_of(
    store: Store,
    content: Arc<libretrv_world::WorldContent>,
    kits: fn() -> Kits,
) -> Harness {
    harness_streamed(store, content, kits, None)
}

/// [`harness_of`], its adventure worlds' map columns streamed as `stream` says.
fn harness_streamed(
    store: Store,
    content: Arc<libretrv_world::WorldContent>,
    kits: fn() -> Kits,
    stream: Option<StreamSettings>,
) -> Harness {
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Adventure
            && let Some(world) = spec.tier
        {
            let ground = ground_of(world, kits());
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            setup.config.stream = stream;
        }
        Ok(setup)
    });
    Harness::with_options(store, content, factory, options())
}

fn step(t: &mut Harness, at: [f32; 3]) {
    t.registry
        .move_player(
            SessionId(1),
            Position::new(at[0], at[1], at[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
}

fn everyone(_: libretrv_world::EntityId) -> bool {
    true
}

/// A blow that fells whatever it reaches.
const BLOW: DamageInfo = DamageInfo {
    flat: 100_000,
    damage_type: 0,
    ..DamageInfo::DEFAULT
};

/// A blow that fells an Uber 9 lair's boss (49,400,000 health, mob_tiers.yaml) in a few.
const FELLING: DamageInfo = DamageInfo {
    flat: 10_000_000,
    ..BLOW
};

/// The players of `placed`, each a session and its x and z off the first lair's boss's spot of the
/// world of session 1, put there from `start`. In [`xp_world`]'s world, Alice is beside it, Bob in
/// the lair and Carol 20 blocks outside it. Session 1 strikes until the boss falls. It gives the
/// events of the strike that felled it before its lair's clear, then the clear's and a second of
/// ticks'.
fn lair_cleared(
    t: &mut Harness,
    placed: &[(u64, f32, f32)],
    start: Instant,
) -> (Vec<libretrv_world::Outgoing>, Vec<libretrv_world::Outgoing>) {
    let world = t.registry.world_of(SessionId(1)).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let ground = ground_of(TierWorld::of_row(&row).unwrap(), kits());
    let (_, dungeon) = ground.mapped_dungeons().remove(0);
    let spots = dungeon.spots();
    let (_, boss_at) = spots.iter().find(|(s, _)| *s == Spot::Boss).unwrap();
    let here = stand(*boss_at);
    for &(session, x, z) in placed {
        put(t, session, [here[0] + x, here[1], here[2] + z]);
    }
    let woke = t.registry.tick(start);
    let boss = woke.iter().find_map(|outgoing| match &outgoing.event {
        WorldEvent::MobSpawned(view) if view.home == *boss_at => Some(view.entity),
        _ => None,
    });
    let boss = boss.expect("the lair wakes");
    let felled = |outgoing: &libretrv_world::Outgoing| matches!(outgoing.event, WorldEvent::MobHit { mob, died: true, .. } if mob == boss);
    let mut now = start;
    loop {
        now += Duration::from_millis(40);
        assert!(now < start + Duration::from_secs(20), "the boss lives");
        let struck = t.registry.strike(
            SessionId(1),
            Strike::Ability,
            Some(&FELLING),
            now,
            &everyone,
        );
        let mut struck = struck.unwrap().events;
        if struck.iter().any(felled) {
            // The clear, in the kill's frame after it: from its first portal or quest end.
            let clear = |outgoing: &libretrv_world::Outgoing| {
                let event = &outgoing.event;
                matches!(
                    event,
                    WorldEvent::PropSpawned { .. } | WorldEvent::QuestCompleted { .. }
                )
            };
            let mut after = struck.split_off(struck.iter().position(clear).unwrap_or(struck.len()));
            let ticks = (1..=25).map(|step| now + Duration::from_millis(40 * step));
            after.extend(ticks.flat_map(|at| t.registry.tick(at)));
            return (struck, after);
        }
        t.registry.tick(now);
    }
}

/// `session`'s player moved to `at`.
fn put(t: &mut Harness, session: u64, at: [f32; 3]) {
    let at = Position::new(at[0], at[1], at[2]);
    let moved = t
        .registry
        .move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
    moved.unwrap();
}

/// The experience grants of `player` that the first player is told of among `told`, as amount
/// and kills.
fn grants(told: &[libretrv_world::Outgoing], player: EntityId) -> Vec<(u32, u32)> {
    let told = told.iter().filter(|outgoing| outgoing.to == SessionId(1));
    let gained = told.filter_map(|outgoing| match outgoing.event {
        WorldEvent::ExperienceGained {
            player: whose,
            amount,
            kills,
            ..
        } if whose == player => Some((amount, kills)),
        _ => None,
    });
    gained.collect()
}

/// Alice stands on `victim` in `world` from `now` and strikes until it dies; the time after.
fn kill(t: &mut Harness, world: WorldId, victim: &MobView, mut now: Instant) -> Instant {
    let on = Position::new(victim.position[0], victim.position[1], victim.position[2]);
    t.registry
        .move_player(SessionId(1), on, Rotation::default(), [0.0; 3])
        .unwrap();
    let everyone = |_| true;
    let died = (0..40).any(|_| {
        t.registry
            .strike(SessionId(1), Strike::Ability, None, now, &everyone)
            .unwrap();
        now += Duration::from_millis(100);
        t.registry.tick(now);
        t.registry
            .instance(world)
            .unwrap()
            .mob(victim.entity)
            .is_none()
    });
    assert!(died, "no kill within forty strikes");
    now
}

/// A quest marker of five cells: an upright red cross a cell deep.
fn marker() -> Arc<libretrv_content::blueprint::Blueprint> {
    use libretrv_content::blueprint::{Blueprint, Colour, Voxel};
    let red = Colour {
        r: 0xcd,
        g: 0x15,
        b: 0x15,
    };
    let voxels = [[0, 0, 0], [-1, 1, 0], [0, 1, 0], [1, 1, 0], [0, 2, 0]]
        .map(|pos| Voxel {
            pos,
            block_type: 21,
            colour: red,
            flags: 0,
        })
        .to_vec();
    Arc::new(Blueprint {
        version: 5,
        origin: None,
        bounds: None,
        voxels,
        entities: Vec::new(),
    })
}

/// `content` on the fixture's palette with a red colour block for [`marker`].
fn with_red(content: Arc<libretrv_world::WorldContent>) -> Arc<libretrv_world::WorldContent> {
    let mut palette = palette();
    palette
        .entries
        .push(libretrv_content::tables::PaletteEntry {
            index: 8,
            path: "placeable/block/color/red_02".into(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(48), Some(0), Some(2 * 0xcd_1515)],
        });
    let mut content = Arc::unwrap_or_clone(content);
    content.blocks = libretrv_world::BlockCatalog::from_palette(&palette).unwrap();
    Arc::new(content)
}

mod adventure_worlds;
mod bosses;
mod chests;
mod colosseum;
mod drowned_world;
mod dungeon_traps;
mod kills_and_experience;
mod sky_realm;
mod wakes_and_barricades;
