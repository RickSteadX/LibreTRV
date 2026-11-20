//! What a later arrival is shown of the effects held (module docs), on made-up prefabs in a hub
//! of the registry with made-up players and a made-up mob.

use crate::data::Data;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{
    ClassInfo, Effect as Component, EffectBase, EffectDetail, Intercept, InterceptEntry, Prefab,
    Prefabs, StatEffect, prefab_key,
};
use trove_store::{Actor, Store, WorldId};

use super::*;
use crate::effects::{EffectMap, Via};
use crate::mobs::sheet::FIRST_EFFECT_KEY;
use crate::mobs::{MobAttack, MobSeed, firefly_attack};
use crate::registry::Registry;
use crate::stats::op;
use crate::{
    BlockCatalog, BlockKey, ClassCatalog, EntityIds, FlatWorlds, PlayerSeed, RegistryOptions,
    WorldContent,
};

const SNARE: &str = "abilities/test/show_snare";
const WARD: &str = "abilities/test/show_ward";
const COUNTER: &str = "abilities/test/show_counter";

/// A made-up item, the ward's source.
const WARD_ITEM: i64 = 9_301;

fn base(duration: f32) -> EffectBase {
    EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    }
}

fn prefab(path: &str, component: u64, duration: f32, detail: EffectDetail) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![component],
        effect: Some(Component {
            component,
            base: base(duration),
            detail,
        }),
        ..Prefab::default()
    }
}

fn modifier(stat: i64, op: i64, amount: f32, label: &str) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: label.to_owned(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A snare with the holder as its mods' source, a two-mod ward with the effect as theirs, and an
/// intercept, which is server-only.
fn prefabs() -> [Prefab; 3] {
    let mut snare = prefab(
        SNARE,
        0x110,
        4.0,
        EffectDetail::Stats(StatEffect {
            modifiers: vec![modifier(8, op::MULTIPLY, 0.45, "testsnare")],
            holder_is_source: true,
        }),
    );
    // Refreshable (f6), as a refresh needs since gaps step G4.
    snare.refreshes.refreshable = true;
    let ward = prefab(
        WARD,
        0x110,
        5.0,
        EffectDetail::Stats(StatEffect {
            modifiers: vec![
                modifier(8, op::ADD, 30.0, "testward"),
                modifier(1, op::MULTIPLY, 1.5, "testward"),
            ],
            holder_is_source: false,
        }),
    );
    let counter = prefab(
        COUNTER,
        0x1B4,
        4.0,
        EffectDetail::Intercept(Intercept {
            mode: 1,
            removes: true,
            own_caster: true,
            entries: vec![InterceptEntry {
                into: String::new(),
                intercepts: vec![prefab_key("abilities/test/show_nothing")],
            }],
            cast: true,
            sourced: true,
        }),
    );
    [snare, ward, counter]
}

/// A hub with Alice (session 1) and Bob (session 2) and one mob Alice spawned.
struct Rig {
    store: Store,
    registry: Registry,
    world: WorldId,
    t0: Instant,
    alice: EntityId,
    bob: EntityId,
    mob: EntityId,
}

impl Rig {
    fn new() -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let blocks =
            BlockCatalog::from_keys([BlockKey::path("placeable/block/textured/stone_01")]).unwrap();
        let knight = ClassInfo {
            id: "knight".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let content = Arc::new(
            WorldContent::new(blocks, ClassCatalog::from_classes(&[knight]).unwrap())
                .with_prefabs(Prefabs::from_prefabs(prefabs())),
        );
        let factory = FlatWorlds::new(&content.blocks).unwrap();
        let mut registry = Registry::new(
            content,
            Box::new(factory),
            RegistryOptions::default(),
            EntityIds::new(1),
        );
        let world = registry.ensure_hub(&mut store).unwrap();
        let t0 = Instant::now();
        let mut rig = Self {
            store,
            registry,
            world,
            t0,
            alice: EntityId(0),
            bob: EntityId(0),
            mob: EntityId(0),
        };
        rig.join(1);
        rig.join(2);
        rig.alice = rig.registry.player(SessionId(1)).unwrap().entity;
        rig.bob = rig.registry.player(SessionId(2)).unwrap().entity;
        let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
        rig.mob = rig
            .registry
            .spawn_mobs(SessionId(1), seed, 1, t0)
            .unwrap()
            .mobs[0]
            .entity;
        rig
    }

    /// The player of `session`, a made-up account, joins the hub: what it is told.
    fn join(&mut self, session: u64) -> Vec<Outgoing> {
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        let account = self
            .store
            .accounts()
            .allow(admin, &format!("test-glyph-{session:04}"), Some("Tester"))
            .unwrap()
            .id;
        self.registry
            .join_hub(
                &mut self.store,
                SessionId(session),
                PlayerSeed::new(account),
            )
            .unwrap()
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    fn apply(
        &mut self,
        holder: EntityId,
        caster: EntityId,
        source: Option<i64>,
        prefab: &str,
        via: Via,
        ms: u64,
    ) -> Vec<Outgoing> {
        let now = self.at(ms);
        let instance = self.registry.instance_mut(self.world).unwrap();
        instance
            .sim
            .apply((holder, caster, source), prefab, via, now)
            .events
    }
}

/// The events of `events` to `session`.
fn to(events: &[Outgoing], session: u64) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|outgoing| outgoing.to == SessionId(session))
        .map(|outgoing| &outgoing.event)
        .collect()
}

