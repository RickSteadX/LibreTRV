#[test]
fn a_mobs_role_and_prefab_scale_its_levels_health_and_stat_12_and_its_birth_tells_them() {
    use crate::combat::{OUTGOING_DAMAGE, PHYSICAL_DAMAGE, SPELL_DAMAGE, STABILITY};
    use crate::dungeons::KitClass;
    let data = Data::builtin();
    let row = |level| data.mob_tier(crate::worlds::ZoneLevel::new(level).unwrap());
    let out = |tier: &TierStats| tier.stats.stat(OUTGOING_DAMAGE);
    // A lair's boss at Uber 9: 3.8 times the row's health, 1.1 times its stat 12, the row's
    // physical, spell and stability, all told at its birth.
    let lair = TierStats::of(data, 12, MobRole::boss_of(KitClass::Lair), None);
    assert_eq!(lair.max_health, row(12).health * 3.8);
    assert_eq!(out(&lair), row(12).outgoing * 1.1);
    let own = [PHYSICAL_DAMAGE, SPELL_DAMAGE, STABILITY].map(|stat| lair.stats.stat(stat));
    assert_eq!(own, [12.0, 12.0, 212.0]);
    let told: BTreeSet<usize> = lair.told().collect();
    assert_eq!(told, BTreeSet::from(TIER_TOLD));
    // A wave's mob hits at half an ordinary one's stat 12, at its health.
    let wave = TierStats::of(data, 5, MobRole::Wave, None);
    assert_eq!((wave.max_health, out(&wave)), (20_000.0, 32.5 * 0.5));
    // A shooter's 0.75 adds to a mini boss's 1.8 (2.55); its damage factors multiply.
    let shooter = libretrv_content::tables::Prefab {
        path: "npc/zq_cannon".into(),
        behaviour: Some(Behaviour {
            class: "shooterBasic".into(),
            ..Behaviour::DEFAULT
        }),
        ..Default::default()
    };
    let mini = TierStats::of(data, 12, MobRole::MiniBoss, Some(&shooter));
    assert!((mini.max_health / row(12).health - 2.55).abs() < 1e-9);
    assert_eq!(out(&mini), row(12).outgoing * 0.85);
    // A merchant takes level 0's row in any world; past Uber 12 the table holds.
    let merchant = libretrv_content::tables::Prefab {
        path: "npc/hub/merchant_zq".into(),
        ..Default::default()
    };
    let at_12 = TierStats::of(data, 12, MobRole::Normal, Some(&merchant));
    assert_eq!(at_12, TierStats::of(data, 0, MobRole::Normal, None));
    let past = TierStats::of(data, 40, MobRole::Normal, None);
    assert_eq!(past, TierStats::of(data, 15, MobRole::Normal, None));
}

#[test]
fn a_level_12_mobs_basic_swing_deals_72000_before_the_players_side_and_no_share() {
    // Its attack's stat 0 (12) times 1, times its stat 12 (6,000), then a target of incoming 1
    // with no Light or Dark (FACT `FUN_1408bfb90`): the same at any of the target's health.
    let mob = TierStats::of(Data::builtin(), 12, MobRole::Normal, None).stats;
    let target = base_stats();
    let hit = |most| {
        let dealt = crate::combat::damage_dealt(Some(&mob), &mob_swing(), most, &mut || 1.0);
        crate::combat::damage_taken(&dealt, Some(&mob), Some(&target))
    };
    assert_eq!((hit(1_000), hit(1_000_000)), (72_000, 72_000));
}

/// gems D2b 1 and 3 (OBSERVED DW, L12; water/mobs-bosses.md 6 and 9): a large dungeon boss's add,
/// a boss-minion pirate_cannoneer (a shooter at 1), is born at 3.0 times the level's health and
/// hits for 72,000 × 0.6 (43,199 seen); a tank adds 2.0 and 0.15 to a quest elite's 2.8 and 0.85, a
/// speedy 0.25 to its damage, both at its level's row; a moray shoots at a health factor of 1,
/// another shooter at 0.75.
#[test]
fn a_boss_minion_hits_for_72000_by_0_6_a_tank_adds_2_and_a_moray_is_a_shooter_at_1() {
    use crate::combat::OUTGOING_DAMAGE;
    let data = Data::builtin();
    let row = data.mob_tier(crate::worlds::ZoneLevel::new(12).unwrap());
    let shooter = |path: &str| libretrv_content::tables::Prefab {
        path: path.into(),
        behaviour: Some(Behaviour {
            class: "shooterBasic".into(),
            ..Behaviour::DEFAULT
        }),
        ..Default::default()
    };
    let cannoneer = shooter("npc/biped_pirate_cannoneer");
    let minion = TierStats::of(data, 12, MobRole::BossMinion, Some(&cannoneer));
    assert_eq!(minion.max_health, row.health * 3.0);
    let dealt = crate::combat::damage_dealt(Some(&minion.stats), &mob_swing(), 1_000, &mut || 1.0);
    let hit = crate::combat::damage_taken(&dealt, Some(&minion.stats), Some(&base_stats()));
    assert!((43_199..=43_200).contains(&hit), "{hit}");
    // The mods add at the level's row.
    let named = |name: &str| (data.mob_tiers().mods().iter()).find(|row| row.name == name);
    let (tank, speedy) = (named("tank").unwrap(), named("speedy").unwrap());
    let elite = MobSeed::of_tier("bat_gloomwing", data, 12, MobRole::MiniBoss, None);
    let brute = elite.clone().modded(tank, row);
    assert!((brute.max_health / row.health - 4.8).abs() < 1e-6);
    let out = |seed: &MobSeed| seed.stats.stat(OUTGOING_DAMAGE) / row.outgoing;
    assert!(
        (out(&brute) - 1.0).abs() < 1e-6 && (out(&elite.modded(speedy, row)) - 1.1).abs() < 1e-6
    );
    // The moray's shots at 1, another shooter's at 0.75.
    let moray = TierStats::of(
        data,
        12,
        MobRole::Normal,
        Some(&shooter("npc/moray_mana_water")),
    );
    let other = TierStats::of(data, 12, MobRole::Normal, Some(&shooter("npc/zq_cannon")));
    assert_eq!(
        (moray.max_health, other.max_health),
        (row.health, row.health * 0.75)
    );
}

#[test]
fn a_level_13_boss_carries_its_roles_dark() {
    // Its level's Dark over its prefab's 0 times its role's, told at its birth (mob_tiers.yaml;
    // OBSERVED aw: 7,620 on ordinary births, ×1.07 on quest bosses, ×1.08 with one more tag);
    // below, none.
    let data = Data::builtin();
    let prefab = libretrv_content::tables::Prefab {
        stats: Some(vec![0.0; crate::stats::STAT_COUNT]),
        ..Default::default()
    };
    let kind = MobKind {
        attack: MobAttack::Melee,
        bounds: MOB_BOUNDS,
        gravity: MOB_GRAVITY,
        reach: Behaviour::DEFAULT.reach,
        prefab: Arc::new(prefab),
        body: None,
        hit: None,
        plan: None,
        zone_plan: None,
        walks: true,
        stance: Stance::Walks,
        moves: Vec::new(),
    };
    let dark = crate::combat::DARK;
    let seed = |level, role| MobSeed::of_tier("spider", data, level, role, None);
    let at_13 = |role| seed(13, role).with_kind(&kind).stats.stat(dark);
    let uber_10 = seed(13, MobRole::Boss).with_kind(&kind);
    assert_eq!(uber_10.stats.stat(dark), 7_620.0 * 1.07);
    assert!(uber_10.told.contains(&dark));
    assert_eq!(
        uber_10.stats.stat(crate::combat::OUTGOING_DAMAGE),
        9_000.0 * 1.1
    );
    assert_eq!(at_13(MobRole::MiniBoss), 7_620.0 * 1.07);
    assert_eq!(at_13(MobRole::DungeonBoss), 7_620.0 * 1.08);
    assert_eq!(at_13(MobRole::Normal), 7_620.0);
    let uber_9 = seed(12, MobRole::Boss).with_kind(&kind);
    assert_eq!(uber_9.stats.stat(dark), 0.0);
    assert_eq!(uber_9.told, BTreeSet::from(TIER_TOLD));
}
use super::*;
use crate::test_rig::ground_speed;
use crate::walks::{WalkCells, flee_spot};

fn ai() -> &'static Ai {
    &Data::builtin().tuning().ai
}

const MOB: EntityId = EntityId(200_001);
const PLAYER: EntityId = EntityId(113_802);
const HEALTH: f64 = 1100.0;

/// Solid below `top`, and in `blocks`.
struct Ground {
    top: i32,
    blocks: Vec<[i32; 3]>,
}

impl Terrain for Ground {
    fn solid(&self, cell: [i32; 3]) -> bool {
        cell[1] < self.top || self.blocks.contains(&cell)
    }
}

/// The flat ground the mobs of these tests stand on, its top at y 85.
fn flat() -> Ground {
    Ground {
        top: 85,
        blocks: Vec::new(),
    }
}

/// A fae with the default body.
fn seed() -> MobSeed {
    MobSeed::new("fae", Data::builtin(), HEALTH)
}

