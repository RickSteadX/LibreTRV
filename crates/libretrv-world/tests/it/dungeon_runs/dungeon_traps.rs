//! Turrets, mortars, falling traps and vanishing blocks.

use super::*;

#[test]
fn blue_turret_rescans_then_shoots() {
    use libretrv_world::{BlockPos, HitForm, HitKind};
    // No open-ground mob comes between Alice and the turrets.
    let content = without_open_ground(Arc::unwrap_or_clone(content_with_fireball()));
    let mut t = harness_with(Store::open_in_memory().unwrap(), Arc::new(content));
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    // A dungeon whose blue turret looks out over open ground for 31 blocks.
    let ground = ground(TierWorld::of_row(&row).unwrap());
    let open = |dungeon: &libretrv_world::dungeons::PlacedDungeon| {
        let [x, y, z] = dungeon.origin;
        let [px, py, pz] = dungeon.layout.placed[0].at(TRAPS[0].0);
        let (x, y, z) = (x + px, y + py, z + pz);
        let [fx, _, fz] =
            libretrv_world::dungeons::turn([0, 0, 1], (ground.cell(x, y, z).data >> 27 & 3) as u8);
        (1..=31).all(|k| !ground.solid(x + fx * k, y, z + fz * k))
    };
    let mapped = ground.mapped_dungeons();
    let (_, dungeon) = mapped.into_iter().find(|(_, d)| open(d)).unwrap();
    let [x, y, z] = dungeon.origin;
    let instance = t.registry.instance(world).unwrap();
    // A turret's cell and the way its front looks.
    let turret = |trap: usize| {
        let [px, py, pz] = dungeon.layout.placed[0].at(TRAPS[trap].0);
        let pos = BlockPos::new(x + px, y + py, z + pz);
        let cell = instance.cell_at(pos, false).unwrap();
        (
            pos,
            libretrv_world::dungeons::turn([0, 0, 1], (cell.data >> 27 & 3) as u8),
        )
    };
    let ((blue, front), (_, red)) = (turret(0), turret(5));
    assert_eq!(red, front.map(|k| -k), "turned");
    let [fx, fy, fz] = front;
    let muzzle = BlockPos::new(blue.x + fx, blue.y + fy, blue.z + fz);
    // Alice `away` blocks out of the blue one's front, on its floor.
    let before = |away: i32| {
        let at = blue.to_array().map(|at| at as f32);
        [0, 1, 2].map(|k| at[k] + [0.5, 0.0, 0.5][k] + (front[k] * away) as f32)
    };
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    step(&mut t, before(31));
    // Woken at the clock's start, each first looks at its slot: the blue one at 3 s, the period's
    // start, the red one 1.5 s later. 31 blocks off, Alice holds them back, and they look again 10 s
    // later, when she stands 20 blocks off.
    let start = Instant::now();
    let (mut shots, mut hurts, mut told) = (Vec::new(), Vec::new(), Vec::new());
    for ms in (0..=20_000).step_by(20) {
        if ms == 8_000 {
            step(&mut t, before(20));
        }
        if ms == 16_000 {
            t.edit(1, muzzle, STONE).unwrap();
        }
        let events = to(&t.registry.tick(start + Duration::from_millis(ms)), 1);
        for event in &events {
            match event {
                WorldEvent::AbilityEntitySpawned(view) if view.trap => {
                    assert_eq!(view.prefab, FIREBALL);
                    shots.push((ms, view.velocity, view.entity));
                }
                WorldEvent::PlayerHurt {
                    attacker: EntityId(0),
                    kind: HitKind::Trap,
                    form:
                        HitForm::Effect {
                            names_holder: false,
                            flags: 0,
                        },
                    amount,
                    ..
                } => hurts.push((amount / max * 100.0).round()),
                _ => {}
            }
        }
        told.extend(events);
    }
    let along = |way: [i32; 3]| Some(way.map(|k| k as f32 * 10.0));
    let times = shots.iter().map(|&(at, velocity, _)| (at, velocity));
    assert_eq!(
        times.collect::<Vec<_>>(),
        [
            (13_000, along(front)),
            (14_500, along(red)),
            (15_000, along(front)),
            (16_500, along(red)),
            (19_500, along(red))
        ]
    );
    assert_eq!(hurts, [22.0, 22.0], "the blue one's");
    // The first, stopped by her, goes with no stop told: on a player, a removal alone.
    let first = shots[0].2;
    let stopped = told
        .iter()
        .any(|event| matches!(event, WorldEvent::BulletStopped { bullet, .. } if *bullet == first));
    let gone = told.iter().any(
        |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == first),
    );
    assert_eq!((stopped, gone), (false, true));
}

