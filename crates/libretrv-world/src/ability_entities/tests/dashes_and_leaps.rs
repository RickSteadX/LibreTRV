//! A block trigger, a teleport, a blink, a charge and a player's leap.

use super::*;

/// A 0x310 block trigger runs its lists as feet land, and Touchdown explodes.
#[test]
fn block_trigger_runs_on_landing() {
    use crate::abilities::Ride;
    use libretrv_content::tables::{BLOCK_TRIGGER_COMPONENT, BlockEntry, NO_BLOCK};
    let path = |name: &str| prefab_key(&format!("abilities/test/cf4_{name}"));
    let entry = |name: &str, blocks: &[u32], tracked| BlockEntry {
        effect: path(name),
        blocks: blocks.iter().map(|&id| i64::from(id)).collect(),
        tracked,
    };
    let feet = vec![
        entry("e1", &[], true),
        entry("e2", &[NO_BLOCK.into()], true),
        entry("e3", &[STONE.0], false),
    ];
    let detail = EffectDetail::BlockTrigger {
        feet,
        body: Vec::new(),
        with_caster: true,
    };
    let prefabs = vec![
        effect(&path("b"), BLOCK_TRIGGER_COMPONENT, -1.0, &[], detail),
        bare(&path("e1"), -1.0),
        bare(&path("e2"), -1.0),
        bare(&path("e3"), -1.0),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let east = Rotation::new(std::f32::consts::FRAC_PI_2, 0.0);
    let step = |rig: &mut Rig, session: u64, ms: u64, y: f32| {
        let (at, now) = (Position::new(0.5, y, 0.5), rig.at(ms));
        (rig.registry).move_player_at(SessionId(session), at, east, [0.0; 3], now)
    };
    let step = |rig: &mut Rig, session, ms, y| step(rig, session, ms, y).unwrap();
    // What session 1 is told is held on `holder`, by prefab, B aside.
    let mut held = BTreeMap::new();
    let mut follow = |events: &[Outgoing], holder: EntityId| {
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder: on,
                    effect,
                    prefab,
                    ..
                } if *prefab != path("b") => {
                    held.insert(*effect, (*on, prefab.clone()));
                }
                WorldEvent::EffectRemoved { effect, .. } => {
                    held.remove(effect);
                }
                _ => {}
            }
        }
        let on = held.values().filter(|(on, _)| *on == holder);
        on.map(|(_, prefab)| prefab.clone())
            .collect::<BTreeSet<_>>()
    };
    let named = |names: &[&str]| names.iter().map(|name| path(name)).collect::<BTreeSet<_>>();
    step(&mut rig, 1, 0, GROUND + 5.0);
    step(&mut rig, 2, 0, GROUND);
    let put = |rig: &mut Rig, holder, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, holder, None), &path("b"), Via::Hit, now)
        })
    };
    let added = put(&mut rig, alice, 100);
    assert_eq!(follow(&added, alice), named(&[]));
    let landed = step(&mut rig, 1, 200, GROUND);
    assert_eq!(follow(&landed, alice), named(&["e1", "e3"]));
    let rose = step(&mut rig, 1, 300, GROUND + 2.0);
    assert_eq!(follow(&rose, alice), named(&["e2", "e3"]));
    let back = step(&mut rig, 1, 400, GROUND);
    assert_eq!(follow(&back, alice), named(&["e1", "e3"]));
    assert_eq!(follow(&put(&mut rig, bob, 500), bob), named(&["e1", "e3"]));

    let Some(real) = installed() else {
        return;
    };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    rig.join(2);
    let passive = "abilities/crimefighter/passive".to_owned();
    rig.registry
        .wear(SessionId(1), vec![(1, passive)], Vec::new(), rig.at(0));
    let [ahead, _behind] = [4.5, -3.5].map(|x| rig.mob_at(standing_mob(), x, 0.5));
    step(&mut rig, 1, 0, GROUND);
    let small = prefab_key("abilities/crimefighter/divebomb_effect_trigger_small");
    // The 0x310s laid on Alice and the effects ended, and the mobs hit, among `events`.
    let seen = |events: &[Outgoing]| {
        let (mut laid, mut ended) = (Vec::new(), Vec::new());
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    ..
                } if *holder == alice && *prefab == small => laid.push(*effect),
                WorldEvent::EffectRemoved { effect, .. } => ended.push(*effect),
                _ => {}
            }
        }
        (laid, ended, mobs_hit(events))
    };
    let glide = AbilityInput::Rode(Ride {
        slot: Some(13),
        kind: Some(2),
        ..Ride::FOOT
    });
    let foot = AbilityInput::Rode(Ride::FOOT);
    step(&mut rig, 1, 100, GROUND + 5.0);
    rig.input(1, 150, glide.clone());
    let (laid, ..) = seen(&ticks(&mut rig, 160, 2_240));
    assert_eq!(laid.len(), 1);
    let mut events = step(&mut rig, 1, 2_300, GROUND);
    events.extend(ticks(&mut rig, 2_320, 2_600));
    let (_, ended, hit) = seen(&events);
    assert!(ended.contains(&laid[0]));
    assert_eq!(hit, [ahead]);
    // A second landing, then a glide cut by a jump at 1.5 s: nothing.
    events = step(&mut rig, 1, 2_700, GROUND + 3.0);
    events.extend(step(&mut rig, 1, 2_800, GROUND));
    events.extend(ticks(&mut rig, 2_820, 3_200));
    rig.input(1, 3_300, foot.clone());
    events.extend(step(&mut rig, 1, 3_400, GROUND + 5.0));
    rig.input(1, 3_500, glide.clone());
    rig.input(1, 5_000, foot.clone());
    events.extend(ticks(&mut rig, 3_520, 6_000));
    events.extend(step(&mut rig, 1, 6_000, GROUND));
    events.extend(ticks(&mut rig, 6_040, 6_400));
    let (laid, _, hit) = seen(&events);
    assert!(laid.is_empty() && hit.is_empty());
    // The client's own order: the fold 0.15 over the ground, then the move onto it, which explodes.
    step(&mut rig, 1, 6_500, GROUND + 5.0);
    rig.input(1, 6_600, glide);
    let (laid, ..) = seen(&ticks(&mut rig, 6_620, 8_700));
    assert_eq!(laid.len(), 1);
    let mut events = step(&mut rig, 1, 8_750, GROUND + 0.15);
    rig.input(1, 8_760, foot);
    events.extend(ticks(&mut rig, 8_780, 8_900));
    let (_, ended, hit) = seen(&events);
    assert!(!ended.contains(&laid[0]) && hit.is_empty());
    let mut events = step(&mut rig, 1, 8_950, GROUND);
    events.extend(ticks(&mut rig, 8_960, 9_300));
    let (_, ended, hit) = seen(&events);
    assert!(ended.contains(&laid[0]));
    assert_eq!(hit, [ahead]);
}

