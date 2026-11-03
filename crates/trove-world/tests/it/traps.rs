//! The dungeons' trap blocks (`trove_world::traps`): a player and a mob on spikes, with a made-up
//! spike block.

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
