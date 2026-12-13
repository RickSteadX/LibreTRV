//! The Geode caves' host tests of G7a (plan §2 G7a): the spawners' stamps and rolls from the
//! arrival on, and a critter's birth and view on the wire. The prefabs mirror the 103-475
//! install's under its paths (critters' 0x140 need pick, its lists, the `gameplay_maxhealth_tN`
//! tier gates).

use libretrv_content::tables::{
    ApplyEffects, AtSpawn, Behaviour, Condition, Effect, EffectBase, EffectDetail, Modifier,
    Prefab, Prefabs, RandomEffect, Requirements, StatEffect,
};
use libretrv_entity::{Change, ComponentView, UpdateView, Val, wires as wire_ids};
use libretrv_world::geode::ground::sites::SpawnerSite;
use libretrv_world::geode::spawners::{add_sites, bear_in};

use super::*;
use crate::world::host::geode::world::ARRIVAL;

const HOPPET: &str = "npc/discovery/critter_hoppet";
const FROLEEK: &str = "npc/discovery/critter_froleek";
const HOWLUG: &str = "npc/discovery/critter_howlug";
const CHOOSER: &str = "abilities/npc/discovery/gameplay_chooser";
const HUNGRY: &str = "abilities/npc/discovery/gameplay_hungry";
const HUNGRY_TAG: &str = "abilities/npc/discovery/hungry_tag";
const SPLITTER: &str = "abilities/npc/discovery/gameplay_maxhealth_splitter";

/// An effect prefab of `component` with `detail`.
fn effect(path: &str, component: u64, detail: EffectDetail) -> Prefab {
    let base = EffectBase {
        world_check: true,
        duration: -1.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    Prefab {
        path: path.to_owned(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        ..Prefab::default()
    }
}

/// A cave critter of brain `brain`, its 0x140 the need pick, as the install's are built.
fn critter(path: &str, brain: &str) -> Prefab {
    Prefab {
        path: path.into(),
        kind: 88,
        components: vec![0x2E, 0x16, 0x56, 0xD4, 0x0E, 0x02, 0xDE, 0x140],
        slots: Some(16),
        stats: Some(vec![0.0; 47]),
        behaviour: Some(Behaviour {
            class: brain.into(),
            ..Behaviour::DEFAULT
        }),
        search: Some(0.0),
        tags: vec!["cavecritter".into()],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![CHOOSER.into()],
        }),
        ..Prefab::default()
    }
}

/// The critters (a standing hoppet, a skittish froleek, a melee howlug) and their need: the
/// chooser (0x226) picks hungry, whose list (0x5C) holds its tag, a sound the content lacks (so
/// the engine runs neither pick nor list whole) and the splitter of the tier gates, each
/// `gameplay_maxhealth_tN` MAX HEALTH 100 and NO HEAL behind the tag `tierN` (FACT).
fn prefabs() -> Prefabs {
    let list = |path: &str, effects: &[&str]| {
        let detail = EffectDetail::Apply(ApplyEffects {
            effects: effects.iter().map(|e| (*e).to_owned()).collect(),
            ..ApplyEffects::default()
        });
        effect(path, 0x5C, detail)
    };
    let chooser = EffectDetail::Random(RandomEffect {
        entries: vec![(HUNGRY.into(), 30.0)],
        as_hit: true,
        field_2: false,
        unique: false,
    });
    let tier = |n: u8| {
        let modifier = |stat, amount, label: &str| Modifier {
            stat,
            op: 2,
            amount,
            label: label.into(),
            flags: 7,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        };
        let stats = EffectDetail::Stats(StatEffect {
            modifiers: vec![
                modifier(2, 100.0, "MAX HEALTH"),
                modifier(4, 0.0, "NO HEAL"),
            ],
            holder_is_source: false,
        });
        let mut gated = effect(
            &format!("abilities/npc/discovery/gameplay_maxhealth_t{n}"),
            0x110,
            stats,
        );
        gated.components.push(0x1DE);
        gated.requirements = Some(Requirements {
            conditions: vec![Condition::Tags(vec![format!("tier{n}")])],
            of_controller: false,
        });
        gated
    };
    let sound = "abilities/npc/discovery/hungry_sound";
    Prefabs::from_prefabs(vec![
        critter(HOPPET, "immobile"),
        critter(FROLEEK, "skittish"),
        critter(HOWLUG, "meleeBasic"),
        effect(CHOOSER, 0x226, chooser),
        list(HUNGRY, &[HUNGRY_TAG, sound, SPLITTER]),
        effect(HUNGRY_TAG, 0x1D2, EffectDetail::Bare),
        list(
            SPLITTER,
            &[
                "abilities/npc/discovery/gameplay_maxhealth_t1",
                "abilities/npc/discovery/gameplay_maxhealth_t2",
            ],
        ),
        tier(1),
        tier(2),
    ])
}