/// A mob born its AI's `wake` before `start`: awake from `start` on.
fn brain(at: [f32; 3], start: Instant) -> Brain {
    Brain::new(MOB, at, 0.0, &seed(), start - ai().wake)
}

#[test]
fn the_mobs_after_one_player_get_places_of_their_own_around_it() {
    let radius = ai().surround_radius;
    let surround_offset = |index, count| surround_offset(index, count, radius);
    assert_eq!(surround_offset(0, 1), None, "alone: straight at it");
    assert_eq!(surround_offset(2, 2), None);
    let places: Vec<[f32; 2]> = (0..5).map(|i| surround_offset(i, 5).unwrap()).collect();
    assert!((places[0][0]).abs() < 1e-6 && (places[0][1] - radius).abs() < 1e-6);
    for (i, a) in places.iter().enumerate() {
        assert!((a[0].hypot(a[1]) - radius).abs() < 1e-5);
        for b in &places[i + 1..] {
            assert!((b[0] - a[0]).hypot(b[1] - a[1]) > 1.5, "{a:?} {b:?}");
        }
    }
    // A pair stands on either side.
    let pair = [
        surround_offset(0, 2).unwrap(),
        surround_offset(1, 2).unwrap(),
    ];
    assert!((pair[0][1] + pair[1][1]).abs() < 1e-5);
}

#[test]
fn a_mob_with_a_place_stops_there_facing_the_player() {
    let start = Instant::now();
    let player = [4.5, 85.0, 0.5];
    let mut brain = brain([0.5, 85.0, 0.5], start);
    brain.surround(surround_offset(1, 4, ai().surround_radius));
    let acts = run(&mut brain, start, 2.0, &[(PLAYER, player)]);
    let end = brain.position(start + TICK * 50);
    // Its place is +x of the player (the second of four), within reach.
    let place = [player[0] + ai().surround_radius, player[2]];
    assert!(
        (end[0] - place[0]).hypot(end[2] - place[1]) <= ai().place_reached + 0.3,
        "{end:?}"
    );
    assert!(!brain.moving());
    assert!(distance(end, player) <= Behaviour::DEFAULT.reach);
    assert!(acts.iter().any(|(_, act)| matches!(act, Act::Swing { .. })));
}

#[test]
fn mobs_stand_on_block_centres_facing_the_player() {
    let (position, home, yaw) = mob_place(Position::new(63.5, 85.0, 64.5), [3.0, 0.0, 0.0]);
    assert_eq!(position, [66.5, 85.0, 64.5]);
    assert_eq!(home, [66, 85, 64]);
    assert!((yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{yaw}");
    // A player a hair below a whole height, off centre and at negative coordinates.
    let (position, home, _) = mob_place(Position::new(-0.2, 40.9999, -7.9), [3.0, 0.0, -2.0]);
    assert_eq!(position, [2.5, 41.0, -9.5]);
    assert_eq!(home, [2, 41, -10]);
}

#[test]
fn a_newborn_mob_keeps_still_until_it_wakes() {
    let start = Instant::now();
    let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed(), start);
    let near = [(PLAYER, [2.5, 85.0, 0.5])];
    assert!(run(&mut brain, start, ai().wake.as_secs_f32() - 0.04, &near).is_empty());
    let acts = run(&mut brain, start + ai().wake - TICK, 0.08, &near);
    assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
}

fn run(
    brain: &mut Brain,
    from: Instant,
    seconds: f32,
    players: &[(EntityId, [f32; 3])],
) -> Vec<(Duration, Act)> {
    run_on(brain, from, seconds, players, &flat())
}

/// [`Brain::think`] at `now`, offered the nearest of `players` it looks for, as `Sim` offers the
/// first valid one, its back-off's next spot over `terrain`, as `Sim::route` finds it, and its
/// shot's gate open, as `Sim` finds it over open ground.
fn think(
    brain: &mut Brain,
    now: Instant,
    players: &[(EntityId, [f32; 3])],
    terrain: &impl Terrain,
) -> Vec<Act> {
    if let Some(radius) = brain.picks(now) {
        let pick = brain.candidates(now, radius, players).first().copied();
        brain.offer(now, pick);
    }
    if let Some(ask) = brain.flee_due() {
        let spot = flee_spot(
            &mut Cells(terrain),
            ask.from,
            ask.away,
            ask.radius,
            ask.first,
        );
        brain.fled(now, spot);
    }
    brain.sight(now, true);
    brain.think(now, players, terrain)
}

/// A test terrain's cells as a walk reads them: its solid ones walk-solid.
struct Cells<'t, T>(&'t T);

impl<T: Terrain> WalkCells for Cells<'_, T> {
    fn walk_solid(&mut self, at: [i32; 3]) -> Option<bool> {
        Some(self.0.solid(at))
    }

    fn refuses_walk(&mut self, _: [i32; 3]) -> bool {
        false
    }
}

/// [`run`] over `terrain`.
fn run_on(
    brain: &mut Brain,
    from: Instant,
    seconds: f32,
    players: &[(EntityId, [f32; 3])],
    terrain: &impl Terrain,
) -> Vec<(Duration, Act)> {
    let mut acts = Vec::new();
    let steps = (seconds / TICK.as_secs_f32()).round() as u32;
    for step in 1..=steps {
        let now = from + TICK * step;
        for act in think(brain, now, players, terrain) {
            acts.push((now - from, act));
        }
    }
    acts
}

/// `brain` set walking from where it stands at `now` along +x at the walking speed, as a
/// wander leg sets it off.
fn walk_east(brain: &mut Brain, now: Instant) {
    let here = brain.position(now);
    let mut acts = Vec::new();
    brain.head_for(
        now,
        here,
        [here[0] + 10.0, here[1], here[2]],
        ai().walk_speed,
        &mut acts,
    );
    brain.state = State::Walk;
    brain.next_think = now + Duration::from_secs(60);
}

fn velocities(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
    acts.iter()
        .filter_map(|(_, act)| match act {
            Act::Velocity { velocity } => Some(*velocity),
            _ => None,
        })
        .collect()
}

fn positions(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
    acts.iter()
        .filter_map(|(_, act)| match act {
            Act::Position { position, .. } => Some(*position),
            _ => None,
        })
        .collect()
}

/// Ground whose top is at y 85 west of x 3 and at y 80 from x 3 on.
struct Ledge;

impl Terrain for Ledge {
    fn solid(&self, [x, y, _]: [i32; 3]) -> bool {
        y < if x < 3 { 85 } else { 80 }
    }
}

#[test]
fn a_mob_walks_off_a_ledge_falls_by_its_gravity_and_lands() {
    let start = Instant::now();
    let mut brain = brain([1.5, 85.0, 0.5], start);
    walk_east(&mut brain, start);
    let acts = run_on(&mut brain, start, 3.0, &[], &Ledge);
    // Each tick of the fall tells the velocity, its vertical part one tick of gravity more,
    // and the landing tells vertical 0 and where it landed.
    let told = velocities(&acts);
    let tick = MOB_GRAVITY * TICK.as_secs_f32();
    assert!((told[0][1] - tick).abs() < 1e-4, "{told:?}");
    for pair in told.windows(2).take_while(|pair| pair[1][1] != 0.0) {
        assert!((pair[1][1] - pair[0][1] - tick).abs() < 1e-3, "{told:?}");
    }
    let landing = told.iter().position(|v| v[1] == 0.0).unwrap();
    assert!(
        landing >= 5,
        "a fall of 5 blocks takes 6 ticks or more: {told:?}"
    );
    assert!(told[..landing].iter().all(|v| v[0] == ai().walk_speed));
    // With the landing, in the same tick, where it landed.
    let lands_at = acts
        .iter()
        .find(|(_, act)| matches!(act, Act::Velocity { velocity } if velocity[1] == 0.0))
        .map(|(at, _)| *at)
        .unwrap();
    let landed: Vec<[f32; 3]> = acts
        .iter()
        .filter(|(at, _)| *at == lands_at)
        .filter_map(|(_, act)| match act {
            Act::Position { position, .. } => Some(*position),
            _ => None,
        })
        .collect();
    assert_eq!(landed.len(), 1, "{acts:?}");
    assert!((landed[0][1] - 80.0).abs() < 1e-4, "{landed:?}");
    // It walks on below, on the ground.
    let later = brain.position(start + Duration::from_millis(3500));
    assert!((later[1] - 80.0).abs() < 1e-4 && later[0] > landed[0][0]);
}

#[test]
fn a_mob_climbs_a_step_and_steps_down_one_telling_where_it_is() {
    let start = Instant::now();
    // A row of blocks one high at x 3 across the mob's way.
    let step = Ground {
        top: 85,
        blocks: (-2..=2).map(|z| [3, 85, z]).collect(),
    };
    let mut brain = brain([1.5, 85.0, 0.5], start);
    walk_east(&mut brain, start);
    let acts = run_on(&mut brain, start, 2.0, &[], &step);
    // No velocity changes on the way: up onto the row and down off it, each told at once.
    assert!(velocities(&acts).is_empty(), "{acts:?}");
    let heights: Vec<f32> = positions(&acts).iter().map(|at| at[1]).collect();
    assert_eq!(heights.len(), 2, "{acts:?}");
    assert!((heights[0] - 86.0).abs() < 1e-3 && (heights[1] - 85.0).abs() < 1e-3);
    assert!(brain.position(start + Duration::from_secs(2))[0] > 4.0);
}

