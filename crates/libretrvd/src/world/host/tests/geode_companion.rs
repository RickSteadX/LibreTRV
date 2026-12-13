//! The Geode caves' host tests of G8b (plan §2 G8b): the companion's rows and node effects in a
//! cave, its follower NPC at the entry, to a second player in range, at a swap near Pell and at
//! the transfer out. The prefabs mirror the 103-475 install's qubrik_common under its paths.

use libretrv_content::tables::{
    Applies, Condition, Effect, EffectBase, EffectDetail, Equip, Intercept, InterceptEntry,
    ItemCatalog, Modifier, Prefab, Prefabs, Pulse, Requirements, StatEffect, UpgradeTree,
    UpgradeTrees,
};
use libretrv_entity::{Change, ComponentView, Val};
use libretrv_store::ItemRow;
use libretrv_world::geode::companion::{CompanionContent, ModuleMods};
use libretrv_world::geode::loadout::{NodeGrant, SuitContent, UpgradeValue};
use libretrv_world::inventory::ContainerKind;

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, LOADOUT_COMPONENT, Route, SELECT_MODULE_FOR_SLOT, loadout};
use crate::world::net_event::Param;

const QUBRIK: &str = "item/companion/qubrik_common";
const HECKBUG: &str = "item/companion/heckbug_common";
const THRUSTER: &str = "abilities/discovery/jump_thruster";
const NODES: &str = "abilities/discovery/companion";

/// The node effects of qubrik_common's levels 2-4 and their children's kinds.
const SPAWNERS: [(&str, u64); 3] = [
    ("barrier_energy_gain_01", 0x1B4),
    ("mining_02", 0x110),
    ("boot_acceleration_02", 0x38A),
];

fn node(name: &str) -> String {
    format!("{NODES}/{name}")
}

fn child(name: &str) -> String {
    format!("{NODES}/{name}_effect")
}

fn npc(item: &str) -> String {
    format!(
        "{}_npc",
        item.replace("item/companion/", "item/companion/npc/")
    )
}

