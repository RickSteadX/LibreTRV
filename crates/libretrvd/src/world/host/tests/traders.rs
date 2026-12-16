//! The gem worlds' stores through the world host (D5): a trader ship's Flux merchant's spawn,
//! turns, store session and purchase, and the placed stores' resets, as the Drowned World capture
//! showed them.

use std::time::Duration;

use super::*;
use libretrv_content::tables::{ItemCatalog, ItemDef, NpcBrains, NpcStores};
use libretrv_entity::{UpdateView, Val};

const FLUX_MERCHANT: &str = "npc/merchant_shippirate_flux";
const FORGE: &str = "placeable/armorforge_interactive";
const PINZO: &str = "npc/goodkarma/giant_chuckp_mma_store";
const FLUX: &str = "item/crafting/flux";
const JELLY_KNIGHT: &str = "item/mount/ball_slimeknight";

/// A Novice world whose spawn pads stand the Flux merchant, the armor forge and the Pinzo store,
/// joined by Alice (session 1, entity 41), her client still loading: the fixture, her outbox,
/// what her join sent, and the entity of each store near her arrival.
fn trader_world() -> (Fixture, OutboxReader, Vec<RawMessage>, [u64; 3]) {
    use libretrv_world::worlds::ZoneLevel;
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = vec![item(FLUX, "Crafting"), item(JELLY_KNIGHT, "Items")];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let brains = [(FLUX_MERCHANT, "wanderer"), (PINZO, "immobile")];
    content.npc_brains = Arc::new(NpcBrains::from_brains(brains));
    let stores = [(FLUX_MERCHANT, 0), (FORGE, 0), (PINZO, 0)];
    content.npc_stores = Arc::new(NpcStores::from_stores(stores));
    let objects = [
        ([-3, 8, 0], FLUX_MERCHANT),
        ([3, 8, 2], FORGE),
        ([0, 8, -3], PINZO),
    ];
    let grounds = AdventureGrounds {
        shrines: Some(Arc::new(super::adventures::shrine_pads_of(&objects))),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, ZoneLevel::NOVICE, Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, mut joined) = f.join_unloaded(1, alice, 41, Seat::Client);
    joined.extend(drain(&mut to_alice));
    let instance = f.host.registry().instance(f.hub).unwrap();
    let near = |path: &str| {
        let mut objects = instance.objects().filter(|object| object.path == path);
        objects.find_map(|object| object.entity).unwrap().0
    };
    let stores = [near(FLUX_MERCHANT), near(FORGE), near(PINZO)];
    (f, to_alice, joined, stores)
}

/// The index of `entity`'s spawn among `messages`.
fn spawn_at(messages: &[RawMessage], entity: u64) -> usize {
    let spawn = |message: &RawMessage| {
        let spawn = wire::WorldSpawnEntity::from_raw(message).ok();
        spawn.is_some_and(|spawn| spawn.entity_id == Some(entity))
    };
    messages.iter().position(spawn).expect("its spawn")
}

/// The components of the update `message` of `entity`, in order; empty for another message.
fn components_of(message: &RawMessage, entity: u64) -> Vec<u64> {
    let ours = wire::WorldEntityUpdate::from_raw(message)
        .is_ok_and(|update| update.entity_or_container_id as u64 == entity);
    if !ours {
        return Vec::new();
    }
    let components = update_components(message);
    components.into_iter().map(|(wire, _)| wire).collect()
}

/// Whether `message` is the net event `name` on `entity`.
fn event_on(message: &RawMessage, entity: u64, name: &str) -> bool {
    let event = wire::WorldNetEvent::from_raw(message).ok();
    event.is_some_and(|event| event.entity_id == entity && event.event_name == name)
}

/// The 0x218 s1 f0 the spawn of `entity` among `messages` carries.
fn spawn_catalogs(messages: &[RawMessage], entity: u64) -> Vec<Val> {
    let spawn = wire::WorldSpawnEntity::from_raw(&messages[spawn_at(messages, entity)]).unwrap();
    let overrides = UpdateView::parse_lenient(&spawn.entity).unwrap();
    match overrides.component(0x218).and_then(|store| store.get(1, 0)) {
        Some(Val::List(catalogs)) => catalogs,
        other => panic!("0x218 s1 f0: {other:?}"),
    }
}

