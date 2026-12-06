//! Titles and name colours through the world host: an admin's title is listed in the own 0x80A,
//! worn, shown to the others, kept over a relog, and opens a `hastitle` gate; a counter's title is
//! earned once, a title item's given and the item used up. Every title and id is made up.

use super::*;
use libretrv_content::binfab::{self as fab, Element, Field, Object, Value};
use libretrv_content::tables::{Param as Node, Requirement, text_object};
use libretrv_entity::{ComponentView, EntityView, Val};

const EITHER: &str = "zq_title_either";
const PREFIX: &str = "zq_title_prefix";
const SERVICE: u64 = 7_000;

/// A `TitleService` entity listing [`EITHER`] (location 3) and [`PREFIX`] (location 1), each in
/// the service's form: a `null` rule, new and not a favourite.
fn title_service() -> bytes::Bytes {
    title_service_of(&[(EITHER, 3, None, false), (PREFIX, 1, None, false)])
}

/// A `TitleService` entity listing `titles`, each its id, location, rule (`null` for none: else
/// its type and its own fields, raw varints) and whether its rule grants it (field 8).
fn title_service_of(titles: &[(&'static str, u64, Option<Rule>, bool)]) -> bytes::Bytes {
    let title = |&(id, location, ref own, earned): &(&'static str, u64, Option<Rule>, bool)| {
        let varint = |number, value| Field {
            number,
            value: Value::Varint(value),
        };
        let (kind, own) = own.clone().unwrap_or(("null", Vec::new()));
        let mut rule = vec![
            Field {
                number: 0,
                value: Value::Bytes(kind.as_bytes()),
            },
            Field {
                number: 1,
                value: Value::Object(text_object("")),
            },
        ];
        rule.extend(own.into_iter().map(|(number, raw)| varint(number, raw)));
        let rule = Object { fields: rule };
        let head = vec![
            Field {
                number: 0,
                value: Value::Bytes(id.as_bytes()),
            },
            Field {
                number: 1,
                value: Value::Object(text_object("$zq_title_name")),
            },
            varint(2, location * 2),
            Field {
                number: 3,
                value: Value::Object(rule),
            },
        ];
        let tags = Value::Vector {
            items: Vec::new(),
            element: Element::Scalar(8),
            header_extra: 0,
        };
        let tail = vec![
            Field {
                number: 4,
                value: tags,
            },
            varint(5, 0),
            varint(6, 2),
            varint(8, u64::from(earned) * 2),
            varint(10, 1),
        ];
        Value::Sections(vec![Object { fields: head }, Object { fields: tail }])
    };
    let list = Value::Vector {
        items: titles.iter().map(title).collect(),
        element: Element::Composite(2),
        header_extra: 0,
    };
    let field = |value| Object {
        fields: vec![Field { number: 0, value }],
    };
    let body = fab::encode_sections(&[field(Value::Object(field(list)))]);
    let mut entity = libretrv_entity::EntityBuilder::new(0x36, SERVICE.cast_signed());
    entity.push_raw(protocol::TITLE_SERVICE_COMPONENT, body);
    entity.assemble().into()
}

/// A rule's type and its own fields, each its number and raw varint.
type Rule = (&'static str, Vec<(u64, u64)>);

/// The ids a 0x80A `body` lists in field 0, each with its favourite and new flags, and its worn
/// prefix and suffix (f1, f2), "" for none or absent.
fn listed(body: &[u8]) -> (Vec<(String, i64, i64)>, String, String) {
    let document = fab::parse_sections(body);
    assert!(document.is_complete(), "{document}");
    let root = document.root().unwrap();
    let titles = root.items(0).unwrap_or_default().iter().map(|title| {
        let sections = title.as_sections().unwrap();
        let fields: Vec<_> = sections.iter().flat_map(|s| &s.fields).collect();
        let flag = |n| {
            fields
                .iter()
                .rev()
                .find(|f| f.number == n)
                .unwrap()
                .value
                .as_zigzag()
        };
        let id = sections[0].str(0).unwrap().to_owned();
        (id, flag(5).unwrap(), flag(6).unwrap())
    });
    let worn = |n| {
        (root.get(n).and_then(Value::as_object))
            .and_then(|worn| worn.str(0))
            .unwrap_or_default()
            .to_owned()
    };
    (titles.collect(), worn(1), worn(2))
}

/// The name colours an own-section update `body` (0x00) sets: f25's types and f29.
fn colours(body: &[u8]) -> (Vec<i64>, Option<Val>) {
    let view = ComponentView::parse_delta(0x00, body).unwrap();
    let held = match view.get(1, 25) {
        Some(Val::Map(held)) => held.iter().map(|(colour, _)| *colour as i64).collect(),
        _ => Vec::new(),
    };
    (held, view.get(1, 29))
}

/// A `hastitle` or `hastitleequipped` node of `title`, mode `mode` (0 any, 2 none).
fn gate(kind: &str, title: &str, mode: i64) -> Requirement {
    Requirement {
        kind: kind.into(),
        fields: vec![(0, Node::Texts(vec![title.into()])), (1, Node::Int(mode))],
        children: Vec::new(),
    }
}

/// Alice gets a title and a name colour from an admin: her own 0x80A lists it new, her colour
/// reaches her and Bob. She sees it, stars it and wears it as a prefix: Bob is told the prefix
/// alone, a newcomer is shown it, a title she does not own or a suffix where it may go is refused.
/// Her gates open, and her next entry holds it all.
#[test]
fn an_admins_title_is_listed_worn_shown_to_others_and_kept_over_a_relog() {
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = Arc::new(entry.with_sent_service(SERVICE, title_service()));
    let mut f = Fixture::with_hub_entry(entry, None, FIRST_ID);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let session = SessionId(1);
    let titles_of = |messages: &[RawMessage]| deltas(messages, 41, protocol::TITLES_COMPONENT);
    let meets = |f: &Fixture, node: Requirement| {
        let lacks = |_: &libretrv_content::tables::RecipeItem| None;
        let (completed, tagged) = (|_: &str| false, |_: &str| false);
        f.host
            .registry()
            .meets(session, &[node], (&lacks, &completed, &tagged), 0)
    };
    assert!(!meets(&f, gate("hastitle", EITHER, 0)));

    // An admin's grant: listed, new; the colour shown to both.
    let grant = (Some(EITHER), Some((9, 7)), false);
    (f.host
        .admin_titles(&mut f.store, Actor::server(), alice, grant))
    .unwrap();
    let (own, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    let [body] = &titles_of(&own)[..] else {
        panic!("one 0x80A update of Alice's");
    };
    assert_eq!(
        listed(body),
        (vec![(EITHER.into(), 0, 1)], String::new(), String::new())
    );
    assert!(titles_of(&seen).is_empty(), "nothing worn yet");
    for told in [&own, &seen] {
        let [section] = &deltas(told, 41, 0x00)[..] else {
            panic!("one own-section update");
        };
        assert_eq!(colours(section), (vec![9], Some(Val::Int(-1))));
    }
    assert!(meets(&f, gate("hastitle", EITHER, 0)));
    assert!(!meets(&f, gate("hastitle", EITHER, 2)));
    assert!(!meets(&f, gate("hastitleequipped", EITHER, 0)));

    // Seen, starred, worn as a prefix; refused: a title not owned, a location that is none.
    f.host.see_title(&mut f.store, session, EITHER).unwrap();
    f.host
        .favorite_title(&mut f.store, session, EITHER, true)
        .unwrap();
    drain(&mut to_alice);
    assert!(titles_of(&drain(&mut to_bob)).is_empty());
    for (title, location) in [(PREFIX, 1), (EITHER, 3)] {
        let refused = f.host.equip_title(&mut f.store, session, title, location);
        assert!(refused.is_err(), "{title} at {location}");
    }
    f.host
        .equip_title(&mut f.store, session, EITHER, 1)
        .unwrap();
    let (own, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(
        listed(&titles_of(&own)[0]),
        (vec![(EITHER.into(), 1, 0)], EITHER.into(), String::new())
    );
    let shown = &titles_of(&seen)[0];
    assert_eq!(listed(shown), (Vec::new(), EITHER.into(), String::new()));
    assert!(meets(&f, gate("hastitleequipped", EITHER, 0)));
    f.host.prefer_name_colour(&mut f.store, session, 9).unwrap();
    assert_eq!(
        colours(&deltas(&drain(&mut to_bob), 41, 0x00)[0]),
        (vec![9], Some(Val::Int(9)))
    );
    assert!(f.host.prefer_name_colour(&mut f.store, session, 3).is_err());

    // A newcomer is shown the prefix in Alice's arrival.
    let (_, direct) = f.join(3, carol, 43);
    let arrival = direct
        .iter()
        .map(shown_blob)
        .find(|blob| EntityView::parse(blob).is_ok_and(|e| e.id() == 41))
        .expect("Alice's arrival");
    let arrival = EntityView::parse(&arrival).unwrap();
    let titles = arrival.component(protocol::TITLES_COMPONENT).unwrap();
    assert_eq!(
        listed(titles.body()),
        (Vec::new(), EITHER.into(), String::new())
    );

    // Kept: her next entry holds the title worn, starred and seen, and the colour preferred.
    f.host.leave(&mut f.store, session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let profile = f.host.own_profile(&mut f.store, session).unwrap();
    assert_eq!(
        listed(&profile.titles),
        (vec![(EITHER.into(), 1, 0)], EITHER.into(), String::new())
    );
    assert_eq!(profile.name_colours.1, 9);
    assert!(meets(&f, gate("hastitleequipped", EITHER, 0)));
}

/// Alice's purchases count toward a title whose rule grants it at two: the first leaves her
/// without, the second gives it, listed new in her 0x80A, and a third gives nothing more. A title
/// of the same rule that its rule does not grant stays hers to get. A title item gives its title
/// and is used up; a second use, the title owned, is refused and the item kept.
#[test]
fn a_counters_title_is_earned_once_and_a_title_item_gives_its_title_and_is_used_up() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, TitleItem, player_metric};

    const EARNED: &str = "zq_title_buyer";
    const UNEARNED: &str = "zq_title_buyer_by_hand";
    const GIVEN: &str = "zq_title_given";
    const ITEM: &str = "item/consumable/titles/zq_title_given";
    let purchases = u64::try_from(player_metric("Purchases").unwrap()).unwrap();
    // `playermetric {0: 2 least, 1: most, 2: Purchases, 3: 0 at least}`, raw zigzag varints.
    let rule = || {
        Some((
            "playermetric",
            vec![(0, 4), (1, 0xFFFF_FFFE), (2, purchases * 2), (3, 0)],
        ))
    };
    let service = title_service_of(&[
        (EARNED, 2, rule(), true),
        (UNEARNED, 2, rule(), false),
        (GIVEN, 1, None, false),
    ]);
    let item = ItemDef {
        category: "Items".into(),
        stackable: true,
        title_item: Some(TitleItem {
            titles: vec![GIVEN.into()],
            one: false,
            answered: true,
        }),
        ..ItemDef::new(ITEM)
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let content = Arc::new(content.with_items(ItemCatalog::from_items(vec![item])));
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = Arc::new(entry.with_sent_service(SERVICE, service));
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let session = SessionId(1);
    let owned = |f: &mut Fixture| -> Vec<String> {
        let rows = f.store.titles().list(alice).unwrap();
        rows.into_iter().map(|row| row.title).collect()
    };
    let titles_of = |messages: &[RawMessage]| deltas(messages, 41, protocol::TITLES_COMPONENT);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    assert!(owned(&mut f).is_empty());

    // The first purchase: below the threshold. The second meets it.
    f.host.count_purchase(session);
    f.host.think(&mut f.store, Instant::now());
    assert!(titles_of(&drain(&mut to_alice)).is_empty());
    f.host.count_purchase(session);
    f.host.think(&mut f.store, Instant::now());
    let own = drain(&mut to_alice);
    let [body] = &titles_of(&own)[..] else {
        panic!("one 0x80A update of Alice's");
    };
    assert_eq!(listed(body).0, vec![(EARNED.into(), 0, 1)]);
    assert_eq!(owned(&mut f), [EARNED]);
    // Once: a third purchase gives nothing more.
    f.host.count_purchase(session);
    f.host.think(&mut f.store, Instant::now());
    assert!(titles_of(&drain(&mut to_alice)).is_empty());

    // The title item: its title given, one used up; the second use refused, the item kept.
    let stack = [libretrv_world::ItemStack::new(ITEM, 2)];
    (f.host)
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    drain(&mut to_alice);
    let held = |f: &Fixture| f.host.registry.inventory(session).unwrap().count_of(ITEM);
    let inventory = f.host.registry.inventory(session).unwrap();
    let slot = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == ITEM);
    let id = slot.map(|(.., slot)| slot.item.id.0 as i64).unwrap();
    let answer = |own: &[RawMessage]| {
        let reply = own.iter().find_map(|m| {
            let event = wire::WorldNetEvent::from_raw(m).ok()?;
            (event.event_name == "ReceiveItemRPC").then_some(event)
        });
        let params = net_event::parse_params(&reply.unwrap().params.bytes).unwrap();
        let payload = params[3].as_text().unwrap().to_vec();
        let values = net_event::parse_params(payload.strip_suffix(&[0]).unwrap()).unwrap();
        (params[1].clone(), params[2].clone(), values)
    };
    f.host.use_box(&mut f.store, session, id, 7);
    let own = drain(&mut to_alice);
    let titles = Param::List(vec![Param::text(GIVEN)]);
    let done = [
        Param::Int64(41),
        titles,
        Param::text("$Title_Consumable_Complete"),
    ];
    let used = (Param::text("OnSuccess"), Param::Int(1033), done.to_vec());
    assert_eq!(answer(&own), used);
    let [body] = &titles_of(&own)[..] else {
        panic!("one 0x80A update of Alice's");
    };
    assert_eq!(listed(body).0.len(), 2);
    assert_eq!(held(&f), 1);
    assert_eq!(owned(&mut f), [EARNED, GIVEN]);
    f.host.use_box(&mut f.store, session, id, 8);
    let refused = [Param::Int64(41), Param::text("$Title_Consumable_Has_All")];
    let refused = (Param::text("OnFailure"), Param::Int(1033), refused.to_vec());
    assert_eq!(answer(&drain(&mut to_alice)), refused);
    assert_eq!(held(&f), 1);
    assert_eq!(owned(&mut f).len(), 2);
}