#[test]
fn a_wall_stops_a_chaser_until_its_target_moves_aside() {
    let start = Instant::now();
    // A wall two high at x 3, too high to climb.
    let wall = Ground {
        top: 85,
        blocks: (-3..=3).flat_map(|z| [[3, 85, z], [3, 86, z]]).collect(),
    };
    let mut brain = brain([1.5, 85.0, 0.5], start);
    let behind = [(PLAYER, [6.5, 85.0, 0.5])];
    let acts = run_on(&mut brain, start, 1.0, &behind, &wall);
    // It runs at the player, the wall zeroes its x, and it does not run into it again.
    assert_eq!(moves(&acts).len(), 1, "{acts:?}");
    let told = velocities(&acts);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0][0], 0.0);
    assert!(!brain.moving());
    let at = brain.position(start + Duration::from_secs(1));
    assert!(at[0] < 2.76 && at[0] > 2.7, "{at:?}");
    // The player steps aside along the wall: the mob heads anew.
    let aside = [(PLAYER, [2.5, 85.0, 5.5])];
    let acts = run_on(
        &mut brain,
        start + Duration::from_secs(1),
        0.2,
        &aside,
        &wall,
    );
    assert_eq!(moves(&acts).len(), 1, "{acts:?}");
}

/// A firefly born its AI's `wake` before `start`.
fn shooter(at: [f32; 3], start: Instant) -> Brain {
    let seed = seed().with_attack(MobAttack::Ranged(firefly_attack()));
    Brain::new(MOB, at, 0.0, &seed, start - ai().wake)
}

#[test]
fn a_shooter_runs_into_range_and_shoots_on_its_period() {
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    // Aggro at 13 blocks, out of its range of 12: it runs at the player first.
    let player = [(PLAYER, [13.5, 85.0, 0.5])];
    let acts = run(&mut brain, start, 5.0, &player);
    let first_move = moves(&acts)[0];
    assert!(
        (first_move.1[0] - ai().chase_speed()).abs() < 1e-3,
        "{first_move:?}"
    );
    let at = |kind: fn(&Act) -> bool| -> Vec<f32> {
        acts.iter()
            .filter(|(_, act)| kind(act))
            .map(|(t, _)| t.as_secs_f32())
            .collect()
    };
    let swings = at(|act| matches!(act, Act::Swing { .. }));
    let shots = at(|act| matches!(act, Act::Shoot { .. }));
    // A shot every 2 s once in range, each bullet leaving 0.525 s after its shot.
    assert!(swings.len() >= 2, "{acts:?}");
    assert!((swings[1] - swings[0] - 2.0).abs() < 0.05, "{swings:?}");
    for (swing, shot) in swings.iter().zip(&shots) {
        assert!((shot - swing - 0.525).abs() < 0.05, "{swings:?} {shots:?}");
    }
    // The bullet flies at 45 blocks/s from the muzzle towards the player's middle.
    let (from, velocity) = acts
        .iter()
        .find_map(|(_, act)| match act {
            Act::Shoot { from, velocity, .. } => Some((*from, *velocity)),
            _ => None,
        })
        .unwrap();
    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!((speed - 45.0).abs() < 1e-3);
    assert!((from[1] - (85.0 + ai().muzzle_height)).abs() < 1e-3);
    assert!(velocity[0] > 0.0, "towards +x: {velocity:?}");
}

#[test]
fn a_shooter_in_range_never_runs_at_a_target_that_stands_still() {
    // Circling all the time would drift it out of its range and back in, again and again.
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    let player = [10.5, 85.0, 0.5];
    let mut acts = Vec::new();
    for step in 1..=1500u32 {
        let now = start + TICK * step;
        acts.extend(think(&mut brain, now, &[(PLAYER, player)], &flat()));
        // It keeps its distance, inside its range.
        let away = distance(brain.position(now), player);
        assert!((9.5..=10.5).contains(&away), "{away} at {step}");
    }
    let speeds: Vec<f32> = acts
        .iter()
        .filter_map(|act| match act {
            Act::Move { velocity, .. } => Some(ground_speed(*velocity)),
            _ => None,
        })
        .collect();
    // Never at the chase speed; both standing (stops, turns) and circling, at its walking
    // pace and, in a shot, at the shot's slower one.
    let walk = ai().chase_speed() * firefly_attack().walk_slow;
    assert!(
        speeds.iter().all(|speed| *speed <= walk + 1e-3),
        "{speeds:?}"
    );
    assert!(speeds.iter().any(|speed| (speed - walk).abs() < 1e-3));
    assert!(
        speeds
            .iter()
            .any(|speed| (speed - walk * firefly_attack().cast_slow).abs() < 1e-3)
    );
    assert!(speeds.contains(&0.0) || acts.iter().any(|act| matches!(act, Act::Turn { .. })));
    // And it shoots all the while, every 2 s.
    let shots = acts
        .iter()
        .filter(|act| matches!(act, Act::Swing { .. }))
        .count();
    assert!((29..=31).contains(&shots), "{shots}");
    // The client moves a mob along its facing: moving, it faces its
    // way, and it walks only once it told the players so (it ran at the aggro, the chase's
    // pace). It looks at its target all the while.
    let mut running = true;
    for act in &acts {
        match act {
            Act::Pace { slow, .. } => running = slow.is_none(),
            Act::Move {
                position,
                yaw,
                look,
                velocity,
            } => {
                let bearing = yaw_to(*position, player);
                assert!(angle_between(*look, bearing) < 1e-3, "{look} {position:?}");
                if ground_speed(*velocity) > 0.0 {
                    let heading = velocity[0].atan2(velocity[2]);
                    assert!(angle_between(*yaw, heading) < 1e-3, "{yaw} {velocity:?}");
                    assert!(!running, "walking while told it runs");
                }
            }
            _ => {}
        }
    }
    // It shoots on its way, as the official firefly did: it stops only to stand, a tactic it
    // picks at most every 6 s, never for a shot (stopping at each shot turns the client's model
    // sideways). So some bullets leave it on the move.
    let stops = acts
        .iter()
        .filter(|act| matches!(act, Act::Move { velocity, .. } if ground_speed(*velocity) == 0.0))
        .count();
    assert!(stops <= 11, "{stops} stops");
    let mut moving = false;
    let mut on_the_move = 0;
    for act in &acts {
        match act {
            Act::Move { velocity, .. } => moving = ground_speed(*velocity) > 0.0,
            Act::Shoot { .. } if moving => on_the_move += 1,
            _ => {}
        }
    }
    assert!(on_the_move > 0, "every bullet left a standing mob");
}

#[test]
fn each_shot_slows_a_shooter_for_a_while_and_its_slows_go_out_as_they_stand() {
    // The official firefly: from each shot (`UseItemInSlot`) its ability's slow, ×0.6, for
    // 0.85 s, beside its walking slow of ×0.4; it moved at 1.63 blocks/s in it, 2.72 out of it.
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    let acts = run(&mut brain, start, 30.0, &[(PLAYER, [10.5, 85.0, 0.5])]);
    let firefly = firefly_attack();
    let walk = ai().chase_speed() * firefly.walk_slow;
    // The two slows as the players were last told them (the 0x0E modifiers): the aggro takes
    // the walking one off, and each change says how the other one stands.
    let (mut walking, mut casting) = (true, false);
    let mut cast_from = None;
    let mut swings = 0;
    let mut casts = 0;
    for (at, act) in &acts {
        match act {
            Act::State(MobState::Chase { .. }) => walking = false,
            Act::State(MobState::GiveUp) => {
                assert!(!casting, "a give-up's slow beside a shot's");
                walking = true;
            }
            Act::Pace {
                slow,
                casting: told,
            } => {
                assert_eq!(*told, casting, "at {at:?}");
                assert!(slow.is_none_or(|slow| slow == firefly.walk_slow));
                walking = slow.is_some();
            }
            Act::Cast {
                slow,
                walking: told,
            } => {
                assert_eq!(*told, walking, "at {at:?}");
                match slow {
                    Some(slow) => {
                        assert_eq!(*slow, firefly.cast_slow);
                        assert!(!casting);
                        cast_from = Some(*at);
                        casts += 1;
                    }
                    None => {
                        let lasted = *at - cast_from.take().unwrap();
                        assert!(lasted >= firefly.cast && lasted < firefly.cast + TICK);
                    }
                }
                casting = slow.is_some();
            }
            Act::Swing { .. } => swings += 1,
            Act::Move { velocity, .. } => {
                // Moving, it goes at its pace, slowed in a shot.
                let speed = ground_speed(*velocity);
                let pace = if casting { firefly.cast_slow } else { 1.0 };
                if speed > 0.0 {
                    let expected = if walking { walk } else { ai().chase_speed() };
                    assert!((speed - expected * pace).abs() < 1e-3, "{speed} at {at:?}");
                }
            }
            _ => {}
        }
    }
    assert!(swings >= 14, "{swings}");
    assert_eq!(casts, swings);
    // A give-up in a shot ends the shot's slow first.
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    let fight = run(&mut brain, start, 0.2, &[(PLAYER, [10.5, 85.0, 0.5])]);
    assert!(
        fight
            .iter()
            .any(|(_, act)| matches!(act, Act::Cast { slow: Some(_), .. }))
    );
    let later = start + Duration::from_millis(200) + TICK;
    let gone = brain.think(later, &[], &flat());
    let cast_off = gone
        .iter()
        .position(|act| matches!(act, Act::Cast { slow: None, .. }));
    let give_up = gone
        .iter()
        .position(|act| matches!(act, Act::State(MobState::GiveUp)));
    assert!(cast_off.unwrap() < give_up.unwrap(), "{gone:?}");
}