// a teleport

const DASH: &str = "abilities/test/dash";

const DASH_ITEM: u64 = 9_030;

/// A dash clamped to 15 hits each mob on its way once, roots all but a `noroot` one, and pays 45.
#[test]
fn dash_hits_each_mob_once() {
    use libretrv_content::tables::{DASH_COMPONENT, DamageModifier, Dash};
    let mut hit = hit(50, DASH_SPAWN);
    hit.hit.factor = 4.5;
    let dash = AbilityUse {
        path: prefab_key(DASH),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Dash(Dash {
            hit: hit.clone(),
            slow: 0.5,
            cost: 45,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, hit)],
        ..AbilityUse::default()
    };
    let root = |stat| Modifier {
        stat,
        ..crate::mobs::sheet::slow(0.0, "stasisblade", Modifier::DEFAULT_FLAGS)
    };
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: vec![root(8), root(9)],
        holder_is_source: false,
    });
    let guard = EffectDetail::DamageModifier(DamageModifier {
        damage: 1.0,
        push: 0.0,
        push_floor: 0.0,
        capacity: -1.0,
        energy: 1.0,
        shows: false,
        types: Vec::new(),
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(DASH_SNARE), prefab_key(DASH_GUARD)],
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(DASH_SPAWN, 0x5C, 0.0, &[], list),
        effect(DASH_SNARE, 0x110, 2.0, &["noroot"], snare),
        effect(DASH_GUARD, 0x20A, 2.0, &["noroot"], guard),
    ];
    let mut rig = Rig::new(vec![dash], prefabs);
    assert!(rig.view().content().abilities.engine_ready(DASH));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = 100.0;
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed
    });
    rig.join(2);
    let tagged = Prefab {
        tags: vec!["noroot".into()],
        ..Prefab::default()
    };
    let noroot = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..testmob()
    };
    let [first, second] = [3.5, 6.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    let immune = rig.mob_at(noroot, 9.5, 0.5);
    rig.mob_at(testmob(), 17.5, 0.5);
    let begin = |counter| begin(DASH_ITEM, counter, DASH);
    let end = |counter| end(counter, DASH);
    rig.input(1, 10, begin(1));
    let (target, position) = ([20.5, 32.5, 0.5], [0.5, 32.0, 0.5]);
    let aim = AbilityInput::PositionTarget {
        counter: 1,
        target,
        position,
    };
    let aimed = rig.input(1, 20, aim);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target,
        position,
    };
    assert_eq!((to(&aimed, 1), to(&aimed, 2)), (vec![], vec![&relayed]));
    // Each hit, then what its effect puts on; nothing past 15, and no move told.
    let ended = rig.input(1, 30, end(1));
    let told: Vec<(EntityId, String)> = (to(&ended, 1).into_iter())
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, amount, .. } => Some((*mob, amount.to_string())),
            WorldEvent::EffectAdded { holder, prefab, .. } => Some((*holder, prefab.clone())),
            _ => None,
        })
        .collect();
    let (hurt, snare, guard) = (
        "500".to_owned(),
        prefab_key(DASH_SNARE),
        prefab_key(DASH_GUARD),
    );
    let held = |mob| {
        [
            (mob, hurt.clone()),
            (mob, snare.clone()),
            (mob, guard.clone()),
        ]
    };
    let wanted = [held(first), held(second)].concat();
    assert_eq!(told, [wanted, vec![(immune, hurt.clone())]].concat());
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 55,
    };
    assert!(to(&ended, 1).contains(&&paid));
    let moved = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerMoved { .. });
    assert!(!to(&ended, 1).iter().any(moved));
    // The root and the guard go 2 s on.
    let removed = |events: &[Outgoing]| {
        let gone = |event: &&WorldEvent| matches!(event, WorldEvent::EffectRemoved { .. });
        to(events, 1).into_iter().filter(gone).count()
    };
    assert_eq!(
        (removed(&rig.tick(1_960)), removed(&rig.tick(2_080))),
        (0, 4)
    );
    // With no target, its end pays nothing and hits nothing.
    rig.input(1, 2_100, begin(2));
    let bare_end = rig.input(1, 2_110, end(2));
    let acted = |event: &&WorldEvent| {
        matches!(
            event,
            WorldEvent::EnergySet { .. } | WorldEvent::MobHit { .. }
        )
    };
    assert!(!to(&bare_end, 1).iter().any(acted));
}

