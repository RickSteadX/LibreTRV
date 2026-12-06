//! The Chaos Factor through the world host: a Chaos Chest claim for each of the day's first
//! dungeons up to the factor, its notice, none past it, the count back at 11:00 UTC, twice in the
//! calendar's Chaos Factor week, each chest's Credit Pouch roll; and the Chaos Forge's event in the
//! Second Stat Reroll week.

use std::collections::BTreeSet;

use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef};
use libretrv_entity::{Obj, ObjectBuilder, Val};
use libretrv_world::{EntityId, Outgoing, WorldEvent};

use super::*;
use crate::world::content::calendar_testing::at;
use crate::world::content::{Bonus, Calendar, CalendarData, Catalog, PlayerBuilder, StoreData};
use crate::world::host::chaos_factor::{CHAOS_FACTOR_KEY, ChaosRecord};

const CHEST: &str = "item/lootbox/chaoschest_notrade";
const POUCH: &str = "item/consumable/credits250_noauction";
const COIN: &str = "item/unlocker/chaos_notrade";
const REWARD: &str = "bonus_chaos_factor";
const LAST: &str = "bonus_chaos_factor_last_reward";
const HOUR: i64 = 3_600_000;

/// The install's two templates' form: one bound Chaos Chest, waiting a day in the window.
fn template() -> Claim {
    let chest = Obj::new()
        .with(0, Val::Str(CHEST.into()))
        .with(1, Val::Int(1));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(false)).unwrap();
    object
        .set_in(1, 0, Val::List(vec![Val::Obj(chest)]))
        .unwrap();
    Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(CHEST.into(), 1)],
        object: object.encode(),
        expires_in: 86_400,
        ..Claim::default()
    }
}

/// The notices among `told`: each key and its arguments.
fn notices(told: &[RawMessage]) -> Vec<(String, Option<Vec<String>>)> {
    let notices = told.iter().filter_map(|message| {
        let notice = wire::WorldLocNotification::from_raw(message).ok()?;
        Some((notice.key, notice.unknown_4))
    });
    notices.collect()
}

/// A new player, of data/store.yaml's base factor 1, uses a Chaos Coin, its factor 2, and clears
/// dungeons: two claims and their notices, the last `$ChaosFactorGrantFinal`, then nothing until
/// 11:00 UTC; the next day's first claim, and in a Chaos Factor week two claims for one clear. The
/// Second Stat Reroll week 2026-12-07 to 12-14 has the Chaos Forge's event on, the week after not.
#[test]
fn the_days_first_dungeons_up_to_the_chaos_factor_each_give_a_chaos_chest() {
    let chest = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(CHEST)
    };
    let coin = ItemDef {
        category: "Items".into(),
        stackable: true,
        components: vec![0x212],
        ..ItemDef::new(COIN)
    };
    let items = ItemCatalog::from_items(vec![chest, coin]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([
        (REWARD.to_owned(), template()),
        (LAST.to_owned(), template()),
    ]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let players = PlayerBuilder::synthetic();
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let calendar = |bonuses: &[Bonus]| {
        let bonuses: BTreeSet<Bonus> = bonuses.iter().copied().collect();
        Arc::new(Calendar::new(
            CalendarData::builtin(),
            true,
            Vec::new(),
            bonuses,
        ))
    };
    f.host.set_calendar(calendar(&[]));
    // Tuesday 2026-12-08 12:00 UTC, in the Second Stat Reroll week.
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, at(2026, 12, 8) + HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let shown = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!((shown.chaos_factor.base, shown.chaos_factor.bonus), (1, 0));
    let coin = [libretrv_world::ItemStack::new(COIN, 1)];
    (f.host.registry)
        .grant_items(&mut f.store, alice, &coin, &[])
        .unwrap();
    drain(&mut to_alice);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (.., held) = inventory
        .items()
        .find(|(.., s)| s.item.prefab == COIN)
        .unwrap();
    let coin = i64::try_from(held.item.id.0).unwrap();
    f.host.use_chaos_coin(&mut f.store, SessionId(1), coin);
    let told = drain(&mut to_alice);
    let line = told
        .iter()
        .find_map(|m| wire::ChatMessage::from_raw(m).ok())
        .unwrap();
    assert_eq!(line.text.expose().as_str(), "$ChaosCoinUsedFormat");
    let args = line.unknown_11.unwrap();
    assert_eq!(
        args.iter()
            .map(|a| a.expose().to_string())
            .collect::<Vec<_>>(),
        ["2"]
    );
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(COIN), 0, "the coin used up");
    let kept: ChaosRecord = f.host.stored_extra(&mut f.store, alice, CHAOS_FACTOR_KEY);
    assert_eq!(kept.coins, 1);
    let shown = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!((shown.chaos_factor.base, shown.chaos_factor.bonus), (2, 0));
    assert!(f.host.bonus_on(Bonus::SecondStatReroll));
    assert!(
        f.host.chaos_forge_on(),
        "the reroll week turns the forge's event on"
    );

    let clear = |f: &mut Fixture| {
        let done = WorldEvent::DungeonCompleted {
            player: EntityId(41),
        };
        f.host
            .route_with_progress(&mut f.store, vec![Outgoing::new(SessionId(1), done)]);
    };
    let held = |f: &mut Fixture| {
        let rows = f.store.claims().list(alice).unwrap();
        let rows = rows.into_iter().filter_map(|row| row.template);
        rows.collect::<Vec<_>>()
    };
    let nag = |left: &str| {
        let args = Some(vec![left.to_owned()]);
        vec![("$ChaosFactorGrantNag".to_owned(), args)]
    };
    let last = vec![("$ChaosFactorGrantFinal".to_owned(), None)];

    clear(&mut f);
    assert_eq!(notices(&drain(&mut to_alice)), nag("1"));
    clear(&mut f);
    assert_eq!(notices(&drain(&mut to_alice)), last);
    clear(&mut f);
    assert!(drain(&mut to_alice).is_empty(), "none past the factor");
    assert_eq!(held(&mut f), [REWARD, LAST]);
    let line = f.host.chaos_factor_line(alice).unwrap();
    let line = wire::ChatMessage::from_raw(&line).unwrap();
    let args: Vec<String> = (line.unknown_11.unwrap().into_iter())
        .map(|arg| arg.expose().to_string())
        .collect();
    assert_eq!(args, ["2", "2", "0"], "/chaosfactor: factor, earned, left");

    // The day turns at 11:00 UTC.
    clock(&mut f, at(2026, 12, 9) - 1);
    clear(&mut f);
    assert!(drain(&mut to_alice).is_empty());
    clock(&mut f, at(2026, 12, 9));
    clear(&mut f);
    assert_eq!(notices(&drain(&mut to_alice)), nag("1"));
    assert_eq!(held(&mut f).len(), 3);

    // A Chaos Factor week: the reward twice.
    f.host.set_calendar(calendar(&[Bonus::ChaosFactor]));
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    clear(&mut f);
    assert_eq!(notices(&drain(&mut to_alice)), last);
    assert_eq!(held(&mut f)[3..], [LAST, LAST]);

    // The week after the reroll's: the forge's event off.
    f.host.set_calendar(calendar(&[]));
    clock(&mut f, at(2026, 12, 14) + HOUR);
    f.host.think(&mut f.store, Instant::now());
    assert!(!f.host.chaos_forge_on());
}