#[test]
fn a_shooter_keeps_its_course_a_moment_after_its_chase_begins() {
    // The client turns a shooter's model and upper body to its target only at a locomotion
    // change it receives once its `shootattack` state is on; a move in its aggro's frame flies it
    // sideways until the next change. So its first move waits `engage`, in range or out of it,
    // aggro or provoked.
    for player in [[10.5, 85.0, 0.5], [13.0, 85.0, 0.5]] {
        let start = Instant::now();
        let mut brain = shooter([0.5, 85.0, 0.5], start);
        let acts = run(&mut brain, start, 3.0, &[(PLAYER, player)]);
        let chase = acts
            .iter()
            .find(|(_, act)| matches!(act, Act::State(MobState::Chase { .. })))
            .map(|(at, _)| *at)
            .unwrap();
        let first = acts
            .iter()
            .find(|(_, act)| matches!(act, Act::Move { .. } | Act::Turn { .. }))
            .map(|(at, _)| *at)
            .unwrap();
        assert!(
            first >= chase + ai().engage,
            "{player:?}: {chase:?} then {first:?}"
        );
        assert!(
            first < chase + ai().engage + TICK * 2,
            "{player:?}: {first:?}"
        );
    }
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    let hit = start + Duration::from_millis(400);
    assert!(brain.provoke(PLAYER, hit));
    let mut now = hit;
    let mut first = None;
    while first.is_none() {
        now += TICK;
        let acts = think(&mut brain, now, &[(PLAYER, [10.5, 85.0, 0.5])], &flat());
        if acts
            .iter()
            .any(|act| matches!(act, Act::Move { .. } | Act::Turn { .. }))
        {
            first = Some(now);
        }
    }
    assert!(first.unwrap() >= hit + ai().engage);
}

#[test]
fn a_shooter_runs_into_range_facing_its_target_then_walks() {
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    // Out of range, then in: it runs at the player, then, circling or backing away, it is
    // told to walk before it walks.
    let acts = run(&mut brain, start, 6.0, &[(PLAYER, [13.5, 85.0, 0.5])]);
    let first = acts
        .iter()
        .find_map(|(_, act)| match act {
            Act::Move { yaw, velocity, .. } => Some((*yaw, *velocity)),
            _ => None,
        })
        .unwrap();
    assert!(
        (first.0 - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
        "faces +x: {first:?}"
    );
    assert!((ground_speed(first.1) - ai().chase_speed()).abs() < 1e-3);
    let walk = ai().chase_speed() * firefly_attack().walk_slow;
    let mut running = true;
    for (_, act) in &acts {
        match act {
            Act::Pace { slow, .. } => running = slow.is_none(),
            Act::Move { velocity, .. } => {
                let speed = ground_speed(*velocity);
                if speed > walk + 1e-3 {
                    assert!(running, "running while told it walks");
                } else if speed > 0.0 {
                    assert!(!running, "walking while told it runs");
                }
            }
            _ => {}
        }
    }
}

#[test]
fn a_near_target_is_backed_away_from_now_and_then() {
    let start = Instant::now();
    let player = [5.5, 85.0, 0.5];
    let mut backed = 0;
    let mut other = 0;
    // Many fireflies, each its own way: a pick with the target nearer than 8 backs away one
    // time in five (FACT, shooterBasic field 3); the others stand or circle.
    for n in 0..200 {
        let seed = seed().with_attack(MobAttack::Ranged(firefly_attack()));
        let mut brain = Brain::new(EntityId(MOB.0 + n), [0.5, 85.0, 0.5], 0.0, &seed, start);
        let acts = run(&mut brain, start + ai().wake, 1.0, &[(PLAYER, player)]);
        // Its first move, which it makes looking at the player: backing away, told its walking
        // slow negated, it heads for a spot on the half turn away from the player.
        let mut backs = false;
        let first = acts.iter().find_map(|(_, act)| match act {
            Act::Pace { slow, .. } => {
                backs = slow.is_some_and(|slow| slow < 0.0);
                None
            }
            Act::Move {
                yaw,
                look,
                velocity,
                ..
            } if ground_speed(*velocity) > 0.0 => Some((*yaw, *look, *velocity)),
            _ => None,
        });
        match first {
            Some((yaw, look, velocity)) if backs => {
                let towards = std::f32::consts::FRAC_PI_2;
                assert!(angle_between(look, towards) < 1e-3, "looks at the player");
                assert!(angle_between(yaw, towards) >= std::f32::consts::FRAC_PI_2 - 0.2);
                assert!(velocity[0] <= 0.1, "away: {velocity:?}");
                backed += 1;
            }
            _ => other += 1,
        }
    }
    // One in five of the 200 picks, give or take.
    assert!(
        (20..=60).contains(&backed),
        "backed {backed}, other {other}"
    );
}

#[test]
fn a_backing_firefly_faces_its_target_while_it_shoots() {
    // A firefly sure to back off (shooterBasic f3 at 1) from a player 4 blocks away: it heads
    // away facing its way, told at locomotion 6 (it looks behind it), so the client turns its
    // model round to the player (FACT `FUN_140778750`), and its walking slow is told negated, as
    // the official server's ×−0.4 (FACT `FUN_14077af10` mode 4; OBSERVED aw).
    let start = Instant::now();
    let ranged = Ranged {
        back_away: 1.0,
        ..firefly_attack()
    };
    let seed = seed().with_attack(MobAttack::Ranged(ranged.clone()));
    let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed, start - ai().wake);
    let player = [4.5, 85.0, 0.5];
    let acts = run(&mut brain, start, 3.0, &[(PLAYER, player)]);
    let (mut told, mut slow, mut shots) = (None, None, 0);
    for (_, act) in &acts {
        match act {
            Act::Move {
                position,
                yaw,
                look,
                velocity,
            } if ground_speed(*velocity) > 0.0 => told = Some((*position, *yaw, *look, *velocity)),
            Act::Pace { slow: walking, .. } => slow = *walking,
            // Its shots once it moves (its first may come as its course holds still).
            Act::Swing { .. } if told.is_some() => {
                let (at, yaw, look, velocity) = told.unwrap();
                let bearing = (player[0] - at[0]).atan2(player[2] - at[2]);
                // It heads for a spot on the half turn away from the player, looking at it.
                assert!(angle_between(yaw, bearing) >= std::f32::consts::FRAC_PI_2 - 0.2);
                assert!(angle_between(look, bearing) < 0.05);
                assert!(velocity[0] <= 0.1, "away from the player: {velocity:?}");
                assert_eq!(slow, Some(-ranged.walk_slow));
                shots += 1;
            }
            _ => {}
        }
    }
    assert!(shots >= 1, "{acts:?}");
}

/// A mob that backs off with a wall at its back heads for a spot it can walk to, along the
/// wall, and never into it (FACT `FUN_14080a4e0`: a straight cell walk to each spot it tries).
#[test]
fn a_backing_mob_against_a_wall_walks_along_it_not_into_it() {
    let start = Instant::now();
    let ranged = Ranged {
        back_away: 1.0,
        ..firefly_attack()
    };
    let seed = seed().with_attack(MobAttack::Ranged(ranged));
    let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed, start - ai().wake);
    let wall = (-12..=12).flat_map(|z| (85..=87).map(move |y| [-1, y, z]));
    let ground = Ground {
        top: 85,
        blocks: wall.collect(),
    };
    let player = [4.5, 85.0, 0.5];
    let mut moved = 0;
    for step in 1..=75 {
        let now = start + TICK * step;
        for act in think(&mut brain, now, &[(PLAYER, player)], &ground) {
            if let Act::Move { velocity, .. } = act {
                assert!(velocity[0] > -0.1, "into the wall: {velocity:?}");
                moved += usize::from(ground_speed(velocity) > 0.0);
            }
        }
        assert!(brain.held.is_none(), "held at {:?}", brain.position(now));
    }
    assert!(moved > 0, "it backed off");
}

/// A thrower's back-off lasts 2 s at most while its target stays near,
/// then it picks again (FACT `FUN_14061b180`).
#[test]
fn a_throwers_back_off_ends_after_two_seconds_and_it_picks_again() {
    let (start, two) = (Instant::now(), Duration::from_secs(2));
    let mut brain = brain([0.5, 85.0, 0.5], start);
    brain.near = 12.0;
    // Sure to back off at its pick, then sure not to.
    assert!(brain.throw_pick(start, 8.0, 1.0));
    assert!(brain.throw_pick(start + two - TICK, 8.0, 0.0));
    assert!(!brain.throw_pick(start + two, 8.0, 0.0));
}