// a blink

const BLINK: &str = "abilities/test/blink";
const BLINK_DECOY: &str = "abilities/test/blink_decoy";
const BLINK_ITEM: u64 = 9_040;

/// A blink pays above zero at its `SetDirection`, leaves its decoy and stops short of a wall.
#[test]
fn blink_leaves_decoy() {
    use libretrv_content::tables::{BLINK_USE, Blink, SPAWNER_COMPONENT};
    let blink = AbilityUse {
        path: prefab_key(BLINK),
        components: vec![BLINK_USE, SPAWNER_COMPONENT],
        kind: UseKind::Blink(Blink {
            distance: 8.0,
            cost: 40,
            cooldown: 0.5,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
            aim_3d: true,
            unread: false,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(BLINK_DECOY),
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    };
    let mut lure = decoy();
    lure.path = prefab_key(BLINK_DECOY);
    lure.components.push(0x154);
    lure.lifetime = Some(4.0);
    let mut rig = Rig::new(vec![blink], vec![lure]);
    assert!(rig.view().content().abilities.engine_ready(BLINK));
    let seeded = |mut seed: PlayerSeed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, seeded), rig.join_seeded(2, seeded));
    rig.place(2, 0.5, 10.5);
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(50, stats);
    });
    let begin = |counter| begin(BLINK_ITEM, counter, BLINK);
    let aim = |counter| AbilityInput::Blink {
        counter,
        direction: [1.0, 0.0, 0.0],
    };
    let end = |counter| end(counter, BLINK);
    let energy = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let cooled = |events: &[Outgoing]| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::CooldownStarted { player, started }
                if *player == alice && started.cooldown.duration == 0.5)
        })
    };
    let at = |rig: &Rig, session| rig.registry.player(SessionId(session)).unwrap().position;
    let moved = |events: &[Outgoing]| {
        let moved = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerMoved { .. });
        to(events, 1).iter().any(moved)
    };
    // The cooldowns run from the first tick.
    let run = |rig: &mut Rig, ms: std::ops::RangeInclusive<u64>| -> Vec<Outgoing> {
        ms.step_by(40).flat_map(|ms| rig.tick(ms)).collect()
    };
    rig.tick(0);
    // The begin alone does nothing; the direction pays, bears the decoy, starts the cooldown and
    // moves her, untold.
    let begun = rig.input(1, 0, begin(1));
    assert!(energy(&begun).is_empty() && sown(&begun).is_empty());
    let blinked = rig.input(1, 20, aim(1));
    rig.input(1, 30, end(1));
    assert_eq!(energy(&blinked), [10]);
    assert!(cooled(&blinked) && !moved(&blinked), "{blinked:?}");
    let [decoy] = sown(&blinked)[..] else {
        panic!("{blinked:?}");
    };
    let ([x, y, z], decoy, yaw) = (decoy.position, decoy.entity, decoy.yaw.unwrap());
    assert!(
        (x, z) == (0.5, 0.5) && (y - GROUND).abs() < 0.01,
        "{:?}",
        [x, y, z]
    );
    assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{yaw}");
    assert_eq!(at(&rig, 1), Position::new(8.5, GROUND, 0.5));
    // Cooling at 0.3 s, then paid at 0.6 s down to -30, then refused at 1.2 s by her energy.
    let mut late = rig.input(1, 300, begin(2));
    late.extend(rig.input(1, 310, aim(2)));
    late.extend(run(&mut rig, 40..=580));
    late.extend(rig.input(1, 600, begin(3)));
    late.extend(rig.input(1, 610, aim(3)));
    rig.input(1, 620, end(3));
    late.extend(run(&mut rig, 640..=1_160));
    late.extend(rig.input(1, 1_200, begin(4)));
    late.extend(rig.input(1, 1_210, aim(4)));
    late.extend(run(&mut rig, 1_240..=1_480));
    assert_eq!(energy(&late), [-30]);
    assert_eq!(sown(&late).len(), 1);
    let refused = (to(&late, 1).into_iter())
        .filter_map(|event| match event {
            WorldEvent::InteractionCancelled { counter, .. } => Some(*counter),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(refused, [2, 4]);
    // Her first decoy goes 4 s after its birth, neither hit nor dead before.
    let mut gone = None;
    for ms in (1_520..=4_200).step_by(40) {
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == decoy => {
                    gone = gone.or(Some(ms));
                }
                WorldEvent::MobHit { mob, .. } | WorldEvent::MobRemoved { mob, .. } => {
                    assert_ne!(*mob, decoy, "{event:?}");
                }
                _ => {}
            }
        }
    }
    assert!(
        gone.is_some_and(|ms| (4_020..=4_080).contains(&ms)),
        "{gone:?}"
    );
    // Bob in one pass, his direction after his end, a wall 5 ahead: stopped short of its face by
    // his box's half width; a second direction does nothing.
    rig.wall(&[[5, 32, 10], [5, 33, 10]]);
    let mut pass = rig.input(2, 4_300, begin(1));
    pass.extend(rig.input(2, 4_300, end(1)));
    pass.extend(rig.input(2, 4_300, aim(1)));
    let born =
        |event: &&WorldEvent| matches!(event, WorldEvent::MinionSpawned(view) if view.owner == bob);
    let paid = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert_eq!(to(&pass, 2).into_iter().filter(born).count(), 1);
    assert_eq!(to(&pass, 2).into_iter().filter(paid).count(), 1);
    let x = at(&rig, 2).x;
    let half = crate::motion::PLAYER_BOUNDS[0] * 0.99 / 2.0;
    assert!((5.0 - half - x).abs() < 0.01, "{x}");
    let again = rig.input(2, 4_300, aim(1));
    let none = !to(&again, 2).iter().any(|event| born(event) || paid(event));
    assert!(none, "{again:?}");
}

