//! The ice mage's switches, class gems, summons and Empowered Growth.

use super::*;

/// A class gem `gem` of `augment`, bound to the ice mage (wire 6), so worn, which a gem slot
/// open from level 1 takes, and its use, which wears `augment`.
fn class_gem(
    uses: &mut Vec<libretrv_content::tables::AbilityUse>,
    content: &mut libretrv_world::WorldContent,
    gem: &str,
    augment: &str,
) {
    use libretrv_content::tables::{Gem, GemSlot, GemSlots, ItemCatalog, ItemDef};
    uses.push(wearing(gem, &[augment]));
    let gem_def = Gem {
        tier: 3,
        colours: Vec::new(),
        class: 6,
        level: -1,
        pool: Vec::new(),
        more: Vec::new(),
        augments: vec![augment.into()],
    };
    content.items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        gem: Some(Box::new(gem_def)),
        ..ItemDef::new(gem)
    }])
    .into();
    let slot = GemSlot {
        min_tier: 0,
        max_tier: 99,
        unlock_level: 1,
        needs_unlock: false,
        colour: -1,
    };
    content.gem_slots = GemSlots {
        groups: vec![vec![slot]],
    };
}

/// Grants Alice (session 1) one `gem` from the server: the request that sockets it from her bag
/// into her first gem slot.
fn gem_socket(f: &mut Fixture, gem: &str) -> GemRequest {
    let alice = f.host.members[&SessionId(1)].account;
    let stack = libretrv_world::ItemStack::new(gem, 1);
    f.host
        .grant_items(&mut f.store, Actor::server(), "grant", alice, &[stack], "")
        .unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (kind, at, _) = inventory
        .items()
        .find(|(.., held)| held.item.prefab == gem)
        .unwrap();
    GemRequest::Socket {
        index: 0,
        slot: at as i64,
        container: i64::from(kind.index()),
    }
}

/// The bar of [`ice_mage_fixture`]'s made-up class keyed `icemage`, each item's unlock level,
/// path and slot type: a shot, a summon, self-casts unlocked at levels 3 and 5, and a passive.
const ICE_MAGE_BAR: [(u64, &str, usize); 5] = [
    (1, "abilities/zqmage/shot", 17),
    (1, "abilities/zqmage/crash", 1),
    (3, "abilities/zqmage/chill", 2),
    (5, "abilities/zqmage/ward", 3),
    (1, "abilities/zqmage/passive", 15),
];

/// [`ice_mage_fixture`]'s host, Alice's and Bob's outboxes, Alice's bar (the locked items too) and
/// what each join sent its own player directly.
type IceMageFixture = (
    Fixture,
    OutboxReader,
    OutboxReader,
    Vec<(String, u64)>,
    [Vec<RawMessage>; 2],
);

/// A host whose new players are the starter `icemage` of [`ICE_MAGE_BAR`] at level 1, with Alice
/// (session 1, entity 41) and Bob in the hub.
fn ice_mage_fixture() -> IceMageFixture {
    ice_mage_fixture_with(|_, _| {})
}

/// [`ice_mage_fixture`] with its uses and its content as `adapt` makes them, before their
/// readiness is assessed.
fn ice_mage_fixture_with(
    adapt: impl FnOnce(
        &mut Vec<libretrv_content::tables::AbilityUse>,
        &mut libretrv_world::WorldContent,
    ),
) -> IceMageFixture {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, EffectDetail, Prefabs, SUMMON_USE, Summon,
        UseKind, prefab_key,
    };
    let [_, crash, chill, ward, passive] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let mut mage = built::knight();
    mage.abilities = ICE_MAGE_BAR
        .iter()
        .map(|&(level, path, slot)| (level, built::item(path, Some(slot))))
        .collect();
    let mut knight = built::knight();
    knight.abilities = [(1, crash, 1), (1, passive, 15)]
        .map(|(level, path, slot)| (level, built::item(path, Some(slot))))
        .into();
    let classes = [(0, knight), (6, mage)].into();
    let players =
        PlayerBuilder::from_parts(classes, vec![], vec![], BaseStats::of(Data::builtin()));
    let summon = AbilityUse {
        path: prefab_key(crash),
        components: vec![SUMMON_USE],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 5.0,
            width: 0.0,
            cost: 15.0,
            weapon: false,
            cooldown: 0.6,
            cast_modifiers: Vec::new(),
            release: 1,
            end_state: "idle".into(),
            height: 4.5,
            aim_marker: String::new(),
            use_target: true,
            scale: true,
            charges: 1,
        }),
        ..AbilityUse::default()
    };
    let effect = format!("{passive}_effect");
    let worn = wearing(passive, &[&effect]);
    // A particle effect (0x2C): a bare 0x1D2 with no shape is told to no one.
    let components = vec![BARE_EFFECT_COMPONENT, 0x2C];
    let bare = effect_prefab(&effect, components, f32::MIN, EffectDetail::Bare);
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([bare]));
    let mut uses = vec![summon, engine_cast(chill), engine_cast(ward), worn];
    adapt(&mut uses, &mut content);
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    let hub = Arc::new(entry::hub(players, Some(6)));
    let (f, to_alice, to_bob, joins) = two_players(hub, Some(6), content);
    let bar = f.host.ability_bar(SessionId(1)).unwrap();
    (f, to_alice, to_bob, bar, joins)
}