#[test]
fn a_birth_stands_on_the_ground_under_its_spot() {
    let ground = flat();
    // In the air: set down on the ground.
    assert_eq!(
        settle([0.5, 90.0, 0.5], MOB_BOUNDS, ai(), &ground),
        [0.5, 85.0, 0.5]
    );
    // In the ground: lifted out of it.
    assert_eq!(
        settle([0.5, 83.0, 0.5], MOB_BOUNDS, ai(), &ground),
        [0.5, 85.0, 0.5]
    );
    // On it: where it is.
    assert_eq!(
        settle([0.5, 85.0, 0.5], MOB_BOUNDS, ai(), &ground),
        [0.5, 85.0, 0.5]
    );
    // Deep in it: lifted out onto it all the same; too deep for any lift, where it was put.
    assert_eq!(
        settle([0.5, 30.0, 0.5], MOB_BOUNDS, ai(), &ground),
        [0.5, 85.0, 0.5]
    );
    assert_eq!(
        settle([0.5, 10.0, 0.5], MOB_BOUNDS, ai(), &ground),
        [0.5, 10.0, 0.5]
    );
    let void = Ground {
        top: 0,
        blocks: Vec::new(),
    };
    assert_eq!(
        settle([0.5, 90.0, 0.5], MOB_BOUNDS, ai(), &void),
        [0.5, 90.0, 0.5]
    );
    // A prefab's body replaces the defaults; a nonsense one does not.
    let body = seed().with_body([1.0, 2.0, 1.0], -20.0);
    assert_eq!((body.bounds, body.gravity), ([1.0, 2.0, 1.0], -20.0));
    let kept = seed().with_body([0.0, 2.0, 1.0], 5.0);
    assert_eq!((kept.bounds, kept.gravity), (MOB_BOUNDS, MOB_GRAVITY));
}

fn moves(acts: &[(Duration, Act)]) -> Vec<([f32; 3], [f32; 3])> {
    acts.iter()
        .filter_map(|(_, act)| match act {
            Act::Move {
                position, velocity, ..
            } => Some((*position, *velocity)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_idle_mob_wanders_about_its_home_at_the_walking_speed() {
    let start = Instant::now();
    let home = [10.5, 85.0, 20.5];
    let mut brain = brain(home, start);
    let acts = run(&mut brain, start, 300.0, &[]);
    let moves = moves(&acts);
    assert!(moves.len() >= 20, "{} moves in five minutes", moves.len());
    // No tether (OBSERVED): its legs keep no bound about its home.
    assert!(ai().wander_tether.is_infinite());
    for (position, velocity) in &moves {
        assert_eq!(position[1], home[1]);
        if *velocity != [0.0; 3] {
            assert!((velocity[0].hypot(velocity[2]) - ai().walk_speed).abs() < 1e-3);
            assert_eq!(velocity[1], 0.0);
        }
    }
    // Walks get positions on the way, and some thinks only turn the mob.
    assert!(
        acts.iter()
            .any(|(_, act)| matches!(act, Act::Position { .. }))
    );
    assert!(acts.iter().any(|(_, act)| matches!(act, Act::Turn { .. })));
    assert!(
        !acts
            .iter()
            .any(|(_, act)| matches!(act, Act::Swing { .. } | Act::State(_)))
    );
}

#[test]
fn a_near_player_is_chased_swung_at_and_hit() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    let player = [8.5, 86.0, 0.5];
    let acts = run(&mut brain, start, 6.0, &[(PLAYER, player)]);
    assert_eq!(acts[0].1, Act::State(MobState::Chase { target: PLAYER }));
    let Act::Move { yaw, velocity, .. } = &acts[1].1 else {
        panic!("the chase starts with a move: {:?}", acts[1]);
    };
    assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "faces +x");
    assert!((velocity[0] - ai().chase_speed()).abs() < 1e-3);
    let swings: Vec<Duration> = acts
        .iter()
        .filter(|(_, act)| {
            *act == Act::Swing {
                target: PLAYER,
                slot: 0,
            }
        })
        .map(|(at, _)| *at)
        .collect();
    let hits: Vec<Duration> = acts
        .iter()
        .filter(|(_, act)| {
            *act == Act::Hit {
                target: PLAYER,
                power: 1.0,
            }
        })
        .map(|(at, _)| *at)
        .collect();
    assert!(swings.len() >= 3, "{swings:?}");
    for pair in swings.windows(2) {
        assert!(pair[1] - pair[0] >= ai().attack_period);
    }
    for (swing, hit) in swings.iter().zip(&hits) {
        assert!(*hit - *swing >= HIT_DELAY && *hit - *swing < HIT_DELAY + TICK * 2);
    }
    // A mob that keeps swinging keeps fighting past the give-up time.
    assert_eq!(brain.target(), Some(PLAYER));
    let here = brain.position(start + Duration::from_secs(6));
    assert!(distance(here, player) <= ai().close_in);
    assert!(!brain.moving());
}

/// A boss with the Death Knight's sequences' shape: its basic attack (5), a strong move and a
/// thrown one (1 each).
fn boss(at: [f32; 3], start: Instant) -> Brain {
    let mv = |slot, weight, reach, area, delay, thrown, power| BossMove {
        slot,
        weight,
        reach,
        area,
        delay: Duration::from_millis(delay),
        thrown,
        power,
        lasts: Duration::ZERO,
        cooldown: Duration::ZERO,
        engine: false,
        aimless: false,
    };
    let kind = MobKind {
        attack: MobAttack::Melee,
        bounds: MOB_BOUNDS,
        gravity: MOB_GRAVITY,
        reach: Behaviour::DEFAULT.reach,
        prefab: Arc::default(),
        body: None,
        hit: None,
        plan: None,
        zone_plan: None,
        walks: true,
        stance: Stance::Walks,
        moves: vec![
            mv(0, 5, 2.0, 3.0, 320, false, 1.0),
            mv(1, 1, 3.5, 4.5, 900, false, 2.0),
            mv(2, 1, 14.0, 3.0, 1200, true, 1.5),
        ],
    };
    let mut seed = MobSeed::new("boss", Data::builtin(), HEALTH * 12.0).with_kind(&kind);
    seed.boss = true;
    Brain::new(MOB, at, 0.0, &seed, start - ai().wake)
}

/// When a Titan of a 2 s action draws in its first `seconds`, its one sequence a use that lasts
/// `lasts`, with a player beside it from its first tick on.
fn titan_draws(lasts: Duration, seconds: f32) -> Vec<Duration> {
    let start = Instant::now();
    let mv = BossMove {
        slot: 0,
        weight: 1,
        reach: 100.0,
        area: 0.0,
        delay: Duration::from_secs(600),
        thrown: false,
        power: 0.0,
        lasts,
        cooldown: Duration::ZERO,
        engine: false,
        aimless: false,
    };
    let plan = BossPlan {
        sequences: vec![BossSequence {
            weight: 1,
            condition: None,
            gate: None,
            first: None,
            moves: vec![mv],
        }],
        action: 2.0,
        search: 20.0,
        retarget: Duration::from_secs(600),
        near: 0.0,
        back: 0.0,
        hold: 4.0,
        stays: true,
        throws: None,
        shoots: None,
        returns: false,
        from_end: false,
        roster: false,
        phases: None,
        wander: Some(Wander {
            sight: 10.0,
            pace: 0.3,
        }),
    };
    let kind = MobKind {
        attack: MobAttack::Melee,
        bounds: MOB_BOUNDS,
        gravity: MOB_GRAVITY,
        reach: Behaviour::DEFAULT.reach,
        moves: Vec::new(),
        plan: Some(Arc::new(plan)),
        zone_plan: None,
        prefab: Arc::default(),
        body: None,
        hit: None,
        walks: true,
        stance: Stance::Walks,
    };
    let mut seed = MobSeed::new("titan", Data::builtin(), HEALTH).with_kind(&kind);
    let mut stats: [f32; crate::stats::STAT_COUNT] = std::array::from_fn(|s| seed.stats.stat(s));
    stats[ACTION_TIME_MOD] = 1.0;
    seed.stats = CombatStats::from_values(stats);
    let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed, start - ai().wake);
    brain.hold(vec![true]);
    let acts = run(&mut brain, start, seconds, &[(PLAYER, [2.5, 85.0, 0.5])]);
    let drawn = acts
        .iter()
        .filter(|(_, act)| matches!(act, Act::Swing { .. }));
    drawn.map(|(at, _)| *at).collect()
}

#[test]
fn a_titans_draw_timer_runs_on_through_its_uses() {
    // A use of 5.4 s outlasts two periods: the timer came due at 2 and 4 with it running, and the
    // draw waits for the third, 6 s after the last (OBSERVED 103-463 capture).
    let long = titan_draws(Duration::from_millis(5_400), 13.0);
    let gaps: Vec<Duration> = long.windows(2).map(|two| two[1] - two[0]).collect();
    assert_eq!(gaps, [Duration::from_secs(6); 2], "{long:?}");
    // One of 1.3 s ends within its period: the next draw comes at 2 s.
    let short = titan_draws(Duration::from_millis(1_300), 7.0);
    let gaps: Vec<Duration> = short.windows(2).map(|two| two[1] - two[0]).collect();
    assert_eq!(gaps, [Duration::from_secs(2); 3], "{short:?}");
}

#[test]
fn a_boss_makes_its_moves_by_their_weights_and_reach() {
    let start = Instant::now();
    // Close by: every move reaches; the basic attack is drawn most, each move lands with its
    // power after its delay, but the thrown one, which fires its projectile then, and the boss
    // stands while it makes them.
    let mut brain = boss([0.5, 85.0, 0.5], start);
    let near = [1.5, 85.0, 0.5];
    let acts = run(&mut brain, start, 120.0, &[(PLAYER, near)]);
    let mut count = [0usize; 3];
    for (_, act) in &acts {
        if let Act::Swing { target, slot } = act {
            assert_eq!(*target, PLAYER);
            count[usize::from(*slot)] += 1;
        }
    }
    assert!(count[0] > count[1] + count[2], "{count:?}");
    assert!(count[1] > 0 && count[2] > 0, "{count:?}");
    let powers: Vec<f32> = acts
        .iter()
        .filter_map(|(_, act)| match act {
            Act::Hit { power, .. } => Some(*power),
            _ => None,
        })
        .collect();
    assert!(powers.contains(&1.0) && powers.contains(&2.0) && !powers.contains(&1.5));
    assert!(acts.iter().any(|(_, act)| *act == Act::Fire { slot: 2 }));
    // From afar only the thrown move reaches; it fires its projectile at its delay, landing no
    // hit itself.
    let mut brain = boss([0.5, 85.0, 0.5], start);
    let far = [10.5, 85.0, 0.5];
    let acts = run(&mut brain, start, 0.2, &[(PLAYER, far)]);
    assert!(acts.iter().any(|(_, act)| *act
        == Act::Swing {
            target: PLAYER,
            slot: 2
        }));
    let later = run(
        &mut brain,
        start + Duration::from_millis(200),
        1.5,
        &[(PLAYER, far)],
    );
    assert!(later.iter().any(|(_, act)| *act == Act::Fire { slot: 2 }));
    assert!(!later.iter().any(|(_, act)| matches!(act, Act::Hit { .. })));
}

#[test]
fn a_boss_neither_wanders_nor_walks_home() {
    let start = Instant::now();
    let mut brain = boss([0.5, 85.0, 0.5], start);
    let idle = run(&mut brain, start, 20.0, &[]);
    assert!(
        !idle.iter().any(|(_, act)| matches!(act, Act::Move { .. })),
        "{idle:?}"
    );
    // A player out of every reach on a ledge: it gives up and stays where it stands.
    let ledge = [20.0, 95.0, 0.5];
    let acts = run(
        &mut brain,
        start + Duration::from_secs(20),
        30.0,
        &[(PLAYER, ledge)],
    );
    assert!(
        !acts
            .iter()
            .any(|(_, act)| *act == Act::State(MobState::GiveUp))
    );
    if acts
        .iter()
        .any(|(_, act)| *act == Act::State(MobState::Idle))
    {
        let here = brain.position(start + Duration::from_secs(50));
        let after = run(&mut brain, start + Duration::from_secs(50), 10.0, &[]);
        assert!(!after.iter().any(|(_, act)| matches!(act, Act::Move { .. })));
        assert_eq!(brain.position(start + Duration::from_secs(60)), here);
    }
}

#[test]
fn a_dodged_swing_does_not_hit() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    let near = [1.5, 85.0, 0.5];
    let acts = run(&mut brain, start, 0.08, &[(PLAYER, near)]);
    assert!(acts.iter().any(|(_, act)| *act
        == Act::Swing {
            target: PLAYER,
            slot: 0
        }));
    // The player steps away before the swing lands.
    let far = [5.5, 85.0, 0.5];
    let acts = run(&mut brain, start + TICK * 2, 0.4, &[(PLAYER, far)]);
    assert!(!acts.iter().any(|(_, act)| matches!(act, Act::Hit { .. })));
}

