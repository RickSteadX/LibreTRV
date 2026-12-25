//! The dungeons' trap blocks (`libretrv_world::traps`): a player and a mob on spikes a player
//! placed, with a made-up spike block, and in the install's acid.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::PaletteEntry;
use libretrv_store::Store;
use libretrv_world::combat::{HitForm, HitKind};
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, EntityId, Outgoing, PlayerSeed, Position,
    Rotation, SessionId, WorldContent, WorldEvent,
};

use crate::common::*;

/// The made-up palette's spikes: kind 150, value 0.
const SPIKES: Block = Block::Palette(BlockId(8));

/// The made-up palette's air vent: kind 151, value 0, facing +z.
const AIR_VENT: Block = Block::Palette(BlockId(9));

fn harness() -> Harness {
    let mut palette = palette();
    palette.entries.push(PaletteEntry {
        index: 8,
        path: "placeable/block/gameplay/spikes".into(),
        block_type: None,
        flags: None,
        value: None,
        raw: [Some(300), Some(0), Some(0)],
    });
    palette.entries.push(PaletteEntry {
        index: 9,
        path: "placeable/block/gameplay/airvent".into(),
        block_type: None,
        flags: None,
        value: None,
        raw: [Some(302), Some(0), Some(0)],
    });
    let blocks = BlockCatalog::from_palette(&palette).unwrap();
    let content = WorldContent::new(blocks, ClassCatalog::from_classes(&class_table()).unwrap());
    let flat = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    Harness::with_factory(store, Arc::new(content), Box::new(flat))
}

#[test]
fn spikes_hurt_once_per_second() {
    let mut t = harness();
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let y = SURFACE + 1;
    for x in [0, 1, 2, 8] {
        t.edit(1, BlockPos::new(x, y, 0), SPIKES).unwrap();
    }
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    let start = Instant::now();
    // The spike hits Alice is told of, in their form from no one: when, and their share of her
    // most health.
    let mut hurts = Vec::new();
    let mut tell = |events: Vec<Outgoing>, ms: u64| {
        hurts.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                attacker: EntityId(0),
                kind: HitKind::Trap,
                form:
                    HitForm::Effect {
                        names_holder: true,
                        flags: 0,
                    },
                amount,
                ..
            } => Some((ms, (amount / max * 1000.0).round() / 1000.0)),
            _ => None,
        }));
    };
    let step = |t: &mut Harness, ms: u64, x: f32| {
        let feet = Position::new(x, y as f32, 0.5);
        let at = start + Duration::from_millis(ms);
        t.registry
            .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], at)
            .unwrap()
    };
    // Across the three in 0.6 s, standing on the last, then off them at 1.2 s.
    for (ms, x) in [(0, 0.5), (300, 1.5), (600, 2.5)] {
        tell(step(&mut t, ms, x), ms);
    }
    for ms in (640..=2_400).step_by(40) {
        if ms == 1_200 {
            tell(step(&mut t, ms, 5.5), ms);
        }
        tell(t.registry.tick(start + Duration::from_millis(ms)), ms);
    }
    assert_eq!(hurts, [(0, 0.05), (1_000, 0.05)]);
    // A mob born 3 blocks beside her, on the spike she placed there, is hurt by its share from no
    // one at most once a second, the mobs' boxes looked at every 250 ms.
    let at = |ms: u64| start + Duration::from_millis(ms);
    let born = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", 1_100.0), 1, at(2_440));
    assert_eq!(born.unwrap().mobs[0].home, [8, y, 0]);
    let mut hits = Vec::new();
    for ms in (2_480..=4_200).step_by(40) {
        let told = to(&t.registry.tick(at(ms)), 1);
        hits.extend(told.into_iter().filter_map(|event| match event {
            WorldEvent::MobHit {
                attacker: EntityId(0),
                kind: HitKind::Trap,
                amount,
                ..
            } => Some((ms, amount)),
            _ => None,
        }));
    }
    // (It may then leave the spike for her.)
    assert!(!hits.is_empty() && hits[0].0 <= 2_440 + 290, "{hits:?}");
    assert!(hits.iter().all(|&(_, amount)| (amount - 55.0).abs() < 1e-6));
    assert!(hits.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 1_000));
}