/// An ice mage's locked begin is cancelled, and its switches move its cooldowns and passive.
#[test]
fn ice_mage_locked_begin_cancels() {
    let (mut f, mut to_alice, mut to_bob, bar, [joined, seen]) = ice_mage_fixture();
    // At the joins, her passive's add in her f1, to both, bare: no source in its section 0, no
    // 0x0C.
    use libretrv_content::tables::{BARE_EFFECT_COMPONENT, prefab_key};
    let passive = prefab_key("abilities/zqmage/passive_effect");
    let form = vec![BARE_EFFECT_COMPONENT, libretrv_entity::wires::TAGS];
    let bare = |added: &Added| -> u64 {
        let [(id, path, wires, section)] = &added[..] else {
            panic!("{added:?}");
        };
        assert_eq!((path, wires, section), (&passive, &form, &vec![0, 5]));
        *id
    };
    let worn = bare(&f1_changes(&joined, 41).0);
    assert_eq!(bare(&f1_changes(&seen, 41).0), worn);
    let t0 = Instant::now();
    // At level 1 the self-cast unlocked at level 3 is locked: its begin is cancelled, to Alice
    // alone, with nothing spent.
    let (chill, item) = bar[2].clone();
    push(&f, begin(item, 1, &chill), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 1)]);
    assert!(drain(&mut to_bob).is_empty());
    // The summon, unlocked at level 1, starts: 15 of her 100 energy spent, its begin shown.
    let (crash, item) = bar[1].clone();
    push(&f, begin(item, 2, &crash), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    assert!(drain(&mut to_alice).contains(&protocol::set_combat_energy_local(41, 85)));
    assert!(drain(&mut to_bob).contains(&protocol::begin_interaction(41, item as i64)));
    // She buys the knight, whose bar holds the summon and the passive too: the summon's pending
    // cooldown completes with empty strings, its switch cooldown starts at 4 s and the passive
    // moves, for both.
    let crash = prefab_key(&crash);
    let bought = f.host.purchase_class(&mut f.store, SessionId(1), "knight");
    let bought = bought.unwrap().unwrap();
    assert!(bought.changed);
    let (told, seen) = (with_own(&bought, drain(&mut to_alice)), drain(&mut to_bob));
    let complete = protocol::cooldown_complete(41, bytes::Bytes::from(crash.clone()), "", "");
    assert!(told.contains(&complete));
    assert_eq!(cooldowns_started(&told, 41), [(crash.clone(), 4.0)]);
    let (added, removed) = f1_changes(&told, 41);
    assert_eq!(removed, [worn]);
    assert_eq!(f1_changes(&seen, 41), (added.clone(), vec![worn]));
    assert_ne!(bare(&added), worn);
    // Back to the ice mage: the summon's switch cooldown alone, at 4 s (the self-casts are
    // locked), and the passive again.
    let back = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let (told, seen) = (with_own(&back, drain(&mut to_alice)), drain(&mut to_bob));
    assert_eq!(cooldowns_started(&told, 41), [(crash, 4.0)]);
    let again = bare(&f1_changes(&told, 41).0);
    assert_eq!(bare(&f1_changes(&seen, 41).0), again);
    // The same class again tells nothing: no cooldown, no effect, no completion.
    let same = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(!same.changed);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
}

