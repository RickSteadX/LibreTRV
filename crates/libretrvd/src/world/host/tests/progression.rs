//! Progression systems beyond the Star Chart, the Minor Experience Coin and the subclass's
//! answers, through the world host.

use super::*;
use crate::world::net_event::ProgressionAsk::{self, Reset, Unlock, Upgrade};
use libretrv_content::tables::{
    Grant, ItemCatalog, ItemDef, Material, Node, Param, ProfessionTier, Professions,
    ProgressionSystem, ProgressionSystems, Requirement, Root, Upgrade as Tier,
};
use libretrv_world::inventory::ContainerKind;

const ELEMENT: &str = "item/crafting/gearcrafting/block_element";
const GEAR_KEY: &str = "item/key/gearcrafting";
const TIER_1: &str = "gearcrafting.unlock_tier_1";
const TIER_2: &str = "gearcrafting.unlock_tier_2";
const ONCRAFT: &str = "gearcrafting.lootbox_oncraft_1";
/// The Gearcrafting profession (the client's `KProfessionType`).
const GEARCRAFTING: i64 = 6;

fn cost(prefab: &str, count: i64) -> Vec<Material> {
    vec![Material {
        prefab: prefab.to_owned(),
        count,
    }]
}

/// Gearcrafting as the 103-457 files lay it out, cut to its first path (forms, the dump of
/// `prefabs/progression/gearcrafting` and its tree and upgrades). The free root is held from the
/// status's creation. Tier 2 is unlocked by elements once the Gearcrafting profession reaches
/// level 6 (its `setall` of `Profession {0: 6, 1: 6.0, 2: 0.0, 3: 0}`; the file's PowerRank 5,000
/// left out). Its upgrade gives the tag `gearcrafting_tier_2`. The first on-craft node is free and
/// open after it. Up to 7 upgrades, reset mode 1, one Gearcrafting Key a reset.
fn gearcrafting() -> ProgressionSystem {
    let profession = Requirement {
        kind: "profession".to_owned(),
        fields: vec![
            (0, Param::Int(GEARCRAFTING)),
            (1, Param::Float(6.0)),
            (2, Param::Float(0.0)),
            (3, Param::Int(0)),
        ],
        children: Vec::new(),
    };
    let tier_2 = Node {
        cost: cost(ELEMENT, 50),
        requirement: Some(Requirement {
            kind: "setall".to_owned(),
            fields: Vec::new(),
            children: vec![profession],
        }),
        ..Node::default()
    };
    let after_tier_2 = Requirement {
        kind: "progression".to_owned(),
        fields: vec![
            (0, Param::Text("gearcrafting".to_owned())),
            (1, Param::Text(String::new())),
            (2, Param::Text(TIER_2.to_owned())),
        ],
        children: Vec::new(),
    };
    let oncraft = Node {
        requirement: Some(after_tier_2),
        auto_unlock: true,
        ..Node::default()
    };
    let nodes = [
        (
            TIER_1,
            Node {
                auto_unlock: true,
                ..Node::default()
            },
        ),
        (TIER_2, tier_2),
        (ONCRAFT, oncraft),
    ];
    let tier = |parent: Option<&str>, children: &[&str], cost, grant| Tier {
        cost,
        parent: parent.map(str::to_owned),
        root: TIER_1.to_owned(),
        children: children.iter().map(|&child| child.to_owned()).collect(),
        grant,
    };
    let tag = Grant::Tags(vec!["gearcrafting_tier_2".to_owned()]);
    let upgrades = [
        (TIER_1, tier(None, &[TIER_2], Vec::new(), Grant::Nothing)),
        (
            TIER_2,
            tier(Some(TIER_1), &[ONCRAFT], cost(ELEMENT, 50), tag),
        ),
        (
            ONCRAFT,
            tier(Some(TIER_2), &[], cost(ELEMENT, 50), Grant::Nothing),
        ),
    ];
    ProgressionSystem {
        name: "gearcrafting".to_owned(),
        roots: vec![Root {
            node: TIER_1.to_owned(),
            at_creation: true,
        }],
        unlock_cap: -1,
        upgrade_cap: 7,
        downgrade: false,
        reset_mode: 1,
        reset_cost: cost(GEAR_KEY, 1),
        nodes: (nodes.into_iter())
            .map(|(id, node)| (id.to_owned(), node))
            .collect(),
        upgrades: (upgrades.into_iter())
            .map(|(id, tier)| (id.to_owned(), tier))
            .collect(),
    }
}