#[test]
fn a_later_arrival_is_shown_each_mobs_effects_and_their_entries_after_its_activation() {
    let mut rig = Rig::new();
    let (alice, mob) = (rig.alice, rig.mob);
    let snared = rig.apply(mob, alice, None, SNARE, Via::Hit, 100);
    // The intercept is told nobody, then or later.
    assert!(
        rig.apply(mob, alice, None, COUNTER, Via::Applier, 120)
            .is_empty()
    );
    // A refresh moves the start the players present hold.
    rig.apply(mob, alice, None, SNARE, Via::Hit, 900);
    let WorldEvent::EffectAdded { effect: id, .. } = to(&snared, 1)[0].clone() else {
        panic!("{snared:?}");
    };
    rig.join(3);
    let shown = rig.registry.show_mobs(SessionId(3), rig.at(950)).unwrap();
    assert!(shown.iter().all(|outgoing| outgoing.to == SessionId(3)));
    let shown = to(&shown, 3);
    assert!(matches!(shown[0], WorldEvent::MobSpawned(_)));
    assert!(matches!(shown[1], WorldEvent::MobActivated { .. }));
    // The add the players present were told, with the refresh's start.
    let WorldEvent::EffectAdded {
        holder,
        effect,
        map,
        prefab,
        component,
        source,
        caster,
        team,
        start,
        transient,
        next_tick,
        from,
    } = shown[2]
    else {
        panic!("{shown:?}");
    };
    assert_eq!(
        (*holder, *effect, *map, prefab.as_str(), *component),
        (mob, id, EffectMap::F0, SNARE, 0x110)
    );
    assert_eq!(
        (*source, *caster, *team, *start, *transient, *next_tick),
        (None, alice, 1, rig.at(900), false, None)
    );
    // A mob's effect came from its caster, as its own add said.
    assert_eq!(*from, alice);
    // Then the snare's entry under its key, counted with the activation's walking slow.
    let WorldEvent::MobSheetChanged {
        mob: changed,
        change,
    } = shown[3]
    else {
        panic!("{shown:?}");
    };
    assert_eq!(*changed, mob);
    assert!(change.removed.is_empty());
    assert_eq!(change.added.len(), 1);
    let (key, entry) = &change.added[0];
    assert_eq!(*key, FIRST_EFFECT_KEY);
    assert_eq!(entry.modifier.label, "testsnare");
    assert_eq!(entry.source, mob.0 as i64);
    assert_eq!(change.size, 2);
    // Nothing more of the effects: no add of the intercept, no second sheet change.
    assert!(!shown[4..].iter().any(|event| matches!(
        event,
        WorldEvent::EffectAdded { .. } | WorldEvent::MobSheetChanged { .. }
    )));
}

