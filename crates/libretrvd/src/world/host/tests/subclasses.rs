//! Passives and subclasses.

use super::*;

/// A listed class's 0x12A passive P that level 3 unlocks, in place of a stand-in P0 that level
/// takes away, is worn from a level set to 3 and taken off at 2.
#[test]
fn level_passive_follows_level() {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, Effect, EffectBase, EffectDetail,
        ITEM_EFFECTS_USE, ItemEffects, Prefab, Prefabs, UseKind, prefab_key,
    };
    use libretrv_world::progress::ProgressChange;
    const P0: &str = "abilities/zq/p0";
    const P: &str = "abilities/zq/p";
    const MARK: &str = "abilities/zq/p_effect";
    let mut class = built::knight();
    class.abilities = vec![
        (1, built::item(P0, Some(15))),
        (3, built::item(P, Some(15))),
    ];
    class.look.removed = [(3, vec![P0.to_owned()])].into();
    let classes = [(0, built::knight()), (16, class)].into();
    let base = BaseStats::of(Data::builtin());
    let players = PlayerBuilder::from_parts(classes, vec![], vec![], base);
    let worn = AbilityUse {
        path: prefab_key(P),
        components: vec![ITEM_EFFECTS_USE],
        slot_type: Some(15),
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(MARK)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let detail = EffectDetail::Bare;
    let mark = Prefab {
        path: prefab_key(MARK),
        components: vec![BARE_EFFECT_COMPONENT],
        effect: Some(Effect {
            component: BARE_EFFECT_COMPONENT,
            base,
            detail,
        }),
        ..Prefab::default()
    };
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([mark]));
    content.abilities = AbilityUses::from_uses(vec![worn])
        .with_class("bard", [P])
        .with_readiness(&content.prefabs);
    let hub = Arc::new(entry::hub(players, Some(16)));
    let mut f = Fixture::start_with_content(None, hub, Some(16), FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let mut set = |f: &mut Fixture, level| {
        let admin = Actor::Admin { uid: 1, pid: 1 };
        let set = ProgressChange::SetLevel(level);
        f.host
            .change_progress(&mut f.store, admin, "level.set", alice, None, set)
            .unwrap();
        drain(&mut to_alice);
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| effect.prefab.clone()).collect::<Vec<_>>()
    };
    assert_eq!(set(&mut f, 3), [prefab_key(MARK)]);
    assert!(set(&mut f, 2).is_empty());
}

