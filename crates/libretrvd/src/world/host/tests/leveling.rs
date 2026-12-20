//! Class levels from kills and the abilities they unlock.

use super::*;

/// A kill that takes a class up a level is stored and shown, and pays the level's mastery; at 20
/// also its milestone's and the level skin's it reaches.
#[test]
fn level_up_kill_is_stored() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{BaseStats, PlayerBuilder};
    use libretrv_content::tables::{MasteryTable, collection_type};
    use libretrv_store::Character;
    use libretrv_world::progress::XP_TO_NEXT;

    // Every class the fixture's knight with a level skin at 20, as the class files name theirs.
    const LEVEL_SKIN: &str = "zq_lvl3";
    let mut knight = built::knight();
    knight.look.skins.insert(20, LEVEL_SKIN.to_owned());
    let skin = knight.skins["zq_lvl1"].clone();
    knight.skins.insert(LEVEL_SKIN.to_owned(), skin);
    let classes = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| (*number, knight.clone()));
    let dodge = vec![built::item("ability_dodge", Some(20))];
    let stats = BaseStats::of(libretrv_world::data::Data::builtin());
    let players = PlayerBuilder::from_parts(classes.collect(), dodge, Vec::new(), stats);
    // The sources ClassLevel's, ClassLevel20Milestone's and Skin's points (the 103-457
    // track), a level far off, so the mastery level stays.
    let mut content = (*tables::placeholder()).clone();
    content.mastery = MasteryTable {
        deltas: vec![0, 1_000_000],
        level_rewards: vec![Vec::new(); 2],
        points: BTreeMap::from([(5, 35), (8, 15), (9, 125)]),
        ..MasteryTable::default()
    };
    let fourth = mastery_grant(&content.mastery, (8, 1), 4, "");
    let wanted = [
        mastery_grant(&content.mastery, (8, 1), 20, ""),
        mastery_grant(&content.mastery, (9, 1), 20, ""),
        mastery_grant(&content.mastery, (5, 1), collection_type::SKIN, LEVEL_SKIN),
    ];
    let entry = Arc::new(entry::hub(players, None));
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let xp = &libretrv_world::data::Data::builtin().tuning().xp;
    let kill = xp.slowed(f64::from(xp.kill[0]));
    let (_, _) = f.join(1, alice, 41);
    let wire = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    f.host.leave(&mut f.store, SessionId(1));
    let class_id = u32::try_from(wire).unwrap();
    // Alice's class stands a Novice kill short of the level after `level` in the store.
    let stand = |f: &mut Fixture, level: u32| {
        let character = Character {
            class_id,
            level,
            xp: i64::from(XP_TO_NEXT[level as usize] - kill),
            prestige: 0,
            gear: None,
        };
        let mut profile = f.store.profile();
        profile.upsert_character_local(alice, &character).unwrap();
    };
    // Alice beside a fae and Bob past the kill's reach, so its experience is Alice's alone.
    let beside_a_fae = |f: &mut Fixture| {
        let mob = fae_beside(f, alice);
        f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
        let reach = libretrv_world::data::Data::builtin().loot().near.reach;
        f.moved(2, [mob[0] - 1.0 - reach - 5.0, mob[1], mob[2]]);
    };
    // Alice's abilities until the fae dies: the frames of the kill to each.
    let killed = |f: &mut Fixture, to_alice: &mut OutboxReader, to_bob: &mut OutboxReader| {
        let now = Instant::now();
        for _ in 0..10 {
            f.host
                .strike(&mut f.store, SessionId(1), Strike::Ability, None, now);
            let own = drain_frames(to_alice);
            let seen = drain_frames(to_bob);
            if own.len() >= 2 {
                return (own, seen);
            }
        }
        panic!("no kill within ten abilities");
    };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let changed = |message: &RawMessage| -> Vec<u64> {
        let components = update_components(message);
        components.iter().map(|(wire, _)| *wire).collect()
    };

    // From 3 to 4: the level up changes her class progression alone, so Bob sees only the level
    // up, and the level's mastery alone pays.
    stand(&mut f, 3);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    beside_a_fae(&mut f);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let (own, seen) = killed(&mut f, &mut to_alice, &mut to_bob);
    assert_eq!(
        names(&own[1]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(changed(&own[1][2]), [0x14]);
    assert_eq!(names(&seen[1]), ["ApplyLevelUpEffects"]);
    assert_eq!(mastery_granted(&own[2]), [fourth]);
    f.host.leave(&mut f.store, SessionId(2));
    f.host.leave(&mut f.store, SessionId(1));

    // From 19 to 20.
    stand(&mut f, 19);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // The entry read it.
    assert_eq!(f.host.level(SessionId(1)), 19);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile.progress_of(wire),
        libretrv_world::Progress::at(19, XP_TO_NEXT[19] - kill)
    );
    beside_a_fae(&mut f);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let embedded_before = f.host.own_ids(EntityId(41)).embedded;
    let (own, seen) = killed(&mut f, &mut to_alice, &mut to_bob);
    // The kill, then GrantExperience, the level up and what level 20 changes in place: her class
    // progression and the level skin she wears now.
    assert_eq!(
        names(&own[1]),
        ["GrantExperience", "ApplyLevelUpEffects", update.as_str()]
    );
    assert_eq!(changed(&own[1][2]), [0x14, 0x1ac, 0x178]);
    // Bob sees the level up and her skin.
    assert_eq!(names(&seen[1]), ["ApplyLevelUpEffects", update.as_str()]);
    // Her own client then gets the mastery of the level, its milestone and the level skin, in that
    // order, and her 0x1C4.
    assert_eq!(mastery_granted(&own[2]), wanted);
    assert_eq!(names(&own[2]).last(), Some(&update));
    // Then both get her new stats: the class progression's modifiers of level 20.
    for frame in [&own[3], &seen[2]] {
        assert_eq!(names(frame), [update.as_str()]);
        assert_eq!(changed(&frame[0]), [0x0e]);
    }
    // Every item keeps its id: an ability that runs stays the entity the client holds.
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, embedded_before);
    assert_eq!(f.host.level(SessionId(1)), 20);
    let stored = |f: &mut Fixture| -> Vec<(u32, u32, i64)> {
        let rows = f.store.profile().load(alice).unwrap().characters;
        rows.into_iter()
            .map(|row| (row.value.class_id, row.value.level, row.value.xp))
            .collect()
    };
    // A level up is stored at once, with no flush, before the mastery it pays.
    assert_eq!(stored(&mut f), [(class_id, 20, 0)]);
}