/// A class gem swaps its ability in place, and its removal swaps back.
#[test]
fn class_gem_swaps_ability() {
    use libretrv_content::tables::{AbilityUse, Prefabs, SWAP_COMPONENT, UseKind, prefab_key};
    use libretrv_world::abilities::AbilityInput;
    const GEM: &str = "item/gem/zq_swap_gem";
    const AUGMENT: &str = "abilities/gems/zqmage_swap";
    let [shot, kept, .., passive] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let (shards, passive_hl) = ("abilities/zqmage/shards", "abilities/zqmage/passive_hl");
    let unready = "abilities/zqmage/unready";
    let fixture = ice_mage_fixture_with(|uses, content| {
        uses.push(engine_shooter(shot));
        uses.push(AbilityUse {
            path: prefab_key(unready),
            components: vec![0x550],
            kind: UseKind::Other(0x550),
            slot_type: Some(1),
            ..AbilityUse::default()
        });
        uses.push(AbilityUse {
            slot_type: Some(17),
            ..engine_shooter(shards)
        });
        uses.push(AbilityUse {
            slot_type: Some(15),
            ..wearing(passive_hl, &[&format!("{passive}_effect")])
        });
        class_gem(uses, content, GEM, AUGMENT);
        let pairs = [(shot, shards), (passive, passive_hl), (kept, unready)];
        let swap = effect_prefab(AUGMENT, vec![SWAP_COMPONENT], -1.0, swaps(&pairs));
        let prefabs = content.prefabs.iter().cloned();
        content.prefabs = Prefabs::from_prefabs(prefabs.chain([wearing_bullet(), swap]));
    });
    let (mut f, mut to_alice, mut to_bob, bar, [joined, _]) = fixture;
    let [(worn, ..)] = f1_changes(&joined, 41).0[..] else {
        panic!("not one passive effect at the join");
    };
    // The bullets every player is shown.
    let fired = |messages: &[RawMessage]| {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns.count()
    };
    let shoot = |counter| AbilityInput::Shot {
        counter,
        origin: [0.0; 3],
        direction: [0.0, 1.0, 0.0],
    };
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let inputs = |f: &mut Fixture, inputs: Vec<(AbilityInput, u64)>| {
        for (input, at) in inputs {
            push(f, input, ms(at));
        }
        f.host.drain_inbox(&mut f.store, SessionId(1));
    };
    // Alice's basic attack is live and fires.
    let (basic, basic_id) = bar[0].clone();
    inputs(
        &mut f,
        vec![(begin(basic_id, 1, &basic), 0), (shoot(1), 10)],
    );
    drain(&mut to_alice);
    assert_eq!(fired(&drain(&mut to_bob)), 1);
    // She sockets the gem from her bag.
    let socket = gem_socket(&mut f, GEM);
    let GemRequest::Socket { slot: at, .. } = socket else {
        unreachable!("a socket request");
    };
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    // Each gets the bar and its bindings in one update, and the same effects added and removed.
    let swapped = |told: &[RawMessage], seen: &[RawMessage]| {
        for messages in [told, seen] {
            let bars: Vec<Vec<u64>> = messages
                .iter()
                .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
                .map(|m| update_components(m).into_iter().map(|(w, _)| w).collect())
                .filter(|wires: &Vec<u64>| wires.contains(&0x194))
                .collect();
            assert_eq!(bars, [vec![0x194, 0x84]]);
        }
        let (added, removed) = f1_changes(told, 41);
        assert_eq!(f1_changes(seen, 41), (added.clone(), removed.clone()));
        let added: Vec<(u64, String)> =
            added.into_iter().map(|(id, path, ..)| (id, path)).collect();
        (added, removed)
    };
    // The passive's effect moves, and the gem's goes on.
    let passive_effect = prefab_key(&format!("{passive}_effect"));
    let (added, removed) = swapped(&drain(&mut to_alice), &drain(&mut to_bob));
    let on_bar = f.host.usable_bar(SessionId(1)).unwrap();
    assert!(on_bar.iter().any(|(path, _)| *path == kept));
    assert!(!on_bar.iter().any(|(path, _)| *path == unready));
    assert_eq!(removed, [worn]);
    let [(moved, ref moved_path), (augment, ref augment_path)] = added[..] else {
        panic!("not two adds: {added:?}");
    };
    assert_eq!(
        [moved_path, augment_path],
        [&passive_effect, &prefab_key(AUGMENT)]
    );
    // The live basic attack's next shot fires nothing; `shards` begins and fires, and the
    // basic attack's begin is trvd's to cancel.
    let usable = f.host.usable_bar(SessionId(1)).unwrap();
    let held = |path: &str| usable.iter().find(|(p, _)| p == path).map(|(_, id)| *id);
    assert_eq!(held(&basic), None);
    let shards_id = held(shards).unwrap();
    inputs(&mut f, vec![(shoot(1), 200)]);
    assert_eq!(fired(&drain(&mut to_bob)), 0);
    let shards_begin = begin(shards_id, 2, shards);
    let basic_begin = begin(basic_id, 3, &basic);
    inputs(
        &mut f,
        vec![(shards_begin, 300), (shoot(2), 310), (basic_begin, 320)],
    );
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert!(seen.contains(&protocol::begin_interaction(41, shards_id as i64)));
    assert_eq!(fired(&seen), 1);
    assert!(told.contains(&protocol::cancel_interaction(41, 3)));
    // She takes the gem out while `shards` is live: the reverse, and its next shot fires nothing.
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (_, _, gem) = inventory
        .items()
        .find(|(kind, ..)| *kind == ContainerKind::Gems)
        .unwrap();
    let remove = GemRequest::Remove {
        index: 0,
        gem: gem.item.id.0 as i64,
        keep: true,
        target: at,
    };
    f.host
        .gem_request(&mut f.store, SessionId(1), remove)
        .unwrap();
    let (added, removed) = swapped(&drain(&mut to_alice), &drain(&mut to_bob));
    assert_eq!(removed, [augment, moved]);
    let [(_, ref back)] = added[..] else {
        panic!("not one add: {added:?}");
    };
    assert_eq!(back, &passive_effect);
    let (_, basic_id) = f.host.usable_bar(SessionId(1)).unwrap()[0].clone();
    let shards_begin = begin(shards_id, 4, shards);
    let basic_begin = begin(basic_id, 5, &basic);
    inputs(
        &mut f,
        vec![(shoot(2), 500), (shards_begin, 510), (basic_begin, 520)],
    );
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fired(&seen), 0);
    assert!(told.contains(&protocol::cancel_interaction(41, 4)));
    assert!(seen.contains(&protocol::begin_interaction(41, basic_id as i64)));
}