// a charge

const RUSH: &str = "abilities/test/rush";

/// A charge hits each mob on its way once and stops by its three rules, with its end hit.
#[test]
fn charge_hits_each_mob_once() {
    use libretrv_content::tables::{DASH_COMPONENT, Rush};
    let (path, end) = (hit(30, ""), hit(70, ""));
    let rush = AbilityUse {
        path: prefab_key(RUSH),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Rush(Rush {
            end: end.clone(),
            path: path.clone(),
            radius: 1.5,
            slow: 0.5,
            cost: 40,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, end), (DASH_COMPONENT, 12, path)],
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![rush], Vec::new());
    assert!(rig.view().content().abilities.engine_ready(RUSH));
    // No mob fights them, so the mobs stand.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 200.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let [a, b, c] = [3.5, 8.5, 13.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    rig.place(1, 0.5, 0.5);
    let step = |rig: &mut Rig, x: f32, ms| {
        let at = Position::new(x, GROUND, 0.5);
        let still = (Rotation::default(), [0.0; 3]);
        let moved = rig
            .registry
            .move_player_at(SessionId(1), at, still.0, still.1, rig.at(ms));
        hurt(&moved.unwrap())
    };
    let charge = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, RUSH);
        let begun = rig.input(1, ms, begin);
        let (target, position) = ([x, 32.5, 0.5], [0.5, 32.0, 0.5]);
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        let aimed = rig.input(1, ms + 10, aim);
        let end = crate::test_rig::end(counter, RUSH);
        (begun, aimed, rig.input(1, ms + 20, end))
    };
    let (begun, aimed, ended) = charge(&mut rig, 1, 14.5, 10);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target: [14.5, 32.5, 0.5],
        position: [0.5, 32.0, 0.5],
    };
    assert_eq!(to(&aimed, 2), [&relayed]);
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 160,
    };
    assert!(to(&ended, 1).contains(&&paid));
    assert!(to(&ended, 2).contains(&&WorldEvent::InteractionEnded { player: alice }));
    let changes = |events: &[Outgoing]| -> Vec<StatChange> {
        let hers = |event: &WorldEvent| match event {
            WorldEvent::StatsChanged { player, change } if *player == alice => Some(change.clone()),
            _ => None,
        };
        to(events, 2).into_iter().filter_map(hers).collect()
    };
    let slowed = changes(&begun);
    let [StatChange { added, .. }] = &slowed[..] else {
        panic!("{slowed:?}");
    };
    let [(key, slow)] = &added[..] else {
        panic!("{added:?}");
    };
    assert_eq!(
        (slow.stat, slow.amount, slow.label.as_str()),
        (8, 0.5, "charge")
    );
    assert!(
        changes(&ended)
            .iter()
            .any(|change| change.removed == [*key])
    );
    // Its way, each mob once; then a position no closer, the end hit on the third; then nothing.
    let way: Vec<(EntityId, i64)> = (1..=6u16)
        .flat_map(|k| step(&mut rig, 0.5 + 2.0 * f32::from(k), 60 + 50 * u64::from(k)))
        .collect();
    assert_eq!(way, [(a, 30), (b, 30), (c, 30)]);
    assert_eq!(step(&mut rig, 12.5, 400), [(c, 70)]);
    assert!(step(&mut rig, 14.5, 450).is_empty());
    // With no position, its stop at 5 s from its jump at 620, with the end hit on the first.
    step(&mut rig, 2.5, 500);
    charge(&mut rig, 2, -10.5, 600);
    let ticked = [1_600, 5_600].map(|ms| hurt(&rig.tick(ms)));
    assert_eq!(ticked, [vec![], vec![]]);
    assert_eq!(hurt(&rig.tick(5_640)), [(a, 70)]);
    // An aim within a block: nothing paid, and its way hits nothing.
    let (_, _, ended) = charge(&mut rig, 3, 3.0, 5_700);
    let pays = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert!(!to(&ended, 1).iter().any(pays));
    assert!(step(&mut rig, 4.5, 5_800).is_empty());
    // A later begin in flight: the end hit, then the begin.
    charge(&mut rig, 4, 14.5, 5_900);
    let begin = begin(DASH_ITEM, 5, RUSH);
    let begun = rig.input(1, 6_000, begin);
    assert_eq!(hurt(&begun), [(a, 70)]);
    let seen = to(&begun, 2);
    let first = |hit: fn(&&WorldEvent) -> bool| seen.iter().position(hit);
    let started = first(|event| matches!(event, WorldEvent::InteractionStarted { .. }));
    let landed = first(|event| matches!(event, WorldEvent::MobHit { .. }));
    assert!(landed.is_some() && landed < started);
    // Its aim at x 14.0 lies 0.48 above the feet: a position at 13.15, d^2 0.96, flies on past the
    // three mobs; one at 13.35, d^2 0.66, below 1.5 * 0.5 though not (1.5 * 0.5)^2, stops it.
    step(&mut rig, 0.5, 6_050);
    charge(&mut rig, 6, 14.5, 6_100);
    let way = step(&mut rig, 13.15, 6_200);
    assert_eq!(way, [(a, 30), (b, 30), (c, 30)]);
    assert_eq!(step(&mut rig, 13.35, 6_250), [(c, 70)]);
}