/// Gearcrafting at its bench. Tier 2 stays shut below Gearcrafting level 6 and opens at it for its
/// elements. Its upgrade gives the tier's tag, which the Crystal recipes' `tags` requirement asks.
/// The Gearcrafting Key's `ResetSystem` (reset mode 1) takes the key and returns the chosen
/// upgrades. Nothing is given back, the root is held again and the unlock kept. A refund is
/// refused.
#[test]
fn gearcrafting_node_unlocks_and_resets() {
    let item = |path: &str| ItemDef {
        category: "Currency".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(vec![item(ELEMENT), item(GEAR_KEY)]));
    let mut tiers = vec![Vec::new(); 7];
    tiers[usize::try_from(GEARCRAFTING).unwrap()] = (0..6)
        .map(|at| ProfessionTier {
            name: format!("tier {at}"),
            skill: 10 * at,
            recipes: Vec::new(),
        })
        .collect();
    content.professions = Professions::from_tiers(tiers);
    content.progression = ProgressionSystems {
        systems: [("gearcrafting".to_owned(), gearcrafting())].into(),
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let held = [(ELEMENT, 200), (GEAR_KEY, 1)].map(|(prefab, count)| libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: if prefab == ELEMENT { 0 } else { 1 },
        prefab: prefab.into(),
        count,
        data: None,
    });
    f.store.items().write(alice, &held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let ask = |f: &mut Fixture, ask: ProgressionAsk| {
        f.host
            .progression(&mut f.store, alice_s, "gearcrafting", &ask);
    };
    let count = |f: &Fixture, prefab| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(prefab)
    };
    let tagged = |f: &Fixture| {
        let content = f.host.registry().content();
        let member = &f.host.members[&alice_s];
        crate::world::host::progression::holds_tag(content, member, "gearcrafting_tier_2")
    };
    let status = |f: &Fixture| f.host.members[&alice_s].progression["gearcrafting"].clone();

    // Level 4 (skill 35): tier 2 stays shut and nothing is taken.
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let skill = |f: &mut Fixture, skill| {
        f.host
            .set_crafting_skill(&mut f.store, admin, alice, (GEARCRAFTING, skill))
            .unwrap();
    };
    skill(&mut f, 35);
    ask(&mut f, Unlock(TIER_2.into()));
    assert_eq!(count(&f, ELEMENT), 200);
    assert!(status(&f).unlocked.is_empty());
    // Level 6 (skill 50): its elements unlock it; its upgrade gives the tag.
    skill(&mut f, 50);
    ask(&mut f, Unlock(TIER_2.into()));
    assert_eq!(status(&f).unlocked, [TIER_2]);
    assert!(!tagged(&f));
    ask(&mut f, Upgrade(TIER_2.into()));
    ask(&mut f, Upgrade(ONCRAFT.into()));
    assert_eq!(status(&f).upgrades, [TIER_1, TIER_2, ONCRAFT]);
    assert_eq!(count(&f, ELEMENT), 50);
    assert!(tagged(&f));
    drain(&mut to_alice);

    // A refund is not this system's (reset mode 1): the refresh alone, nothing changed.
    ask(&mut f, ProgressionAsk::Refund);
    let frames = drain_frames(&mut to_alice);
    assert_eq!(
        frames.iter().map(|frame| names(frame)).collect::<Vec<_>>(),
        [["ClientRefreshProgressionUI"]]
    );
    assert_eq!(count(&f, GEAR_KEY), 1);
    // The key's reset: the chosen upgrades return, their elements do not, the unlock stays.
    ask(&mut f, Reset);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    let after = status(&f);
    assert_eq!(
        (after.upgrades, after.unlocked),
        (vec![TIER_1.to_owned()], vec![TIER_2.to_owned()])
    );
    assert_eq!((count(&f, GEAR_KEY), count(&f, ELEMENT)), (0, 50));
    assert!(!tagged(&f));
    // Without a key, the next reset changes nothing.
    ask(&mut f, Upgrade(TIER_2.into()));
    ask(&mut f, Reset);
    assert_eq!(status(&f).upgrades, [TIER_1, TIER_2]);
}

/// A knight with the solarion as its subclass, solarion level 10 (5 + 10 Light under
/// `subclassmods`), in the made-up hub of knights, gunslingers and solarions.
fn subclassed() -> (Fixture, AccountId) {
    use crate::world::content::testing::{built, entry};
    use libretrv_content::tables::{ClassGear, Modifier};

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
    let admin = Actor::Admin { uid: 1, pid: 1 };
    f.host
        .admin_subclass(&mut f.store, admin, alice, ("knight", Some("solarion")))
        .unwrap();
    (f, alice)
}