/// `content` whose open ground holds no mobs, the dungeons' own standing as before. The zone
/// spawns keep only the kinds a content's `mob_kinds` holds, every kind if it holds none
/// (`is_known` in instance.rs's `tick_spawner`). This one holds only the Spike Walker, whom no
/// open ground holds.
fn without_open_ground(mut content: libretrv_world::WorldContent) -> libretrv_world::WorldContent {
    use libretrv_world::mobs::{MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    let titan = data.by_prefab("npc/shadowtitan/spikewalker").unwrap();
    let seed = content.mob_seed(titan, 0, MobRole::Boss);
    let kind = MobKind {
        attack: seed.attack,
        bounds: seed.bounds,
        gravity: seed.gravity,
        reach: seed.reach,
        moves: Vec::new(),
        plan: None,
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
        stance: libretrv_world::mobs::Stance::Walks,
    };
    content.mob_kinds.insert(titan, kind);
    content
}

/// `content` with every roster mob a chaser ([`libretrv_world::mobs::MobAttack::Chase`]): they
/// come round a player and never swing at her.
fn chasers_only(mut content: libretrv_world::WorldContent) -> libretrv_world::WorldContent {
    use libretrv_world::mobs::{MobAttack, MobKind, MobRole};
    let data = libretrv_world::data::Data::builtin();
    for (mob, _) in data.roster() {
        let seed = content.mob_seed(mob, 0, MobRole::Boss);
        let kind = MobKind {
            attack: MobAttack::Chase,
            bounds: seed.bounds,
            gravity: seed.gravity,
            reach: seed.reach,
            moves: Vec::new(),
            plan: None,
            zone_plan: None,
            prefab: Arc::default(),
            body: None,
            hit: None,
            walks: true,
            stance: libretrv_world::mobs::Stance::Walks,
        };
        content.mob_kinds.insert(mob, kind);
    }
    content
}

#[test]
fn red_mortar_spares_nearby_mobs() {
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, Effect, EffectBase, EffectDetail,
        Explosion, ITEM_EFFECTS_USE, ItemEffects, MeleeShape, Prefab, Prefabs, Projectile, Spawner,
        UseKind,
    };
    use libretrv_world::{HitForm, HitKind};
    const BOMB: &str = "abilities/environment/trap_aimed_bomb_projectile";
    const BLAST: &str = "abilities/environment/trap_aimed_bomb_explosion";
    // The install's: the bomb, of team 2, falls at 10, meets players' bodies and lands
    // nothing; its blast, of team 0, takes 5 % + 15 within 2.75 blocks, a spell.
    let mut projectile = Projectile::default();
    (projectile.group, projectile.impact_at_contact) = (64, true);
    let mut hit = projectile.hit.clone();
    projectile.hit.hit.damage_type = -1;
    (hit.hit.health_share, hit.hit.flat, hit.hit.damage_type) = (0.05, 15, 1);
    let spawner = Spawner {
        prefab: BLAST.into(),
        ..Spawner::default()
    };
    let bomb = Prefab {
        path: BOMB.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(projectile)),
        gravity: Some(-10.0),
        team: Some(2),
        spawner: Some(Box::new(spawner)),
        ..Default::default()
    };
    let shape = Some(MeleeShape::Sphere { radius: 2.75 });
    let explosion = Explosion {
        hit,
        shape,
        offset: [0.0; 3],
        max_targets: 100,
        removes: true,
    };
    let blast = Prefab {
        path: BLAST.into(),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(explosion)),
        team: Some(0),
        ..Default::default()
    };
    // A charm whose wearer holds `noaggro` (made up).
    const CHARM: &str = "abilities/test/noaggro_charm";
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let noaggro = Prefab {
        path: "abilities/test/noaggro".into(),
        components: vec![BARE_EFFECT_COMPONENT],
        effect: Some(Effect {
            component: BARE_EFFECT_COMPONENT,
            base,
            detail: EffectDetail::Bare,
        }),
        tags: vec!["noaggro".into()],
        ..Default::default()
    };
    let charm = AbilityUse {
        path: CHARM.into(),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![noaggro.path.clone()],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = Prefabs::from_prefabs([bomb, blast, noaggro]);
    let uses = AbilityUses::from_uses([charm]).with_readiness(&prefabs);
    // Its mobs come round her but never swing, so no mob's hit opens her hit window before the
    // blast.
    let content = chasers_only(Arc::unwrap_or_clone(content())).with_prefabs(prefabs);
    let mut t = harness_with(
        Store::open_in_memory().unwrap(),
        Arc::new(content.with_abilities(uses)),
    );
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    // Strong enough to outlast the room's mobs.
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(100_000.0);
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    // Alice stands still in the room 8 blocks in front of the red mortar, its mobs coming round her.
    let [x, y, z] = dungeon.layout.placed[0].at([7, 1, 8]);
    let [ox, oy, oz] = dungeon.origin.map(|k| k as f32);
    step(
        &mut t,
        [ox + x as f32 + 0.5, oy + y as f32, oz + z as f32 + 0.5],
    );
    let start = Instant::now();
    let max = t.registry.player_health(SessionId(1)).unwrap().max;
    // She wears the charm for the first 5 s, so the blue mortar beside, its slot the period's
    // start, holds fire at 4 s.
    let mut told = Vec::new();
    for ms in (0..8_000).step_by(40) {
        let at = start + Duration::from_millis(ms);
        let worn = match ms {
            0 => Some(vec![(1, CHARM.to_owned())]),
            5_000 => Some(Vec::new()),
            _ => None,
        };
        if let Some(worn) = worn {
            told.extend(to(&t.registry.wear(SessionId(1), worn, Vec::new(), at), 1));
        }
        told.extend(to(&t.registry.tick(at), 1));
    }
    let spawns: Vec<_> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view),
            _ => None,
        })
        .collect();
    let [bomb, blast] = spawns[..] else {
        panic!("{spawns:?}");
    };
    // The bomb at its first slot, 2 s into the 4 s period, with its prefab's team, 10 blocks a
    // second for 4 s.
    assert_eq!(
        (bomb.prefab.as_str(), bomb.trap, bomb.team),
        (BOMB, true, 2)
    );
    let six = start + Duration::from_secs(6);
    assert_eq!(
        (bomb.life, bomb.mask, bomb.start),
        (Some(4.0), Some(11), six)
    );
    let speed = bomb
        .velocity
        .unwrap()
        .map(|k| k * k)
        .iter()
        .sum::<f32>()
        .sqrt();
    assert!((speed - 10.0).abs() < 1e-3);
    // Its blast takes its team, 2 over its prefab's 0, hits her in its own name and spares the
    // mobs, one of which stood in it.
    assert_eq!(
        (blast.prefab.as_str(), blast.trap, blast.team),
        (BLAST, true, 2)
    );
    let hurts: Vec<(EntityId, f64)> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                attacker,
                kind: HitKind::Trap,
                form: HitForm::Direct,
                amount,
                ..
            } => Some((*attacker, *amount)),
            _ => None,
        })
        .collect();
    assert_eq!(hurts, [(blast.entity, (max * 0.05).floor() + 15.0)]);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { .. }))
    );
    // Where each mob stood as the blast came.
    let blasted = told.iter().position(
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == blast.entity),
    );
    let mut last = std::collections::BTreeMap::new();
    for event in &told[..blasted.unwrap()] {
        if let WorldEvent::MobMoved {
            mob,
            position,
            velocity,
            ..
        } = event
        {
            last.insert(*mob, (*position, *velocity));
        }
    }
    let inside = |&(at, v): &([f32; 3], [f32; 3])| {
        let off = (0..3).map(|k| (at[k] - blast.position[k]).powi(2));
        v == [0.0; 3] && off.sum::<f32>().sqrt() < 2.75
    };
    assert!(last.values().any(inside), "{last:?}");
}