// a player's leap

const SLAM: &str = "abilities/test/slam";

/// A leap jumps at its release and slams where it lands, or at once if it does not jump.
#[test]
fn leap_slams_where_it_lands() {
    use libretrv_content::tables::{DASH_COMPONENT, LeapUse};
    let slam = hit(70, STUN);
    let leap = AbilityUse {
        path: prefab_key(SLAM),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Leap(LeapUse {
            states: Default::default(),
            hit: slam.clone(),
            radius: 3.0,
            slow: 0.5,
            speed: 1.0,
            rise: 15.0,
            cost: 10,
            carry: 1.0,
            sweep: 1.0,
            cooldown: 15.0,
            unread: true,
        }),
        hits: vec![(DASH_COMPONENT, 1, slam)],
        ..AbilityUse::default()
    };
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let mut rig = Rig::new(vec![leap], vec![effect(STUN, 0x1E4, 4.0, &[], stun)]);
    assert!(rig.view().content().abilities.engine_ready(SLAM));
    // No mob fights them, so the mobs stand.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 50.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let [near, far] = [2.5, 6.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    rig.place(1, 0.5, 0.5);
    let leap = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, SLAM);
        let begun = rig.input(1, ms, begin);
        let (target, position) = ([x, GROUND, 0.5], [0.5, GROUND, 0.5]);
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        let aimed = rig.input(1, ms + 10, aim);
        let end = end(counter, SLAM);
        (begun, aimed, rig.input(1, ms + 20, end))
    };
    let (begun, aimed, ended) = leap(&mut rig, 1, 10.5, 10);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target: [10.5, GROUND, 0.5],
        position: [0.5, GROUND, 0.5],
    };
    assert_eq!(to(&aimed, 2), [&relayed]);
    let jumped = WorldEvent::DashLeapt {
        player: alice,
        item: DASH_ITEM,
        velocity: [1.0, 15.0, 0.0],
    };
    assert!(to(&ended, 2).contains(&&jumped));
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 40,
    };
    assert!(to(&ended, 1).contains(&&paid));
    let slowed = |events: &[Outgoing]| -> Vec<StatChange> {
        let hers = |event: &WorldEvent| match event {
            WorldEvent::StatsChanged { player, change } if *player == alice => Some(change.clone()),
            _ => None,
        };
        to(events, 2).into_iter().filter_map(hers).collect()
    };
    let [StatChange { added, .. }] = &slowed(&begun)[..] else {
        panic!("not one slow");
    };
    let [(key, _)] = &added[..] else {
        panic!("{added:?}");
    };
    assert!(slowed(&ended).iter().any(|change| change.removed == [*key]));
    // Its flight: the slam within a tick of 2 * 15 / 29 s from its jump at 30.
    let stunned = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == near && *prefab == prefab_key(STUN))
        })
    };
    let mut slammed = Vec::new();
    for ms in (70..=1_400).step_by(40) {
        let events = rig.tick(ms);
        if !hurt(&events).is_empty() {
            slammed.push((ms, hurt(&events), stunned(&events)));
        }
    }
    let [(at, hits, true)] = &slammed[..] else {
        panic!("{slammed:?}");
    };
    assert!((990..=1_110).contains(at), "{at}");
    assert_eq!(hits, &[(near, 70)]);
    assert!(!hits.iter().any(|(mob, _)| *mob == far));
    // Aimed within a block, past its cooldown: nothing paid, the slam at once.
    rig.tick(15_080);
    rig.place(1, 0.5, 0.5);
    let (_, _, ended) = leap(&mut rig, 2, 1.0, 15_100);
    let pays = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert!(!to(&ended, 1).iter().any(pays));
    assert_eq!(hurt(&ended), [(near, 70)]);
    // Cooling 10 s on: not started.
    let (begun, _, _) = leap(&mut rig, 3, 10.5, 25_100);
    let started = |event: &&WorldEvent| matches!(event, WorldEvent::InteractionStarted { .. });
    assert!(!to(&begun, 2).iter().any(started));
}

