//! Allies, styles, rides and costumes.

use super::*;

/// The fastest a client lets `ally` move after the spawn and updates among `messages`: its stat 8,
/// MovementSpeed, as the client computes it ([`libretrv_world::stats::StatSheet::value`],
/// `FUN_1408f35b0`) from the ally's 0x0E as its updates leave it, times 0.1
/// (`FUN_140775c10`).
fn ally_top_speed(messages: &[RawMessage], ally: u64) -> f32 {
    use libretrv_content::tables::Modifier;
    use libretrv_entity::{Change, ComponentView, Val};
    use libretrv_world::stats::{STAT_COUNT, Source, StatSheet};
    let mut base = 0.0;
    let mut modifiers: BTreeMap<u64, Modifier> = BTreeMap::new();
    let about = |m: &&RawMessage| m.field(0).and_then(|f| f.value.as_int()) == Some(ally.into());
    for message in messages.iter().filter(about) {
        let spawned = message.type_id == wire::WorldSpawnEntity::TYPE_ID;
        if !spawned && message.type_id != wire::WorldEntityUpdate::TYPE_ID {
            continue;
        }
        for (_, body) in update_components(message)
            .into_iter()
            .filter(|(w, _)| *w == 0x0E)
        {
            let stats = ComponentView::parse_delta(0x0E, &body).unwrap();
            let stat = stats.patch(0, 0).into_iter().flat_map(|p| p.entries);
            if let Some((_, Change::Update(Val::F32(speed)))) = stat.into_iter().find(|e| e.0 == 8)
            {
                base = speed;
            }
            let Some(changed) = stats.patch(0, 1) else {
                continue;
            };
            for key in changed.removed {
                modifiers.remove(&key);
            }
            for (key, change) in changed.entries {
                let Change::Replace(Val::Obj(entry)) = change else {
                    panic!("a fresh modifier: {change:?}");
                };
                let int = |field, default| match entry.get(0, field) {
                    Some(Val::Int(value)) => *value,
                    _ => default,
                };
                let label = match entry.get(0, 3) {
                    Some(Val::Str(label)) => label.clone(),
                    _ => String::new(),
                };
                let amount = match entry.get(0, 2) {
                    Some(Val::F32(amount)) => *amount,
                    _ => 0.0,
                };
                let modifier = Modifier {
                    stat: int(0, 0),
                    op: int(1, 0),
                    amount,
                    label,
                    flags: int(5, Modifier::DEFAULT_FLAGS),
                    depth_factor: 0.0,
                    depth_mode: 0,
                    added: 0.0,
                };
                modifiers.insert(key, modifier);
            }
        }
    }
    let mut stats = [0.0; STAT_COUNT];
    stats[8] = base;
    let mut sheet = StatSheet::new(stats);
    for (key, modifier) in modifiers {
        // An effect's source holds its modifier as it is, unmerged.
        sheet.set(Source::Effect(key), vec![modifier]);
    }
    sheet.value(8) * 0.1
}