#[test]
fn a_fighting_shooters_effects_come_before_its_slows_whose_counts_take_them() {
    let mut rig = Rig::new();
    let alice = rig.alice;
    let seed = MobSeed::new("testfly", Data::builtin(), 1000.0)
        .with_attack(MobAttack::Ranged(firefly_attack()));
    let fly = rig
        .registry
        .spawn_mobs(SessionId(1), seed, 1, rig.t0)
        .unwrap()
        .mobs[0]
        .entity;
    // It fights until it walks in a shot, both of its slows on, as Alice is told them.
    let (mut walking, mut casting) = (false, false);
    let mut ms = 0;
    while !(walking && casting) {
        ms += 40;
        assert!(ms < 60_000, "never walking in a shot");
        for event in to(&rig.registry.tick(rig.at(ms)), 1) {
            match event {
                WorldEvent::MobPace { mob, slow, .. } if *mob == fly => walking = slow.is_some(),
                WorldEvent::MobCast { mob, slow, .. } if *mob == fly => casting = slow.is_some(),
                WorldEvent::MobState { mob, .. } if *mob == fly => walking = false,
                _ => {}
            }
        }
    }
    rig.apply(fly, alice, None, SNARE, Via::Hit, ms);
    rig.join(3);
    let shown = rig.registry.show_mobs(SessionId(3), rig.at(ms)).unwrap();
    let shown = to(&shown, 3);
    let activated = shown
        .iter()
        .position(|event| {
            *event
                == &WorldEvent::MobActivated {
                    mob: fly,
                    fighting: false,
                }
        })
        .unwrap();
    // Right after its activation, its snare and the snare's entry, counted with the walking slow.
    assert!(
        matches!(shown[activated + 1], WorldEvent::EffectAdded { holder, .. } if *holder == fly),
        "{shown:?}"
    );
    let WorldEvent::MobSheetChanged { mob, change } = shown[activated + 2] else {
        panic!("{shown:?}");
    };
    assert_eq!((*mob, change.added.len(), change.size), (fly, 1, 2));
    // Then its chase and its two slows, each count taking the snare's entry.
    let after: Vec<&WorldEvent> = shown[activated + 3..]
        .iter()
        .copied()
        .take_while(|event| !matches!(event, WorldEvent::MobSpawned(_)))
        .collect();
    assert!(
        after
            .iter()
            .any(|event| matches!(event, WorldEvent::MobState { mob, .. } if *mob == fly)),
        "{after:?}"
    );
    let sizes: Vec<usize> = after
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobPace { size, .. } | WorldEvent::MobCast { size, .. } => Some(*size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [2, 3], "{after:?}");
}

#[test]
fn a_later_arrival_is_shown_the_effects_of_the_players_present_with_their_mods() {
    let mut rig = Rig::new();
    let (alice, bob) = (rig.alice, rig.bob);
    let warded = rig.apply(bob, alice, Some(WARD_ITEM), WARD, Via::Applier, 200);
    let told = to(&warded, 1);
    assert_eq!(told.len(), 2, "{told:?}");
    let hers = rig.apply(alice, bob, Some(WARD_ITEM), WARD, Via::Applier, 300);
    let hers = to(&hers, 1);
    let joined = rig.join(3);
    // To the newcomer alone; the others are told only of its spawn.
    assert!(joined.iter().all(|outgoing| outgoing.to == SessionId(3)
        || matches!(outgoing.event, WorldEvent::PlayerSpawned(_))));
    let joined = to(&joined, 3);
    // After the players present, in session order (Alice's ward came later): each ward as it was
    // added, then its mods in the effect form.
    let spawned = joined
        .iter()
        .rposition(|event| matches!(event, WorldEvent::PlayerSpawned(_)))
        .unwrap();
    let effects: Vec<&WorldEvent> = joined
        .iter()
        .copied()
        .filter(|event| {
            matches!(
                event,
                WorldEvent::EffectAdded { .. } | WorldEvent::EffectStatsChanged { .. }
            )
        })
        .collect();
    assert_eq!(effects, [hers[0], hers[1], told[0], told[1]]);
    let first = joined
        .iter()
        .position(|event| matches!(event, WorldEvent::EffectAdded { .. }))
        .unwrap();
    assert!(first > spawned);
    let WorldEvent::EffectStatsChanged {
        player,
        source,
        change,
        ..
    } = effects[3]
    else {
        panic!("{effects:?}");
    };
    assert_eq!(*player, bob);
    let WorldEvent::EffectAdded { effect, .. } = effects[2] else {
        panic!("{effects:?}");
    };
    assert_eq!(source, effect, "the ward's mods have the effect as source");
    let sheet = rig.registry.stats(SessionId(2)).unwrap();
    assert_eq!(change.size, sheet.modifiers().len());
    assert_eq!(change.added.len(), 2);
    assert!(
        change
            .added
            .iter()
            .all(|(key, modifier)| sheet.modifiers().get(key) == Some(modifier))
    );
}
