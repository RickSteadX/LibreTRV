//! Collections through the world host: a memento's unlocker, the ally's pet look and the recent
//! lists. Every key is made up.

use super::*;
use crate::world::content::{ALLY_KIND, PlayerBuilder, SYNTHETIC_MARK};
use libretrv_content::tables::{Collectable, Equip, ItemCatalog, ItemDef, collection_type};
use libretrv_entity::{Change, ComponentView, Val};

/// Field `field` of the last 0x1BC among `messages`.
fn collections_field(messages: &[RawMessage], field: u64) -> Option<Val> {
    let updates = messages.iter();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let mut components = updates.flat_map(update_components);
    let (_, body) = components.rfind(|(wire, _)| *wire == 0x1bc)?;
    ComponentView::parse(0x1bc, &body).unwrap().get(0, field)
}

/// The kind and key of the newest entry of a recent list (0x1BC f19 or f20).
fn newest(list: Option<Val>) -> (Val, Val) {
    let Some(Val::Map(entries)) = list else {
        panic!("not a map: {list:?}");
    };
    let Some((_, Val::Obj(entry))) = entries.iter().max_by_key(|(at, _)| *at) else {
        panic!("no entry");
    };
    (
        entry.get(0, 0).unwrap().clone(),
        entry.get(0, 1).unwrap().clone(),
    )
}

/// The NPC prefab of each entity spawned in `messages`.
fn spawned(messages: &[RawMessage]) -> Vec<String> {
    let spawns = messages.iter();
    let spawns = spawns.filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID);
    let paths = spawns.filter_map(|m| m.field(2)?.value.as_bytes().map(|path| path.to_vec()));
    paths
        .map(|path| String::from_utf8_lossy(&path).into_owned())
        .collect()
}

/// A memento's unlocker used puts the memento in the collection (0x1BC f23) and first in
/// Recently Acquired (f20); the ally chosen on the bar goes first in Recently Equipped (f19); a
/// pet look put on in the collections window shows on the ally for everyone (another pet's NPC
/// beside the player, 0x1B6 f1 of the class), the bar unchanged, and taken off brings the bar's
/// ally back. A look not owned is refused.
#[test]
fn a_memento_unlocker_collects_it_and_a_pet_look_shows_on_the_ally() {
    let memento = format!("item/unlocker/delve/path/{SYNTHETIC_MARK}_memento");
    let pet = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}");
    let npc = |n: u32| format!("collections/pet/{SYNTHETIC_MARK}_{n}_npc");
    let ally = |n: u32| ItemDef {
        category: "Collections".into(),
        equip: Some(Equip {
            slot_type: 11,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ally_npc: Some(npc(n)),
        ..ItemDef::new(&pet(n))
    };
    let unlocker = ItemDef {
        category: "Items".into(),
        stackable: true,
        unlocks: vec![Collectable {
            kind: collection_type::MEMENTO,
            key: memento.clone(),
        }],
        ..ItemDef::new(&memento)
    };
    let items = ItemCatalog::from_items(vec![ally(1), ally(2), unlocker]);
    let content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let players =
        PlayerBuilder::synthetic().with_owned_only(collection_type::MEMENTO, vec![memento.clone()]);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.collect(alice, &[(ALLY_KIND, pet(1)), (ALLY_KIND, pet(2))]);
    let stack = [libretrv_world::ItemStack::new(&memento, 1)];
    (f.host)
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);

    // The unlocker used: the memento is hers, listed in f23, the newest of Recently Acquired.
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let held = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == memento);
    let id = held.map(|(.., slot)| slot.item.id.0 as i64).unwrap();
    f.host.consume_item(&mut f.store, SessionId(1), id);
    let own = drain(&mut to_alice);
    let kept = &f.host.members[&SessionId(1)].collected;
    assert!(kept.holds(collection_type::MEMENTO, &memento));
    let Some(Val::Obj(mementos)) = collections_field(&own, 23) else {
        panic!("f23 is an object");
    };
    assert_eq!(
        mementos.get(0, 0),
        Some(&Val::List(vec![Val::Str(memento.clone())]))
    );
    let acquired = newest(collections_field(&own, 20));
    assert_eq!(
        acquired,
        (Val::Int(collection_type::MEMENTO), Val::Str(memento))
    );

    // Pet 1 on the bar: its NPC beside her for Bob, the newest of Recently Equipped.
    (f.host)
        .equip(&mut f.store, SessionId(1), ALLY_KIND, &pet(1))
        .unwrap();
    assert_eq!(spawned(&drain(&mut to_bob)), [npc(1)]);
    let equipped = newest(collections_field(&drain(&mut to_alice), 19));
    assert_eq!(equipped, (Val::Int(ALLY_KIND), Val::Str(pet(1))));

    // Pet 2's look: its NPC in pet 1's place, and Bob's 0x1B6 holds it in her class's f1.
    (f.host)
        .ally_look(&mut f.store, SessionId(1), AllyLookKind::Pet, Some(&pet(2)))
        .unwrap();
    let seen = drain(&mut to_bob);
    assert_eq!(spawned(&seen), [npc(2)]);
    let looks = seen.iter();
    let looks = looks.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let looks = looks.flat_map(update_components);
    let looks: Vec<Val> = looks
        .filter(|(wire, _)| *wire == 0x1b6)
        .flat_map(|(_, body)| {
            let delta = ComponentView::parse_delta(0x1b6, &body).unwrap();
            let entries = delta.patch(0, 0).unwrap().entries;
            entries.into_iter().filter_map(|(_, change)| match change {
                Change::Update(Val::Obj(class)) | Change::Replace(Val::Obj(class)) => {
                    class.get(0, 1).cloned()
                }
                _ => None,
            })
        })
        .collect();
    assert_eq!(looks, [Val::Str(pet(2))]);
    let chosen = &f.host.members[&SessionId(1)].selected;
    assert_eq!(chosen.get(&ALLY_KIND), Some(&pet(1)), "the bar keeps pet 1");

    // A look she does not own changes nothing; taken off, pet 1 comes back.
    let none = format!("collections/pet/{SYNTHETIC_MARK}_none");
    let refused = f
        .host
        .ally_look(&mut f.store, SessionId(1), AllyLookKind::Pet, Some(&none));
    assert!(matches!(refused, Err(EquipRefusal::Unknown)));
    assert!(drain(&mut to_bob).is_empty());
    (f.host)
        .ally_look(&mut f.store, SessionId(1), AllyLookKind::Pet, None)
        .unwrap();
    assert_eq!(spawned(&drain(&mut to_bob)), [npc(1)]);
}