#[test]
fn falling_trap_warns_then_drops() {
    use libretrv_content::kiwi::{self, ChunkCells, KiwiColumn};
    use libretrv_content::tables::{Prefab, Prefabs, Projectile};
    use libretrv_world::{Block, BlockPos, column_origin};
    const BOMB: &str = "abilities/environment/trap_falling";
    // The install's bomb falls at 20; made up, it lands nothing.
    let bomb = Prefab {
        path: BOMB.into(),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile::default())),
        gravity: Some(-20.0),
        ..Default::default()
    };
    let content = Arc::unwrap_or_clone(content());
    let content = Arc::new(content.with_prefabs(Prefabs::from_prefabs([bomb])));
    let mut t = harness_with(Store::open_in_memory().unwrap(), content);
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice")).with_max_health(100_000.0);
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let (placed, [x, y, z]) = (dungeon.layout.placed[0], dungeon.origin);
    let cell_of = |pos| {
        let [px, py, pz] = placed.at(pos);
        BlockPos::new(x + px, y + py, z + pz)
    };
    let feet = |pos| {
        let [x, y, z] = cell_of(pos).to_array().map(|k| k as f32);
        [x + 0.5, y, z + 0.5]
    };
    let trap = cell_of(TRAPS[4].0);
    let instance = t.registry.instance(world).unwrap();
    let before = instance.cell_at(trap, false).unwrap();
    // Alice stands 2 blocks beside the box under it, then walks in 2 s on.
    step(&mut t, feet([6, 1, 6]));
    let start = Instant::now();
    let (mut changes, mut bombs) = (Vec::new(), Vec::new());
    for ms in (0..4_000).step_by(40) {
        if ms == 2_000 {
            step(&mut t, feet([2, 1, 6]));
        }
        for event in to(&t.registry.tick(start + Duration::from_millis(ms)), 1) {
            match event {
                WorldEvent::BlocksChanged(changed) if changed.iter().any(|c| c.pos == trap) => {
                    let instance = t.registry.instance(world).unwrap();
                    let cell = instance.cell_at(trap, false).unwrap();
                    changes.push((ms, cell.kind, cell.data));
                }
                WorldEvent::AbilityEntitySpawned(view) if view.trap => bombs.push((ms, view)),
                _ => {}
            }
        }
    }
    // Its warning, value 1, then 1 s later air keeping that value, and its bomb drops from the
    // middle of its bottom face drifting along its front.
    assert_eq!(changes, [(2_000, 156, before.data + 1), (3_000, 0, 1)]);
    let [(3_000, bomb)] = &bombs[..] else {
        panic!("{bombs:?}");
    };
    let [bx, by, bz] = trap.to_array().map(|k| k as f32);
    assert_eq!(
        (bomb.prefab.as_str(), bomb.position),
        (BOMB, [bx + 0.5, by, bz + 0.5])
    );
    let front = libretrv_world::dungeons::turn([0, 0, 1], (before.data >> 27 & 3) as u8);
    let drift = front.map(|k| k as f32 * 0.1);
    assert_eq!(
        (bomb.velocity, bomb.mask, bomb.life),
        (Some(drift), Some(11), None)
    );
    // A column built now shows the air without the trap's record, and so it stays under the
    // block Alice puts there.
    let shown = |t: &Harness| {
        let instance = t.registry.instance(world).unwrap();
        let origin = column_origin(trap.x, trap.z);
        let blob = instance.column(origin, false).unwrap().unwrap().column;
        let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
        let chunk = &column.chunks[usize::try_from(trap.y / 16).unwrap()];
        let local = [trap.x - origin[0], trap.y % 16, trap.z - origin[1]];
        let [lx, ly, lz] = local.map(|v| usize::try_from(v).unwrap());
        let index = ChunkCells::index(lx, ly, lz).unwrap();
        let kind = chunk.cells.as_ref().unwrap().get(index).unwrap().kind;
        let records = chunk.records().unwrap().block_entities;
        (kind, records.iter().any(|record| record.pos == local))
    };
    assert_eq!(shown(&t), (0, false));
    let instance = t.registry.instance(world).unwrap();
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
    t.edit(1, trap, STONE).unwrap();
    let (kind, recorded) = shown(&t);
    assert!(kind != 0 && !recorded, "{kind}");
    // Alice takes another dungeon's falling trap away: its bomb drops at once.
    let (_, other) = ground(TierWorld::of_row(&row).unwrap())
        .mapped_dungeons()
        .remove(1);
    let [px, py, pz] = other.layout.placed[0].at(TRAPS[4].0);
    let [ox, oy, oz] = other.origin;
    let taken = t.edit(1, BlockPos::new(ox + px, oy + py, oz + pz), Block::Air);
    let dropped = to(&taken.unwrap().events, 1).into_iter().filter(
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == BOMB),
    );
    assert_eq!(dropped.count(), 1);
}