/// A subclass from the Subclasses window. It is checked when it arrives with nothing sent or
/// changed, then answered and shown in 0x14 f8 and the stats. It is kept over a relog, refused for
/// a class not owned, and named by each class switch.
#[test]
fn subclass_choice_is_stored() {
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{ClassGear, Modifier};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::subclass::SubclassRefusal;

    // Knights, gunslingers and solarions; new ones start as knights and own what they are given.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 1, 17]), Some(0)));
    let light = |amount| Modifier {
        stat: 39,
        op: 1,
        amount,
        label: "subclassLightTierI".into(),
        flags: 3,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let solarion = ClassGear {
        subclass_stats: [(1, vec![light(5.0)]), (10, vec![light(10.0)])].into(),
        ..ClassGear::default()
    };
    let mut world = Arc::unwrap_or_clone(tables::placeholder());
    world.class_gear = [("solarion".to_owned(), solarion)].into();
    let mut f = Fixture::start_with_content(None, content, Some(0), FIRST_ID, Arc::new(world));
    let alice = f.account("Alice");
    let mut profile = f.store.profile();
    for key in ["knight", "solarion"] {
        profile.grant_class_local(alice, key).unwrap();
    }
    let character = Character {
        class_id: 17,
        level: 10,
        xp: 0,
        prestige: 0,
        gear: None,
    };
    profile.upsert_character_local(alice, &character).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let f8 = |f: &mut Fixture| {
        let profile = f.host.player_profile(&mut f.store, alice_s).unwrap();
        let body = f.host.entry.class_progress(&profile).unwrap();
        match ComponentView::parse(0x14, &body).unwrap().field(8) {
            Some(Val::List(entries)) => entries,
            other => panic!("f8 {other:?}"),
        }
    };
    let light_of = |f: &Fixture| f.host.registry().stats(alice_s).unwrap().value(39);
    assert_eq!(f8(&mut f), vec![Val::Int(-1); 18]);
    let power_rank = f.host.registry().power_rank(alice_s).unwrap();

    // Taken when it arrives: nothing is sent or changed until its answer.
    let now = Instant::now();
    f.host
        .check_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(light_of(&f), 0.0);
    // The answer: the subclass named, then 0x14 with f8 and the stats in one update, 5 + 10 Light
    // and 30 power rank under `subclassmods`.
    let frame = f
        .host
        .set_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    assert_eq!(frame[0], protocol::subclass_reply(41, 17));
    let own: Vec<u64> = update_components(&frame[1])
        .iter()
        .map(|(wire, _)| *wire)
        .collect();
    assert_eq!(own, [0x14, 0x0e]);
    assert_eq!(f8(&mut f)[0], Val::Int(17));
    assert_eq!(light_of(&f), 15.0);
    assert_eq!(f.host.registry().power_rank(alice_s), Some(power_rank + 30));

    // Refused: again within 0.5 s, a class not owned.
    let later = now + Duration::from_secs(1);
    let refused =
        |f: &mut Fixture, asked, at| f.host.check_subclass(&mut f.store, alice_s, asked, at);
    assert!(matches!(
        refused(&mut f, (0, 17), now),
        Err(SubclassRefused::Refused(SubclassRefusal::Unchanged))
    ));
    assert!(matches!(
        refused(&mut f, (17, 0), now),
        Err(SubclassRefused::Refused(SubclassRefusal::TooSoon))
    ));
    assert!(matches!(
        refused(&mut f, (0, 1), later),
        Err(SubclassRefused::Refused(SubclassRefusal::NotOwned(_)))
    ));

    // A switch names the new class's subclass: none for the solarion, the solarion back.
    let away = f.host.switch_class(&mut f.store, alice_s, 17).unwrap();
    assert_eq!((away.subclass, light_of(&f)), (-1, 0.0));
    let back = f.host.switch_class(&mut f.store, alice_s, 0).unwrap();
    assert_eq!((back.subclass, light_of(&f)), (17, 15.0));

    // Kept over a relog.
    f.host.leave(&mut f.store, alice_s);
    let (_, _) = f.join(1, alice, 41);
    assert_eq!(f8(&mut f)[0], Val::Int(17));
    assert_eq!(light_of(&f), 15.0);
}

/// The subclass's passive on the bar: at its own slot, bound at slot type 34, worn to every player
/// of the world. A switch tells its cooldowns apart from its update, and none for the passive. A
/// `SetSubclass` replaces that slot alone, answered in one update in the official order. The
/// passive's tier follows the subclass's own power rank.
#[test]
fn subclass_passive_takes_slot() {
    use crate::world::content::PlayerBuilder;
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{
        APPLY_EFFECTS_COMPONENT, AbilityUse, AbilityUses, ApplyEffects, BARE_EFFECT_COMPONENT,
        Condition, Effect, EffectBase, EffectDetail, ITEM_EFFECTS_USE, ItemEffects, Prefab,
        Prefabs, REQUIREMENTS_COMPONENT, Requirements, UseKind, prefab_key,
    };
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::stats::{Granted, power_rank_modifier};

    // The install's names: each passive wears a chooser of two tiers, one per power rank band.
    const GUNSLINGER: &str = "abilities/subclass/gun_slinger/gun_slinger";
    const GS_CHOOSER: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier_chooser";
    const KNIGHT: &str = "abilities/subclass/knight/knight";
    const KN_CHOOSER: &str = "abilities/subclass/knight/knight_defense_effect_tier_chooser";
    const KN_TIER1: &str = "abilities/subclass/knight/knight_effect_defense_tier1";
    const KN_TIER2: &str = "abilities/subclass/knight/knight_effect_defense_tier2";
    const GS_TIER1: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier1";
    const GS_TIER2: &str = "abilities/subclass/gun_slinger/gun_slinger_effect_tier2";
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    // Each tier and the gunslinger's chooser have a shape (0x2C), so their holder's clients are
    // told of them, as of the install's; the knight's chooser has none.
    let held = |path: &str, component, detail, band: Option<(i64, i64, i64)>| Prefab {
        path: prefab_key(path),
        components: [component]
            .into_iter()
            .chain((band.is_some() || path == GS_CHOOSER).then_some(0x2c))
            .chain(band.map(|_| REQUIREMENTS_COMPONENT))
            .collect(),
        effect: Some(Effect {
            component,
            base: base.clone(),
            detail,
        }),
        requirements: band.map(|(low, high, mode)| Requirements {
            conditions: vec![Condition::SubclassPowerRank { low, high, mode }],
            of_controller: false,
        }),
        ..Prefab::default()
    };
    let chooser = |path, tiers: [&str; 2]| {
        let list = ApplyEffects {
            effects: tiers.map(prefab_key).to_vec(),
            held: true,
            ends_children: true,
            ..ApplyEffects::default()
        };
        held(
            path,
            APPLY_EFFECTS_COMPONENT,
            EffectDetail::Apply(list),
            None,
        )
    };
    let tier = |path, band| held(path, BARE_EFFECT_COMPONENT, EffectDetail::Bare, Some(band));
    let passive = |path: &str, chooser: &str| AbilityUse {
        path: prefab_key(path),
        components: vec![ITEM_EFFECTS_USE],
        slot_type: Some(34),
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(chooser)],
            casts: true,
        }),
        ..AbilityUse::default()
    };
    let mut content = (*tables::placeholder()).clone();
    let chain = [
        chooser(GS_CHOOSER, [GS_TIER1, GS_TIER2]),
        tier(GS_TIER1, (0, 4_999, 1)),
        tier(GS_TIER2, (5_000, 9_999, 2)),
        chooser(KN_CHOOSER, [KN_TIER1, KN_TIER2]),
        tier(KN_TIER1, (0, 4_999, 1)),
        tier(KN_TIER2, (5_000, 9_999, 2)),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(chain));
    content.abilities = AbilityUses::from_uses(vec![
        passive(GUNSLINGER, GS_CHOOSER),
        passive(KNIGHT, KN_CHOOSER),
    ])
    .with_subclass_passive("gunslinger", GUNSLINGER)
    .with_subclass_passive("knight", KNIGHT)
    .with_readiness(&content.prefabs);
    // Knights, gunslingers and solarions, the first two with their passives.
    let classes = [0, 1, 17].map(|class| {
        let mut body = built::knight_of(class);
        body.subclass_item = [(0, KNIGHT), (1, GUNSLINGER)]
            .into_iter()
            .find(|(of, _)| *of == class)
            .map(|(_, path)| built::item(path, Some(34)));
        (class, body)
    });
    let generic = vec![
        built::item("ability_dodge", Some(20)),
        built::item("abilities/jump/multi", Some(40)),
    ];
    let base_stats = BaseStats::of(Data::builtin());
    let players = PlayerBuilder::from_parts(classes.into(), generic, vec![], base_stats);
    let hub = Arc::new(entry::hub(players, Some(0)));
    let mut f = Fixture::start_with_content(None, hub, Some(0), FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mut profile = f.store.profile();
    for key in ["knight", "gunslinger", "solarion"] {
        profile.grant_class_local(alice, key).unwrap();
    }
    let character = Character {
        class_id: 17,
        level: 10,
        xp: 0,
        prestige: 0,
        gear: None,
    };
    profile.upsert_character_local(alice, &character).unwrap();
    // A knight and a solarion, each with a gunslinger subclass.
    let kept = BTreeMap::from([(0_i64, 1_i64), (17, 1)]);
    let key = super::super::subclass::SUBCLASSES_KEY;
    f.host.store_extra(&mut f.store, alice, key, &kept).unwrap();
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let on_alice = |f: &Fixture| -> Vec<String> {
        let instance = f.host.registry().instance(f.hub).unwrap();
        let on = instance.effects().on(libretrv_world::EntityId(41));
        on.map(|effect| effect.prefab.clone()).collect()
    };
    let bar = |f: &Fixture| f.host.usable_bar(alice_s).unwrap();
    let bound = |f: &mut Fixture| {
        let profile = f.host.player_profile(&mut f.store, alice_s).unwrap();
        let body = f
            .host
            .entry
            .players()
            .equipment_body(&profile, None)
            .unwrap();
        match ComponentView::parse(0x84, &body).unwrap().field(0) {
            Some(Val::List(bindings)) => bindings[34].clone(),
            other => panic!("0x84 f0 {other:?}"),
        }
    };
    let slot_of = |bar: &[(String, u64)], path: &str| bar.iter().position(|(p, _)| p == path);

    // The gunslinger's passive at a slot of its own, bound at slot type 34, its chooser and tier
    // worn (in the entity Bob is shown).
    let joined = bar(&f);
    let at = slot_of(&joined, GUNSLINGER).expect("the passive on the bar");
    // Bar slot 5, after two class abilities, two generic ones and the launcher's: global slot 405
    // (`FUN_1408d5060`).
    assert_eq!(bound(&mut f), Val::Int(405));
    let worn = on_alice(&f);
    assert!(worn.contains(&prefab_key(GS_CHOOSER)) && worn.contains(&prefab_key(GS_TIER1)));
    assert!(!worn.contains(&prefab_key(GS_TIER2)), "{worn:?}");

    // A switch to the solarion of the same subclass keeps the passive and its id.
    let switch = f.host.switch_class(&mut f.store, alice_s, 17).unwrap();
    assert_eq!(switch.subclass, 1);
    let switched = bar(&f);
    assert_eq!(
        switched[slot_of(&switched, GUNSLINGER).unwrap()],
        joined[at]
    );
    let own = update_components(&switch.own_update().unwrap());
    assert!(own.iter().all(|(wire, _)| *wire != 0x112));
    let told = with_own(&switch, drain(&mut to_alice));
    let started = cooldowns_started(&told, 41);
    assert!(
        started
            .iter()
            .all(|(path, _)| *path != prefab_key(GUNSLINGER))
    );

    // The knight as its subclass: that slot alone takes the knight's passive under a fresh id,
    // and Bob is told of its effects.
    drain(&mut to_bob);
    let now = Instant::now() + Duration::from_secs(1);
    f.host
        .check_subclass(&mut f.store, alice_s, (17, 0), now)
        .unwrap();
    let frame = f
        .host
        .set_subclass(&mut f.store, alice_s, (17, 0), now)
        .unwrap();
    // One update after the reply, in the official answer's order; neither subclass
    // has stat rows here, so no 0x0E follows the effects.
    let mut own: Vec<u64> = update_components(&frame[1])
        .iter()
        .map(|(w, _)| *w)
        .collect();
    own.dedup();
    assert_eq!((frame.len(), own), (2, vec![0x194, 0x84, 0x14, 0x102]));
    let (added, _) = f1_patches(&drain(&mut to_bob), 41);
    let added: Vec<&str> = added.iter().map(|(_, path, _)| path.as_str()).collect();
    assert_eq!(added, [prefab_key(KN_TIER1)]);
    let chosen = bar(&f);
    let (path, id) = &chosen[slot_of(&chosen, KNIGHT).expect("the knight's passive")];
    assert!(path == KNIGHT && !switched.iter().any(|(_, old)| old == id));
    let others = |bar: &[(String, u64)]| -> Vec<(String, u64)> {
        let others = bar.iter().filter(|(p, _)| p != GUNSLINGER && p != KNIGHT);
        others.cloned().collect()
    };
    assert_eq!(others(&chosen), others(&switched));
    // Its tier by the knight's own power rank, under 5,000, then past it.
    let rank = f
        .host
        .registry()
        .class_power_rank(alice_s, ClassId(0))
        .unwrap();
    assert!(rank < 5_000, "{rank}");
    let worn = on_alice(&f);
    assert!(!worn.contains(&prefab_key(GS_CHOOSER)), "{worn:?}");
    assert!(worn.contains(&prefab_key(KN_TIER1)) && !worn.contains(&prefab_key(KN_TIER2)));
    let raised = vec![power_rank_modifier(5_000, "zq_bonus")];
    let events = (f.host.registry).set_granted(alice_s, Granted::Bonuses, raised);
    f.host.route(events.unwrap(), None);
    let worn = on_alice(&f);
    assert!(worn.contains(&prefab_key(KN_TIER2)) && !worn.contains(&prefab_key(KN_TIER1)));
    assert!(worn.contains(&prefab_key(KN_CHOOSER)), "{worn:?}");
}
