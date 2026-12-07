//! The hub's dressing through the world host: its kiosks' and guides' begins, the linked portals'
//! teleports and the entry's walking creatures.

use super::*;
use libretrv_content::tables::{NpcBrains, PortalBook};

const GUIDE: &str = "placeable/guideui/guideui_dragon_interactive";
const BLUE: &str = "placeable/portal/linked_geode_blue_interactive";
const GREEN: &str = "placeable/portal/linked_geode_green_interactive";
const PENGUIN: &str = "npc/hub/penguin_wanderer_01";

/// A captured entity's spawn of `prefab` standing at `at`.
fn placed(id: u64, prefab: &str, at: [f32; 3]) -> wire::WorldSpawnEntity {
    let transform = crate::protocol::transform_component(at, None, Some(0.0));
    let message = crate::protocol::object_spawn(id, prefab, transform, at);
    wire::WorldSpawnEntity::from_raw(&message).unwrap()
}

/// Where the `TeleportTo` of `sent` takes its player, if one is there.
fn teleport_of(sent: &[RawMessage]) -> Option<[f32; 3]> {
    sent.iter().find_map(|message| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == net_event::TELEPORT_TO).then_some(())?;
        match net_event::parse_params(&event.params.bytes)
            .ok()?
            .as_slice()
        {
            [Param::Vec3f(to), ..] => Some(*to),
            _ => None,
        }
    })
}

/// A PATHFINDER guide's begin stands, as the hub's boards' do, so that the client opens its
/// guide; a kiosk trvd has no answer for is cancelled. The geode hub's linked portals lead each
/// to the next of its colour, the last to the first; one alone of its colour leads nowhere.
#[test]
fn a_guide_kiosk_opens_its_guide_and_linked_portals_lead_to_their_partners() {
    let (blue_a, blue_b, green) = ([10.5, 85.0, 12.5], [60.5, 117.0, 62.5], [30.5, 9.0, 40.5]);
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(placed(900_101, GUIDE, [20.5, 85.0, 20.5]))
        .with_spawn(placed(
            900_102,
            "placeable/hub/unknown_interactive",
            [22.5, 85.0, 20.5],
        ))
        .with_spawn(placed(900_103, BLUE, blue_a))
        .with_spawn(placed(900_104, GREEN, green))
        .with_spawn(placed(900_105, BLUE, blue_b));
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let linked = [(BLUE.to_owned(), 1), (GREEN.to_owned(), 2)];
    content.portals = PortalBook::from_portals(Vec::<(String, _)>::new()).with_linked(linked);
    let mut f =
        Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let mut begin = |f: &mut Fixture, subject: u64| {
        f.host
            .world_interaction(&mut f.store, SessionId(1), subject.cast_signed(), 7);
        drain(&mut to_alice)
    };

    assert!(
        begin(&mut f, 900_101).is_empty(),
        "the guide's begin stands"
    );
    let other = begin(&mut f, 900_102);
    assert!(names(&other).contains(&"CancelInteractionRPC".to_owned()));

    assert_eq!(teleport_of(&begin(&mut f, 900_103)), Some(blue_b));
    assert_eq!(teleport_of(&begin(&mut f, 900_105)), Some(blue_a));
    let alone = begin(&mut f, 900_104);
    assert_eq!(teleport_of(&alone), None);
    assert!(names(&alone).contains(&"CancelInteractionRPC".to_owned()));
}

/// The entry's creatures of the `wanderer` brain walk, each from where it stands; the others
/// stand.
#[test]
fn the_entrys_wanderers_walk_from_where_they_stand() {
    let penguin = [40.5, 85.0, 30.5];
    let entry = HubEntry::synthetic(None)
        .unwrap()
        .with_spawn(placed(900_201, PENGUIN, penguin))
        .with_spawn(placed(900_202, GUIDE, [20.5, 85.0, 20.5]));
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.npc_brains = Arc::new(NpcBrains::from_brains([(PENGUIN, "wanderer")]));
    let walkers = super::super::entry_walkers(&entry, &content);
    assert_eq!(walkers, vec![(EntityId(900_201), penguin)]);
}