/// An ally follows its player for everyone and goes when taken off or when its player leaves.
#[test]
fn ally_follows_player() {
    use crate::world::content::{ALLY_KIND, SYNTHETIC_MARK};
    use libretrv_content::tables::{Equip, ItemCatalog, ItemDef, PowerRankTable};

    let pet = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}");
    let npc = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}_npc");
    let items = ItemCatalog::from_items(
        (1..=2)
            .map(|n| ItemDef {
                category: "Collections".into(),
                equip: Some(Equip {
                    slot_type: 11,
                    modifiers: Vec::new(),
                    power_rank_key: 401,
                    class: -1,
                }),
                ally_npc: Some(format!("{}.prefab", npc(n))),
                ..ItemDef::new(&pet(n))
            })
            .collect(),
    );
    let content = Arc::new(
        Arc::unwrap_or_clone(tables::placeholder())
            .with_items(items)
            .with_power_ranks(PowerRankTable {
                rows: [(401, 20)].into(),
            }),
    );
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    for account in [alice, bob, carol] {
        f.own_all(account);
    }
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let spawned_npc = |frames: &[Vec<RawMessage>]| -> Vec<(u64, String)> {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID)
            .filter_map(|m| {
                let entity = u64::try_from(m.field(0)?.value.as_int()?).ok()?;
                let path = m.field(2)?.value.as_bytes()?;
                Some((entity, String::from_utf8_lossy(path).into_owned()))
            })
            .collect()
    };
    let gone = |frames: &[Vec<RawMessage>]| -> Vec<u64> {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldEntityPosition::TYPE_ID)
            .filter_map(|m| u64::try_from(m.field(0)?.value.as_int()?).ok())
            .collect()
    };
    let before = f.host.registry().power_rank(SessionId(1)).unwrap();
    // No ally until one is chosen.
    assert!(
        f.host
            .registry()
            .ally_of(SessionId(1), Instant::now())
            .is_none()
    );
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(1))
        .unwrap();
    let seen_by_bob = drain_frames(&mut to_bob);
    let seen = spawned_npc(&seen_by_bob);
    let [(ally, path)] = &seen[..] else {
        panic!("one ally spawn: {seen:?}");
    };
    assert_eq!(path, &npc(1));
    assert_eq!(spawned_npc(&drain_frames(&mut to_alice)), seen);
    assert_eq!(
        f.host.registry().power_rank(SessionId(1)),
        Some(before + 20),
        "its power rank under Pet"
    );
    // Alice walks off at 7 blocks a second: her ally is sent after her at her speed, and Bob's
    // client lets it go that fast, as Carol's does at her join.
    let spawn = f.spawn;
    f.moved_at(1, [spawn[0], spawn[1], spawn[2] + 10.0], [0.0, 0.0, 7.0]);
    f.host.think(&mut f.store, Instant::now());
    let mut bobs: Vec<RawMessage> = seen_by_bob.into_iter().flatten().collect();
    bobs.extend(drain(&mut to_bob));
    let (_, direct) = f.join(3, carol, 43);
    assert!(
        spawned_npc(std::slice::from_ref(&direct))
            .iter()
            .any(|(id, _)| id == ally)
    );
    for messages in [&bobs, &direct] {
        let top = ally_top_speed(messages, *ally);
        let sent = messages
            .iter()
            .filter_map(set_velocity_of)
            .filter(|(entity, _)| entity == ally)
            .map(|(_, [x, _, z])| x.hypot(z))
            .next_back();
        assert!(
            sent.is_some_and(|sent| (sent - top).abs() < 1e-3 && (sent - 7.0).abs() < 1e-3),
            "sent {sent:?}, the client's top speed {top}"
        );
    }
    // Alice stops short of it: it walks on at a mob's walk, which Bob's client lets it go only
    // with the mob's MovementSpeed its spawn gave it.
    f.moved_at(1, [spawn[0], spawn[1], spawn[2] + 10.0], [0.0; 3]);
    f.host
        .think(&mut f.store, Instant::now() + Duration::from_millis(50));
    bobs.extend(drain(&mut to_bob));
    let top = ally_top_speed(&bobs, *ally);
    let walked = bobs
        .iter()
        .filter_map(set_velocity_of)
        .filter(|(entity, _)| entity == ally)
        .map(|(_, [x, _, z])| x.hypot(z))
        .next_back();
    let walk = libretrv_world::allies::walk_speed(Data::builtin());
    assert!(
        walked.is_some_and(|walked| (walked - top).abs() < 1e-3 && (walked - walk).abs() < 1e-3),
        "walked {walked:?}, the client's top speed {top}"
    );
    // Another ally replaces it; taking that one off leaves none.
    drain(&mut to_bob);
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(2))
        .unwrap();
    let frames = drain_frames(&mut to_bob);
    assert_eq!(gone(&frames), [*ally]);
    let next = spawned_npc(&frames);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].1, npc(2));
    f.host
        .unequip_collectable(&mut f.store, SessionId(1), ALLY_KIND, &pet(2))
        .unwrap();
    assert_eq!(gone(&drain_frames(&mut to_bob)), [next[0].0]);
    assert!(
        f.host
            .registry()
            .ally_of(SessionId(1), Instant::now())
            .is_none()
    );
    assert_eq!(f.host.registry().power_rank(SessionId(1)), Some(before));
    // Chosen again, it goes when Alice leaves.
    f.host
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(1))
        .unwrap();
    let again = spawned_npc(&drain_frames(&mut to_bob));
    f.host.leave(&mut f.store, SessionId(1));
    assert_eq!(gone(&drain_frames(&mut to_bob)), [again[0].0]);
}