/// A summon of f13 0 summons at its end, and a switch cools the socketed swap's item.
#[test]
fn f13_0_summons_at_end() {
    use libretrv_content::tables::{
        AbilityUse, Prefab, Prefabs, SWAP_COMPONENT, Spawner, UseKind, prefab_key,
    };
    use libretrv_world::abilities::AbilityInput;
    const GEM: &str = "item/gem/zq_dance_gem";
    const AUGMENT: &str = "abilities/gems/zqmage_dance";
    const STAFF: &str = "abilities/zqmage/staff";
    const SWAPPED: &str = "abilities/zqmage/crash_gem";
    let fixture = ice_mage_fixture_with(|uses, content| {
        let dance = &mut uses[0];
        dance.components.push(0x146);
        dance.spawner = Some(Spawner {
            prefab: prefab_key(STAFF),
            ..Spawner::default()
        });
        let UseKind::Summon(summon) = &mut dance.kind else {
            panic!("not the summon");
        };
        summon.release = 0;
        (summon.count, summon.width, summon.use_target) = (2, 4.0, false);
        let mut swapped = AbilityUse {
            path: prefab_key(SWAPPED),
            slot_type: Some(1),
            ..dance.clone()
        };
        if let UseKind::Summon(summon) = &mut swapped.kind {
            summon.cooldown = 6.0;
        }
        uses.push(swapped);
        class_gem(uses, content, GEM, AUGMENT);
        let pair = swaps(&[(ICE_MAGE_BAR[1].1, SWAPPED)]);
        let swap = effect_prefab(AUGMENT, vec![SWAP_COMPONENT], -1.0, pair);
        let staff = Prefab {
            path: prefab_key(STAFF),
            components: vec![0x2E],
            ..Prefab::default()
        };
        let prefabs = content.prefabs.iter().cloned().chain([swap, staff]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
    });
    let (mut f, mut to_alice, mut to_bob, bar, _) = fixture;
    let staff = prefab_key(STAFF);
    let staves = |messages: &[RawMessage]| {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        (spawns.filter(|spawn| spawn.asset_path.as_deref() == Some(&staff))).count()
    };
    // Its begin and its aim summon nothing, its end both, which Bob is shown.
    let (dance, item) = bar[1].clone();
    let (direction, target) = ([1.0, 0.0, 0.0], [0.0; 3]);
    let aim = AbilityInput::Aim {
        counter: 1,
        direction,
        target,
    };
    let end = AbilityInput::End {
        counter: 1,
        path: dance.clone(),
        until: None,
    };
    let t0 = Instant::now();
    for (inputs, staves_told) in [(vec![begin(item, 1, &dance), aim], 0), (vec![end], 2)] {
        for input in inputs {
            push(&f, input, t0);
        }
        f.host.drain_inbox(&mut f.store, SessionId(1));
        assert_eq!(staves(&drain(&mut to_bob)), staves_told);
    }
    // She sockets the gem, buys the knight and switches back.
    let socket = gem_socket(&mut f, GEM);
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    // It is on her bar (`bar_id` finds it).
    bar_id(&f, SWAPPED);
    let bought = f.host.purchase_class(&mut f.store, SessionId(1), "knight");
    assert!(bought.unwrap().is_some_and(|switch| switch.changed));
    drain(&mut to_alice);
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let told = drain(&mut to_alice);
    assert_eq!(cooldowns_started(&told, 41), [(prefab_key(SWAPPED), 6.0)]);
}

/// Empowered Growth swaps in place for its effect's life, and the class gem's aura heals a friend.
#[test]
fn empowered_growth_and_aura_heal() {
    use libretrv_content::tables::{
        AbilityUse, Applies, ApplyEffects, EffectDetail, Filter, Finder, HealingParameters,
        MeleeShape, Prefabs, Pulse, SWAP_COMPONENT, SelfCast, UseKind, prefab_key,
    };
    const GEM: &str = "item/gem/zq_growth_gem";
    const EMPOWER: &str = "abilities/zqmage/empower";
    const SWAP: &str = "abilities/zqmage/empower_swap";
    const TRIGGER: &str = "abilities/gems/zq_growth_trigger";
    const AURA: &str = "abilities/gems/zq_growth_aura";
    const HEAL: &str = "abilities/gems/zq_growth_heal";
    let [shot, crash, ..] = ICE_MAGE_BAR.map(|(_, path, _)| path);
    let shards = "abilities/zqmage/shards";
    let effect = |path: &str, component, duration, detail| {
        effect_prefab(path, vec![component], duration, detail)
    };
    let fixture = ice_mage_fixture_with(|uses, content| {
        let mut grow = engine_cast(crash);
        if let UseKind::SelfCast(cast) = &mut grow.kind {
            *cast = SelfCast {
                effects: vec![prefab_key(EMPOWER)],
                cost: 0,
                ..cast.clone()
            };
        }
        uses[0] = AbilityUse {
            slot_type: Some(1),
            ..grow
        };
        uses.push(AbilityUse {
            slot_type: Some(17),
            ..engine_shooter(shards)
        });
        class_gem(uses, content, GEM, TRIGGER);
        let empower = EffectDetail::Apply(ApplyEffects {
            effects: vec![prefab_key(SWAP)],
            field_7: Vec::new(),
            held: true,
            ends_children: true,
            to_owner: false,
            ends_at_begin: false,
            delay: 0.0,
            icon: "ui/zq/empower.png".into(),
        });
        let swap = swaps(&[(shot, shards)]);
        let trigger = EffectDetail::Trigger(trigger(AURA, 1, 40.0));
        let aura = EffectDetail::Pulse(Pulse {
            applies: Applies {
                effect: prefab_key(HEAL),
                by_holder: true,
                ..Applies::default()
            },
            period: 1.5,
            at_holder: false,
            keeps_holder: false,
            shape: None,
            bone: String::new(),
            offset: [0.0; 3],
            delay: 1.0,
        });
        let heal = EffectDetail::Heal {
            heal: HealingParameters {
                health_share: 0.1,
                ..HealingParameters::default()
            },
            resets_save: false,
        };
        let mut aura = effect(AURA, 0x108, 12.0, aura);
        aura.components.push(0x1B0);
        aura.finder = Some(Box::new(Finder {
            count: 5,
            source: "Chunk".into(),
            shape: Some(MeleeShape::Sphere { radius: 7.0 }),
            bone: None,
            offset: [0.0; 3],
            types: vec![0, 44],
            everywhere: false,
            filter: Filter::class("Friendly"),
            sort: "None".into(),
            sort_types: Vec::new(),
        }));
        let prefabs = content.prefabs.iter().cloned().chain([
            wearing_bullet(),
            effect(EMPOWER, 0x5C, 2.0, empower),
            effect(SWAP, SWAP_COMPONENT, 3.0, swap),
            effect(TRIGGER, 0x12C, -1.0, trigger),
            aura,
            effect(HEAL, 0x1D6, 0.1, heal),
        ]);
        content.prefabs = Prefabs::from_prefabs(prefabs);
    });
    let (mut f, mut to_alice, mut to_bob, bar, _) = fixture;
    // Alice sockets the gem; Bob, 2 away, is hurt in a moment of PvP.
    let socket = gem_socket(&mut f, GEM);
    let actor = Actor::server();
    f.host
        .gem_request(&mut f.store, SessionId(1), socket)
        .unwrap();
    f.step(2, [2.0, 0.0, 0.0]);
    let hub = f.hub;
    for on in [true, false] {
        f.host
            .set_pvp(&mut f.store, actor, hub, on, Some("test"))
            .unwrap();
        if on {
            let now = Instant::now();
            assert_eq!(
                f.host
                    .strike(&mut f.store, SessionId(1), Strike::Ability, None, now),
                1
            );
        }
    }
    let most = f.host.registry.player_health(SessionId(2)).unwrap().max;
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The ids of the shot and `shards` on Alice's bar, and the bar updates among messages.
    let shot_key = prefab_key(shot);
    let ids = |f: &Fixture| {
        let usable = f.host.usable_bar(SessionId(1)).unwrap();
        let id = |path: &str| usable.iter().find(|(p, _)| *p == path).map(|(_, id)| *id);
        (id(&shot_key), id(shards))
    };
    let bars = |messages: &[RawMessage]| {
        let updates = messages
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let wires = updates.map(|m| update_components(m).into_iter().map(|(w, _)| w).collect());
        wires
            .filter(|wires: &Vec<u64>| wires.contains(&0x194))
            .collect::<Vec<_>>()
    };
    // Its begin swaps the shot for `shards` under a fresh id, in one update to each.
    let (shot_id, _) = ids(&f);
    let t0 = Instant::now();
    let (grow, item) = bar[1].clone();
    push(&f, begin(item, 1, &grow), t0);
    f.host.drain_inbox(&mut f.store, SessionId(1));
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(
        (bars(&told), bars(&seen)),
        (vec![vec![0x194, 0x84]], vec![vec![0x194, 0x84]])
    );
    let (none, shards_id) = ids(&f);
    assert!(none.is_none() && shards_id.is_some_and(|id| Some(id) != shot_id));
    // The aura heals Bob by 10 % of his most 1 s after it went on, at the tick after the begin,
    // and 1.5 s later; the swap goes back at the first tick past 2 s.
    let mut heals = Vec::new();
    let mut back = Vec::new();
    for ms in (40..=3_000).step_by(40) {
        f.host.think(&mut f.store, t0 + Duration::from_millis(ms));
        let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
        for event in told
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok())
        {
            if event.event_name == "QueueCombatText" {
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                heals.push((ms, params));
            }
        }
        if !bars(&told).is_empty() {
            back.push((ms, bars(&told), bars(&seen)));
        }
    }
    let amount = Param::Int64((most / 10.0).round() as i64);
    let text = vec![Param::Int64(41), Param::Int64(42), amount, Param::Int(5)];
    assert_eq!(heals, [(1_040, text.clone()), (2_560, text)]);
    let one = vec![vec![0x194, 0x84]];
    assert_eq!(back, [(2_040, one.clone(), one)]);
    let (again, gone) = ids(&f);
    assert!(gone.is_none() && again.is_some_and(|id| Some(id) != shot_id));
}