/// A host with the critters' content and a cave b-1 with `sites`, opened as G1 opens one.
fn cave_with(sites: Vec<SpawnerSite>) -> (Fixture, WorldId) {
    let world = Arc::unwrap_or_clone(tables::placeholder()).with_prefabs(prefabs());
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(world));
    let cave = f.host.registry.open_cave(&mut f.store, 'b', 7).unwrap();
    assert!(add_sites(&mut f.host.registry, cave, sites));
    (f, cave)
}

/// Alice (session 1, entity 41) joins the cave at its arrival: her outbox and the join's direct
/// messages.
fn join_cave(f: &mut Fixture, cave: WorldId) -> (OutboxReader, Vec<RawMessage>) {
    let (hub, alice) = (f.hub, f.account("Alice"));
    f.hub = cave;
    let joined = f.join(1, alice, 41);
    f.hub = hub;
    joined
}

/// The asset spawns among `messages`: each one's entity and prefab.
fn asset_spawns<'a>(messages: impl IntoIterator<Item = &'a RawMessage>) -> Vec<(u64, String)> {
    let spawns = messages
        .into_iter()
        .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok());
    spawns
        .filter_map(|spawn| Some((spawn.entity_id?, spawn.asset_path?)))
        .collect()
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Seeded on the stub ground (stone to y 216), standing critters' sites 28 blocks apart, so no
/// birth (at most 7.1 blocks off its site) lies within 20 of another site. Alice's join bears
/// from her arrival before she moves: every site within 64 of it stamped day 1 and none beyond,
/// each birth on the floor within Chebyshev 5 of its site at y + 0.001, shown to her once with
/// the live mobs of her join (its own-prefab asset spawn). Visiting the grid on day 1 rolls the
/// first chance, 0.28; a second visit the same day rolls nothing. After w + 480 a visit stamps
/// day 2 and each site rolls again but where its creature stands within 20: births at the re-roll
/// chance, 0.28, none beside a site that bore on day 1 (±0.05 over hundreds of sites).
#[test]
fn spawners_stamp_the_day_and_roll_from_the_arrival_with_the_exclusion() {
    let floor = ARRIVAL[1].floor();
    let grid = (0..23).flat_map(|i| (0..23).map(move |k| (i, k)));
    let sites: Vec<SpawnerSite> = grid
        .map(|(i, k)| SpawnerSite {
            pos: [i as f32 * 28.0 - 7.5, floor, k as f32 * 28.0 - 8.5],
            prefab: HOPPET.into(),
            flower: false,
        })
        .collect();
    let (mut f, cave) = cave_with(sites.clone());
    let spawners_of = |f: &Fixture| {
        let instance = f.host.registry().instance(cave).unwrap();
        instance.geode().unwrap().spawners.clone()
    };

    // The join: births from the arrival, before any move.
    let (_out, joined) = join_cave(&mut f, cave);
    let state = spawners_of(&f);
    for (site, &stamp) in sites.iter().zip(state.stamps()) {
        let near = flat(site.pos, ARRIVAL) <= 64.0;
        assert_eq!(stamp, u32::from(near), "{site:?}");
    }
    let born: Vec<EntityId> = state.critters().map(|(id, _)| id).collect();
    assert!(!born.is_empty(), "no birth at the arrival");
    let shown = asset_spawns(&joined);
    for id in &born {
        let sent: Vec<_> = shown.iter().filter(|(entity, _)| *entity == id.0).collect();
        assert_eq!(sent, [&(id.0, HOPPET.to_owned())], "{id:?} shown once");
        let at = f
            .host
            .registry()
            .instance(cave)
            .unwrap()
            .mob(*id)
            .unwrap()
            .position;
        assert_eq!(at[1], floor + 0.001);
        let site = sites
            .iter()
            .find(|site| flat(site.pos, at) < 7.1)
            .expect("beside its site");
        assert!((at[0] - site.pos[0]).abs() <= 5.0 && (at[2] - site.pos[2]).abs() <= 5.0);
    }

    // Day 1: a visit of the grid, then a second the same day.
    let alice = f.account("Alice");
    let t0 = Instant::now();
    // Each of 36 points 100 apart, a check (1 s) at each: when the last ran, in ms from t0.
    let visit = |f: &mut Fixture, from: u64| {
        let points = (0..6).flat_map(|i| (0..6).map(move |k| (i, k)));
        let mut clock = from;
        for (i, k) in points {
            let at = [
                ARRIVAL[0] + i as f32 * 100.0,
                ARRIVAL[1],
                ARRIVAL[2] + k as f32 * 100.0,
            ];
            assert!(f.host.teleport(alice, at));
            f.moved(1, at);
            clock += 1_001;
            f.host.registry.tick(t0 + Duration::from_millis(clock));
        }
        clock
    };
    let clock = visit(&mut f, 0);
    let day1 = spawners_of(&f);
    let stamped = day1.stamps().iter().filter(|&&stamp| stamp == 1).count();
    let first: Vec<EntityId> = day1.critters().map(|(id, _)| id).collect();
    let rate = first.len() as f64 / stamped as f64;
    assert!(
        stamped > 300 && (rate - 0.28).abs() <= 0.05,
        "{} of {stamped}",
        first.len()
    );
    visit(&mut f, clock);
    let again = spawners_of(&f);
    assert_eq!(again.stamps(), day1.stamps(), "the same day stamps nothing");
    assert_eq!(
        again.critters().count(),
        first.len(),
        "the same day rolls nothing"
    );

    // Day 2: every site in reach stamped 2; those whose creature stands within 20 roll nothing.
    let at = |f: &Fixture, id: EntityId| {
        f.host
            .registry()
            .instance(cave)
            .unwrap()
            .mob(id)
            .unwrap()
            .position
    };
    let bore: Vec<[f32; 3]> = first.iter().map(|&id| at(&f, id)).collect();
    visit(&mut f, 480_000);
    let day2 = spawners_of(&f);
    let restamped: Vec<&SpawnerSite> = (sites.iter().zip(day2.stamps()))
        .filter(|&(_, &stamp)| stamp == 2)
        .map(|(site, _)| site)
        .collect();
    let blocked = |site: &SpawnerSite| bore.iter().any(|&b| flat(site.pos, b) <= 20.0);
    let rolled = restamped.iter().filter(|site| !blocked(site)).count();
    let second: Vec<[f32; 3]> = (day2.critters())
        .filter(|(id, _)| !first.contains(id))
        .map(|(id, _)| at(&f, id))
        .collect();
    let rate = second.len() as f64 / rolled as f64;
    assert!(
        rolled > 200 && (rate - 0.28).abs() <= 0.05,
        "{} of {rolled}",
        second.len()
    );
    for birth in &second {
        let site = sites
            .iter()
            .find(|site| flat(site.pos, *birth) < 7.1)
            .unwrap();
        assert!(!blocked(site), "a birth beside a blocked site at {birth:?}");
    }
}

