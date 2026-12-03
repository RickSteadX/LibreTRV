//! The barbershop through the world host: a preview's race, hair and colour kept by its apply,
//! shown to the player and to the others, and in its own entity at the next entry.

use super::*;
use crate::world::host::HeadEdit;
use libretrv_entity::{ComponentView, EntityView, Val};

const RACE: &str = "$CustomHead_Race_Guy";
const HAIR: &str = "C_H_zq_hair_02";

/// The head update `messages` hold for the entity `entity`: its 0xDC delta read.
fn head_of(messages: &[RawMessage], entity: u64) -> Option<Vec<u8>> {
    let heads = deltas(messages, entity, crate::world::content::HEAD_COMPONENT);
    heads.into_iter().next()
}

/// Alice previews another race and hair with the official hair colour (`d2 1e 00 ff`) and applies
/// it: she and Bob each get one 0xDC update, f3 false, f5's element of her class and f6 the head,
/// f10 −1; a discarded preview after it changes nothing; the head is stored and her next entry's
/// own entity shows it in f6.
#[test]
fn apply_preview_keeps_the_chosen_look_and_others_see_it() {
    let mut f = Fixture::start(None);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let session = SessionId(1);

    let edits = [
        HeadEdit::Preview,
        HeadEdit::Race(RACE.into()),
        HeadEdit::Hair(HAIR.into()),
        HeadEdit::HairColor(0xD21E_00FF),
    ];
    for edit in edits {
        f.host.head_edit(&mut f.store, session, edit);
    }
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());
    f.host.head_edit(&mut f.store, session, HeadEdit::Apply);
    let (own, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let own = head_of(&own, 41).expect("the player's own head update");
    assert_eq!(
        head_of(&seen, 41).as_deref(),
        Some(&own[..]),
        "Bob sees the same head"
    );
    let head = ComponentView::parse_delta(crate::world::content::HEAD_COMPONENT, &own).unwrap();
    assert_eq!(head.get(0, 3), Some(Val::Bool(false)));
    assert_eq!(head.get(0, 10), Some(Val::Int(-1)));
    let Some(Val::Obj(current)) = head.get(0, 6) else {
        panic!("no f6 in {head:?}");
    };
    assert_eq!(current.get(0, 1), Some(&Val::Str(HAIR.into())));
    assert_eq!(current.get(0, 7), Some(&Val::Str(RACE.into())));
    assert_eq!(current.get(0, 4), Some(&Val::Color(0xD21E_00FF)));

    // A preview discarded keeps the head applied and tells nothing.
    f.host
        .head_edit(&mut f.store, session, HeadEdit::Hair("C_H_zq_other".into()));
    f.host.head_edit(&mut f.store, session, HeadEdit::Discard);
    assert!(drain(&mut to_alice).is_empty() && drain(&mut to_bob).is_empty());

    // Stored, and in the own entity at the next entry.
    f.host.leave(&mut f.store, session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let profile = f.host.own_profile(&mut f.store, session).unwrap();
    let at = crate::world::content::EntryContext::new(
        f.hub.0,
        "hub",
        libretrv_store::WorldKind::Hub,
        alice.0,
        9,
        41,
        [0; 3],
    );
    let loaded = (f.host.entry).player_loaded_messages(&at.with_profile(profile, Vec::new()));
    let own = loaded
        .iter()
        .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
        .expect("the own entity");
    let blob = own.field(2).unwrap().value.as_bytes().unwrap();
    let entity = EntityView::parse(blob).unwrap();
    let head = entity
        .component(crate::world::content::HEAD_COMPONENT)
        .unwrap();
    let Some(Val::Obj(current)) = head.get(0, 6) else {
        panic!("no f6 at the entry");
    };
    assert_eq!(current.get(0, 1), Some(&Val::Str(HAIR.into())));
}

/// The placed barbershop's spawn as the official one (D5, na 08:35.869: placed on the cell
/// (-101, 84, -119) at one quarter turn): its transform alone, the cell's floor centre byte for
/// byte and the turn's quaternion, which the official server wrote 3e-6 off the exact one; the
/// cell's kind 61 and turn bits come from its item's material (`libretrv_world::ObjectCatalog`,
/// checked against the install).
#[test]
fn a_placed_barbershop_spawns_as_the_capture_shows() {
    const OFFICIAL: &str = "2e210c340000c9c20000a8420000edc26c44000000000a05353f00000000dd0435bf1e";
    let official: Vec<u8> = (0..OFFICIAL.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&OFFICIAL[at..at + 2], 16).unwrap())
        .collect();
    let spawn = protocol::placed_object_spawn(
        353_262,
        "placeable/barbershop_interactive",
        [-101, 84, -119],
        1,
    );
    let body = spawn.field(1).unwrap().value.as_bytes().unwrap();
    // `2e 21 0c 34 <x y z> 6c 44`, then the quaternion's four floats and the end.
    let floats = |bytes: &[u8]| -> Vec<f32> {
        (bytes.chunks(4))
            .map(|f| f32::from_le_bytes(f.try_into().unwrap()))
            .collect()
    };
    assert_eq!(body.len(), official.len());
    assert_eq!(body[..18], official[..18]);
    let (ours, theirs) = (floats(&body[18..34]), floats(&official[18..34]));
    for (ours, theirs) in ours.iter().zip(&theirs) {
        assert!((ours - theirs).abs() < 1e-5, "{ours} against {theirs}");
    }
    assert_eq!(body[34..], official[34..]);
}
