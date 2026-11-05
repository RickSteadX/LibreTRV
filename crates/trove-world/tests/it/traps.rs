//! The dungeons' trap blocks (`trove_world::traps`): a player and a mob on spikes, with a made-up
//! spike block, and in the install's acid.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::PaletteEntry;
use trove_store::Store;
use trove_world::combat::{HitForm, HitKind};
use trove_world::worlds::ZoneLevel;
use trove_world::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, EntityId, Outgoing, PlayerSeed, Position,
    Rotation, SessionId, WorldContent, WorldEvent,
};

use crate::common::*;

/// The made-up palette's spikes: kind 150, value 0.
const SPIKES: Block = Block::Palette(BlockId(8));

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
    let blocks = BlockCatalog::from_palette(&palette).unwrap();
    let content = WorldContent::new(blocks, ClassCatalog::from_classes(&class_table()).unwrap());
    let flat = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    Harness::with_factory(store, Arc::new(content), Box::new(flat))
}

#[test]
fn a_player_crossing_spikes_is_hurt_once_then_once_a_second_while_it_stands_on_them() {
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
    // A mob born 3 blocks beside her, on the spike there, is never hurt.
    let at = |ms: u64| start + Duration::from_millis(ms);
    let born = t
        .registry
        .spawn_mobs(SessionId(1), mob("fae", 1_100.0), 1, at(2_440));
    assert_eq!(born.unwrap().mobs[0].home, [8, y, 0]);
    let mut hits = 0;
    for ms in (2_480..=3_400).step_by(40) {
        let told = to(&t.registry.tick(at(ms)), 1);
        hits += told
            .iter()
            .filter(|event| matches!(event, WorldEvent::MobHit { .. }))
            .count();
    }
    assert_eq!(hits, 0);
}

/// Shadow Titans step HK4, on the install's acid and effects: acid hurts a player in an adventure
/// world by no one, a copy of its effect at a time. Alice steps in 20 ms off the tick's grid and
/// stands: her 0x26 and plasma's look at once, hits of 5 % then and each 0.5 s, the copy gone in
/// the first tick past 2 s, and the next at the first tick past the 3 s touch, not at the 2 s one
/// it lasted to. Bob steps onto a fresh cell at 1 s, which gives nothing while he holds his copy,
/// and onto another at 2.5 s, and his next copy starts then. Dave on a toxic cell (value 32) gets
/// `acid_toxic_damage` as Alice gets hers. No health comes back while a copy is held (Shadow
/// Titans step LU3). Carol in the hub's acid gets the look alone, and a Hydrasnek in acid takes
/// nothing.
#[test]
fn the_installs_acid_hurts_a_player_a_copy_at_a_time_outside_the_hub() {
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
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
    for (session, name) in [(1, "Alice"), (2, "Bob"), (4, "Dave")] {
        let seed = PlayerSeed::new(t.account(name));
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
    let bob = [
        &alice[..],
        &[gone.clone(), acid(2_500)],
        &hits(&[2_500, 3_000]),
    ]
    .concat();
    let back = told(2_650, "regen");
    let alice = [&alice[..], &[gone, back, acid(3_050)], &hits(&[3_050])].concat();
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
    let snake = content.mob_seed(snake, 0, trove_world::mobs::MobRank::Normal);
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