/// An effect prefab of `component` lasting `duration`, refreshable, held in caves alone (the
/// install's node children: 2.5 s, refreshed every 2.0 s).
fn effect(path: &str, component: u64, duration: f32, detail: EffectDetail) -> Prefab {
    let base = EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let mut prefab = Prefab {
        path: path.to_owned(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        requirements: Some(Requirements {
            conditions: vec![Condition::WorldType {
                only: vec![16, 17],
                never: Vec::new(),
            }],
            of_controller: false,
        }),
        ..Prefab::default()
    };
    prefab.refreshes.refreshable = true;
    prefab
}

/// The three node effects, each a 0x108 spawner of its child every 2.0 s, and their children:
/// the barrier's intercept, mining_02's 0x110 {14 ×1.15 f5 16}, the boots' 0x38A.
fn prefabs() -> Prefabs {
    let mut all = Vec::new();
    for (name, component) in SPAWNERS {
        let pulse = Pulse {
            applies: Applies {
                effect: child(name),
                by_holder: true,
                transient: true,
                removed_at_end: false,
            },
            period: 2.0,
            shape: None,
            bone: String::new(),
            offset: [0.0; 3],
            at_holder: false,
            keeps_holder: true,
            delay: 0.0,
        };
        all.push(effect(&node(name), 0x108, -1.0, EffectDetail::Pulse(pulse)));
        let detail = match component {
            0x110 => EffectDetail::Stats(StatEffect {
                modifiers: vec![row(14, 4, 1.15, 16)],
                holder_is_source: false,
            }),
            0x1B4 => EffectDetail::Intercept(Intercept {
                mode: 1,
                removes: false,
                own_caster: false,
                entries: vec![InterceptEntry {
                    into: String::new(),
                    intercepts: vec!["test/nothing".into()],
                }],
                cast: true,
                sourced: false,
            }),
            _ => EffectDetail::Other,
        };
        all.push(effect(&child(name), component, 2.5, detail));
    }
    Prefabs::from_prefabs(all)
}

fn row(stat: i64, op: i64, amount: f32, flags: i64) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: String::new(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A host whose content holds the two companions (their trees, level mods and NPCs), qubrik's
/// node effects and the jump thruster, and a cave b-1 opened as G1 opens one.
fn companion_fixture() -> (Fixture, WorldId) {
    let item = |path: &str, category: &str, slot_type: i64, tree: Option<String>| ItemDef {
        category: category.into(),
        equip: Some(Equip {
            slot_type,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        components: vec![0x62, 0x68],
        upgrade_tree: tree,
        ..ItemDef::new(path)
    };
    let key = |path: &str| path.trim_start_matches("item/companion/").to_owned();
    let tree = |path: &str| Some(format!("{}_upgrade_tree", key(path)));
    let mut items = vec![
        item(HECKBUG, "Geode", 46, tree(HECKBUG)),
        item(QUBRIK, "Geode", 46, tree(QUBRIK)),
        item(THRUSTER, "Discovery", 40, None),
    ];
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut world = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(prefabs());
    let level = |path: &str, n: u8| format!("{}_level_0{n}", key(path));
    world.upgrade_trees = UpgradeTrees::from_trees([QUBRIK, HECKBUG].map(|path| {
        let nodes = (2..=4).map(|n| (level(path, n), Vec::new()));
        let name = tree(path).unwrap();
        (name, UpgradeTree::chain(&level(path, 1), nodes))
    }));
    let stats = |amount| NodeGrant {
        stats: vec![row(36, 1, amount, 20)],
        ..NodeGrant::default()
    };
    let effects = |name: &str| NodeGrant {
        effects: vec![node(name)],
        ..NodeGrant::default()
    };
    let mut grants = vec![
        (level(QUBRIK, 1), stats(300.0)),
        (level(HECKBUG, 1), stats(400.0)),
    ];
    grants.extend(
        (2..=4)
            .zip(SPAWNERS)
            .map(|(n, (name, _))| (level(QUBRIK, n), effects(name))),
    );
    world.suit = SuitContent {
        grants: grants.into_iter().collect(),
        unlockers: Vec::new(),
    };
    let boots = ModuleMods {
        module: THRUSTER.into(),
        values: vec![UpgradeValue {
            name: "thrustAccelerationXZ".into(),
            op: 1,
            amount: 2.0,
        }],
    };
    world.companions = CompanionContent {
        npcs: [QUBRIK, HECKBUG]
            .map(|path| (path.to_owned(), npc(path)))
            .into(),
        module_mods: [(child("boot_acceleration_02"), boots)].into(),
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(world));
    let cave = f.host.registry.open_cave(&mut f.store, 'b', 7).unwrap();
    (f, cave)
}

/// `account`'s rows: qubrik trained to level 4 in 0x3AA slot 0, an untrained heckbug in the
/// GeodeInventory's slot 0, the jump thruster in the DiscoveryInventory's slot 5.
fn write_rows(f: &mut Fixture, account: AccountId) {
    let nodes = [
        "qubrik_common_level_02",
        "qubrik_common_level_03",
        "qubrik_common_level_04",
    ];
    let rows = [
        ItemRow {
            container: ContainerKind::Modules.index(),
            slot: 0,
            prefab: QUBRIK.into(),
            count: 1,
            data: Some(serde_json::json!({"upgraded": {"nodes": nodes}})),
        },
        ItemRow {
            container: ContainerKind::Geode.index(),
            slot: 0,
            prefab: HECKBUG.into(),
            count: 1,
            data: None,
        },
        ItemRow {
            container: ContainerKind::Discovery.index(),
            slot: 5,
            prefab: THRUSTER.into(),
            count: 1,
            data: None,
        },
    ];
    f.store.items().write(account, &rows, &[]).unwrap();
}

/// `account`'s player joins `world` as session `n`, entity `40 + n`, as its game connection does
/// (`WorldHost::join_deferred`), then loads: its outbox, the frame its connection sends before the
/// entry frame and the join's messages after it.
fn join_in(
    f: &mut Fixture,
    world: WorldId,
    n: u64,
    account: AccountId,
) -> (OutboxReader, Vec<RawMessage>, Vec<RawMessage>) {
    let (outbox, reader) = outbox();
    let (map, map_reader) = map_outbox();
    f.maps.insert(n, map_reader);
    let roles = f.host.entry.embedded_entities() as u64;
    let join = Join {
        world,
        session: SessionId(n),
        account,
        entity: EntityId(40 + n),
        outbox,
        map: Some(map),
        seat: Seat::Client,
        embedded: (1..=roles).map(|k| (40 + n) * 1000 + k).collect(),
        shown_name: None,
        clock: None,
        started: None,
    };
    let (before, present) = f.host.join_deferred(&mut f.store, join).unwrap();
    f.host.client_loaded(&mut f.store, SessionId(n));
    let present = present.into_iter().filter_map(Direct::build).collect();
    (reader, before, present)
}

/// The 0x378 f1 over its prefab of the companion in 0x3AA slot 0 of session `n`'s entry.
fn entry_named(f: &mut Fixture, n: u64) -> Option<Val> {
    let profile = f.host.own_profile(&mut f.store, SessionId(n)).unwrap();
    let ids = OwnIds {
        entity: 40 + n,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let Some(Val::List(slots)) = entity.component(0x3AA).unwrap().field(0) else {
        panic!("0x3AA's slots");
    };
    let Val::Obj(slot) = &slots[0] else {
        panic!("slot 0");
    };
    let Some(Val::Prefab { overrides, .. }) = slot.get(0, 0) else {
        panic!("over its prefab");
    };
    let (_, npc) = overrides.iter().find(|(wire, _)| *wire == 0x378)?;
    ComponentView::parse_delta(0x378, npc).ok()?.get(0, 1)
}

/// The asset spawns among `messages`: each one's entity, asset path, cell fields 3-5 and
/// whether its overrides carry a place (0x2E).
fn asset_spawns(messages: &[RawMessage]) -> Vec<(u64, String, Vec<u32>, bool)> {
    let spawns = messages
        .iter()
        .filter(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID);
    spawns
        .filter_map(|message| {
            let id = u64::try_from(message.field(0)?.value.as_int()?).ok()?;
            let path = message.field(2)?.value.as_bytes()?;
            let cell = (3..=5)
                .filter(|&num| message.field(num).is_some())
                .collect();
            let overrides = message.field(1)?.value.as_bytes()?;
            let placed = update_components(&RawMessage {
                type_id: wire::WorldEntityUpdate::TYPE_ID,
                fields: vec![libretrv_codec::RawField::bytes(1, overrides.to_vec())],
            });
            let placed = placed.iter().any(|(wire, _)| *wire == 0x2E);
            Some((id, String::from_utf8_lossy(path).into_owned(), cell, placed))
        })
        .collect()
}

/// The ids `WORLD_ENTITY_POSITION` takes away among `messages`.
fn removed(messages: &[RawMessage]) -> Vec<u64> {
    let gone = messages
        .iter()
        .filter(|m| m.type_id == wire::WorldEntityPosition::TYPE_ID);
    gone.filter_map(|m| u64::try_from(m.field(0)?.value.as_int()?).ok())
        .collect()
}

/// The 0x9E f0 states told of `follower` among `messages`.
fn states(messages: &[RawMessage], follower: u64) -> Vec<Val> {
    let bodies = deltas(messages, follower, 0x9E).into_iter();
    let state = |body: Vec<u8>| ComponentView::parse_delta(0x9E, &body).ok()?.get(0, 0);
    bodies.filter_map(state).collect()
}

/// The `ResetActivationTime` indexes among `messages`.
fn resets(messages: &[RawMessage]) -> Vec<i64> {
    let index = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == "ReceiveEffectRPC").then_some(())?;
        let params = crate::world::net_event::parse_params(&event.params.bytes).ok()?;
        match params.get(2)? {
            Param::Int(index) => Some(*index),
            _ => None,
        }
    };
    messages.iter().filter_map(index).collect()
}

/// The 0x378 f1 that `messages` patch into 0x3AA slot 0 of entity 41.
fn named(messages: &[RawMessage]) -> Vec<Val> {
    let mut out = Vec::new();
    for body in deltas(messages, 41, 0x3AA) {
        let Some(patch) = ComponentView::parse_delta(0x3AA, &body)
            .unwrap()
            .patch(0, 0)
        else {
            continue;
        };
        for (slot, change) in patch.entries {
            let (Change::Update(Val::Obj(item)) | Change::Replace(Val::Obj(item))) = change else {
                continue;
            };
            let Some(Val::Patch { changes }) = item.get(0, 0) else {
                continue;
            };
            let npc = changes.iter().find(|(wire, _)| *wire == 0x378);
            let npc = npc.and_then(|(_, b)| ComponentView::parse_delta(0x378, b).ok()?.get(0, 1));
            out.extend(npc.filter(|_| slot == 0));
        }
    }
    out
}

/// The prefabs `messages` add to entity 41's effect map f1, and the ids they remove.
fn effect_map(messages: &[RawMessage]) -> (Vec<String>, Vec<u64>) {
    let (mut added, mut gone) = (Vec::new(), Vec::new());
    for body in deltas(messages, 41, 0x102) {
        let Some(patch) = ComponentView::parse_delta(0x102, &body)
            .unwrap()
            .patch(0, 1)
        else {
            continue;
        };
        gone.extend(patch.removed);
        for (_, change) in patch.entries {
            if let Change::Replace(Val::Obj(entry)) = change
                && let Some(Val::Prefab { path, .. }) = entry.get(0, 0)
            {
                added.push(path.clone());
            }
        }
    }
    (added, gone)
}

/// Alice's sheet rows of the companions' stats, each (stat, op, amount, flags).
fn companion_rows(f: &Fixture) -> Vec<(i64, i64, f32, i64)> {
    let sheet = f.host.registry().stats(SessionId(1)).unwrap();
    let rows = sheet.modifiers().values();
    let mine = rows.filter(|m| m.label.is_empty() && matches!(m.stat, 14 | 36));
    mine.map(|m| (m.stat, m.op, m.amount, m.flags)).collect()
}

/// Alice enters with a qubrik: its level row {36 +300 f5 20} and mining_02's {14 ×1.15 f5 16} on
/// her sheet, G.A.S. 1200; her follower alone in the frame before her entry frame, in the asset
/// form with no cell and no place, then its first update (state 1); her entry names it in 0x3AA
/// slot 0 and the join puts the boots on; state 5 9 ms on and its place 900 ms on, the first tick
/// after the load telling no name and no boots again; Bob, in range, is shown it with its place
/// and cell. The triad of resets comes every 2.0 s, the boots' with their 0x102 patch. The
/// transfer out tells Alice it gone in the frame after `WORLD_TRANSFER`, her leave tells Bob.
#[test]
fn the_entry_brings_the_companions_rows_and_its_follower_in_range() {
    let (mut f, cave) = companion_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    write_rows(&mut f, alice);
    let (mut to_bob, ..) = join_in(&mut f, cave, 2, bob);
    f.moved(2, ARRIVAL);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_bob);

    let (mut to_alice, before, direct) = join_in(&mut f, cave, 1, alice);
    assert_eq!(companion_rows(&f), [(36, 1, 300.0, 20), (14, 4, 1.15, 16)]);
    assert_eq!(
        f.host.registry().stats(SessionId(1)).unwrap().max_health(),
        1200.0
    );
    let qubrik = npc(QUBRIK);
    let spawns = asset_spawns(&before);
    let [(follower, path, cell, placed)] = &spawns[..] else {
        panic!("one follower spawn before the entry frame: {before:?}");
    };
    let follower = *follower;
    assert_eq!(*path, qubrik);
    assert!(
        cell.is_empty() && !*placed,
        "the entry form: no cell, no place"
    );
    let [_, first] = &before[..] else {
        panic!("its spawn, then its first update: {before:?}");
    };
    assert_eq!(deltas(std::slice::from_ref(first), follower, 0x26).len(), 1);
    assert_eq!(states(&before, follower), [Val::Int(1)]);
    assert!(
        asset_spawns(&direct).is_empty(),
        "none after the entry frame"
    );
    assert_eq!(entry_named(&mut f, 1), Some(Val::I64(follower as i64)));
    assert_eq!(effect_map(&direct).0, [child("boot_acceleration_02")]);

    // Bob in range: the follower with its place and the cell of its chunk.
    let to_bob_told = drain(&mut to_bob);
    let seen = asset_spawns(&to_bob_told);
    let seen: Vec<_> = seen.iter().filter(|(id, ..)| *id == follower).collect();
    let [(_, path, cell, placed)] = &seen[..] else {
        panic!("Bob is shown the follower once: {seen:?}");
    };
    assert_eq!(*path, qubrik);
    assert!(*placed && !cell.is_empty());

    // The first tick after the load: nothing named or put on again; state 5, then its place.
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    f.moved(1, ARRIVAL);
    f.host.think(&mut f.store, ms(10));
    let told = drain(&mut to_alice);
    assert!(named(&told).is_empty());
    assert!(effect_map(&told).0.is_empty());
    assert_eq!(states(&told, follower), [Val::Int(5)]);
    f.host.think(&mut f.store, ms(1000));
    let told = drain(&mut to_alice);
    assert_eq!(deltas(&told, follower, 0x2E).len(), 1, "its place");

    // The triad every 2.0 s, the first a period after it came, the boots' with their 0x102 patch.
    let mut seen = Vec::new();
    for at in (1100..=6500).step_by(100) {
        f.host.think(&mut f.store, ms(at));
        let told = drain(&mut to_alice);
        let reset = resets(&told);
        if !reset.is_empty() {
            seen.push((at, reset, deltas(&told, 41, 0x102).len()));
        }
    }
    let triad = || vec![218, 136, 453];
    let spacing: Vec<_> = seen.windows(2).map(|w| w[1].0 - w[0].0).collect();
    assert_eq!(spacing, [2000, 2000], "{seen:?}");
    assert!(
        seen.iter()
            .all(|(_, reset, patched)| *reset == triad() && *patched == 1)
    );

    // The transfer out, then the leave.
    let gone = f.host.depart(SessionId(1));
    assert!(removed(&gone).contains(&follower));
    drain(&mut to_bob);
    f.host.leave(&mut f.store, SessionId(1));
    assert!(removed(&drain(&mut to_bob)).contains(&follower));
}

/// `SelectModuleForSlot (global, 46)` of Alice at `now`.
fn select(f: &mut Fixture, global: i64, now: Instant) {
    let call = Call {
        name: SELECT_MODULE_FOR_SLOT.into(),
        component: Some(LOADOUT_COMPONENT),
        item: None,
        params: vec![Param::Int(global), Param::Int(46)],
        in_cave: true,
    };
    let routed = loadout::select(&mut f.host, &mut f.store, SessionId(1), &call, now);
    assert_eq!(routed, Route::Handled(()));
}

/// Near Pell, qubrik out for heckbug: one frame with the new follower (asset form, its chunk's
/// cell), the old one's removal, the new one's first update, the answer, its name in 0x3AA slot
/// 0 and G.A.S. 1200 → 900 → 1300 by two SetHealthLocal; the +400 row alone; the boots off 0x102
/// and the thruster's 0x382; no reset at the choice, none after.
#[test]
fn a_swap_near_pell_brings_the_new_follower_in_one_frame() {
    let (mut f, cave) = companion_fixture();
    let alice = f.account("Alice");
    write_rows(&mut f, alice);
    let (mut to_alice, before, _) = join_in(&mut f, cave, 1, alice);
    let old = asset_spawns(&before)[0].0;
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    f.moved(1, ARRIVAL);
    let mut seen = Vec::new();
    for at in (0..=2500).step_by(100) {
        f.host.think(&mut f.store, ms(at));
        let reset = resets(&drain(&mut to_alice));
        if !reset.is_empty() {
            seen.push(reset);
        }
    }
    assert_eq!(seen, [vec![218, 136, 453]]);

    select(&mut f, 1600, ms(2550));
    f.host.think(&mut f.store, ms(2550 + 91));
    let frames: Vec<Vec<RawMessage>> = drain_frames(&mut to_alice)
        .into_iter()
        .filter(|frame| !frame.is_empty())
        .collect();
    let [frame] = &frames[..] else {
        panic!("one frame: {frames:?}");
    };
    let heckbug = npc(HECKBUG);
    let spawns = asset_spawns(frame);
    let [(new, path, cell, placed)] = &spawns[..] else {
        panic!("one spawn: {spawns:?}");
    };
    assert_eq!(*path, heckbug);
    assert!(
        *placed && !cell.is_empty(),
        "the swap's form: its place and cell"
    );
    assert_eq!(removed(frame), [old]);
    assert_eq!(states(frame, *new), [Val::Int(1)]);
    assert_eq!(named(frame), [Val::I64(*new as i64)]);
    let health: Vec<(u64, i64)> = frame.iter().filter_map(set_health).collect();
    assert_eq!(health, [(41, 900), (41, 1300)]);
    assert!(resets(frame).is_empty(), "no reset at a choice");
    let (added, gone) = effect_map(frame);
    assert!(added.is_empty());
    assert_eq!(gone.len(), 1, "the boots off");
    let thruster = deltas(frame, 41, 0x374);
    assert_eq!(thruster.len(), 1, "the thruster's 0x382 changed");
    assert_eq!(companion_rows(&f), [(36, 1, 400.0, 20)]);

    // Heckbug untrained: no node effects, no more resets.
    for at in (2700..=7000).step_by(100) {
        f.host.think(&mut f.store, ms(at));
        assert!(resets(&drain(&mut to_alice)).is_empty());
    }
}