#[test]
fn style_and_ride_swap_rig() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    // A name no pool holds, or a style she does not own, is refused and changes nothing.
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    for name in ["zq_nope.blueprint", &blade] {
        assert!(matches!(
            f.host.style(&mut f.store, SessionId(1), name, true),
            Err(StyleRefusal::Unknown)
        ));
    }
    assert!(drain(&mut to_alice).is_empty());
    f.collect(alice, &[(0, blade.clone())]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // The blade over Alice's starter sword: the sword changed in place (its new look to her, an
    // empty change to Bob), its part replaced at its key, her class's styles; every id kept.
    let ids = f.host.own_ids(EntityId(41)).embedded;
    f.host
        .style(&mut f.store, SessionId(1), &blade, true)
        .unwrap();
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, ids);
    let mine = drain(&mut to_alice);
    let seen = drain(&mut to_bob);
    assert_eq!((mine.len(), seen.len()), (1, 1));
    assert_eq!(wires(&mine[0]), [0x1c0, 0x50, 0x1b6]);
    assert_eq!(wires(&seen[0]), [0x1c0, 0x50, 0x1b6]);
    let sword = |message: &RawMessage| {
        let components = update_components(message);
        let delta = ComponentView::parse_delta(0x1c0, &components[0].1).unwrap();
        match &delta.patch(0, 0).unwrap().entries[..] {
            [(_, Change::Update(Val::Obj(slot)))] => slot.get(0, 0).cloned(),
            other => panic!("{other:?}"),
        }
    };
    assert!(matches!(sword(&mine[0]), Some(Val::Patch { changes }) if changes.len() == 2));
    assert_eq!(sword(&seen[0]), Some(Val::Patch { changes: vec![] }));
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[1].1).unwrap();
    let parts = rig.patch(0, 1).unwrap();
    assert!(
        matches!(&parts.entries[..], [(0, Change::Replace(Val::Obj(part)))]
        if part.get(0, 0) == Some(&Val::Str(blade.clone())))
    );
    // The store keeps it; the same style again changes nothing.
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(
        profile
            .styles
            .get(&profile.active_class)
            .and_then(|styles| styles.get(&libretrv_content::tables::item_type::WEAPON_MELEE)),
        Some(&blade)
    );
    f.host
        .style(&mut f.store, SessionId(1), &blade, true)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    // A ride takes the sword off Alice's rig for both, the dismount puts it back at its key.
    f.host.hide_weapon(SessionId(1), 1);
    let mine = drain(&mut to_alice);
    assert_eq!(wires(&mine[0]), [0x50]);
    assert_eq!(drain(&mut to_bob).len(), 1);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    assert_eq!(rig.patch(0, 1).unwrap().removed, [0]);
    f.host.hide_weapon(SessionId(1), 0);
    let mine = drain(&mut to_alice);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    assert_eq!(rig.patch(0, 1).unwrap().entries[0].0, 0);
    // Taken off: the sword's own look back, in place.
    f.host
        .style(&mut f.store, SessionId(1), &blade, false)
        .unwrap();
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x1c0, 0x50, 0x1b6]);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert!(profile.styles.is_empty());
}

#[test]
fn costume_swaps_skin_and_saves() {
    use crate::world::classes::CLASS_NUMBERS;
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_entity::{Change, ComponentView, Val};

    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let wires = |message: &RawMessage| -> Vec<u64> {
        update_components(message)
            .iter()
            .map(|(wire, _)| *wire)
            .collect()
    };
    let class = f
        .host
        .player_profile(&mut f.store, SessionId(1))
        .unwrap()
        .active_class;
    let stem = |class: i64| {
        CLASS_NUMBERS
            .iter()
            .find(|(number, _)| *number == class)
            .map(|(_, stem)| *stem)
            .unwrap()
    };
    let costume = format!("{SYNTHETIC_MARK}_{}_costume", stem(class));
    let other = format!("{SYNTHETIC_MARK}_{}_costume", stem((class + 1) % 18));
    // An unknown skin, one she does not own and another class's costume are refused, nothing
    // sent.
    for name in ["zq_nope", &costume] {
        assert!(matches!(
            f.host.costume(&mut f.store, SessionId(1), name, true),
            Err(CostumeRefusal::Unknown)
        ));
    }
    assert!(matches!(
        f.host.costume(&mut f.store, SessionId(1), &other, true),
        Err(CostumeRefusal::NotForClass)
    ));
    assert!(drain(&mut to_alice).is_empty());
    f.collect(alice, &[(4, costume.clone())]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // On: the skin's parts replaced at their keys, the class's costume, the attachments and the
    // effect mappings, to both, every id kept.
    let ids = f.host.own_ids(EntityId(41)).embedded;
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    assert_eq!(f.host.own_ids(EntityId(41)).embedded, ids);
    let (mine, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(wires(&mine[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    assert_eq!(wires(&seen[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    let components = update_components(&mine[0]);
    let rig = ComponentView::parse_delta(0x50, &components[0].1).unwrap();
    let parts = rig.patch(0, 1).unwrap();
    assert!(parts.removed.is_empty());
    assert!(parts.entries.iter().all(|(_, change)| matches!(change,
        Change::Replace(Val::Obj(part))
            if matches!(part.get(0, 0), Some(Val::Str(model)) if model.ends_with("_costume")))));
    // Stored; the same again changes nothing; off, the level's skin again.
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(profile.costumes.get(&class), Some(&costume));
    f.host
        .costume(&mut f.store, SessionId(1), &costume, true)
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .costume(&mut f.store, SessionId(1), &costume, false)
        .unwrap();
    assert_eq!(wires(&drain(&mut to_alice)[0]), [0x50, 0x1ac, 0x178, 0x1ca]);
    let profile = f.host.player_profile(&mut f.store, SessionId(1)).unwrap();
    assert!(profile.costumes.is_empty());
}