/// A mob on a player's spikes, the player far away, loses health to them for good: hurt by no one,
/// it chases no one, so it neither walks home nor heals.
#[test]
fn spikes_wear_down_idle_mob() {
    let mut t = harness();
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let y = SURFACE + 1;
    // Under its place, 8 blocks beside her, and all around it.
    for x in 4..=12 {
        for z in -4..=4 {
            t.edit(1, BlockPos::new(x, y, z), SPIKES).unwrap();
        }
    }
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut seed = mob("fae", 1_100.0);
    seed.search = 0.0;
    t.registry.spawn_mobs(SessionId(1), seed, 1, at(0)).unwrap();
    let away = Position::new(-60.0, y as f32, 0.5);
    t.registry
        .move_player(SessionId(1), away, Rotation::default(), [0.0; 3])
        .unwrap();
    let mut healths = Vec::new();
    for ms in (40..=25_000).step_by(40) {
        for event in to(&t.registry.tick(at(ms)), 1) {
            if let WorldEvent::MobHit {
                health_after,
                provoked,
                ..
            } = event
            {
                assert!(!provoked);
                healths.push(health_after);
            }
        }
    }
    let falling = healths.windows(2).all(|pair| pair[1] < pair[0]);
    assert!(falling && healths.len() >= 5, "{healths:?}");
}

/// A mob born on an air vent a player placed is launched at the vent's velocity, up 20 and 10
/// along +z, once.
#[test]
fn air_vent_launches_mob() {
    let mut t = harness();
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let y = SURFACE + 1;
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let feet = Position::new(5.5, y as f32, 0.5);
    (t.registry)
        .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], at(0))
        .unwrap();
    t.edit(1, BlockPos::new(8, y, 0), AIR_VENT).unwrap();
    let born = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", 1_100.0), 1, at(40));
    let mob = born.unwrap().mobs[0].entity;
    let mut launches = Vec::new();
    for ms in (80..=1_600).step_by(40) {
        let told = to(&t.registry.tick(at(ms)), 1);
        launches.extend(told.into_iter().filter_map(|event| match event {
            WorldEvent::MobMoved {
                mob: moved,
                velocity,
                ..
            } if moved == mob && velocity[1] > 0.0 => Some(velocity),
            _ => None,
        }));
    }
    assert_eq!(launches.first(), Some(&[0.0, 20.0, 10.0]), "{launches:?}");
}