#[test]
fn an_unreached_player_is_given_up_after_five_seconds_and_the_mob_walks_home() {
    let start = Instant::now();
    let home = [0.5, 85.0, 0.5];
    let mut brain = brain(home, start);
    let mut now = start;
    // The player stands on a ledge out of the mob's reach: it runs below and waits.
    let player = [6.0, 90.0, 0.5];
    let mut acts = Vec::new();
    while brain.target().is_some() || now == start {
        now += TICK;
        acts.extend(think(&mut brain, now, &[(PLAYER, player)], &flat()));
        assert!(now - start < Duration::from_secs(7));
    }
    let gave_up = now - start;
    assert!(
        gave_up >= ai().give_up && gave_up < ai().give_up + TICK * 3,
        "{gave_up:?}"
    );
    assert!(!acts.iter().any(|act| matches!(act, Act::Swing { .. })));
    assert!(acts.contains(&Act::State(MobState::GiveUp)));
    // Home it goes at the walking speed, ignoring a player right beside it, and stands there.
    let beside = brain.position(now);
    let way = run(&mut brain, now, 1.0, &[(PLAYER, beside)]);
    assert!(
        !way.iter()
            .any(|(_, act)| matches!(act, Act::Swing { .. } | Act::State(MobState::Chase { .. })))
    );
    let back = run(&mut brain, now + Duration::from_secs(1), 25.0, &[]);
    let moves = moves(&back);
    let stop = moves.iter().find(|(_, velocity)| *velocity == [0.0; 3]);
    assert_eq!(stop, Some(&(home, [0.0; 3])));
    // There it heals (`Sim::tick_mobs` idles it once whole).
    assert!(back.iter().any(|(_, act)| *act == Act::Home));
    assert!(!back.iter().any(|(_, act)| matches!(act, Act::Swing { .. })));
}

#[test]
fn a_hit_provokes_a_mob_and_a_dead_one_thinks_no_more() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    let far = [20.5, 85.0, 0.5];
    assert!(run(&mut brain, start, 1.0, &[(PLAYER, far)]).is_empty());
    let now = start + Duration::from_secs(1);
    assert!(brain.provoke(PLAYER, now));
    assert_eq!(brain.target(), Some(PLAYER));
    let acts = think(&mut brain, now + TICK, &[(PLAYER, far)], &flat());
    assert!(matches!(acts[..], [Act::Move { .. }]), "{acts:?}");
    assert!(!brain.provoke(PLAYER, now + TICK));
    brain.die(now + TICK * 2);
    assert!(brain.dead() && !brain.moving());
    assert!(think(&mut brain, now + TICK * 3, &[(PLAYER, far)], &flat()).is_empty());
}

#[test]
fn a_late_tick_does_not_let_a_returning_mob_walk_past_home() {
    let start = Instant::now();
    let home = [0.5, 85.0, 0.5];
    let mut brain = brain(home, start);
    // It runs at a player for 0.3 s (2 blocks), the player goes, and it walks back...
    think(
        &mut brain,
        start + TICK,
        &[(PLAYER, [8.5, 85.0, 0.5])],
        &flat(),
    );
    let gone = start + TICK + Duration::from_millis(300);
    let acts = brain.think(gone, &[], &flat());
    assert!(acts.contains(&Act::State(MobState::GiveUp)), "{acts:?}");
    // ...and the host's thread stalls past the moment it gets home.
    let late = gone + Duration::from_secs(3);
    let acts = brain.think(late, &[], &flat());
    assert!(acts.contains(&Act::Home), "{acts:?}");
    assert_eq!(brain.position(late), home);
    assert!(!brain.moving());
}

#[test]
fn mobs_wander_their_own_ways() {
    let start = Instant::now();
    let first = |entity: EntityId| {
        let mut brain = Brain::new(entity, [0.5, 85.0, 0.5], 0.0, &seed(), start);
        run(&mut brain, start, 30.0, &[])
            .into_iter()
            .find_map(|(at, act)| matches!(act, Act::Move { .. }).then_some((at, act)))
    };
    assert_ne!(first(MOB), first(EntityId(MOB.0 + 2)));
    assert_eq!(first(MOB), first(MOB));
}

// Stuns and roots

/// The times of `brain`'s swings and hits on `PLAYER` in `acts`.
fn swings_and_hits(acts: &[(Duration, Act)]) -> (Vec<Duration>, Vec<Duration>) {
    let at = |wanted: &Act| {
        acts.iter()
            .filter(|(_, act)| act == wanted)
            .map(|(at, _)| *at)
            .collect::<Vec<_>>()
    };
    (
        at(&Act::Swing {
            target: PLAYER,
            slot: 0,
        }),
        at(&Act::Hit {
            target: PLAYER,
            power: 1.0,
        }),
    )
}

/// `at` rounded up to a whole tick, when a think first sees it.
fn on_tick(at: Duration) -> Duration {
    let tick = TICK.as_millis();
    Duration::from_millis(u64::try_from(at.as_millis().div_ceil(tick) * tick).unwrap())
}