/// The first catalog's offers' f11 and its limits' keys.
fn keys_of(catalogs: &[Val]) -> (Vec<String>, Vec<String>) {
    let Some(Val::Obj(first)) = catalogs.first() else {
        panic!("no catalog");
    };
    let Some(Val::List(offers)) = first.get(0, 0) else {
        panic!("no offers");
    };
    let counted = offers.iter().map(|offer| match offer {
        Val::Obj(offer) => match offer.get(0, 11) {
            Some(Val::Str(key)) => key.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    });
    let limits = match first.get(0, 1) {
        Some(Val::StrMap(limits)) => limits.iter().map(|(key, _)| key.clone()).collect(),
        _ => Vec::new(),
    };
    (counted.collect(), limits)
}

/// The Flux merchant: its activation follows its spawn in the spawn's frame, it turns every 3 s
/// and never walks; a begin holds it on the next tick (0x21A 7) and its turns stop; Purchase (0, 0)
/// is answered `OnPurchaseCompleted (0, 2)`, then one own update of the bag and the materials,
/// 7,000 Flux taken; `NotifyFinished` lets it wander (0x21A 1) and turn again.
#[test]
fn a_flux_merchant_turns_holds_for_its_store_and_sells_the_jelly_knight() {
    let (mut f, mut to_alice, joined, [merchant, ..]) = trader_world();
    let at = spawn_at(&joined, merchant);
    assert_eq!(
        components_of(&joined[at + 1], merchant),
        [0x58, 0x26, 0x0E, 0x21A]
    );
    assert_eq!(
        joined[at + 1],
        protocol::store_activation(merchant, true, 0.3)
    );
    f.host.client_loaded(&mut f.store, SessionId(1));
    drain(&mut to_alice);

    let start = Instant::now();
    let think = |f: &mut Fixture, secs: f32| {
        f.host
            .think(&mut f.store, start + Duration::from_secs_f32(secs));
    };
    // Its turns: a SetRotationLocal and its 0x2E in one frame, every 3.00 to 3.04 s.
    let turns = |frames: &[Vec<RawMessage>]| {
        let turned = |frame: &&Vec<RawMessage>| {
            let turn = |m: &RawMessage| event_on(m, merchant, "SetRotationLocal");
            let facing = |m: &RawMessage| components_of(m, merchant) == [0x2E];
            frame.iter().any(turn) && frame.iter().any(facing)
        };
        frames.iter().filter(turned).count()
    };
    let walked = |frames: &[Vec<RawMessage>]| {
        let walks = frames.iter().flatten();
        walks
            .filter(|m| event_on(m, merchant, "SetVelocity"))
            .count()
    };
    think(&mut f, 0.0);
    think(&mut f, 2.9);
    assert_eq!(turns(&drain_frames(&mut to_alice)), 0);
    let mut frames = Vec::new();
    for tick in 1..=6 {
        think(&mut f, 3.05 * tick as f32);
        frames.extend(drain_frames(&mut to_alice));
    }
    assert_eq!((turns(&frames), walked(&frames)), (6, 0));

    // The begin: nothing answers it, the next tick holds the merchant.
    let session = SessionId(1);
    let subject = i64::try_from(merchant).unwrap();
    f.host.world_interaction(&mut f.store, session, subject, 6);
    assert!(drain(&mut to_alice).is_empty());
    think(&mut f, 18.4);
    let held = drain(&mut to_alice);
    assert!(
        held.contains(&protocol::store_state(merchant, 7)),
        "{held:?}"
    );
    let mut frames = Vec::new();
    for tick in 7..=9 {
        think(&mut f, 3.05 * tick as f32);
        frames.extend(drain_frames(&mut to_alice));
    }
    assert_eq!(turns(&frames), 0);

    let alice = f.account("Alice");
    let flux = [libretrv_world::ItemStack::new(FLUX, 10_000)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &flux, "test")
        .unwrap();
    drain(&mut to_alice);
    f.host.purchase(&mut f.store, session, 0, 0);
    let frames = drain_frames(&mut to_alice);
    let [bought] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    let [answer, update] = &bought[..] else {
        panic!("{bought:?}");
    };
    assert_eq!(*answer, protocol::purchase_completed_official(41, 0));
    assert_eq!(components_of(update, 41), [0x196, 0x120]);
    let inventory = f.host.registry().inventory(session).unwrap();
    let held = (inventory.count_of(FLUX), inventory.count_of(JELLY_KNIGHT));
    assert_eq!(held, (3_000, 1));

    // NotifyFinished: it wanders again on the next tick, and turns.
    f.host.close_merchant(session);
    assert!(drain(&mut to_alice).is_empty());
    think(&mut f, 27.5);
    let wanders = drain(&mut to_alice);
    assert!(wanders.contains(&protocol::store_state(merchant, 1)));
    let mut frames = Vec::new();
    for tick in 10..=11 {
        think(&mut f, 3.05 * tick as f32);
        frames.extend(drain_frames(&mut to_alice));
    }
    assert!(turns(&frames) >= 1);
}

/// The resets: an NPC store (the Flux merchant, the Pinzo store) is told its reset in its spawn's
/// frame, a placeable one shown before the entry (the forge) with the entry, each once; the Pinzo
/// store's spawn is pre-reset and its `OnDailyReset` comes before the update that sets its monthly
/// keys.
#[test]
fn the_placed_stores_get_one_reset_each_the_pinzo_stores_before_its_keys() {
    let (mut f, mut to_alice, joined, [merchant, forge, pinzo]) = trader_world();
    let resets = |messages: &[RawMessage], entity| {
        let reset = |m: &&RawMessage| event_on(m, entity, "OnDailyReset");
        messages.iter().filter(reset).count()
    };
    let after = |entity| joined[spawn_at(&joined, entity)..].to_vec();
    assert_eq!(resets(&after(merchant), merchant), 1);
    assert_eq!(resets(&joined, forge), 0);

    // The Pinzo store: pre-reset, then its activation, the reset and the update in that order.
    let catalogs = spawn_catalogs(&joined, pinzo);
    let (counted, limits) = keys_of(&catalogs);
    assert!(counted.iter().all(String::is_empty), "{counted:?}");
    let own = [
        "pinzo_scam_coin",
        "pinzo_scam_cred",
        "pinzo_scam_shoe",
        "pinzo_scam_tank",
    ];
    assert_eq!(limits, own);
    let at = spawn_at(&joined, pinzo);
    assert_eq!(components_of(&joined[at + 1], pinzo), [0x58, 0x26, 0x76]);
    assert!(event_on(&joined[at + 2], pinzo, "OnDailyReset"));
    assert_eq!(components_of(&joined[at + 3], pinzo), [0x218]);
    let update = UpdateView::parse(joined[at + 3].field(1).unwrap().value.as_bytes().unwrap());
    let renewed = match update.unwrap().component(0x218).unwrap().get(1, 0) {
        Some(Val::List(catalogs)) => catalogs,
        other => panic!("{other:?}"),
    };
    let (counted, limits) = keys_of(&renewed);
    assert!(counted[0].starts_with("pinzo_scam_coin-") && counted[0].ends_with("-1-MonthlyReset"));
    assert!(
        counted[4].is_empty() && counted[5].is_empty(),
        "{counted:?}"
    );
    assert_eq!(limits.len(), 8);

    // The entry tells the forge its reset; nothing tells any store a second one.
    f.host.client_loaded(&mut f.store, SessionId(1));
    let entered = drain(&mut to_alice);
    assert_eq!(resets(&entered, forge), 1);
    assert_eq!(resets(&entered, merchant) + resets(&entered, pinzo), 0);
}