#[test]
fn level_up_unlocks_ability() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{BaseStats, PlayerBuilder};
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_store::Character;

    // Every class the fixture's knight with a fourth ability (slot type 18) from level 4.
    let mut knight = built::knight();
    knight
        .abilities
        .push((4, built::item("abilities/zq/fourth", Some(18))));
    let classes = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| (*number, knight.clone()))
        .collect();
    let players = PlayerBuilder::from_parts(
        classes,
        vec![built::item("ability_dodge", Some(20))],
        Vec::new(),
        BaseStats::of(Data::builtin()),
    );
    let mut f = Fixture::with_hub_entry(Arc::new(entry::hub(players, None)), None, 500);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    // Alice's class stands 2 short of level 4 in the store.
    f.join(1, alice, 41);
    let wire = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    f.host.leave(&mut f.store, SessionId(1));
    f.store
        .profile()
        .upsert_character_local(
            alice,
            &Character {
                class_id: u32::try_from(wire).unwrap(),
                level: 3,
                xp: 118,
                prestige: 0,
                gear: None,
            },
        )
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let mob = fae_beside(&mut f, alice);
    f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let before = f.host.own_ids(EntityId(41)).embedded;
    // An Other is heard where the bar binds it: the dodge at 20, the locked fourth and a block from
    // the bag at none, the fourth at 18 once unlocked.
    let slots = ["ability_dodge", "abilities/zq/fourth", "placeable/block/zq"];
    let slots = slots.map(|path| f.host.bar_slot_type(SessionId(1), path));
    assert_eq!(slots, [Some(20), None, None]);
    // The patched slot's item: its path and id.
    let unlocked = |body: &[u8]| -> Vec<(u64, String, i64, bool)> {
        ComponentView::parse_delta(0x194, body)
            .unwrap()
            .patch(0, 0)
            .unwrap()
            .entries
            .into_iter()
            .map(|(slot, change)| match change {
                Change::Update(Val::Obj(held)) => match held.get(0, 0) {
                    Some(Val::Prefab {
                        path,
                        id,
                        overrides,
                    }) => (
                        slot,
                        path.clone(),
                        *id,
                        overrides.iter().any(|(wire, _)| *wire == 0x68),
                    ),
                    other => panic!("slot {slot}: {other:?}"),
                },
                other => panic!("slot {slot}: {other:?}"),
            })
            .collect()
    };
    for _ in 0..10 {
        f.host.strike(
            &mut f.store,
            SessionId(1),
            Strike::Ability,
            None,
            Instant::now(),
        );
        let own = drain_frames(&mut to_alice);
        let seen = drain_frames(&mut to_bob);
        if own.len() < 2 {
            continue;
        }
        // The fourth ability comes unlocked under a fresh id, its slot type bound to its slot
        // again; Bob's view the same, without the class progression. Every other id stays.
        let after = f.host.own_ids(EntityId(41)).embedded;
        assert_eq!(after.len(), before.len());
        let changed: Vec<usize> = (0..before.len())
            .filter(|&r| before[r] != after[r])
            .collect();
        assert_eq!(changed, [2]);
        let fourth = f.host.bar_slot_type(SessionId(1), "abilities/zq/fourth");
        assert_eq!(fourth, Some(18));
        let fresh = i64::try_from(after[2]).unwrap();
        let mine = update_components(&own[1][2]);
        let theirs = update_components(&seen[1][1]);
        let wires = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
            components.iter().map(|(wire, _)| *wire).collect()
        };
        assert_eq!(wires(&mine), [0x194, 0x84, 0x14]);
        assert_eq!(wires(&theirs), [0x194, 0x84]);
        for components in [&mine, &theirs] {
            assert_eq!(
                unlocked(&components[0].1),
                [(2, "abilities/zq/fourth".to_owned(), fresh, false)]
            );
        }
        return;
    }
    panic!("no kill within ten abilities");
}