/// The velocities `acts` set off with.
fn courses(acts: &[(Duration, Act)]) -> Vec<[f32; 3]> {
    acts.iter()
        .filter_map(|(_, act)| match act {
            Act::Move { velocity, .. } => Some(*velocity),
            _ => None,
        })
        .collect()
}

#[test]
fn a_stun_holds_a_mobs_next_swing_and_the_swing_on_its_way_so_they_resume_where_they_stood() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    // A player within reach: the mob swings at its first think.
    let near = [(PLAYER, [1.5, 85.0, 0.5])];
    let (swings, hits) = swings_and_hits(&run(&mut brain, start, 0.12, &near));
    assert_eq!(swings, [TICK]);
    assert!(hits.is_empty());
    // Stunned 0.12 s after the swing, 0.2 s before its hit would land, for 2 s.
    let stunned = start + Duration::from_millis(160);
    brain.stun(stunned);
    assert!(brain.stunned());
    let during = run(&mut brain, stunned, 2.0, &near);
    assert!(during.is_empty(), "{during:?}");
    brain.release_stun();
    // Its first think after the stun takes its mind up 2.04 s after it stood: the hit lands
    // 0.2 s later, and the next swing comes the rest of its period later.
    let after = start + Duration::from_millis(2_160);
    let acts = run(&mut brain, after, 3.0, &near);
    let (swings, hits) = swings_and_hits(&acts);
    let resumed = Duration::from_millis(2_040);
    let hit = TICK + HIT_DELAY + resumed;
    let swing = TICK + ai().attack_period + resumed;
    assert_eq!(
        hits.first().map(|at| after - start + *at),
        Some(on_tick(hit)),
        "{acts:?}"
    );
    assert_eq!(
        swings.first().map(|at| after - start + *at),
        Some(on_tick(swing)),
        "{acts:?}"
    );
}

#[test]
fn a_stun_holds_a_shooters_bullet_and_its_shots_slow_so_they_resume_where_they_stood() {
    let start = Instant::now();
    let mut brain = shooter([0.5, 85.0, 0.5], start);
    let player = [(PLAYER, [10.5, 85.0, 0.5])];
    // It shoots at the player in its range: the shot, its slow on, its bullet on its way.
    let mut shot = None;
    for step in 1..=125u32 {
        let now = start + TICK * step;
        if think(&mut brain, now, &player, &flat())
            .iter()
            .any(|act| matches!(act, Act::Swing { .. }))
        {
            shot = Some(TICK * step);
            break;
        }
    }
    let shot = shot.expect("a shot within 5 s");
    // Stunned 0.2 s into its wind-up of 0.525 s, for 1.6 s.
    let before = run(&mut brain, start + shot, 0.2, &player);
    assert!(
        !before
            .iter()
            .any(|(_, act)| matches!(act, Act::Shoot { .. })),
        "{before:?}"
    );
    let stunned = start + shot + Duration::from_millis(200);
    brain.stun(stunned);
    let during = run(&mut brain, stunned, 1.6, &player);
    assert!(
        !during.iter().any(|(_, act)| matches!(
            act,
            Act::Shoot { .. } | Act::Swing { .. } | Act::Cast { .. } | Act::Turn { .. }
        )),
        "{during:?}"
    );
    brain.release_stun();
    // Its first think after the stun takes its mind up 1.64 s after it stood: the bullet leaves
    // 0.525 s after its shot and the shot's slow goes 0.85 s after it, each that much later.
    let from = stunned + Duration::from_millis(1_600);
    let after = run(&mut brain, from, 1.5, &player);
    let first = |wanted: fn(&Act) -> bool| {
        after
            .iter()
            .find(|(_, act)| wanted(act))
            .map(|(at, _)| from - start + *at)
    };
    let paused = Duration::from_millis(1_640);
    let ranged = firefly_attack();
    assert_eq!(
        first(|act| matches!(act, Act::Shoot { .. })),
        Some(on_tick(shot + ranged.wind_up + paused)),
        "{after:?}"
    );
    assert_eq!(
        first(|act| matches!(act, Act::Cast { slow: None, .. })),
        Some(on_tick(shot + ranged.cast + paused)),
        "{after:?}"
    );
    // No new shot before its period, moved on as well, is over.
    assert!(
        !after
            .iter()
            .any(|(_, act)| matches!(act, Act::Swing { .. })),
        "{after:?}"
    );
}

#[test]
fn a_stunned_mob_stops_whatever_its_mods_and_takes_its_course_up_again_after() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    // Chasing a far player along +x.
    let far = [(PLAYER, [12.5, 85.0, 0.5])];
    run(&mut brain, start, 0.08, &far);
    assert!(brain.moving());
    let stunned = start + Duration::from_millis(80);
    brain.stun(stunned);
    let during = run(&mut brain, stunned, 1.0, &far);
    // One stop where it stands, and nothing more.
    assert_eq!(courses(&during), [[0.0; 3]], "{during:?}");
    let here = brain.position(stunned + Duration::from_millis(40));
    assert_eq!(brain.position(stunned + Duration::from_secs(1)), here);
    brain.release_stun();
    let after = run(&mut brain, stunned + Duration::from_secs(1), 0.04, &far);
    let [velocity] = courses(&after)[..] else {
        panic!("{after:?}");
    };
    assert!(
        (velocity[0] - ai().chase_speed()).abs() < 1e-3,
        "{velocity:?}"
    );
}

#[test]
fn a_rooted_mob_stops_once_heads_nowhere_and_walks_the_course_it_meant_after() {
    let start = Instant::now();
    let mut brain = brain([0.5, 85.0, 0.5], start);
    let mut far = [(PLAYER, [12.5, 85.0, 0.5])];
    run(&mut brain, start, 0.08, &far);
    brain.set_speed_factor(0.0);
    // Its target steps aside while it is rooted: it neither moves nor heads anew.
    far[0].1 = [12.5, 85.0, 6.5];
    let during = run(&mut brain, start + Duration::from_millis(80), 1.0, &far);
    assert_eq!(courses(&during), [[0.0; 3]], "{during:?}");
    assert!(!brain.moving());
    brain.set_speed_factor(1.0);
    let after = run(&mut brain, start + Duration::from_millis(1_080), 0.04, &far);
    let velocity = courses(&after)[0];
    assert!(
        (velocity[0].hypot(velocity[2]) - ai().chase_speed()).abs() < 1e-3,
        "{after:?}"
    );
}

/// With tuning.yaml's `ai.transform_on_steer` off, a chasing mob's steers leave its transform to
/// its own timer, which goes on every `transform_period` through them (OBSERVED, the official
/// chases' 1.05 s); with it on, each steer restarts the timer, as each carried a transform.
#[test]
fn a_chasers_transform_keeps_its_period_through_its_steers() {
    let period = ai().transform_period.as_secs_f32();
    let chase = |transform_on_steer: bool| {
        let start = Instant::now();
        let mut seed = seed();
        seed.ai.transform_on_steer = transform_on_steer;
        let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed, start - ai().wake);
        // The player circles the mob's home 9 blocks out, so that the chase steers all along.
        let (mut steers, mut positions) = (0, Vec::new());
        for step in 1..=100u32 {
            let now = start + TICK * step;
            let turn = step as f32 * 0.05;
            let player = [0.5 + 9.0 * turn.cos(), 85.0, 0.5 + 9.0 * turn.sin()];
            let moving = brain.moving();
            for act in think(&mut brain, now, &[(PLAYER, player)], &flat()) {
                match act {
                    Act::Move { velocity, .. } if moving && ground_speed(velocity) > 0.0 => {
                        steers += 1;
                    }
                    Act::Position { .. } => positions.push((now - start).as_secs_f32()),
                    _ => {}
                }
            }
        }
        (steers, positions)
    };
    let (steers, positions) = chase(false);
    assert!(steers >= 10, "{steers} steers");
    assert!(positions.len() >= 2, "{positions:?}");
    for pair in positions.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(gap >= period - 1e-3 && gap <= period + 0.1, "{positions:?}");
    }
    let (steers, positions) = chase(true);
    assert!(steers >= 10, "{steers} steers");
    assert!(positions.len() < 2, "{positions:?}");
}

#[test]
fn a_crowd_read_by_its_squares_pushes_as_one_read_whole() {
    // Mobs on a lattice dense enough to crowd, at uneven heights, with some on square edges.
    let mut x = 0x2545_f491_u32;
    let mut unit = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x % 10_000) as f32 / 10_000.0
    };
    let live: Vec<(usize, [f32; 3])> = (0..300)
        .map(|i| {
            (
                i,
                [unit() * 24.0 - 12.0, unit() * 3.0, unit() * 24.0 - 12.0],
            )
        })
        .chain([
            (300, [2.0, 0.0, 4.0]),
            (301, [4.0, 0.0, 2.0]),
            (302, [0.0, 0.0, 0.0]),
        ])
        .collect();
    let squares = CrowdSquares::new(&live);
    for &(me, here) in &live {
        let whole = live.iter().filter(|(id, _)| *id != me).map(|&(_, at)| at);
        let near = squares.near(here).map(|index| live[index]);
        let near = near.filter(|&(id, _)| id != me).map(|(_, at)| at);
        let (whole, near) = (crowding(here, whole), crowding(here, near));
        assert_eq!(whole.map(f32::to_bits), near.map(f32::to_bits), "{me}");
    }
}

