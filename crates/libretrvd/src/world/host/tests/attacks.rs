//! A firefly's bullet and blocks worn by attacks.

use super::*;

#[test]
fn firefly_bullet_hits_for_everyone() {
    let mut f = Fixture::new();
    f.host.set_player_health(1000.0);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let firefly = mob("firefly");
    let shooter = mobs::firefly_shooter();
    let mob = f
        .host
        .spawn_objects(alice, firefly, 1, ROLE)
        .unwrap()
        .entities[0]
        .0;
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The firefly's 0x0E updates: whether each adds a shot's slow (key 1) or removes it.
    let cast = |message: &RawMessage| -> Option<bool> {
        if message.type_id != wire::WorldEntityUpdate::TYPE_ID
            || message.field(0)?.value.as_int()? != i128::from(mob)
        {
            return None;
        }
        let (_, stats) = update_components(message)
            .into_iter()
            .find(|(kind, _)| *kind == libretrv_entity::wires::STATS)?;
        let added = [0x12, 0x00, 0x10, 0x10, 0x08, 0x24];
        if stats.windows(added.len()).any(|window| window == added) {
            Some(true)
        } else {
            stats.ends_with(&[0x16, 0x08, 0x1e]).then_some(false)
        }
    };
    // Beside Alice it shoots at her. Bob is shown the bullet as she is, and the shot's slow on
    // the firefly. Its hit costs her health. The bullet is told the velocity that ends its way
    // in the hit's frame, and it goes for both.
    let start = Instant::now();
    let mut now = start;
    let (mut bullet, mut hit, mut stopped, mut gone) = (None, false, 0, 0);
    // Per player, the shots' slows added and removed.
    let mut slowed = [[0, 0], [0, 0]];
    while now < start + Duration::from_secs(4) && gone < 2 {
        now += mobs::TICK;
        f.host.think(&mut f.store, now);
        for (reader, to_her) in [(&mut to_alice, true), (&mut to_bob, false)] {
            for message in drain(reader) {
                if let Some(shown) = reading::parse_object_spawn(&message)
                    && shown.asset_path.as_deref() == Some(shooter.bullets[0].as_str())
                {
                    assert!(bullet.is_none_or(|known| known == shown.entity));
                    bullet = Some(shown.entity);
                }
                if to_her && set_health(&message).is_some_and(|(entity, _)| entity == 41) {
                    hit = true;
                }
                if let Some((entity, velocity)) = set_velocity_of(&message)
                    && Some(entity) == bullet
                {
                    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
                    assert!(speed <= shooter.speed + 1e-3);
                    stopped += 1;
                }
                if bullet.is_some() && reading::parse_object_despawn(&message) == bullet {
                    gone += 1;
                }
                if let Some(added) = cast(&message) {
                    slowed[usize::from(!to_her)][usize::from(!added)] += 1;
                }
            }
        }
    }
    assert!(bullet.is_some(), "a bullet");
    assert!(hit, "its hit");
    assert_eq!(stopped, 2, "its last velocity for both");
    assert_eq!(gone, 2, "gone for both");
    // Each shot's slow went out to both, and each that ended too: at most the last one is on.
    assert_eq!(slowed[0], slowed[1]);
    let [added, removed] = slowed[0];
    assert!(
        added >= 1 && (0..=1).contains(&(added - removed)),
        "{slowed:?}"
    );
}

/// Attacks wear blocks with their ability's power and damage, shown to every player.
#[test]
fn attacks_wear_blocks_by_power() {
    use libretrv_content::tables::{BlockAttack, BlockAttacks};
    let attack = |power, damage| BlockAttack {
        power,
        damage,
        mining_factor: None,
        damage_type: 0,
    };
    let players = crate::world::content::PlayerBuilder::synthetic().with_attacks(
        BlockAttacks::from_entries([
            ("abilities/zq/shot", attack(200, 20)),
            ("abilities/zq/swing", attack(100, 12)),
        ]),
    );
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let blocks = tables::placeholder();
    let model = columns::HubModel::from_entry(&plaza_entry()).unwrap();
    let map = MapStream {
        block_entities: model.block_entities(),
        terrain: model.terrain(&blocks.blocks).unwrap(),
        settings: None,
        objects: Vec::new(),
    };
    let mut f = Fixture::start_with(Some(map), entry, None, FIRST_ID);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    // Alice stands on the grass (50 to wear) and shoots it from her hand.
    let grass = [104, 40, 64];
    f.moved(1, [104.5, 41.0, 64.5]);
    wear_and_changes(&mut f, 1);
    wear_and_changes(&mut f, 2);
    let now = Instant::now();
    let shot = Strike::Shot {
        origin: [104.5, 42.5, 64.5],
        direction: [0.0, -1.0, 0.0],
    };
    // A swing of power 100 leaves grass alone, and an ability trvd knows no attack of hits
    // nothing.
    f.host.attack_blocks(
        SessionId(1),
        Strike::Swing { yaw: Some(0.0) },
        Some(b"abilities/zq/swing"),
        now,
    );
    f.host
        .attack_blocks(SessionId(1), shot.clone(), Some(b"abilities/zq/other"), now);
    f.host.attack_blocks(SessionId(1), shot.clone(), None, now);
    for session in [1, 2] {
        assert_eq!(wear_and_changes(&mut f, session), (vec![], vec![]));
    }
    for (amount, gone) in [(20, false), (20, false), (10, true)] {
        f.host
            .attack_blocks(SessionId(1), shot.clone(), Some(b"abilities/zq/shot"), now);
        for session in [1, 2] {
            let changes = if gone { vec![grass] } else { vec![] };
            assert_eq!(
                wear_and_changes(&mut f, session),
                (vec![(grass, amount, Some(200), Some(41))], changes),
                "session {session}"
            );
        }
    }
}