/// The install's acid hurts a player a copy at a time outside the hub.
#[test]
fn acid_hurts_outside_hub() {
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    let content = Arc::new(WorldContent::from_install(&install, "en").unwrap());
    let acid = content.blocks.item_block("placeable/block/gameplay/acid");
    let (acid, flat) = (Block::Palette(acid.unwrap()), flat_worlds(&content.blocks));
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(flat));
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let mut own = BTreeMap::new();
    // trvd's base stats (tuning.yaml's), whose HealthRegen of 25 regenerates.
    let base = content.data.player_base_stats();
    for (session, name) in [(1, "Alice"), (2, "Bob"), (4, "Dave")] {
        let seed = PlayerSeed::new(t.account(name)).with_base_stats(base);
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        own.insert(session, joined_entity(&joined.unwrap(), session));
    }
    let carol = t.account("Carol");
    own.insert(3, joined_entity(&t.join(3, carol), 3));
    let y = SURFACE + 1;
    for (session, x) in [(1, 0), (1, 3), (1, 4), (1, 6), (3, 40)] {
        t.edit(session, BlockPos::new(x, y, 0), acid).unwrap();
    }
    let toxic = "placeable/block/gameplay/acid_toxic";
    let toxic = Block::Palette(content.blocks.item_block(toxic).unwrap());
    t.edit(4, BlockPos::new(10, y, 0), toxic).unwrap();
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    // What each is told of itself: its liquid, its effects' adds and removals, and the shares of
    // the hits by no one.
    let (mut seen, mut names) = (BTreeMap::<_, Vec<_>>::new(), BTreeMap::new());
    let mut tell = |events: Vec<Outgoing>, ms: u64| {
        for Outgoing { to, event } in events {
            let me = own[&to.0];
            let what = match event {
                WorldEvent::LiquidChanged { player, now, .. } if player == me => {
                    format!("in {}", now.kind)
                }
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    ..
                } if holder == me => {
                    names.insert(effect, prefab.rsplit('/').next().unwrap().to_owned());
                    format!("+{}", names[&effect])
                }
                WorldEvent::EffectRemoved { holder, effect, .. } if holder == me => {
                    format!("-{}", names[&effect])
                }
                WorldEvent::PlayerHurt {
                    victim,
                    attacker: EntityId(0),
                    kind: HitKind::Trap,
                    amount,
                    ..
                } if victim == me => format!("{:.3}", amount / max),
                WorldEvent::HealthRegenerated { entity, .. } if entity == me => "regen".to_owned(),
                _ => continue,
            };
            seen.entry(to.0).or_default().push((ms, what));
        }
    };
    let step = |t: &mut Harness, session: u64, x: f32, ms: u64| {
        let (feet, still) = (Position::new(x, y as f32, 0.5), Rotation::default());
        let moved = (t.registry).move_player_at(SessionId(session), feet, still, [0.0; 3], at(ms));
        moved.unwrap()
    };
    for (session, x) in [(1, 0.5), (2, 4.5), (3, 40.5), (4, 10.5)] {
        tell(step(&mut t, session, x, 20), 20);
    }
    for ms in (50..=3_400).step_by(50) {
        if ms == 1_000 {
            tell(step(&mut t, 2, 3.5, ms), ms);
        }
        if ms == 2_500 {
            tell(step(&mut t, 2, 6.5, ms), ms);
        }
        tell(t.registry.tick(at(ms)), ms);
    }
    let told = |ms, what: &str| (ms, what.to_owned());
    let hits = |at: &[u64]| at.iter().map(|&ms| told(ms, "0.050")).collect::<Vec<_>>();
    let entered = [told(20, "in 83"), told(20, "+plasma_vfx")];
    let acid = |ms| told(ms, "+acid_damage");
    let alice = [&entered[..], &[acid(20)], &hits(&[20, 550, 1_050, 1_550])].concat();
    let gone = told(2_050, "-acid_damage");
    // The acid holds HealthRegen at 0. Off it, health comes back, told at each player's next
    // update (every regen period from its first tick, at 50 ms), and the one after tells what came
    // back before the next copy.
    let (back, again) = (told(2_250, "regen"), told(3_350, "regen"));
    let bob = [
        &alice[..],
        &[gone.clone(), back.clone(), acid(2_500)],
        &hits(&[2_500, 3_000]),
        std::slice::from_ref(&again),
    ]
    .concat();
    let alice = [
        &alice[..],
        &[gone, back, acid(3_050)],
        &hits(&[3_050]),
        &[again],
    ]
    .concat();
    assert_eq!(seen[&1], alice);
    assert_eq!(seen[&2], bob);
    assert_eq!(seen[&3], entered);
    let as_toxic = |(ms, what): &(u64, String)| (*ms, what.replace("acid_", "acid_toxic_"));
    assert_eq!(seen[&4], alice.iter().map(as_toxic).collect::<Vec<_>>());
    // A Hydrasnek born on the acid 3 blocks beside Alice is never hurt.
    let snake = content
        .data
        .by_prefab("npc/shadowtitan/hydra_snake")
        .unwrap();
    let snake = content.mob_seed(snake, 0, libretrv_world::mobs::MobRole::Normal);
    let born = t.registry.spawn_mobs(SessionId(1), snake, 1, at(3_450));
    assert_eq!(born.unwrap().mobs[0].home, [3, y, 0]);
    for ms in (3_500..=4_500).step_by(50) {
        let told = t.registry.tick(at(ms));
        assert!(
            !told
                .iter()
                .any(|told| matches!(told.event, WorldEvent::MobHit { .. }))
        );
    }
}