#[test]
fn a_leg_swept_on_from_where_it_was_ends_as_one_swept_whole_each_tick() {
    // Walking east into a wall two high at x 10, and north-east over open ground: the same acts
    // and course with the sweep carried on from tick to tick as with each tick's sweep from the
    // leg's start.
    let wall = Ground {
        top: 85,
        blocks: (-3..=3).flat_map(|z| [[10, 85, z], [10, 86, z]]).collect(),
    };
    for to in [[30.0, 85.0, 0.5], [21.5, 85.0, 20.5]] {
        let start = Instant::now();
        let set_off = |brain: &mut Brain| {
            let here = brain.position(start);
            brain.head_for(start, here, to, ai().walk_speed, &mut Vec::new());
            brain.state = State::Walk;
            brain.next_think = start + Duration::from_secs(60);
        };
        let (mut carried, mut whole) = (
            brain([1.5, 85.0, 0.5], start),
            brain([1.5, 85.0, 0.5], start),
        );
        set_off(&mut carried);
        set_off(&mut whole);
        let mut carried_on = false;
        for step in 1..=100 {
            let now = start + TICK * step;
            carried_on |= carried.swept.is_some();
            whole.swept = None;
            let acts = (carried.think(now, &[], &wall), whole.think(now, &[], &wall));
            assert_eq!(acts.0, acts.1, "{to:?} at tick {step}");
            assert_eq!(
                carried.position(now),
                whole.position(now),
                "{to:?} at tick {step}"
            );
        }
        assert!(carried_on, "{to:?}: the sweep was carried on");
    }
}

/// When a lair boss of `prefab` draws in its first 12 s, its uses `lasts`, a player standing at
/// `away` blocks: its kind read from `prefab` and `abilities` ([`MobKind::of`]), its stat 24 at 1.
fn lair_boss_draws(
    prefab: Prefab,
    abilities: Vec<Prefab>,
    lasts: &[u64],
    away: f32,
) -> Vec<Duration> {
    let data = Data::builtin();
    let mob = data.named("mushroom_cave_boss").unwrap();
    let mut stats = vec![0.0; crate::stats::STAT_COUNT];
    stats[ACTION_TIME_MOD] = 1.0;
    let prefab = Prefab {
        stats: Some(stats),
        ..prefab
    };
    let prefabs = Prefabs::from_prefabs(abilities);
    let tables = Default::default();
    let tables: &(BlockAttacks, CreatureSwings, CreatureKeys, CreatureShots) = &tables;
    let tables = (&tables.0, &tables.1, &tables.2, &tables.3);
    let mut kind = MobKind::of(mob, &prefab, &prefabs, tables, data);
    // Its uses as long as their states run (the install's keys, which the test has none of).
    let mut plan = (**kind.plan.as_ref().expect("a roster birth draws")).clone();
    assert!(plan.roster);
    for (sequence, &ms) in plan.sequences.iter_mut().zip(lasts) {
        sequence.moves[0].lasts = Duration::from_millis(ms);
    }
    let gates = vec![true; plan.sequences.len()];
    kind.plan = Some(Arc::new(plan));
    let start = Instant::now();
    let seed = MobSeed::of_tier("boss", data, 5, MobRole::Boss, Some(&prefab)).with_kind(&kind);
    let mut brain = Brain::new(MOB, [0.5, 85.0, 0.5], 0.0, &seed, start - ai().wake);
    brain.hold(gates);
    let acts = run(
        &mut brain,
        start,
        12.0,
        &[(PLAYER, [0.5 + away, 85.0, 0.5])],
    );
    let drawn = acts
        .iter()
        .filter(|(_, act)| matches!(act, Act::Swing { .. }));
    drawn.map(|(at, _)| *at).collect()
}

#[test]
fn a_lair_boss_uses_its_slots_at_the_observed_cadence() {
    use libretrv_content::tables::Sequence;
    // Each keyed as the table reads it, so that its 0x72 makes its move thrown.
    let ability = |path: &str, thrown: bool| Prefab {
        path: path.to_lowercase(),
        components: if thrown { vec![THROWER] } else { Vec::new() },
        ..Prefab::default()
    };
    let sequence = |path: &str, weight| Sequence {
        abilities: vec![path.into()],
        weight,
        condition: None,
    };
    let gaps = |draws: &[Duration]| -> Vec<f32> {
        draws
            .windows(2)
            .map(|two| (two[1] - two[0]).as_secs_f32())
            .collect()
    };
    // The mushroom cave boss, a `throwerBasic` (f0 12, f1 18) of 0x56 f3 2.0, throws its bomb or
    // its cloud every 2.0 s from draw to draw (OBSERVED na: 2.022 and 2.028 s), not after each
    // throw's delay and a recovery (2.1 s), as trvd's undrawn bosses did.
    let mushroom = Prefab {
        path: "npc/biped_mushroom_cave_boss".into(),
        behaviour: Some(Behaviour {
            class: Behaviour::THROWER.into(),
            near: 12.0,
            reach: 18.0,
            back_away: 0.2,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![
            sequence("abilities/NPC/mushroom_bomb", 1),
            sequence("abilities/NPC/mushroom_bomb_cloud", 1),
        ],
        action_time: Some(2.0),
        ..Prefab::default()
    };
    let bombs = vec![
        ability("abilities/NPC/mushroom_bomb", true),
        ability("abilities/NPC/mushroom_bomb_cloud", true),
    ];
    // Out of its back-off's f0, within its moves' reach.
    let draws = lair_boss_draws(mushroom, bombs, &[767, 767], 13.0);
    assert!(draws.len() >= 5, "{draws:?}");
    for gap in gaps(&draws) {
        assert!((gap - 2.0).abs() <= TICK.as_secs_f32(), "{draws:?}");
    }
    // The wight king, a `meleeBasic` of f3 1.3: its basic attack (5) and its slam (1), every
    // 1.3 s from draw to draw (OBSERVED: 1.325 to 1.339 s, 13 gaps), and a draw due while the
    // slam's 1.6 s run is skipped, the next coming two periods after the slam's (OBSERVED: 2.667
    // to 2.678 s, 5 gaps).
    let wight = Prefab {
        path: "npc/biped_wight_king_boss".into(),
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            ..Behaviour::DEFAULT
        }),
        sequences: vec![
            sequence("abilities/NPC/basic_attack_melee", 5),
            sequence("abilities/NPC/slam", 1),
        ],
        action_time: Some(1.3),
        ..Prefab::default()
    };
    let swings = vec![
        ability("abilities/NPC/basic_attack_melee", false),
        ability("abilities/NPC/slam", false),
    ];
    let draws = lair_boss_draws(wight, swings, &[433, 1_600], 1.0);
    let (period, tick) = (1.3, TICK.as_secs_f32());
    assert!(draws.len() >= 5, "{draws:?}");
    for gap in gaps(&draws) {
        let whole = (gap / period).round();
        assert!((1.0..=2.0).contains(&whole), "{draws:?}");
        assert!((gap - whole * period).abs() <= tick, "{draws:?}");
    }
}

/// Where two fae of `crowds`, born 0.2 blocks apart, stand after chasing a player 10 blocks off for
/// 6 s, each tick crowded by the other as `Sim::tick_mobs` crowds them.
fn two_chasers(crowds: bool) -> [[f32; 3]; 2] {
    let start = Instant::now() - ai().wake;
    let mut seed = seed();
    seed.crowds = crowds;
    let born = |n: u64, z: f32| Brain::new(EntityId(MOB.0 + n), [0.5, 85.0, z], 0.0, &seed, start);
    let mut brains = [born(0, 0.4), born(1, 0.6)];
    let player = [(PLAYER, [10.5, 85.0, 0.5])];
    let steps = (6.0 / TICK.as_secs_f32()).round() as u32;
    for step in 1..=steps {
        let now = start + TICK * step;
        let at = brains.each_ref().map(|brain| brain.position(now));
        brains[0].crowd(now, [at[1]]);
        brains[1].crowd(now, [at[0]]);
        for brain in &mut brains {
            think(brain, now, &player, &flat());
        }
    }
    let end = start + TICK * steps;
    brains.each_ref().map(|brain| brain.position(end))
}

#[test]
fn two_f16_walkers_chasing_one_player_end_apart() {
    // Two mobs of 0x56 f16 after one player: each pushes the other off along the line between
    // them, the unit direction over the distance within 2 blocks, at most 3 blocks/s (FACT
    // `FUN_14077b610`), so they stand apart at the player rather than in one spot; without f16
    // they end where they would stack.
    let apart = |[a, b]: [[f32; 3]; 2]| (a[0] - b[0]).hypot(a[2] - b[2]);
    let crowded = apart(two_chasers(true));
    let stacked = apart(two_chasers(false));
    assert!(crowded > 0.8, "{crowded}");
    assert!(stacked < 0.3, "{stacked}");
}