/// A leap's end is heard after its slam at the landing, not at its release.
#[test]
fn leap_end_follows_landing_slam() {
    use libretrv_content::tables::{DASH_COMPONENT, LeapUse};
    const WORN: &str = "abilities/test/leap_trigger";
    let slam = hit(10, "");
    let leap = AbilityUse {
        path: prefab_key(SLAM),
        slot_type: Some(2),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Leap(LeapUse {
            states: Default::default(),
            hit: slam.clone(),
            radius: 3.0,
            slow: 0.5,
            speed: 0.0,
            rise: 15.0,
            cost: 0,
            carry: 0.0,
            sweep: 1.0,
            cooldown: 0.0,
            unread: true,
        }),
        hits: vec![(DASH_COMPONENT, 1, slam)],
        ..AbilityUse::default()
    };
    let trigger = Trigger {
        on_begin: 2,
        removes_at_end: true,
        ..hearing(by_holder(MARK))
    };
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let prefabs = vec![
        effect(WORN, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger)),
        bare(MARK, -1.0),
        effect(STUN, 0x1E4, 0.1, &[], stun),
    ];
    let mut rig = Rig::new(vec![leap], prefabs);
    // No mob fights them, so the mob stands.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 50.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let mob = rig.mob_at(testmob(), 2.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.outside(0, |instance, now| {
        instance
            .sim
            .apply((alice, alice, None), WORN, Via::Hit, now);
    });
    let mark = prefab_key(MARK);
    // What Bob is told in order: the slam's hit on the mob, and the marker put on or taken off.
    let told = |events: &[Outgoing]| -> Vec<&'static str> {
        let seen = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::MobHit { mob: hit, .. } if *hit == mob => Some("hit"),
            WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == alice && *prefab == mark =>
            {
                Some("on")
            }
            WorldEvent::EffectRemoved { holder, .. } if *holder == alice => Some("off"),
            _ => None,
        });
        seen.collect()
    };
    // A begin, its marker on at the next tick, then an aim at x `x` and the end.
    let leap = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, SLAM);
        let mut seen = told(&rig.input(1, ms, begin));
        seen.extend(told(&rig.tick(ms + 30)));
        assert_eq!(seen, ["on"]);
        let target = [x, GROUND, 0.5];
        let position = [0.5, GROUND, 0.5];
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        rig.input(1, ms + 40, aim);
        let end = end(counter, SLAM);
        told(&rig.input(1, ms + 50, end))
    };
    // Aimed 11 ahead: on 0.3 s into the flight, off after the slam about 2 * 15 / 29 s on (the
    // long first step of the copy's fall lands it a little early).
    assert!(leap(&mut rig, 1, 11.5, 10).is_empty());
    assert!(told(&rig.tick(360)).is_empty());
    let mut landed = Vec::new();
    for ms in (400..=1_400).step_by(40) {
        let seen = told(&rig.tick(ms));
        if !seen.is_empty() {
            landed.push((ms, seen));
        }
    }
    let [(at, seen)] = &landed[..] else {
        panic!("{landed:?}");
    };
    assert!((900..=1_160).contains(at), "{at}");
    assert_eq!(seen, &["hit", "off"]);
    // Aimed within a block: the slam at once, then off.
    assert_eq!(leap(&mut rig, 2, 1.0, 2_000), ["hit", "off"]);
    // A begin mid-flight lands it: the slam, off, and on again at the next tick.
    assert!(leap(&mut rig, 3, 11.5, 3_000).is_empty());
    assert!(told(&rig.tick(3_300)).is_empty());
    let begin = begin(DASH_ITEM, 4, SLAM);
    assert_eq!(told(&rig.input(1, 3_400, begin)), ["hit", "off"]);
    assert_eq!(told(&rig.tick(3_440)), ["on"]);
    let end = |counter| end(counter, SLAM);
    assert_eq!(told(&rig.input(1, 3_500, end(4))), ["hit", "off"]);
    // Stunned, a leap's begin, aim and end queue, then another begin: when the stun goes, within
    // the begins' deadlines, the leap starts and jumps, and the later begin lands it first.
    rig.outside(4_000, |instance, now| {
        instance
            .sim
            .apply((alice, alice, None), STUN, Via::Hit, now);
    });
    let begin = |counter| crate::test_rig::begin(DASH_ITEM, counter, SLAM);
    let aim = AbilityInput::PositionTarget {
        counter: 5,
        target: [11.5, GROUND, 0.5],
        position: [0.5, GROUND, 0.5],
    };
    for (ms, input) in [
        (4_010, begin(5)),
        (4_020, aim),
        (4_030, end(5)),
        (4_040, begin(6)),
    ] {
        assert!(told(&rig.input(1, ms, input)).is_empty());
    }
    assert!(told(&rig.tick(4_060)).is_empty());
    // The stun's off, then the slam, the leap's end taking its begin's queued marker with it;
    // the later begin's marker on at the next tick, off at its end.
    assert_eq!(told(&rig.tick(4_150)), ["off", "hit"]);
    assert_eq!(told(&rig.tick(4_190)), ["on"]);
    assert_eq!(told(&rig.input(1, 4_200, end(6))), ["hit", "off"]);
}