/// Each chest the Chaos Factor gives rolls data/store.yaml's pouch once: at a chance of 100 a
/// Chaos Factor week's two chests for a new player's clear each bring an ad-hoc claim of one Credit
/// Pouch, waiting beside them with their claim's text, in the same frame; at 0 the next day's
/// bring none.
#[test]
fn each_daily_chaos_chest_rolls_a_credit_pouch() {
    use crate::world::host::claims::AdHoc;
    let stack = |path| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![stack(CHEST), stack(POUCH)]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([
        (REWARD.to_owned(), template()),
        (LAST.to_owned(), template()),
    ]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let players = PlayerBuilder::synthetic();
    let catalog = |f: &Fixture, chance| {
        let mut data = StoreData::builtin().clone();
        let pouch = data.chaos_factor.pouch.as_mut().unwrap();
        assert_eq!((pouch.item.as_str(), pouch.chance), (POUCH, 5));
        pouch.chance = chance;
        let content = f.host.registry().content();
        Arc::new(Catalog::load(class_page(), &data, content, &players).unwrap())
    };
    let chancy = catalog(&f, 100);
    f.host.set_catalog(chancy);
    let bonuses = [Bonus::ChaosFactor].into();
    let calendar = Calendar::new(CalendarData::builtin(), false, Vec::new(), bonuses);
    f.host.set_calendar(Arc::new(calendar));
    let clock = |f: &mut Fixture, ms| f.host.registry.set_wall_clock(Instant::now(), ms);
    clock(&mut f, at(2026, 12, 8) + HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    let clear = |f: &mut Fixture| {
        let done = WorldEvent::DungeonCompleted {
            player: EntityId(41),
        };
        f.host
            .route_with_progress(&mut f.store, vec![Outgoing::new(SessionId(1), done)]);
    };
    // The claims stored, each its template or its ad-hoc items and text, and whether it waits.
    let held = |f: &mut Fixture| {
        let rows = f.store.claims().list(alice).unwrap().into_iter();
        let rows = rows.map(|row| {
            let adhoc = row
                .adhoc
                .map(|adhoc| serde_json::from_value::<AdHoc>(adhoc).unwrap());
            let adhoc = adhoc.map(|adhoc| (adhoc.items, adhoc.text));
            (
                row.template,
                adhoc,
                row.state == libretrv_store::claims::UNCLAIMED,
            )
        });
        rows.collect::<Vec<_>>()
    };
    clear(&mut f);
    let told = drain(&mut to_alice);
    let chest = (Some(LAST.to_owned()), None, true);
    let text = "$Claims_ChaosFactorDescriptionLastReward".to_owned();
    let pouch = (None, Some((vec![(POUCH.to_owned(), 1)], text)), true);
    assert_eq!(
        held(&mut f),
        [chest.clone(), chest.clone(), pouch.clone(), pouch]
    );
    let added: usize = (told.iter())
        .filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?;
            let update = libretrv_entity::UpdateView::parse(run).ok()?;
            let claims = update.component(protocol::CLAIMS_COMPONENT)?;
            Some(claims.patch(0, 0)?.entries.len())
        })
        .sum();
    assert_eq!(added, 4, "the chests and their pouches told in one add");

    let never = catalog(&f, 0);
    f.host.set_catalog(never);
    clock(&mut f, at(2026, 12, 9) + HOUR);
    clear(&mut f);
    assert_eq!(held(&mut f)[4..], [chest.clone(), chest]);
}