/// The authority skips the subclass's rows while the player's PvP state is set (`FUN_140645dc0`). A
/// world's entry sets it from the world's combat mode (`FUN_14072f0f0`). In a world whose PvP
/// switch is on, the knight enters without its solarion's Light and power rank. A later entry with
/// the switch off has them again.
#[test]
fn pvp_drops_subclass_rows() {
    let (mut f, alice) = subclassed();
    let alice_s = SessionId(1);
    let enter = |f: &mut Fixture| {
        let (mut to_alice, _) = f.join(1, alice, 41);
        drain(&mut to_alice);
        let sheet = f.host.registry().stats(alice_s).unwrap();
        let subclass = sheet
            .modifiers()
            .values()
            .filter(|m| m.label == "subclassmods");
        (
            sheet.value(39),
            subclass.count(),
            f.host.registry().power_rank(alice_s),
        )
    };
    let (light, rows, power_rank) = enter(&mut f);
    assert_eq!((light, rows), (15.0, 2));
    f.host.leave(&mut f.store, alice_s);

    let admin = Actor::Admin { uid: 1, pid: 1 };
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, admin, hub, true, None)
        .unwrap();
    let (light, rows, pvp_rank) = enter(&mut f);
    assert_eq!((light, rows), (0.0, 0));
    assert_eq!(
        pvp_rank.zip(power_rank).map(|(pvp, not)| not - pvp),
        Some(30)
    );
    f.host.leave(&mut f.store, alice_s);

    f.host
        .set_pvp(&mut f.store, admin, hub, false, None)
        .unwrap();
    let (light, rows, _) = enter(&mut f);
    assert_eq!((light, rows), (15.0, 2));
}

/// An accepted `SetSubclass` is answered as the official server answered one (seen aw, 1
/// change). First `OnSubclassChangeComplete (subclass)`, then one update of the own entity
/// holding the class progression and the stats in the order of the official update. No stats of
/// its own come after it.
#[test]
fn subclass_change_answers_aw_order() {
    let (mut f, alice) = subclassed();
    let alice_s = SessionId(1);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    f.host
        .admin_subclass(&mut f.store, admin, alice, ("knight", None))
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let now = Instant::now();
    f.host
        .check_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    let frame = f
        .host
        .set_subclass(&mut f.store, alice_s, (0, 17), now)
        .unwrap();
    let [reply, update] = &frame[..] else {
        panic!("{} messages", frame.len());
    };
    assert_eq!(reply, &protocol::subclass_reply(41, 17));
    let own: Vec<u64> = update_components(update).iter().map(|(w, _)| *w).collect();
    assert_eq!(own, [0x14, 0x0e]);
    let later = drain(&mut to_alice);
    let own_stats = |m: &RawMessage| {
        m.field(0).and_then(|id| id.value.as_int()) == Some(41)
            && update_components(m).iter().any(|(wire, _)| *wire == 0x0e)
    };
    assert!(!later.iter().any(own_stats));
    assert_eq!(f.host.registry().stats(alice_s).unwrap().value(39), 15.0);
}

/// A class switch's own update holds what the official one did, in its order (seen aw, one
/// `SetClass` on 103-473). First the bar, class inventory, animation, rig, bindings and class
/// progression. Then the head, effects, costume, attachments, costume effects, fuel and stats, each
/// that changed. The stats are in it, none after it.
#[test]
fn a_class_switch_update_matches_aw() {
    const AW: [u64; 13] = [
        0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x102, 0x1ac, 0x178, 0x1ca, 0x1cc, 0x0e,
    ];
    let (mut f, alice) = subclassed();
    let alice_s = SessionId(1);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let switch = f.host.switch_class(&mut f.store, alice_s, 17).unwrap();
    let update = switch.own_update().expect("the switch's own update");
    let mut own: Vec<u64> = update_components(&update).iter().map(|(w, _)| *w).collect();
    own.dedup();
    let at: Vec<usize> = (own.iter())
        .map(|wire| {
            AW.iter()
                .position(|aw| aw == wire)
                .expect("a component aw's update held")
        })
        .collect();
    assert!(at.is_sorted(), "{own:x?}");
    assert!(own.contains(&0x14) && own.contains(&0x0e), "{own:x?}");
    let later = drain(&mut to_alice);
    let own_stats = |m: &RawMessage| {
        m.field(0).and_then(|id| id.value.as_int()) == Some(41)
            && update_components(m).iter().any(|(wire, _)| *wire == 0x0e)
    };
    assert!(!later.iter().any(own_stats));
}