/// The states of the state component `wire` in the run `run`, by key, with their names.
fn states(run: &UpdateView<'_>, wire: u64) -> Option<Vec<(u64, String)>> {
    let component = run.component(wire)?;
    let entries = component.patch(1, 0)?.entries;
    let named = entries.into_iter().map(|(key, change)| match change {
        Change::Replace(Val::Obj(state)) | Change::Update(Val::Obj(state)) => match state.get(0, 0)
        {
            Some(Val::Str(name)) => (key, name.clone()),
            _ => (key, String::new()),
        },
        _ => (key, String::new()),
    });
    Some(named.collect())
}

/// The asset spawn of `id` among `frames`, its override run.
fn spawn_of(frames: &[Vec<RawMessage>], id: EntityId) -> Option<Vec<u8>> {
    let spawns = frames.iter().flatten();
    let spawns = spawns.filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok());
    let mut own = spawns.filter(|spawn| spawn.entity_id == Some(id.0));
    own.next().map(|spawn| spawn.entity.to_vec())
}

/// The updates of `id` among `frames`, their component runs.
fn updates_of(frames: &[Vec<RawMessage>], id: EntityId) -> Vec<Vec<u8>> {
    let updates = frames.iter().flatten();
    let updates = updates.filter_map(|message| wire::WorldEntityUpdate::from_raw(message).ok());
    (updates.filter(|update| update.entity_or_container_id == id.0.cast_signed()))
        .map(|update| update.state.to_vec())
        .collect()
}

