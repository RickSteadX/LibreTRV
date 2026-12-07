//! Who sees a gated NPC: Fiona Catastra, whose gate asks `visibility_catastrophe`, which an
//! equipped Catastrophe banner gives. The prefabs, item and effect stand in for the install's.

use super::*;
use libretrv_content::tables::{
    AbilityUse, AbilityUses, BARE_EFFECT_COMPONENT, Effect, EffectBase, EffectDetail, Equip,
    ITEM_EFFECTS_USE, ItemCatalog, ItemDef, ItemEffects, Param, Prefab, Prefabs, Requirement,
    UseKind, VisibilityGates, item_type, prefab_key, slot_type,
};
use libretrv_world::inventory::{ContainerKind, class_slot, global_slot};

const FIONA: &str = "npc/noncombat/merchant_pentapod_catastrophe";
const FIONA_ITEM: &str = "placeable/npc/merchant_pentapod_catastrophe";
const BANNER: &str = "equipment/banner/banner_catastrophe";
const VISION: &str = "abilities/equipment/catastrophe_vision_banner";
const GRAVESIGHT: &str = "visibility_catastrophe";

/// The placeholder content with Fiona gated on [`GRAVESIGHT`], an item placing her, and the
/// banner, whose effect list holds the effect carrying the tag, one the engine runs when `runs`
/// (else it holds a made-up kind, as the install's holds a grave the engine does not run yet).
fn gravesight_content(runs: bool) -> WorldContent {
    let mut content = (*tables::placeholder()).clone();
    let gate = Requirement {
        kind: "tags".into(),
        fields: vec![(0, Param::Texts(vec![GRAVESIGHT.into()]))],
        children: Vec::new(),
    };
    content.visibility = Arc::new(VisibilityGates::from_gates([(FIONA, vec![gate])]));
    content.objects =
        libretrv_world::ObjectCatalog::from_pairs([(FIONA_ITEM.into(), FIONA.into())]);
    let base = EffectBase {
        world_check: true,
        duration: f32::MIN,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let vision = Prefab {
        path: prefab_key(VISION),
        components: if runs {
            vec![BARE_EFFECT_COMPONENT]
        } else {
            vec![BARE_EFFECT_COMPONENT, 0x7ffe]
        },
        tags: vec![GRAVESIGHT.into()],
        effect: Some(Effect {
            component: BARE_EFFECT_COMPONENT,
            base,
            detail: EffectDetail::Bare,
        }),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([vision]));
    let banner = AbilityUse {
        path: prefab_key(BANNER),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(VISION)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    content.abilities = AbilityUses::from_uses([banner])
        .with_gear([BANNER])
        .with_readiness(&content.prefabs);
    let item = ItemDef {
        category: "Items".into(),
        item_type: item_type::PVP_BANNER,
        equip: Some(Equip {
            slot_type: slot_type::PVP_BANNER,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(BANNER)
    };
    content.items = ItemCatalog::from_items(vec![item]).into();
    content
}

/// The 0x316 deltas of Fiona's updates among `messages`.
fn flags(messages: &[RawMessage], fiona: u64) -> Vec<Vec<u8>> {
    deltas(
        messages,
        fiona,
        libretrv_content::tables::VISIBILITY_FLAG_COMPONENT,
    )
}

/// Fiona, placed beside Alice, comes with Alice's own entry false; the banner equipped gives
/// her the tag, worn when the engine runs its effect and listed when not, and within a second her
/// entry turns true in place; unequipped, false again.
#[test]
fn with_the_catastrophe_banner_equipped_the_player_sees_fiona_without_it_not() {
    sees_fiona_with_the_banner(true);
    sees_fiona_with_the_banner(false);
}

fn sees_fiona_with_the_banner(runs: bool) {
    use crate::world::content::testing::{built, entry};
    let hub = Arc::new(entry::hub(built::builder_of(&[0]), Some(0)));
    let content = Arc::new(gravesight_content(runs));
    let mut f = Fixture::start_with_content(None, hub, Some(0), FIRST_ID, content);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let world = f.hub;
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), world, FIONA_ITEM, cell, 0)
        .unwrap();
    let placed = drain(&mut to_alice);
    let fiona = objects_in(&placed).0[0].entity;
    // Alice's own entry, false (op 1, f0 written, as the goldens' spawns hold it).
    let entry = |op: u8, sees: u8| vec![op, 0x52, 0x00, sees, 0x1e];
    let holds = |deltas: &[Vec<u8>], entry: Vec<u8>| {
        deltas
            .iter()
            .any(|body| body.windows(5).any(|at| at == entry))
    };
    assert!(holds(&flags(&placed, fiona), entry(1, 0)), "{placed:?}");
    // Equipped, the banner gives the tag; the next look flips her entry in place.
    let stack = [libretrv_world::ItemStack::new(BANNER, 1)];
    let actor = Actor::server();
    f.host
        .grant_items(&mut f.store, actor, "test", alice, &stack, "test")
        .unwrap();
    f.host
        .equip_prefab(&mut f.store, SessionId(1), BANNER)
        .unwrap();
    let instance = f.host.registry().instance(f.hub).unwrap();
    let on = instance.effects().on(libretrv_world::EntityId(41));
    let worn = on.map(|effect| effect.prefab.clone()).collect::<Vec<_>>();
    assert_eq!(worn, [prefab_key(VISION)][..usize::from(runs)]);
    let now = Instant::now();
    f.host.think(&mut f.store, now + Duration::from_secs(2));
    assert!(holds(&flags(&drain(&mut to_alice), fiona), entry(2, 2)));
    // Unequipped, hidden again.
    let at = class_slot(0, slot_type::PVP_BANNER).unwrap();
    let banner_slot = global_slot(ContainerKind::Class, at).unwrap();
    f.host
        .equip_request(
            &mut f.store,
            SessionId(1),
            banner_slot,
            EquipRequest::Unequip,
        )
        .unwrap();
    f.host.think(&mut f.store, now + Duration::from_secs(4));
    assert!(holds(&flags(&drain(&mut to_alice), fiona), entry(2, 0)));
}

/// The October hub entry `TRV_PRIVATE_ENTRY` names, read with the install `TRV_INSTALL` names: the
/// capture's players' flags its spawns hold (OBSERVED: 64 spawns, all form B) are left out of nearly every
/// one, each spawn otherwise as captured, and the gated spawns it sends are found.
#[test]
fn the_hub_entrys_spawns_leave_the_captures_flags_out() {
    use crate::world::content::{
        CapturedEntryContent, HubEntry, PlayerBuilder, spawn_components, spawn_prefab,
    };
    use libretrv_content::tables::VISIBILITY_FLAG_COMPONENT;
    use libretrv_entity::Val;
    let (Some(root), Some(path)) = (
        std::env::var_os("TRV_INSTALL"),
        std::env::var_os("TRV_PRIVATE_ENTRY"),
    ) else {
        return;
    };
    let file = CapturedEntryContent::load(std::path::Path::new(&path)).unwrap();
    let install = libretrv_content::Install::open(&root).unwrap();
    let players = PlayerBuilder::load(&install, BaseStats::of(Data::builtin())).unwrap();
    let entry = HubEntry::new(&file, Arc::new(players), Some(0)).unwrap();
    let (ours, cleared) = entry.without_stale_flags();
    let held = |spawn: &wire::WorldSpawnEntity| {
        let components = spawn_components(spawn);
        let flags = components
            .iter()
            .find(|view| view.wire() == VISIBILITY_FLAG_COMPONENT);
        match flags.and_then(|flags| flags.get(0, 0)) {
            Some(Val::Map(entries) | Val::Entries(entries)) => entries.len(),
            _ => 0,
        }
    };
    let holding = |entry: &HubEntry| entry.spawn_burst().filter(|spawn| held(spawn) > 0).count();
    let (before, after) = (holding(&entry), holding(&ours));
    assert_eq!(before - after, cleared);
    assert!(cleared * 10 >= before * 9, "{cleared} of {before} cleared");
    let prefabs = |entry: &HubEntry| entry.spawn_burst().map(spawn_prefab).collect::<Vec<_>>();
    assert_eq!(prefabs(&entry), prefabs(&ours));
    let gates = VisibilityGates::load(&install).unwrap();
    let gated = |spawn: &&wire::WorldSpawnEntity| {
        spawn_prefab(spawn).is_some_and(|prefab| gates.gate(&prefab).is_some())
    };
    let sent = ours.spawns_sent().filter(gated).count();
    assert!(sent > 0);
    eprintln!("{cleared} of {before} spawns cleared; {sent} gated spawns sent");
}