#[test]
fn vanishing_block_clears_after_touch() {
    use libretrv_content::kiwi::{self, ChunkCells, KiwiColumn};
    use libretrv_world::{BlockPos, block_kinds::variant, column_origin, motion::PLAYER_BOUNDS};
    let mut t = harness();
    let adept = ZoneLevel::new(1).unwrap();
    let world = t.registry.fixed_tier_world(&mut t.store, adept).unwrap();
    let row = t.store.worlds().get(world).unwrap().unwrap();
    let alice = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), alice)
        .unwrap();
    let (_, dungeon) = ground_of(TierWorld::of_row(&row).unwrap(), kits())
        .mapped_dungeons()
        .remove(0);
    let placed = dungeon.layout.placed[0];
    let (at, beside) = (placed.at(VANISHING), placed.at([1, 1, 4]));
    let [x, y, z] = [0, 1, 2].map(|k| dungeon.origin[k] + at[k]);
    let block = BlockPos::new(x, y, z);
    let instance = t.registry.instance(world).unwrap();
    let before = instance.cell_at(block, false).unwrap();
    assert_eq!(before.kind, 154);
    // Alice beside it on the floor, her box 0.005 off its side.
    let off = 0.505 + PLAYER_BOUNDS[0] / 2.0;
    let out = [beside[0] - at[0], beside[2] - at[2]].map(|k| k as f32 * off);
    let feet = Position::new(x as f32 + 0.5 + out[0], y as f32, z as f32 + 0.5 + out[1]);
    let start = Instant::now();
    t.registry
        .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], start)
        .unwrap();
    let mut changes = Vec::new();
    for ms in (0..5_000).step_by(50) {
        for event in to(&t.registry.tick(start + Duration::from_millis(ms)), 1) {
            if let WorldEvent::BlocksChanged(changed) = event
                && changed.iter().any(|c| c.pos == block)
            {
                let cell = t.registry.instance(world).unwrap().cell_at(block, false);
                changes.push((ms, cell.map(|cell| (cell.kind, cell.data))));
            }
        }
    }
    // 3.7 s on, air keeping its value; a column built now agrees, and the store holds nothing.
    let air = Some((0, variant(before.data)));
    assert_eq!(changes, [(3_700, air)]);
    let instance = t.registry.instance(world).unwrap();
    let origin = column_origin(x, z);
    let blob = instance.column(origin, false).unwrap().unwrap().column;
    let column = KiwiColumn::decode(&kiwi::inflate_column(&blob).unwrap()).unwrap();
    let chunk = &column.chunks[usize::try_from(y / 16).unwrap()];
    let [lx, ly, lz] = [x - origin[0], y % 16, z - origin[1]].map(|v| usize::try_from(v).unwrap());
    let index = ChunkCells::index(lx, ly, lz).unwrap();
    let shown = chunk.cells.as_ref().unwrap().get(index);
    let shown = shown.map(|cell| (cell.kind, cell.data));
    assert_eq!(shown, air);
    assert_eq!(instance.edit_count(), 0, "nothing for the store");
}