/// Whether `id` was told gone among `frames`.
fn gone(frames: &[Vec<RawMessage>], id: EntityId) -> bool {
    let removals = frames.iter().flatten();
    let mut removals =
        removals.filter_map(|message| wire::WorldEntityPosition::from_raw(message).ok());
    removals.any(|removal| removal.entity_id == Some(id.0))
}

/// A tier-2 froleek (skittish) born beside Alice: at 1 of its most, its need drawn (hungry, the
/// engine running neither the pick nor its list whole), the need's tag and the tier-2 gate's MAX
/// HEALTH 100 and NO HEAL on it, its tag `tier2`. On the wire, its own-prefab asset spawn: 0x02
/// f22 1, 0xD4 f1 `tier2`, 0x0E f1 the gate's two mods, 0xDE f1 269 and its states on 0x21A
/// (idlewanderescape, idleimmobile, escape), no 0x76; its activation 0x58, 0x26, 0x0E and 0x21A,
/// then the need's adds (0x102). A howlug (meleeBasic) is born on 0x76, 0xDE f1 59. Out of her view it is told gone, and
/// sent whole again when she comes back.
#[test]
fn a_critter_is_born_hurt_with_its_need_and_tier_on_its_brains_states_and_resent_at_view_entry() {
    let (mut f, cave) = cave_with(Vec::new());
    let (mut out, _) = join_cave(&mut f, cave);
    f.moved_at(1, ARRIVAL, [0.0; 3]);
    drain_frames(&mut out);
    let t0 = Instant::now();
    let beside = [ARRIVAL[0] + 3.0, ARRIVAL[1], ARRIVAL[2]];
    let (froleek, events) = bear_in(&mut f.host.registry, cave, FROLEEK, (beside, 0.0), 2, t0);
    let froleek = froleek.expect("a froleek");
    let _ = f.host.route(events, None);
    let (howlug, events) = bear_in(&mut f.host.registry, cave, HOWLUG, (beside, 0.0), 1, t0);
    let howlug = howlug.expect("a howlug");
    let _ = f.host.route(events, None);
    let frames = drain_frames(&mut out);

    let instance = f.host.registry().instance(cave).unwrap();
    let held = instance.geode().unwrap().spawners.critter(froleek).unwrap();
    assert_eq!((held.need(), held.tier), (Some(HUNGRY), 2));
    assert_eq!(instance.mob(froleek).unwrap().health, 1.0);

    let birth = spawn_of(&frames, froleek).expect("the froleek's spawn");
    let run = UpdateView::parse(&birth).unwrap();
    assert_eq!(
        run.component(wire_ids::HEALTH).unwrap().field(22),
        Some(Val::F64(1.0))
    );
    let tags = run.component(wire_ids::TAGS).unwrap().field(1);
    assert_eq!(tags, Some(Val::List(vec![Val::Str("tier2".into())])));
    let stats = run.component(wire_ids::STATS).unwrap();
    let stats = ComponentView::parse_delta(wire_ids::STATS, stats.body()).unwrap();
    let mods = stats.patch(0, 1).unwrap().entries;
    let labels: Vec<String> = (mods.iter())
        .filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(entry)) | Change::Update(Val::Obj(entry)) => {
                // A 0 amount is the field's default, left out.
                let amount = match entry.get(0, 2) {
                    Some(Val::F32(amount)) => *amount,
                    _ => 0.0,
                };
                match (entry.get(0, 0), entry.get(0, 3)) {
                    (Some(Val::Int(stat)), Some(Val::Str(label))) => {
                        Some(format!("{stat} {amount} {label}"))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["2 100 MAX HEALTH", "4 0 NO HEAL"]);
    assert_eq!(
        run.component(wire_ids::BEHAVIOUR_HOST).unwrap().field(1),
        Some(Val::Int(269))
    );
    let skittish = [(1, "idlewanderescape"), (7, "idleimmobile"), (9, "escape")];
    let skittish: Vec<(u64, String)> = skittish
        .iter()
        .map(|(k, n)| (*k, (*n).to_owned()))
        .collect();
    assert_eq!(states(&run, wire_ids::WANDER_BEHAVIOUR), Some(skittish));
    assert!(run.component(wire_ids::BEHAVIOUR).is_none());
    let activations = updates_of(&frames, froleek);
    let activation = UpdateView::parse(&activations[0]).unwrap();
    assert!(activation.component(wire_ids::WANDER_BEHAVIOUR).is_some());
    assert!(activation.component(wire_ids::BEHAVIOUR).is_none());
    let wires: Vec<u64> = activation.wires().collect();
    assert_eq!(
        wires,
        [0x58, 0x26, wire_ids::STATS, wire_ids::WANDER_BEHAVIOUR]
    );
    let adds = activations[1..]
        .iter()
        .map(|run| UpdateView::parse(run).unwrap());
    assert!(
        adds.filter(|run| run.component(0x102).is_some()).count() == 1,
        "the need's adds"
    );

    let birth = spawn_of(&frames, howlug).expect("the howlug's spawn");
    let run = UpdateView::parse(&birth).unwrap();
    assert_eq!(
        run.component(wire_ids::BEHAVIOUR_HOST).unwrap().field(1),
        Some(Val::Int(59))
    );
    assert!(run.component(wire_ids::BEHAVIOUR).is_some());
    assert!(run.component(wire_ids::WANDER_BEHAVIOUR).is_none());

    // Out of her view and back.
    let mut clock = t0;
    let mut think = |f: &mut Fixture, out: &mut OutboxReader| {
        let mut frames = Vec::new();
        for _ in 0..30 {
            clock += Duration::from_millis(40);
            f.host.think(&mut f.store, clock);
            frames.extend(drain_frames(out));
        }
        frames
    };
    let alice = f.account("Alice");
    let far = [ARRIVAL[0] + 600.0, ARRIVAL[1], ARRIVAL[2]];
    assert!(f.host.teleport(alice, far));
    f.moved(1, far);
    let frames = think(&mut f, &mut out);
    assert!(gone(&frames, froleek), "told gone at view exit");
    assert!(
        f.host
            .registry()
            .instance(cave)
            .unwrap()
            .mob(froleek)
            .is_some(),
        "it stays"
    );
    assert!(f.host.teleport(alice, ARRIVAL));
    f.moved(1, ARRIVAL);
    let frames = think(&mut f, &mut out);
    let again = spawn_of(&frames, froleek).expect("sent again at view entry");
    let run = UpdateView::parse(&again).unwrap();
    assert_eq!(
        run.component(wire_ids::BEHAVIOUR_HOST).unwrap().field(1),
        Some(Val::Int(269))
    );
    assert_eq!(
        run.component(wire_ids::HEALTH).unwrap().field(22),
        Some(Val::F64(1.0))
    );
}
