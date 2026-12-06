//! The install's liquids on what wades in them (`libretrv_world::liquids`): a player in lava, one
//! on a lava-proof mount, a mob in chocolate; and Melty Ice pressed.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::Readiness;
use libretrv_store::Store;
use libretrv_world::abilities::{AbilityInput, Ride};
use libretrv_world::combat::HitKind;
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    Block, BlockPos, EntityId, Outgoing, PlayerSeed, Position, Rotation, SessionId, WorldContent,
    WorldEvent,
};

use crate::common::*;

/// The first block of the install whose cell is of `kind` and `value`.
fn block_of(content: &WorldContent, kind: i64, value: i64) -> Block {
    let blocks = &content.blocks;
    let found = blocks.iter().map(|entry| entry.id).find(|&id| {
        blocks
            .material(id)
            .is_some_and(|m| m.block_type == kind && m.value & 0xFF_FFFF == value)
    });
    Block::Palette(found.unwrap())
}

#[test]
fn lava_hurts_a_wading_player_not_a_mounted_one_chocolate_slows_a_mob_and_melty_ice_melts() {
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    let content = Arc::new(WorldContent::from_install(&install, "en").unwrap());
    // Every effect a liquid gives runs whole.
    for effect in content.data.liquids().contact_effects() {
        let ready = Readiness::of_chain(effect, &content.prefabs);
        assert!(ready.chain_ready(), "{effect}: {ready:?}");
    }
    let flat = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(flat));
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    let base = content.data.player_base_stats();
    let mut own = BTreeMap::new();
    for (session, name) in [(1, "Alice"), (2, "Bob"), (3, "Carol")] {
        let seed = PlayerSeed::new(t.account(name)).with_base_stats(base);
        let joined = t
            .registry
            .join(&mut t.store, world, SessionId(session), seed);
        own.insert(session, joined_entity(&joined.unwrap(), session));
    }
    let y = SURFACE + 1;
    let (lava, chocolate) = (block_of(&content, 67, 0), block_of(&content, 80, 0));
    for x in [0, 10] {
        t.edit(1, BlockPos::new(x, y, 0), lava).unwrap();
    }
    for x in 21..=30 {
        for z in -4..=4 {
            t.edit(3, BlockPos::new(x, y, z), chocolate).unwrap();
        }
    }
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let step = |t: &mut Harness, session: u64, x: f32, ms: u64| {
        let (feet, still) = (Position::new(x, y as f32, 0.5), Rotation::default());
        let moved = (t.registry).move_player_at(SessionId(session), feet, still, [0.0; 3], at(ms));
        moved.unwrap()
    };
    // Bob rides a mount whose riding abilities make it lava-proof (the raptor_birdfire's 0xA0 f3).
    let rode = Ride {
        slot: Some(12),
        kind: Some(0),
        mounted: true,
    };
    t.registry
        .ability_input(SessionId(2), AbilityInput::Rode(rode), at(10));
    let proof = vec!["abilities/equipment/mount_lavaimmunity".to_owned()];
    t.registry.ride_abilities(SessionId(2), proof, at(10));
    // What each is told of itself, the mob as Carol is told of it.
    let (mut seen, mut names) = (BTreeMap::<_, Vec<_>>::new(), BTreeMap::new());
    let mut fae = EntityId(u64::MAX);
    let mut tell = |events: Vec<Outgoing>, ms: u64, fae: EntityId| {
        for Outgoing { to, event } in events {
            let me = if to.0 == 3 { fae } else { own[&to.0] };
            let what = match event {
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
                WorldEvent::MobSheetChanged { mob, change } if mob == me => {
                    let added = change.added.iter().map(|(_, entry)| &entry.modifier);
                    let added = added.map(|m| format!("{} {}", m.label, m.amount));
                    added.collect::<Vec<_>>().join(" ")
                }
                _ => continue,
            };
            seen.entry(to.0).or_default().push((ms, what));
        }
    };
    for (session, x) in [(1, 0.5), (2, 10.5), (3, 19.5)] {
        tell(step(&mut t, session, x, 20), 20, fae);
    }
    // A mob born 3 blocks beside Carol, in the chocolate.
    let born = t
        .registry
        .spawn_mobs(SessionId(3), mob("fae", 1e9), 1, at(30));
    let born = born.unwrap().mobs[0].clone();
    assert_eq!(born.home, [22, y, 0]);
    fae = born.entity;
    for ms in (50..=4_500).step_by(50) {
        if ms == 3_000 {
            for (session, x) in [(1, 4.5), (2, 14.5)] {
                tell(step(&mut t, session, x, ms), ms, fae);
            }
        }
        tell(t.registry.tick(at(ms)), ms, fae);
    }
    let told = |ms, what: &str| (ms, what.to_owned());
    let hits = |at: &[u64]| at.iter().map(|&ms| told(ms, "0.050")).collect::<Vec<_>>();
    // Alice: a copy at a time, given again at the stay look its end comes by, her lava's look
    // gone as she leaves, the last copy's ticks running out.
    let copy = |ms| [told(ms, "+lava_damage"), told(ms, "0.050")];
    let alice = [
        &[told(20, "+lava_vfx")][..],
        &copy(20),
        &hits(&[550, 1_050, 1_550]),
        &[told(2_050, "-lava_damage")],
        &copy(2_050),
        &hits(&[2_550]),
        &[told(3_000, "-lava_vfx")],
        &hits(&[3_050, 3_550]),
        &[told(4_100, "-lava_damage")],
    ]
    .concat();
    assert_eq!(seen[&1], alice);
    // Bob, on the lava-proof mount, has the look and no hurt.
    assert_eq!(seen[&2], [told(20, "+lava_vfx"), told(3_000, "-lava_vfx")]);
    // The mob, at its first look, holds the mobs' chocolate slow: half its speed.
    let first = &seen[&3][..2];
    assert_eq!(
        first,
        [
            told(50, "+chocolate_slow_npc"),
            told(50, "chocolateslownpc 0.5")
        ]
    );
    // Melty Ice, three in a row and one apart, melts into water at a press, the row together.
    let ice = block_of(&content, 161, 3);
    for x in [40, 41, 42, 44] {
        t.edit(1, BlockPos::new(x, y, 5), ice).unwrap();
    }
    let pressed = t
        .registry
        .press_source(SessionId(1), BlockPos::new(41, y, 5), at(4_600));
    let melted = to(&pressed.unwrap(), 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes),
            _ => None,
        });
    let cell = |block| match block {
        Block::Palette(id) => content.blocks.material(id).map(|m| (m.block_type, m.value)),
        Block::Air => None,
    };
    let melted: Vec<_> = (melted.unwrap().iter())
        .map(|change| (change.pos.x, cell(change.block)))
        .collect();
    let water = Some((19, 0));
    assert_eq!(melted, [(41, water), (40, water), (42, water)]);
}