/// A class at level 1 uses the Minor Experience Coin (`item/consumable/xp_level_10`, 0x2E0 s1
/// f0 10,000, f4 0; the 103-457 files) from the bag. One is taken, with `OnConsumed` on its
/// container. Its 10,000 is told as `GrantExperience`, and the class is at level 10 with 315
/// into it, not slowed. A second use with none left is cancelled.
#[test]
fn minor_xp_coin_reaches_10() {
    use libretrv_content::tables::ExperienceCoin;
    use libretrv_world::progress::Progress;

    const COIN: &str = "item/consumable/xp_level_10";
    let coin = ItemDef {
        category: "Items".into(),
        stackable: true,
        experience_coin: Some(ExperienceCoin {
            experience: 10_000,
            below_level: 0,
        }),
        ..ItemDef::new(COIN)
    };
    let content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(vec![coin]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let held = libretrv_store::ItemRow {
        container: ContainerKind::Adventure.index(),
        slot: 0,
        prefab: COIN.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[held], &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let inventory = f.host.registry().inventory(alice_s).unwrap();
    let found = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == COIN);
    let item = found.unwrap().2.item.id.0 as i64;
    let active = |f: &Fixture| {
        let class = f.host.active_class(alice_s).unwrap();
        let progress = f.host.registry().player_progress(alice_s).unwrap();
        progress.get(&class).copied().unwrap_or_default()
    };
    assert_eq!(active(&f), Progress::START);

    f.host.use_box(&mut f.store, alice_s, item, 7);
    assert_eq!(active(&f), Progress::at(10, 315));
    let told = drain(&mut to_alice);
    let told = names(&told);
    let at = |name: &str| told.iter().position(|told| told == name);
    let (consumed, granted) = (at("ReceiveItemRPC"), at("GrantExperience"));
    assert!(consumed.is_some() && consumed < granted, "{told:?}");
    assert!(at("ApplyLevelUpEffects").is_some(), "{told:?}");
    let left = f.host.registry().inventory(alice_s).unwrap();
    assert_eq!(left.count_of(COIN), 0);

    f.host.use_box(&mut f.store, alice_s, item, 8);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 8)]);
    assert_eq!(active(&f), Progress::at(10, 315));
}

/// With the install `TRV_INSTALL` names, runecrafting is served. The Air Rune's first node stays
/// shut until every Stone Rune node is upgraded (its `setall`, "Unlock all Stone Rune Nodes
/// first"). Then it takes its Deep Cores, Air Rune and Rune Fragments and gives
/// `swift_rune_unlock`, the tag the Swift Rune's recipe asks.
#[test]
fn runecrafting_opens_swift_rune() {
    const FRAGMENT: &str = "item/crafting/runecrafting/rune_fragment";
    const CORE: &str = "item/crafting/deep_core";
    const AIR: &str = "item/crafting/rune_air";
    const AIR_1: &str = "runecrafting.air_node_1";
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let swift = content
        .recipes
        .get("recipe_item_crafting_runecrafting_air_rune_swift")
        .and_then(|recipe| recipe.requirement.as_ref());
    assert!(
        format!("{swift:?}").contains("swift_rune_unlock"),
        "{swift:?}"
    );
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let alice = f.account("Alice");
    let held = [(FRAGMENT, 2000), (CORE, 15), (AIR, 1)];
    let held = held
        .iter()
        .zip(0..)
        .map(|(&(prefab, count), slot)| libretrv_store::ItemRow {
            container: ContainerKind::Currency.index(),
            slot,
            prefab: prefab.into(),
            count,
            data: None,
        });
    let held: Vec<_> = held.collect();
    f.store.items().write(alice, &held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let ask = |f: &mut Fixture, ask: ProgressionAsk| {
        f.host
            .progression(&mut f.store, alice_s, "runecrafting", &ask);
    };
    let count = |f: &Fixture, prefab| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(prefab)
    };
    let tagged = |f: &Fixture| {
        let content = f.host.registry().content();
        let member = &f.host.members[&alice_s];
        crate::world::host::progression::holds_tag(content, member, "swift_rune_unlock")
    };
    ask(&mut f, Unlock(AIR_1.into()));
    ask(&mut f, Upgrade(AIR_1.into()));
    assert_eq!(
        (count(&f, FRAGMENT), count(&f, CORE), count(&f, AIR)),
        (2000, 15, 1)
    );
    assert!(!tagged(&f));
    for node in 1..=8 {
        let node = format!("runecrafting.stone_node_{node}");
        ask(&mut f, Unlock(node.clone()));
        ask(&mut f, Upgrade(node));
    }
    // The stone nodes' 1,150 fragments, then the Air Rune's first node.
    assert_eq!(count(&f, FRAGMENT), 850);
    ask(&mut f, Unlock(AIR_1.into()));
    ask(&mut f, Upgrade(AIR_1.into()));
    assert_eq!(
        (count(&f, FRAGMENT), count(&f, CORE), count(&f, AIR)),
        (600, 0, 0)
    );
    assert!(tagged(&f));
}
