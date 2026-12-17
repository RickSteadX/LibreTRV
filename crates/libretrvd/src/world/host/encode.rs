//! The world host's encode table: the frames that tell a player of each of libretrv-world's
//! events, and what the other players are shown of a player and of its class switches.
//!
//! [`WorldHost::encode`] is the one place that turns libretrv-world's events into frames: for an
//! event and a player it names, the frames in order, each with its delivery, the connection it
//! takes and whether a client that stopped reading may lose it (lossy) or not (reliable,
//! [`Delivery`]), and [`WorldHost::route`] delivers them. Its docs hold the table, row by row. A
//! player who enters gets the frames of its join for its world connection in its entry, after
//! `WORLD_LOCAL_PLAYER_LOADED`: the players present, then the placed objects in the columns it
//! holds ([`Registry::show_objects`]) and the world's mobs ([`Registry::show_mobs`]); libretrv-world
//! addresses those, and what a later arrival is shown of the effects present, to it alone.
//!
//! The events about a player (its presence, moves, class, hits, health, inventory, stats,
//! interactions, energy, cooldowns, effects and bullets) reach only the players it is shown to
//! ([`WorldHost::shown_to`]): a hidden puppet, its hits and its health stay among the puppets. A
//! puppet has no map-data connection: what the table sends there does not reach it.
//!
//! A cornerstone's claim and what it shows are on the wire (the `plots` module); saving it and
//! picking it up are libretrv-world's domain operations without a message
//! ([`libretrv_world::Registry::save_cornerstone`] and [`libretrv_world::Registry::remove_cornerstone`];
//! docs/flows.md section 8).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    Category, EffectDetail, FamiliarForm, FuelDef, GRAPPLE_ATTACH_COMPONENT, NO_RIDE_COMPONENT,
    POLYMORPH_COMPONENT, RESIZE_COMPONENT, SLOT_SWAP_COMPONENT, slot_type,
};
use libretrv_entity::{Body, UpdateBuilder, Val};
use libretrv_world::ability_entities::{AbilityEntityView, BirthEffect, MinionView};
use libretrv_world::allies::AllyView;
use libretrv_world::delves::types::SpawnForm;
use libretrv_world::mobs::sheet::MobModifier;
use libretrv_world::stats::Source;
use libretrv_world::tower::{Portal, TowerData};
use libretrv_world::{
    EntityId, HitForm, MobView, ObjectView, PlayerView, PlotView, Progress, SessionId,
    WorldContent, WorldEvent,
};
use tracing::{debug, error, warn};

use super::mapdata::{PlantForm, column_message};
use super::{Delivery, Member, WorldHost};

/// The world service component of the world health bar's list, `worldhealthservice`'s (FACT).
const WORLD_HEALTH: u64 = 0x2CE;

/// The 0x02 f11 of a death save forgotten: no save for long (FACT `FUN_1408c1be0`, the respawn's
/// value too).
const SAVE_REARMED: f64 = -10.0;

/// The prefab a grapple's attach's 0x27E is told over (OBSERVED 4 of 4 attaches, the goldens).
const GRAPPLE_CARRIER: &str = "abilities/npc/affixes/affix";

/// What each player's equip changed of its look, by its entity id: the overrides of its styled
/// class inventory pieces and its look's deltas (`WorldHost::look_change`), worked out once before
/// the equip's events are encoded for their recipients.
pub(super) type Looks =
    std::collections::BTreeMap<u64, (protocol::SlotOverrides, protocol::LookDelta)>;
use crate::protocol::{self, PlotInfo};
use crate::world::content::{
    HUB_TAG, Look, MOB_SLOTS, MinionBirth, MobCatalog, OwnIds, POLE_HIDES_WEAPON, Part,
    PlayerProfile, dressed_pieces, familiar_birth, minion_birth, minion_states_wire,
    placed_npc_behaviour,
};

/// Where the encode table sends a frame ([`WorldHost::encode`], its Delivery column): on the
/// player's world connection or on its map-data connection, each as [`Delivery`] says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Via {
    /// The world connection's outbox ([`Join::outbox`]); for a player entering, in what its join
    /// returns.
    World(Delivery),
    /// The map-data connection's outbox ([`Join::map`]); a puppet has none and gets nothing.
    Map(Delivery),
}

/// A mob's AI state as its wire form names it ([`protocol::mob_state`]), a give-up's slow
/// `walk_slow`.
fn wire_state(state: libretrv_world::MobState, walk_slow: f32) -> protocol::MobState {
    match state {
        libretrv_world::MobState::Idle => protocol::MobState::Idle,
        libretrv_world::MobState::Chase { target } => {
            protocol::MobState::Chase { target: target.0 }
        }
        libretrv_world::MobState::GiveUp => protocol::MobState::GiveUp { slow: walk_slow },
        libretrv_world::MobState::Follow => protocol::MobState::Follow,
        libretrv_world::MobState::Dead => protocol::MobState::Dead,
        libretrv_world::MobState::Escape { pace } => protocol::MobState::Escape { pace },
        libretrv_world::MobState::Calm { pace } => protocol::MobState::Calm { pace },
    }
}

/// How a hit came, as `DamageReceived` shows it ([`protocol::HitKind`]): a player's swing or
/// ability is a melee hit, a shot or a mob's swing the other kind (OBSERVED, s8-combat section
/// 4.2, s8-mob-attacks section 4.1).
fn wire_kind(kind: libretrv_world::HitKind) -> protocol::HitKind {
    match kind {
        libretrv_world::HitKind::Swing | libretrv_world::HitKind::Ability => {
            protocol::HitKind::Melee
        }
        libretrv_world::HitKind::Shot
        | libretrv_world::HitKind::Mob
        | libretrv_world::HitKind::Trap => protocol::HitKind::Other,
    }
}

/// `DamageReceived` of a hit on `target` in its form: a strike's, a mob's or a projectile's by its
/// kind, or an effect's ([`protocol::effect_damage_received`]).
fn damage_received(
    target: u64,
    attacker: u64,
    kind: libretrv_world::HitKind,
    form: HitForm,
) -> RawMessage {
    match form {
        HitForm::Direct => protocol::damage_received(target, attacker, wire_kind(kind)),
        HitForm::Effect {
            names_holder,
            flags,
        } => protocol::effect_damage_received(target, attacker, names_holder, flags),
    }
}

/// Whether a hit in `form` opens its target's hit window, `SetHitInvincibility` right after its
/// `DamageReceived`: an effect's hit whose rec+0x38 is 0 (FACT, docs/research/abilities-icemage.md
/// section 3.8; the place in the frame INFERRED). A mode-1 event, it goes to a mob's every viewer
/// and to a player's own client alone (the note's section 3.1: OBSERVED on the own player and on
/// mobs, the recipients INFERRED).
fn opens_hit_window(form: HitForm) -> bool {
    matches!(
        form,
        HitForm::Effect {
            names_holder: false,
            ..
        }
    )
}

/// The frame of a player's hit on the mob `mob` ([`WorldEvent::MobHit`]; [`WorldHost::encode`]):
/// to every player `SetHealthLocal` and `DamageReceived` on the mob, at its death
/// `PlayDyingEffects`, then its updates; the attacker's own client gets the numbers between
/// (OBSERVED forms and receivers, s8-combat sections 4, 5 and 8).
#[allow(clippy::too_many_arguments)] // the hit event's own fields
fn mob_hit_frame(
    mob: u64,
    attacker: u64,
    kind: libretrv_world::HitKind,
    form: HitForm,
    health_after: f64,
    died: bool,
    provoked: bool,
    amount: f64,
    yaw: f32,
    stopped: Option<[f32; 3]>,
    text: Option<protocol::CombatText>,
    creature: bool,
    (wire, states): (u64, u64),
) -> Vec<RawMessage> {
    let mut frame = vec![
        protocol::set_health_local(mob, health_after.round() as i64),
        damage_received(mob, attacker, kind, form),
    ];
    if opens_hit_window(form) {
        frame.push(protocol::set_hit_invincibility(mob));
    }
    let mut updates = Vec::new();
    if died {
        frame.push(protocol::play_dying_effects(mob, yaw));
        if let Some(at) = stopped {
            // It stops where it fell rather than slide on until its removal.
            frame.push(protocol::set_velocity(mob, [0.0; 3]));
            updates.push(protocol::mob_position(mob, at, [0.0; 3], yaw));
        }
        if creature {
            updates.push(protocol::mob_state_on(
                mob,
                wire,
                states,
                protocol::MobState::Dead,
            ));
        }
    } else {
        if provoked {
            updates.push(protocol::mob_state_on(
                mob,
                wire,
                states,
                protocol::MobState::Chase { target: attacker },
            ));
        }
        updates.push(protocol::health_update(mob, health_after));
    }
    if let Some(text) = text {
        let amount = amount.round() as i64;
        frame.push(protocol::queue_combat_text(attacker, mob, amount, text));
        frame.push(protocol::on_damage_dealt(attacker, mob, amount));
    }
    frame.extend(updates);
    frame
}

/// The frame of a player's hit on a dungeon's chest ([`WorldEvent::PropHit`]), the official's
/// (OBSERVED, 52 of 52 chest hits in the wg and dv captures): to every player `SetHealthLocal`
/// and `DamageReceived` on the chest, at 0 `PlayDyingEffects` towards the attacker; to the
/// attacker's own client, with `text`, its number 1 and `OnDamageDealt`, which are how it learns
/// its hit counted (FACT: its own melee shows its tick by itself, `FUN_14076e410`). Then the
/// chest's health bar while it stands (ours: the official sends it at its next sync instead).
fn prop_hit_frame(
    chest: u64,
    attacker: u64,
    (kind, health_after, yaw): (libretrv_world::HitKind, u8, f32),
    text: Option<protocol::CombatText>,
) -> Vec<RawMessage> {
    let mut frame = vec![
        protocol::set_health_local(chest, i64::from(health_after)),
        protocol::damage_received(chest, attacker, wire_kind(kind)),
    ];
    if health_after == 0 {
        frame.push(protocol::play_dying_effects(chest, yaw));
    }
    if let Some(text) = text {
        frame.push(protocol::queue_combat_text(attacker, chest, 1, text));
        frame.push(protocol::on_damage_dealt(attacker, chest, 1));
    }
    if health_after > 0 {
        frame.push(protocol::health_update(chest, f64::from(health_after)));
    }
    frame
}

/// The frame of a hit on the player `victim` ([`WorldEvent::PlayerHurt`]; [`WorldHost::encode`]):
/// `SetHealthLocal`, `DamageReceived` and `CancelFishing` to every player who sees it, and the rest
/// as the encode table's `PlayerHurt` rows say (OBSERVED for a mob's hit, s8-mob-attacks section 4;
/// OBSERVED: a death save's own 7 of 7, a seen player's 3 of 3; OBSERVED, a push's order).
#[allow(clippy::too_many_arguments)] // the hurt event's fields and the frame's receivers
fn player_hurt_frame(
    victim: u64,
    attacker: u64,
    kind: libretrv_world::HitKind,
    form: HitForm,
    health_after: f64,
    amount: f64,
    text: protocol::CombatText,
    saved: bool,
    push: Option<[f32; 3]>,
    own_victim: bool,
    own_attacker: bool,
) -> Vec<RawMessage> {
    let mut frame = Vec::new();
    if saved {
        frame.push(protocol::set_health_local(victim, 0));
    }
    frame.push(protocol::set_health_local(
        victim,
        health_after.round() as i64,
    ));
    frame.push(damage_received(victim, attacker, kind, form));
    if own_victim && opens_hit_window(form) {
        frame.push(protocol::set_hit_invincibility(victim));
    }
    frame.push(protocol::cancel_fishing(victim));
    frame.extend(push.map(|velocity| protocol::add_external_velocity(victim, velocity)));
    if saved && own_victim {
        frame.push(protocol::on_death_save(victim));
    }
    let amount = amount.round() as i64;
    if kind == libretrv_world::HitKind::Mob {
        if own_victim {
            frame.push(protocol::on_damage_dealt(attacker, victim, amount));
        }
    } else if own_attacker {
        frame.push(protocol::queue_combat_text(attacker, victim, amount, text));
        frame.push(protocol::on_damage_dealt(attacker, victim, amount));
    }
    frame
}

/// The components of the official update of a class switch, in its order: the ability bar
/// 0x194, the class inventory 0x1C0, the animation player 0x52, the model rig 0x50, the equipment
/// 0x84 and the class progression 0x14, to the switcher and to the others alike (OBSERVED,
/// docs/research/s1-gameplay-messages.md section 4.3); then, to the switcher, the head 0xDC, the
/// effects 0x102, the costume 0x1AC, the attachments 0x178, the costume's effects 0x1CA, the
/// fuel 0x1CC and the stats 0x0E (OBSERVED aw, 1 switch on 103-473; a subclass change's answer
/// held 0x194, 0x84, 0x14, 0x102 and 0x0E in this order). The styles 0x1B6, which no switch held,
/// go before the head, as an equip's and a style's updates had them (OBSERVED,
/// docs/research/gear-items.md section 3.4).
const CLASS_CHANGE_ORDER: [u64; 14] = [
    0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0x1b6, 0xdc, 0x102, 0x1ac, 0x178, 0x1ca, 0x1cc, 0x0e,
];

/// `components` in the order of [`CLASS_CHANGE_ORDER`], those it does not name after them in the
/// order they came: in the official update they follow the leading ones, in an order nobody
/// recorded (INFERRED).
fn in_class_change_order(mut components: Vec<(u64, Vec<u8>)>) -> Vec<(u64, Vec<u8>)> {
    components.sort_by_key(|(wire, _)| {
        CLASS_CHANGE_ORDER
            .iter()
            .position(|leading| leading == wire)
            .unwrap_or(CLASS_CHANGE_ORDER.len())
    });
    components
}

/// `WORLD_ENTITY_UPDATE` of `entity` with the `(wire, body)` pairs of a class switch, framed in
/// the order of the official update ([`CLASS_CHANGE_ORDER`]).
pub(crate) fn class_switch_update(entity: u64, components: Vec<(u64, Vec<u8>)>) -> RawMessage {
    let mut run = UpdateBuilder::new();
    for (component, body) in in_class_change_order(components) {
        run.push_raw(component, body);
    }
    protocol::entity_update(entity, &[run.bytes()])
}

/// The form-A spawn of the placed object `object` ([`protocol::placed_object_spawn`]), with the
/// entity id libretrv-world gave it when it first showed it ([`ObjectView::entity`]), a key mold's,
/// an open portal's with their own, and a creature NPC's with its brain's running
/// ([`placed_npc_behaviour`]), a giver's `offer` in its 0x336 (`None` empty,
/// [`WorldHost::giver_offer`]) and a store's catalogs at `now` (Unix ms) in its 0x218, `fresh`
/// before its reset to the player ([`super::merchants::placed_store_component`], `hub` the hub
/// entries' stores); `None` for one
/// without an id, and for a store trvd has no catalog for, whose window would end the client's game
/// ([`super::merchants::shows_placed`]).
fn object_spawn(
    object: &ObjectView,
    (content, hub): (&WorldContent, &super::merchants::HubStores),
    (portal, offer): (Option<&Portal>, Option<Option<String>>),
    (now, fresh): (i64, bool),
) -> Option<RawMessage> {
    let entity = object.entity?;
    if !super::merchants::shows_placed(&content.npc_stores, hub, &object.path) {
        debug!(path = object.path, "a store with no catalog is not shown");
        return None;
    }
    let (cell, turns) = (object.cell.to_array(), object.rotation);
    if let Some(portal) = portal.filter(|portal| portal.run.is_some()) {
        match protocol::open_portal_spawn(entity.0, &object.path, cell, turns, portal) {
            Ok(spawn) => return Some(spawn),
            Err(error) => error!(%error, "an open station's spawn could not be built"),
        }
    }
    let (tower, path) = (TowerData::builtin(), &object.path);
    let named = |mold: &String| mold.eq_ignore_ascii_case(path);
    if tower.molds.prefabs.iter().any(named) {
        let own = content.stations.get(path).map(|own| own.categories.clone());
        let keys = tower.key_recipes(&content.recipes).into_iter().flatten();
        let recipes = keys.map(|recipe| recipe.id.clone()).collect();
        let name = tower.molds.category.clone();
        let categories = [own.unwrap_or_default(), vec![Category { name, recipes }]].concat();
        match protocol::station_spawn(entity.0, path, cell, turns, &categories) {
            Ok(spawn) => return Some(spawn),
            Err(error) => error!(%error, "a key mold's spawn could not be built"),
        }
    }
    // A creature runs its brain, and a giver shows its offer, only as its spawn tells it.
    let brain = content.npc_brains.brain(path);
    let mut more = brain.and_then(placed_npc_behaviour).unwrap_or_default();
    if let Some(offer) = offer {
        let offer = offer.as_deref().unwrap_or_default();
        more.extend(protocol::objectives::offer_component(offer));
    }
    let store = super::merchants::placed_store_component(path, cell, hub, (now, fresh));
    more.extend(store.unwrap_or_default());
    Some(protocol::placed_object_spawn_with(
        entity.0, path, cell, turns, &more,
    ))
}

/// The town portal component 0xAA's wire (registry 85).
const PORTAL_COMPONENT: u64 = 0xaa;

/// The form-A spawn of an Origin Portal Potion's portal (`libretrv_world::town_portal`), the way
/// out or the way back: its prefab at `position` (a cell's floor centre), its transform's position
/// alone, and 0xAA s1.2 its owner `owner` and s1.3 the owner's `name` (OBSERVED, na: 3 of 3 ways
/// out so, and a stranger's way back; the owner-only s1.0 of a way back is left out).
fn town_portal_spawn(
    portal: u64,
    position: [f32; 3],
    owner: u64,
    name: &str,
) -> Result<RawMessage, libretrv_entity::BuildError> {
    let mut record = libretrv_entity::Delta::new(PORTAL_COMPONENT)?;
    record.set_in(1, 2, Val::I64(owner.cast_signed()))?;
    record.set_in(1, 3, Val::Str(name.to_owned()))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&record);
    let cell = position.map(|v| v.floor() as i32);
    let path = libretrv_world::town_portal::PORTAL_PREFAB;
    Ok(protocol::placed_object_spawn_with(
        portal,
        path,
        cell,
        0,
        &run.bytes(),
    ))
}

impl WorldHost {
    /// The spawn of `plot` for the player of `to` ([`protocol::plot_spawn`]): the cornerstone's
    /// owner on it by the name the others know it by, the sign the entry's plot on its lot shows
    /// in the hub ([`HubEntry::plots`]).
    fn plot_spawn(&self, plot: &PlotView, to: SessionId) -> RawMessage {
        let owner = plot.owner.and_then(|account| self.shown_owner(account));
        let sign = self.plot_sign(to, &plot.spec);
        let info = PlotInfo {
            id: plot.id.0,
            spec: plot.spec,
            state: plot.state,
            owner: owner
                .as_ref()
                .map(|(entity, name)| (*entity, name.as_str())),
            damageable: plot.damageable,
        };
        protocol::plot_spawn(&info, sign)
    }

    /// The encode table: the frames that tell the player of `to` of `event`, in order, each with
    /// the connection it takes and how it is delivered; none for an event without a wire form.
    /// The numbers of a hit go to the attacker's own client, a mob's damage dealt and what only a
    /// dying or respawning player is told to the victim's. `told_size` is the size of the counted
    /// map the event changes as `to`'s client holds it after it ([`WorldHost::note_told`]).
    ///
    /// | libretrv-world event | Frame | Delivery | Source |
    /// |---|---|---|---|
    /// | `Joined` | nothing: the entry sends `WORLD_LOCAL_PLAYER_LOADED` | | P1 |
    /// | `PlayerSpawned` | `WORLD_PLAYER_FULL_DATA` ([`protocol::player_full_data_of`]) with the entity the hub entry builds for the others of the player ([`HubEntry::others_entity`]: its own entity without what only its owner gets), for its name, class, position, facing, current health, the ability ids its own entity got and the local account id it carries; nothing for a class without a wire number | world, reliable | OBSERVED message; the entity inside INFERRED |
    /// | `PlayerDespawned` | `WORLD_PLAYER_REMOVED` 0x0AA401B5 ([`protocol::player_removed`]) | world, reliable | OBSERVED |
    /// | `PlayerMoved` | `WORLD_ENTITY_UPDATE` with the transform component ([`protocol::transform_update`]) of a player another has just come into range of: where it stands and faces. The mover's own update is its tick's (the host's module docs) | world, lossy | OBSERVED |
    /// | `ClassChanged` | nothing here: the host sends a switch's changes itself to the players the event names ([`WorldHost::switch_class`], [`WorldHost::purchase_class`], [`WorldHost::buy_class`]): a `WORLD_ENTITY_UPDATE` ([`protocol::entity_update`]) of what the switch changed in place ([`HubEntry::changes`]: the bar's delta of the class's items, each new one with a fresh id, every other item kept with its slot and id, the bindings' delta, the animation set, the rig, the head's scale and their view of the class progression), in the order of the official update ([`class_switch_update`], [`CLASS_CHANGE_ORDER`]); never a `SetClass`. The switcher gets [`protocol::class_switch_reply`] and its own update ([`ClassSwitch::own`]) from its connection (`crate::world::game`) | world, reliable | OBSERVED messages, order and which items stay (every switch of the goldens); the rest of the update's content INFERRED |
    /// | `BlocksChanged` | `MAPDATA_BLOCK_CHANGE` per chunk ([`crate::world::build::block_changes`]), the cells as the world shows them ([`WorldHost::cells_at`]) and their planted cells' bodies, then a garden plant's `MAPDATA_PLANT_STAGE` where its state is not 0 and the recipient holds its column ([`WorldHost::cell_changes`]), several in a frame of up to [`crate::world::build::MAP_FRAME_BYTES`] | map data, reliable | OBSERVED message; the lists INFERRED (H-A) |
    /// | `PlantsChanged` | `MAPDATA_BLOCK_CHANGE` per chunk with the garden plants' bodies alone in list 4, then each one's `MAPDATA_PLANT_STAGE` where its state changed ([`WorldHost::plant_changes`], [`PlantForm::Bodies`]), framed as `BlocksChanged` | map data, reliable | OBSERVED messages; the body-only update ours |
    /// | `PlantsWatered` | per chunk, each one's `MAPDATA_PLANT_STAGE` where its state changed, then one `MAPDATA_BLOCK_CHANGE` with their cells, whose data words changed, and their bodies in list 4 ([`PlantForm::Water`]), framed as `BlocksChanged` | map data, reliable | OBSERVED (the 103-463 water capture, one chunk) |
    /// | `PlantsHarvested` | as `PlantsChanged`, each body with its cell, whose data word changed, the stages only to the players that hold the column ([`PlantForm::Harvest`]) | map data, reliable | OBSERVED stage; the cell ours |
    /// | `BlockDamaged` | `MAPDATA_BLOCK_DAMAGE` with the amount, the power of what hit (the block tool's [`crate::world::build::BLOCK_TOOL_POWER`], an attack's, a mount's) and the hitter ([`protocol::block_damage`]) | map data, lossy | OBSERVED form (s1-gameplay-messages section 6; mining.md section 1.5) |
    /// | `BlockRegrown` | `MAPDATA_BLOCK_DAMAGE` with the negative damage, without power or hitter ([`protocol::block_damage`]) | map data, lossy | OBSERVED (s1-gameplay-messages section 6.2) |
    /// | `CornerstonePlaced` | to a player who holds the plot's column `PlayClaimEffect` and three `SetLightingEnabled` on the plot ([`protocol::claim_effects`]); to every player the owner's update, its own fields' f0 and f1 and 0x96 f0 with op 3 for the plot a move leaves and op 1 for the plot's `CornerstoneInfo` ([`protocol::owner_update`]); to the holder the plot's 0x92 with the owner and state 2 and its sign ([`protocol::plot_update`]); in one frame | world, reliable | OBSERVED forms, order and receivers (every claim of the goldens) |
    /// | `CornerstoneReady` | `UpdateLighting (true, 0)` and `SetLightingEnabled (true)` on the plot ([`protocol::ready_lights`]), then its 0x92 state 1 and its sign ([`protocol::plot_update`]), in one frame; libretrv-world sends it to the players who hold the plot's column | world, reliable | OBSERVED |
    /// | `CornerstoneLit` | `UpdateLighting (false, chunk)` on the plot ([`protocol::chunk_lit`]), to the holders | world, reliable | OBSERVED |
    /// | `CornerstoneDamage` | to every player the owner's 0x96 f0 entry with f9 ([`protocol::owner_damage`]); to a player who holds the plot's column its 0x92 f9 ([`protocol::plot_damage`]); in one frame | world, reliable | INFERRED (no golden) |
    /// | `CornerstoneRemoved` | unless a claim moves it, the owner's 0x96 f0 op 3 ([`protocol::owner_update`]), to every player while the owner is in the world; to a player who holds the plot's column its 0x92 free, state 0 ([`protocol::plot_update`]); in one frame | world, reliable | INFERRED (no pick-up in the goldens) |
    /// | `PlotShown` | the form-A `WORLD_SPAWN_ENTITY` of the plot over `cornerstone` ([`protocol::plot_spawn`]): where it stands, its 0x92 with its lot, state and owner, and in the hub the sign of the entry's plot on its lot ([`HubEntry::plots`]); libretrv-world sends it to the players who hold its map column | world, reliable | OBSERVED components; the official spawn is form B, form A ours (103-459) |
    /// | `ObjectPlaced` | the form-A `WORLD_SPAWN_ENTITY` of a placed object, its transform alone ([`protocol::placed_object_spawn`]), a key mold's with 0x7A f14, its categories and the old keys' ([`protocol::station_spawn`]), a station's open portal's with its 0x134 ([`protocol::open_portal_spawn`]), with the entity id libretrv-world gave it the first time it showed it ([`libretrv_world::ObjectView::entity`]); libretrv-world sends it to the players who hold its map column ([`libretrv_world::Instance::has_column`]) | world, reliable | OBSERVED form (one placement in S1); the prefab rule, docs/research/s9-map-columns.md section 14; f14 read live, FACT (exe read 9) |
    /// | `ObjectRemoved` | the cell as air, as `BlocksChanged` shows it, where the world holds no block (a station's stays as the client holds it); then `WORLD_ENTITY_POSITION` with the object's cell ([`protocol::object_despawn`]) and the entity id it was shown with, nothing for an object nobody was shown | map data, reliable; then world, reliable | OBSERVED form for mobs; INFERRED for objects |
    /// | `ColumnsDue` | per column, its `WORLD_MAP_DATA` ([`protocol::encoded_column_with`]) as the world's instance encodes it ([`libretrv_world::Instance::column`], a lot owned by its plot) in the variant the event names, with the column's block-entity updates, each in a frame of its own; the plots and placed objects in them follow as `PlotShown` and `ObjectPlaced` | map data, reliable | OBSERVED form (s9-map-columns sections 1 and 8) |
    /// | `MobSpawned` | the form-A `WORLD_SPAWN_ENTITY` ([`protocol::object_spawn`]) whose override list the mob catalog builds over the mob's prefab ([`MobCatalog::birth`]), with the hub's biome tag | world, reliable | OBSERVED (s7-spawn-and-chat sections 3 and 5) |
    /// | `MobActivated` | `WORLD_ENTITY_UPDATE` with the activation ([`protocol::object_activation`], [`MobCatalog::activation`]; one born fighting's [`MobCatalog::fighting_activation`]; one whose brain stands [`MobCatalog::standing_activation`]); an asset-form delve birth's carries the adds of its batch ([`WorldHost::activation_with_adds`]) | world, reliable | OBSERVED (section 4.1; the 103-463 capture; the delves capture) |
    /// | `MobAwoke` | `WORLD_ENTITY_UPDATE` of 0x56 f6, f8 and f18, with a target the walking slow and 0x76's attack state ([`protocol::mob_awoke`]) | world, reliable | OBSERVED (the 103-463 capture, 8 of 8 Titans) |
    /// | `MobMoved` | `SetRotationLocal`, `SetVelocity`, the locomotion update with where the mob looks against its facing ([`protocol::mob_locomotion`]) when that changed for the recipient ([`Told`]), and the transform, in one frame ([`protocol::mob_motion`]) | world, reliable: a lost stop leaves the mob walking on | OBSERVED forms (s8-mob-motion section 4.1), the locomotion update at starts and stops alone (the aw capture); the states FACT and OBSERVED (`mob_locomotion`) |
    /// | `MobSteered` | as `MobMoved`, without the transform: the mob's next timed `MobPosition` carries it | world, reliable | OBSERVED (the aw capture of 2026-11-26: 525 of 16,034 mob `SetVelocity` frames held a transform) |
    /// | `MobPosition` | the transform with position, velocity and facing ([`protocol::mob_position`]) | world, lossy | OBSERVED |
    /// | `MobPlaced` | the transform with its position alone ([`protocol::transform_update`]) | world, lossy | OBSERVED (the 103-463 capture: the Spike Walker's roll, 2 of 2 snapshots); at a drive's end ours |
    /// | `BulletStopped` | `SetVelocity` on the bullet ([`protocol::set_velocity`]), the velocity along its way that takes it to where it stops within a tick, at most its speed | world, reliable: the client carries the bullet on without it | OBSERVED (in the hit's frame, scaled down to the impact, 5 of 5 of the firefly's bullets); ours the cap |
    /// | `MobVelocity` | `SetVelocity` alone ([`protocol::set_velocity`]): each tick of a fall, the landing, a block that stopped an axis | world, reliable: the client carries the mob along its last velocity, so a lost landing would sink it | OBSERVED forms (s8-mob-motion section 7) |
    /// | `MobPushed` | `SetVelocity` alone ([`protocol::set_velocity`]): a crowd's push that changed while the mob moves on | world, lossy: a newer one replaces it while it waits, and the mob's `MobPosition` tells its velocity again within a transform period | the form OBSERVED (as `MobVelocity`); lossy ours |
    /// | `MobKnocked` | `AddExternalVelocityLocal` on the mob ([`protocol::add_external_velocity`]), in a frame after its hit's | world, reliable | OBSERVED (na: 773 on mobs, each right after the hit's `DamageReceived`) |
    /// | `MobPace` | `WORLD_ENTITY_UPDATE` with the 0x0E walking slow alone, off to run and on, at the shooter's factor or a leashed Titan's 0x56 f12, to walk ([`protocol::mob_pace`]), the map's count the sheet's size the event carries | world, reliable: the client moves the mob at the pace it gives | the delta and the firefly's ×0.4 OBSERVED; its use between a shooter's tactics and at a Titan's leash INFERRED |
    /// | `MobCast` | `WORLD_ENTITY_UPDATE` with the 0x0E slow of a shot, from the mob's ability, added at the shot or removed when it ends ([`protocol::mob_cast`]), the count the event's; a walker's use's too | world, reliable | OBSERVED (each of the firefly's shots in S1; 69 chickens' uses, the new capture) |
    /// | `MobTurned` | `SetRotationLocal` ([`protocol::rotation_local`]) | world, lossy | OBSERVED |
    /// | `MobState` | the AI state's update, its map's count the mob's ([`protocol::mob_state_on`] on its state component, [`MobCatalog::state_count`]; one whose brain stands [`protocol::standing_state`]) | world, reliable | OBSERVED (s8-mob-motion section 3.3) |
    /// | `MobAttack`, `MinionUsed` | `UseItemInSlot (0)` ([`protocol::mob_attack`]); a mob's first use of a slot with the 0x16 touch of its item after it, in one frame ([`protocol::slot_touch`]), a minion's without | world, reliable | OBSERVED (s8-mob-attacks sections 2.1 and 2.2; the chloromancer golden, 6 of 6 plants that fired; the 103-463 capture, 93 of 93 first uses) |
    /// | `MobLeapt` | `ReceiveItemRPC` of the leap's item, `SetLeapVelocity (velocity)` on its 0x78 ([`protocol::leap_velocity`]) | world, reliable: a client's copy jumps at what it was last told | FACT the RPC (exe 103-457); OBSERVED 103-463 capture, 4 of 4 jumps, and no `SetPositionTarget` at the begin |
    /// | `MinionCooled`, `MobCooled` | `CooldownComplete` with two empty strings ([`protocol::cooldown_complete`]), an effect's apply cooldown on a mob with `$SFX_COOLDOWN` as its sound, none under `silentcooldown` (INFERRED) | world, reliable | OBSERVED (the new capture, 5 of 5 on phoenixes; a Titan's, the 103-463 capture, and its shields' spawn's, 9 of 9) |
    /// | `MobHealing` | the heal's update: the walking slow at ×0 and `HealingState` added with its regeneration, 0x76 in `heal`; with none, the heal's entry removed, its aggro ending it ([`protocol::mob_healing`]), the count the event's | world, reliable | OBSERVED (aw and na, 176 of 176 arrivals home); the removal at an aggro ours |
    /// | `MobHealed` | the health bar's update, then the heal's end: 0x58 standing, the walking slow back and `HealingState` removed, 0x76 `idlewander` ([`protocol::health_update`], [`protocol::mob_healed`]), the count the event's, in one frame | world, reliable | OBSERVED (aw and na: one update at each heal's end) |
    /// | `MobHealth` | the health bar's update ([`protocol::health_update`]) | world, reliable | OBSERVED form |
    /// | `MobHit` (a minion's and a fuse's death too, a fuse's without the dead state) | `SetHealthLocal`, `DamageReceived` (an effect's with `SetHitInvincibility` after it while rec+0x38 is 0, [`protocol::effect_damage_received`]), at death `PlayDyingEffects` (and `SetVelocity` 0 for a mob that was moving), the attacker's own client `QueueCombatText` of the hit's f22, or 3 when critical, and `OnDamageDealt` (a minion's owner's, its effect's too), then the state or health update, in one frame | world, reliable | OBSERVED forms and receivers (s8-combat sections 4, 5 and 8) |
    /// | `MobPartsLost` | per part `DetachPart` as it comes off, then the update of its 0x1B2 f1s and 0x50 pieces, in one frame ([`protocol::parts_lost`]); a minion's pieces those its owner's skin dressed it with ([`dressed_pieces`]) | world, reliable | FACT the content; OBSERVED the form (the shadow knight, 75 of 75); a later player's update alone ours |
    /// | `MobRemoved` | `WORLD_ENTITY_POSITION` ([`protocol::object_despawn`]) | world, reliable | OBSERVED (s7-spawn-and-chat section 4.3) |
    /// | `NibbleRose` | `WORLD_ENTITY_UPDATE` of the service entity that holds 0x7F4 with its whole body, f0 the chance ([`protocol::fishing_nibble`]); nothing without it | world, reliable | OBSERVED aw, na |
    /// | `FishingAreaTag` | `WORLD_AREA_TAG {0: "FishingPoolGroup"}` ([`protocol::fishing_area_tag`]) | world, reliable | OBSERVED S1 |
    /// | `WorldHealthMobs` | `WORLD_ENTITY_UPDATE` of the service entity that holds 0x2CE with its whole body, f0 the ids ([`WorldHost::world_health`]); nothing without it | world, reliable | FACT the list (`FUN_1407c99a0`); INFERRED the form, `dungeon_marks`' |
    /// | `PlayerHurt` | `SetHealthLocal`, `DamageReceived` in its form (as for `MobHit`, an effect's `SetHitInvincibility` to the victim's own client alone), `CancelFishing` and a push's `AddExternalVelocityLocal` on the player; for a mob's hit the victim's own client also gets the mob's `OnDamageDealt`, for a PvP hit the attacker's its combat text, in one frame | world, reliable | OBSERVED for a mob's hit (s8-mob-attacks section 4); PvP ours; the push's velocity the formula's plus the player's last reported one (OBSERVED 103-463 capture) |
    /// | `PlayerHurt` that kills | the same, its `SetHealthLocal` 0 | world, reliable | OBSERVED: a real death in c1, a seen player's in the Boomeranger capture, neither with `OnDeathSave` |
    /// | `PlayerHurt` that a death save ends | the same led by `SetHealthLocal (0)`, its `SetHealthLocal` 1, and for the victim's own client `OnDeathSave` after `CancelFishing` and `<0x02 {11: the world clock}>` last, the whole blow as the amount, in one frame | world, reliable | OBSERVED: own 7 of 7, hub-world; a seen player's 3 of 3, without the two |
    /// | `PlayerDied` | `PlayDyingEffects` (4.0) and `OnPlayerDeath` on the player, its tombstone's spawn ([`protocol::tombstone_spawn`]; a delve's with its 0xCE epitaph, `delves::run`) when it left one, then the death update ([`protocol::death_update`]), in one frame; no `ShowDeathUI` | world, reliable | OBSERVED PC 1/1 (the club world), its chat line and the update's 0x50, 0x102 and 0x0E parts left out; a Pinnacle's, with no tombstone, OBSERVED (103-463 capture, 2 of 2) |
    /// | `TombstoneGone` | `WORLD_ENTITY_POSITION` of the tombstone ([`protocol::object_despawn`]) | world, reliable | OBSERVED for its own client, in the teleport's frame; the others' ours |
    /// | `Knockout` (`world.player_death: off`) | the health bar full, and for the victim's own client `SetHealthLocal` and `TeleportTo` the spawn, in one frame after its `PlayerHurt` | world, reliable | ours |
    /// | `ExperienceGained` | to the others, after a level up: `ApplyLevelUpEffects (level, 0)` ([`protocol::apply_level_up_effects`]) and, when the level changes their view, an update of what it changes in place (`WorldHost::level_up_seen`, `HubEntry::changes`: the abilities it unlocks as new items under fresh ids, every other item kept with its id, the skin of the level); the own client's frames come from the host after the kill (`WorldHost::progress_made`): `GrantExperience (amount)`, then the class progression, or after a level up `ApplyLevelUpEffects` and the same changes with the class progression | world, reliable | the forms OBSERVED (S1's kill frames, s8-combat section 4; level ups on other players); the in-place update ours, after the official answer to `Equip`: a rebuild under fresh ids crashed the real client while an ability ran (FACT, docs/research/client-crashes.md) |
    /// | `RespawnHeld` | the respawn gate closed ([`protocol::respawn_gate_held`]), to the dead player's own client | world, reliable | ours (the PC server's gate stayed open) |
    /// | `RespawnAllowed` | the respawn gate open ([`protocol::respawn_gate_open`]), to the dead player's own client, as at its entry | world, reliable | the form OBSERVED (every entry); after a hold, ours |
    /// | `PlayerRespawned` | to the player's own client three frames: the death's 0x36 f0 back ([`protocol::respawn_gate_reset`]); its tombstone's despawn and `TeleportTo` the spawn; `OnPlayerResurrect`, `SetHealthLocal` at its most, what the death update changed put back ([`protocol::alive_update`]) and the health bar full. One the server raised gets `OnPlayerResurrect`, `SetHealthLocal` and the put-back alone; the others `OnPlayerResurrect`, the health bar full and the put-back, in one frame | world, reliable | OBSERVED PC 1/1 (the club world), its 0.15 s and 0.21 s gaps closed and its liquid reset a `LiquidChanged` after (ours); a raise's OBSERVED (103-463 capture, 2 of 2) |
    /// | `PlayerTaken` | `TeleportTo` where it goes, to the player's own client | world, reliable | OBSERVED (103-463 capture, 2 of 2 wipes); a void rescue's the same, ours |
    /// | `LiquidChanged` | `WORLD_ENTITY_UPDATE` of the player's 0x26 with the fields that changed: f0 the environment effect's id or 0, f1 the liquid's kind or 0, f2 its data ([`protocol::liquid_update`]); the effect's `EffectRemoved` and `EffectAdded` come after it | world, reliable | OBSERVED forms (the ship capture); the official server put the 0x26 and the 0x102 in one update |
    /// | `HealthRegenerated` | the health bar's update | world, lossy; reliable for the step to full health, which ends the updates | OBSERVED cadence (s8-mob-attacks section 5) |
    /// | `EquipmentChanged` | `WORLD_ENTITY_UPDATE` of the player with the changed containers' slots, the quick slots that followed, 0x84 field 0's elements of the slot types bound anew and the stats' delta ([`protocol::equipment_change`]): to the owner every changed slot, to the others the slots of the containers they are shown, as libretrv-world addressed them | world, reliable | OBSERVED order of the others' equips (docs/research/gear-items.md section 3.4); the own form INFERRED the same until capture shot 1 |
    /// | `StatsChanged` | `WORLD_ENTITY_UPDATE` of the player with a delta of its stats 0x0E: the modifier keys that went, the entries that came and the map's size, the context when it changed, a summon's cast modifiers and a throw's slow in the effect form with their item as source ([`protocol::stats_update_sourced`]), to every player present | world, reliable | FACT fields, OBSERVED delta form (the `protocol::stats` module's docs) |
    /// | `InventoryChanged` | `WORLD_ENTITY_UPDATE` of the player with a delta of each container that changed, its size and the slots libretrv-world named, then the quick slots that followed ([`protocol::inventory_update`]): to the owner every changed slot, to the others the slots of the containers they are shown, as libretrv-world addressed them | world, reliable | OBSERVED forms (docs/research/gear-inventory.md sections 2.6 and 3.1) |
    /// | `Deconstructed` | as `InventoryChanged`, then the player's 0x214 records added and dropped ([`protocol::deconstructed_update`]), to the owner | world, reliable | OBSERVED order 0x196, 0x120, 0x2AA, 0x214 |
    /// | `BuyBackFailed` | `OnBuyBackFailed (int bought)` on the player's 0x214 ([`protocol::buy_back_failed`]), after the Buy Back's update, to the owner | world, reliable | FACT form (`FUN_1402494b0`); the exchange INFERRED (section 7) |
    /// | `DeconstructFailed` | `OnDeconstructFailed (int collected, bool unknown, bool full)` on the player's 0x214 ([`protocol::deconstruct_failed`]), after the collect's update, to the owner | world, reliable | FACT form (`FUN_140249380`); no refusal OBSERVED |
    /// | `UpgradeFinished` | `ReceiveItemRPC (gem, "OnUpgradeFinished", 361, (int result))` on the gem's container ([`protocol::upgrade_finished`]), before the upgrade's update, to the owner | world, reliable | OBSERVED (S1's gem upgrade, `(int 2)` with field 4 364); for the Gem Forge's types INFERRED |
    /// | `LockboxRefused` | `ReceiveItemRPC (box, "OnUpgradeFinished", 241, (uint 0, "", 0, 0, 0, 0))` on the box's container ([`protocol::lockbox_refused`]), to the owner | world, reliable | FACT form (`FUN_1406ef820`); the refusal's 0 INFERRED |
    /// | `LockboxOpened` | `ReceiveItemRPC (box, "OnUpgradeFinished", 241, (uint 2, prefab, count, tier, rarity, quality))` on the box's container ([`protocol::lockbox_opened`]), then the open's update, the own 0x2A4 f0 whole last when the karma changed ([`protocol::lockbox_update`]), in one frame, to the owner | world, reliable | OBSERVED (44 of 44); the tier's and quality's readings INFERRED, the karma whole ours |
    /// | `BoxUsed` | in one frame, the cube's spawn as for `LootCollected` but with no toss, `ReceiveItemRPC (box, "OnConsumed", 398, ())` on the box's container ([`protocol::box_consumed`]), `OnQueuedText` of the ring ([`protocol::queued_text`]), the use's update and the cube's collection; then `CooldownComplete (box path, "", "$SFX_COOLDOWN")`, to the owner | world, reliable | OBSERVED (S1, 5 of 5 ring box uses; the cooldown came 35 to 46 ms later, ours at once) |
    /// | `ConsumableUsed` | `ReceiveItemRPC (item, "OnConsumed", 398, ())` on the item's container and the use's update in one frame, then `CooldownComplete (item path, "", "$SFX_COOLDOWN")`, to the owner | world, reliable | INFERRED, the ring box's form |
    /// | `ConsumableBlocked` | `ReceiveItemRPC (item, "OnBlocked", 398, (bool applied, reason))` on the item's container ([`protocol::consumable_blocked`]), to the owner | world, reliable | FACT form (`FUN_140674630`); a running boost's `(uint 2, "")` OBSERVED (tf, 2 of 2); the failing requirements' texts FACT (`FUN_140735250`); a gearcraft use that gives nothing ours |
    /// | `UpgradePreviewed` | `WORLD_ENTITY_UPDATE` of the player with its 0x126 whole: f0 the item made as an item pointer, or null, f1 the item's id (0 with a null f0), f2 0 ([`protocol::stored_item_update`]), to the owner | world, reliable | FACT what the window reads (`FUN_140336a90`, `FUN_1406ebe70`); the answer INFERRED |
    /// | `CraftStarted` | `WORLD_ENTITY_UPDATE` of the player with its crafting component 0x7A's delta {f3 the recipe, f6 true, f7 the items after the first, f8 0} ([`protocol::crafting_update`]), to the owner | world, reliable | OBSERVED (8 of 8 crafts, 93 to 129 ms after `BeginCrafting`), without f5 and f15 (the `crafting` module's docs) |
    /// | `Crafted` | `WORLD_ENTITY_UPDATE` of the player with a delta of each container its items changed, then 0x7A's {f7 the items left, f8 those made, f13 the skills after a profession recipe's, f18 a limited recipe's history whole}, at its end f6 false and f7 −1, a completed craft's led by `WORLD_LOC_NOTIFICATION` `$Crafting_Complete` ([`protocol::crafting_complete`]), in one frame; to the owner | world, reliable | OBSERVED forms and order (8 of 8); a stopped craft's end INFERRED |
    /// | `CraftingReset` | `WORLD_ENTITY_UPDATE` of the player with 0x7A's {18: each history reset, whole, at entry k − 1 of its kind k}, to the owner | world, reliable | FACT fields (`FUN_140758d60`: the authority resets them); a renewed entry's timepoint OBSERVED (s1, 16:00 UTC); the whole entry INFERRED |
    /// | `PowerRankChanged` | nothing: the client computes the power rank from the stats (0x0E) the change that raised it sends | | FACT (docs/research/gear-items.md section 8.1) |
    /// | `FloorCleared` | the host keeps the clear and its time, and sends the player's own client `OnFloorSetCompleted` ([`protocol::floor_set_completed`]) with its own 0x272 whole again after it, in one frame ([`WorldHost::keep_clears`]) | world, reliable | the event OBSERVED (103-463 capture, 6 of 6); the 0x272 ours |
    /// | `VaultOpened` | nothing: the host gives the week's souls ([`WorldHost::give_souls`]) | | ours |
    /// | `PropSpawned` of a vault, `LockChanged` | the vault's form-A spawn with its health 1, its sign and its lock whole ([`protocol::vault_spawn`]); the lock's f4, f10 and f11 ([`protocol::lock_update`]), the openings' begins in the recipient's world clock | world, reliable | OBSERVED (boom's Everdark vault, 1 of 1); FACT the fields (exe reads 8 and 9) |
    /// | `LootItemSpawned` | its form-A spawn with its transform and its owner in 0x0C f0 and f1 ([`protocol::loot_item_spawn`]) | world, reliable | OBSERVED (boom, 1 of 1) |
    /// | `Invasion` | a warning's `WillSpawnInvader` on the world's `invasion` service ([`protocol::will_spawn_invader`]); an explosion's form-A spawn with its transform ([`protocol::explosion_spawn`]) | world, reliable | OBSERVED (c1101b conn 8, the Colosseum's) |
    /// | `LootCollected` | in one frame, the cube's form-B `WORLD_SPAWN_ENTITY` of kind 46 at where the loot fell ([`protocol::loot_cube_spawn`]), its toss `SetVelocity` ([`protocol::set_velocity`]) and its collection by its owner, a `WORLD_ENTITY_UPDATE` of its own section's collector and flight time ([`protocol::loot_cube_collected`]) | world, reliable | OBSERVED forms (every cube of a mined ore in a capture; docs/research/gear-inventory.md section 5.5); one toss where the official server streamed a few, ours |
    /// | `TradePost` | to the players shown the post (a placed one's column held): a listing's `PendingPlayerAdded (player)` or a removal's `PendingPlayerRemoved (player)` on the post, field 4 30, then `WORLD_ENTITY_UPDATE` of the post with its 0x3C delta: s1.0's entry `{0: entity}` inserted or removed, s1.1's trade `{0: [{0: entity, 2: state}; 2], 2: the change in the recipient's world clock as an f32}` inserted, patched or removed (`trade`) | world, reliable | FACT fields (schema); OBSERVED the pending events' form (5 of 5) |
    /// | `TradeEnded` | `TradeTerminated (int key, int reason)` on the post, field 4 30, to the sides libretrv-world names, ahead of the entry's removal | world, reliable | FACT form (`FUN_140780470`) |
    /// | `EscrowPost` | `WORLD_ENTITY_UPDATE` of the player with its 0xE2 s1.0, the post or 0, to its own client | world, reliable | FACT field |
    /// | `ObjectPlaced` of a trading post in use | its spawn as above, then its 0x3C insertion of every listed player and trade, in one frame (`trade`) | world, reliable | ours |
    /// | `ChestChanged` | `WORLD_ENTITY_UPDATE` of the chest with its FlatInventory's (0x16) changed slots ([`protocol::chest_update`]) | world, reliable | ours (no golden holds a community chest; the slot form is a player container's, OBSERVED) |
    /// | `ClubChestChanged` | `WORLD_ENTITY_UPDATE` of the club's `clubchest` or `officerchest` service with its 0x1A6's changed slots, to the players with a chest of that kind open | world, reliable | the community chest's form |
    /// | `AllySpawned` | the ally's form-A `WORLD_SPAWN_ENTITY` of its NPC prefab with its transform, its player in 0x0C, the ally tag and a mob's stats ([`protocol::ally_spawn`]), then its activation ([`protocol::ally_activation`]), in one frame; an attached familiar's form A alone, its owner's skin's parts on it ([`familiar_birth`]) | world, reliable | OBSERVED forms (S1's 94 form-A ally spawns, 78 with the activation in their frame; the tag STUB; the dragon's 5 of 5); the official activation's 0x9E left out, as the client runs no behaviour on a replica (FACT, `FUN_14075a930`) |
    /// | `AllyMoved` | a mob's start or stop with the change of its pace's modifiers ([`protocol::ally_motion`]) | world, reliable | OBSERVED (S1's and the hub-world golden's allies, gear-items.md section 6.3) |
    /// | `SlotHidden` | `WORLD_ENTITY_UPDATE` of the player with its slot's 0x84 f2 ([`protocol::slot_hide_update`]), the face's with its helmet's hide and the weapon's with its own client's hides | world, reliable | FACT form (`FUN_1407c1db0`), never seen for a slot of 28 |
    /// | `RideBlocked` | `WORLD_ENTITY_UPDATE` of the player with 0xA2 f6's four elements at 2, or once free 0 but for the kinds a PvP match's map bars ([`protocol::no_ride_update`]), to the owner; its connection refuses rides while it holds, and ends the one it rides at its next event | world, reliable | FACT values (`FUN_14066f9b0`, `FUN_140771e20`); the element form INFERRED from 0x84 f2's, OBSERVED |
    /// | `AllyGone` | `WORLD_ENTITY_POSITION` with its cell ([`protocol::object_despawn`]) | world, reliable | INFERRED (a mob's removal) |
    /// | `LootSpawned` | the cube's form-B `WORLD_SPAWN_ENTITY` of kind 46 with its own section's field 7 false, true on a drop's, and its item's own values ([`protocol::loot_cube_spawn`]) and its toss `SetVelocity` | world, reliable | OBSERVED forms (S1's 57 cubes that did not collect themselves; gear-inventory.md section 5.2; a drop's, 45 cubes of 103-459) |
    /// | `LootPickedUp` | the cube's collection by its looter, as for `LootCollected` ([`protocol::loot_cube_collected`]) | world, reliable | OBSERVED (S1: 1.75 to 11.75 s after the spawn, once the player looted) |
    /// | `LootGone` | `WORLD_ENTITY_POSITION` with the cube's cell ([`protocol::object_despawn`]) | world, reliable | OBSERVED (121 to 366 ms after the collection, its flight and the way) |
    /// | `LootNoticed` | `OnQueuedText` to the owner with the items' name keys, counts and build-bag flags ([`protocol::queued_text`]) | world, reliable | OBSERVED form; the second's wait INFERRED (the official notices came 0.2 to 2 s after a collection) |
    /// | `ItemFound` | `ApplyEffects (particles, sound, text)` on the own 0x31E ([`protocol::apply_effects`]), to the owner | world, reliable | OBSERVED (c1 and hub-world, a Chaos Chest's drop) |
    /// | `MagicFindTriggered` | the top-level `#INFO` line `$MagicFind_Triggered` ([`protocol::magic_find_line`]), to the owner, before its raised piece's cube | world, reliable | OBSERVED (aw, 29 of 29 triggers) |
    /// | `ChestBroken` | nothing: the host gives everyone it credits its stars and their fills ([`WorldHost::chest_rewards`]) | | ours |
    /// | `DungeonCompleted` | nothing: the host pays the player's Chaos Factor ([`WorldHost::chaos_factor_rewards`]) | | ours |
    /// | `InteractionStarted`, `InteractionEnded` | `BeginInteraction (item)`, `EndInteraction ()` on the player ([`protocol::begin_interaction`], [`protocol::end_interaction`]), to the others | world, reliable | FACT mode 2 (docs/research/abilities-icemage.md section 3.2) |
    /// | `DashAimed` | `ReceiveItemRPC` of the teleport's item, `SetPositionTarget (target, position)` on its 0x78 ([`protocol::dash_aim`]), to the others | world, reliable | FACT mode 2 (`FUN_14075cb10`); the field 4 ours |
    /// | `DashLeapt` | `ReceiveItemRPC` of the leap's item, `SetLeapVelocity (velocity)` on its 0x78 ([`protocol::dash_leap`]), to the others | world, reliable | FACT mode 2 (`FUN_14075c980`); the field 4 ours |
    /// | `InteractionCancelled` | `CancelInteractionRPC (counter)` on the player ([`protocol::cancel_interaction`]), to whom libretrv-world names | world, reliable | FACT modes 1 and 3 (docs/research/abilities-icemage.md section 3.2) |
    /// | `FishingState` | `WORLD_ENTITY_UPDATE` of 0x202 f0 ([`protocol::fishing_state_update`]), to the others alone; at 1 and 0 the rig's delta of the pole at `AP_pole` and the weapon off, or back, and the weapon's hide element ahead of it, the look kept as an equip's ([`WorldHost::route`]) | world, reliable | FACT flag 0xA1, the owner skips its own; FACT `FUN_1406d36c0`, `FUN_1406d3b20` the authority's look; OBSERVED 1, 2, 3, 0 and the look on an observer |
    /// | `LureSpawned` | `SpawnedLure (int64 bobber)` on 0x202 ([`protocol::spawned_lure`]), to whom libretrv-world names: every player present | world, reliable | FACT the handler `FUN_1406d4640`; OBSERVED on an observer, after the bobber's spawn |
    /// | `FishCaught` | `SpawnedLoot (int rarity)` on 0x202 ([`protocol::spawned_loot`]), to the fisher alone, after its catch's drop | world, reliable | FACT the handler `FUN_1406d43e0` plays the catch's sound |
    /// | `FishingCancelled` | `CancelFishing ()` on 0x202 ([`protocol::cancel_fishing`]), to whom libretrv-world names: the owner first, then the others, ahead of its cast's removals | world, reliable | FACT the handler; OBSERVED a timeout's on an observer; ours that every server reset sends it |
    /// | `EnergySet` | `SetCombatEnergyLocal (int)` ([`protocol::set_combat_energy_local`]), to the owner | world, reliable | FACT, OBSERVED (docs/research/abilities-icemage.md section 3.4) |
    /// | `SaveRearmed` | `<0x02 {11: −10}>` ([`protocol::death_save_update`], [`SAVE_REARMED`]), to the owner | world, reliable | FACT `FUN_1408c1be0`, OBSERVED after each of 7 automatic drinks (hub-world) |
    /// | `FuelChanged` | `OnFuelChanged (type, old, new)` ([`protocol::on_fuel_changed`]); after a route's events, one 0x1CC update of each holder's pools they changed ([`protocol::fuel_update`], `WorldHost::route`), led by 0x194's in-place change of the count each flask they feed shows (`<0x174 f0>`, [`crate::world::content::PlayerBuilder::charges_patch`]) | world, reliable | FACT, OBSERVED (the flask's, every drink and refill of the goldens) |
    /// | `FuelDropped` | no event; its pool's entry at 0 in that 0x1CC update | world, reliable | OBSERVED 3 of 3; op 2 ours, the goldens op 1 |
    /// | `CooldownChanged` | 0x112 op 2 with f5, f6 at a wrap or a spend, to the owner | world, reliable | OBSERVED |
    /// | `CooldownStarted`, `CooldownCompleted` | 0x112 op 1 with the whole entry ([`protocol::cooldowns_update`]); `CooldownComplete (path, vfx, sound)` then op 3, in one frame; to the owner, the count what its client was told ([`Told`]) | world, reliable | FACT, OBSERVED (docs/research/abilities-icemage.md section 3.5); op 3 with the completion, ours |
    /// | `EffectAdded`, `EffectRefreshed`, `EffectRemoved` | 0x102 op 1, 2 or 3 in the effect's map ([`protocol::effects_update`]), its times in the world clock's seconds, the count what the recipient was told, a slot swap's s1.f10 the pick before it; a refresh adds `ResetActivationTime` on a mob or a minion, or to the holder's own client, and a damage over time's grown s1 hits; a refresh without the patch (`patch` false, one told by its mods alone) is its `ResetActivationTime` alone (OBSERVED) | world, reliable | OBSERVED (docs/research/abilities-icemage.md section 3.6); the refresh's recipients INFERRED |
    /// | `EffectStatsChanged`, `MobSheetChanged` | `WORLD_ENTITY_UPDATE` with the 0x0E delta: a player's with the effect's entries in the effect form, its source in f4 ([`protocol::stats_update_sourced`]); a mob's sheet's ([`protocol::modifiers_update`]), the event's count | world, reliable | OBSERVED (docs/research/abilities-icemage.md section 3.6) |
    /// | `MobAiFlags` | 0x56 f17 ([`protocol::mob_ai_flags`]), the word whole, in an update of its own, where the official server put a stun's in the hit's 0x56 delta | world, reliable | FACT, OBSERVED (docs/research/abilities-icemage.md section 4.1; a key's `rotate_off`, the 103-463 capture); its own update ours |
    /// | `Healed` | `SetHealthLocal` on the target; for the healer's own client `QueueCombatText` of kind 5 after it, in one frame | world, reliable | OBSERVED (the chloromancer golden: 72 of 72 heals of plants; S1's heals of players) |
    /// | `NothingDealt` | `OnDamageDealt (target, 0)` alone ([`protocol::nothing_dealt`]), to the attacker's own client | world, reliable | FACT, OBSERVED (docs/research/abilities-icemage.md section 3.8) |
    /// | `DamageModified` | `ReceiveEffectRPC (modifier, "OnDamageModified", 261, "\0")` on its holder ([`protocol::on_damage_modified`]) | world, reliable | FACT mode 3; OBSERVED 103-463 capture, 252 of 252 cut hits on the Dreadnought, the name INFERRED by its length and index |
    /// | `BulletFired` | the form-A spawn with the owner in field 6 and the draw in field 7 ([`protocol::bullet_spawn_of`]), its start in the world clock's seconds, a throw's or a launcher's gravity in 0x2E f3; a returner's 0x22A in 0xAE's place with its f7, f11 and s1.f2; a mob's with team 2 and a number of its own; for the others a launcher's led by its `SetAimDirection` ([`protocol::aim_direction`]) in one frame; one that does not fly, a blast leap's explosion, with 0x2E f0, 0x0C and 0x28 alone ([`protocol::predicted_spawn_of`]) | world, reliable | OBSERVED (docs/research/abilities-icemage.md section 4.1; a mob's, every one of S1, s8-mob-attacks section 8.2; a throw's and a launcher's, docs/research/strikes.md sections 6 and 7; a blast leap's, 1) |
    /// | `BulletTurned` | one update of its 0x22A: f3 with what its hit changes, f4 empty, f7 ([`protocol::bullet_turned`]) | world, reliable | OBSERVED 75 of 75, the new capture N |
    /// | `AbilityEntitySpawned` | its form-A spawn, a thrown one's velocity in 0x2E f1, its team in 0x0C f1 where its prefab holds another, a fuse's health in 0x02 f22, a capped prefab's birth in 0x162 f5, then the scale and mask its spawner set, in one frame ([`protocol::ability_entity_spawn`]); no model of its own, so the prefab's shows | world, reliable | OBSERVED (docs/research/abilities-icemage.md section 3.7; the team, S1's Mini Bloom seed) |
    /// | `AbilityEntityGone` | `WORLD_ENTITY_POSITION` ([`protocol::object_despawn`]) | world, reliable | OBSERVED (docs/research/abilities-icemage.md section 3.7; a mob's bullet's, removed in the next frame, 5 of 5, s8-mob-attacks section 8.2; a minion's, 12 of 12 plants in the chloromancer golden) |
    /// | `MinionSpawned` | its form-A spawn with the overrides of [`crate::world::content::minion_birth`], its stats the listed ones, 0x162 f5 its birth in the recipient's world clock, the parts its owner's worn skin hangs on its skeleton and an armed one's owner's shown weapon at `AP_weapon` in its rig alone, its team where its prefab holds another and 0x0C f2 its parent | world, reliable | OBSERVED (the chloromancer golden: 12 of 12 plants; f2 on 122 of 122 births whose spawner holds a 0x11A in the five goldens) |
    /// | `MinionActivated` | `WORLD_ENTITY_UPDATE` with [`MobCatalog::minion_activation`] ([`protocol::object_activation`]) | world, reliable | OBSERVED (same golden, 12 of 12) |
    /// | `WalkerActivated` | `WORLD_ENTITY_UPDATE` with [`MobCatalog::walker_activation`] | world, reliable | OBSERVED (the new capture, 24 of 24 walkers) |
    /// | `WalkerState` | [`protocol::walker_state`], 0x56, 0x0E and the brain's states as a mob's | world, reliable | OBSERVED (same capture); the key on a change only, ours |
    /// | `Scaled` | `WORLD_ENTITY_UPDATE` of 0x2E f4, 0x0A f4 and 0x2A f0 ([`protocol::scale_update`]) | world, reliable | OBSERVED (same golden, 56 of 56) |
    /// | `Reshaped` | the same of the parts it holds alone, a capsule of one part its f4 of that field alone ([`protocol::size_update`]) | world, reliable | OBSERVED (gap-2-10 §2.3: 0x0A {4: {2}} on 82 of 82 first stacks, 0x2A on 28 of 28 later ones) |
    /// | `PlayerResized` | the same of the player's scale and box times its factor, no capsule | world, reliable | FACT what changes (`FUN_140736f10`); the form INFERRED from `Scaled`, no capture has one |
    /// | `PlayerHeadResized` | `WORLD_ENTITY_UPDATE` of 0x178 f2, the worn skin's head scale times its factor ([`protocol::head_scale_update`]) | world, reliable | FACT a 0x178 float changes (`FUN_140736f10`); f2 and the form INFERRED, no capture has one |
    /// | `MinionTargeted` | `WORLD_ENTITY_UPDATE` of 0x56 f8 and f18 and 0x76's state ([`protocol::minion_target`]) | world, reliable | OBSERVED (same golden); the state FACT |
    /// | `MinionTurned` | `SetRotationLocal` and `WORLD_ENTITY_UPDATE` of 0x2E f6 ([`protocol::facing_update`]), in one frame | world, reliable: a minion stands, so nothing later carries a lost turn, where a mob's next motion does (`MobTurned`, lossy) | OBSERVED (same golden, 15 of each) |
    pub(super) fn encode(
        &self,
        event: &WorldEvent,
        to: SessionId,
        looks: &Looks,
        told_size: Option<u64>,
    ) -> Vec<(Vec<RawMessage>, Via)> {
        if let Some(frames) = self.encode_engine(event, to, looks, told_size) {
            return frames;
        }
        let own = |entity: EntityId| {
            self.members
                .get(&to)
                .is_some_and(|member| member.entity == entity)
        };
        let one = |message: RawMessage, via: Via| vec![(vec![message], via)];
        // A vault's openings' begins in `to`'s world clock.
        let begun = |lock: &libretrv_world::locks::Lock| -> Vec<f64> {
            let begins = lock.opening.iter();
            begins.map(|&(_, at)| self.world_time_at(to, at)).collect()
        };
        let data = &self.registry.content().data;
        let world = Via::World(Delivery::Reliable);
        let map = Via::Map(Delivery::Reliable);
        // The cells as the world holds them for `to`'s world, on the map-data connection.
        let cells = |positions: &[[i32; 3]]| -> Vec<(Vec<RawMessage>, Via)> {
            self.registry
                .world_of(to)
                .map(|world| self.cell_changes(world, positions, to))
                .filter(|changes| !changes.is_empty())
                .map(|changes| (changes, map))
                .into_iter()
                .collect()
        };
        match event {
            WorldEvent::PlayerSpawned(view) => self
                .arrival(view)
                .map_or_else(Vec::new, |arrival| one(arrival, world)),
            WorldEvent::PlayerDespawned { entity } => {
                one(protocol::player_removed(entity.0), world)
            }
            // `to` came into range of the player `entity`: where it stands and faces. The mover's
            // own update is its tick's ([`WorldHost::tick`]).
            WorldEvent::PlayerMoved {
                entity,
                position,
                rotation,
            } => one(
                protocol::transform_update(
                    entity.0,
                    [position.x, position.y, position.z],
                    None,
                    Some(rotation.yaw),
                ),
                Via::World(Delivery::Lossy),
            ),
            // The host sends a switch's changes itself, to the players this event names
            // ([`WorldHost::switch_to`]): only it knows the player before the switch.
            WorldEvent::ClassChanged { .. } => Vec::new(),
            // Block changes travel on the map-data connection ([`crate::world::build`]).
            WorldEvent::BlocksChanged(changes) => {
                let positions: Vec<[i32; 3]> =
                    changes.iter().map(|change| change.pos.to_array()).collect();
                cells(&positions)
            }
            WorldEvent::PlantsChanged(plants)
            | WorldEvent::PlantsWatered(plants)
            | WorldEvent::PlantsHarvested(plants) => self
                .registry
                .world_of(to)
                .map(|world| {
                    let form = match event {
                        WorldEvent::PlantsWatered(_) => PlantForm::Water,
                        WorldEvent::PlantsHarvested(_) => PlantForm::Harvest,
                        _ => PlantForm::Bodies,
                    };
                    self.plant_changes(world, plants, form, to)
                })
                .filter(|changes| !changes.is_empty())
                .map(|changes| (changes, map))
                .into_iter()
                .collect(),
            // Placed objects travel as spawns with the entity id libretrv-world gave them, to the
            // players who hold their column (libretrv-world sends the others theirs as the column
            // streams in).
            WorldEvent::TownPortalOpened {
                portal,
                position,
                owner,
                name,
            } => match town_portal_spawn(portal.0, *position, owner.0, name) {
                Ok(spawn) => one(spawn, world),
                Err(error) => {
                    error!(%error, "a town portal's spawn could not be built");
                    Vec::new()
                }
            },
            WorldEvent::TownPortalClosed { portal, position } => {
                one(protocol::object_despawn(portal.0, *position), world)
            }
            WorldEvent::ObjectPlaced(object) => {
                // A community chest shows what it holds (libretrv_world::chests).
                let chest = object.entity.zip(self.registry.chest_of(object.id));
                match chest {
                    Some((entity, held)) => match protocol::chest_spawn(
                        entity.0,
                        &object.path,
                        object.cell.to_array(),
                        object.rotation,
                        held,
                        &self.registry.content().items,
                    ) {
                        Ok(spawn) => one(spawn, world),
                        Err(error) => {
                            error!(%error, "a chest's spawn could not be built");
                            Vec::new()
                        }
                    },
                    None => {
                        let portal = self.registry.world_of(to);
                        let portal = portal.and_then(|at| self.registry.portal(at, object.cell));
                        let now = self.registry.wall_ms(std::time::Instant::now());
                        let (content, hub) = (self.registry.content(), self.hub_stores());
                        let offer = object.entity.and_then(|entity| {
                            let source = content.activities.source(&object.path)?;
                            Some(self.giver_offer(&object.path, source, entity, now))
                        });
                        // A store's catalogs are pre-reset until its reset is told (`merchants`,
                        // whose `store_shown` adds what follows a store's spawn).
                        let fresh = !self.store_reset_told(to, object.entity);
                        let at = (now, fresh);
                        let spawn = object_spawn(object, (content, hub), (portal, offer), at);
                        // A trading post in use carries its state after its spawn (`trade`).
                        let state = object.entity.and_then(|post| self.post_state_of(to, post));
                        // A Delve Gateway carries its 0x3b4 (`delves::gateway`).
                        let state = state.or_else(|| self.gateway_state_of(object.entity));
                        spawn.map_or_else(Vec::new, |spawn| {
                            let frame = std::iter::once(spawn).chain(state);
                            vec![(frame.collect(), world)]
                        })
                    }
                }
            }
            // A plot as trvd spawns it, to the players who hold its column.
            WorldEvent::PlotShown(plot) => one(self.plot_spawn(plot, to), world),
            WorldEvent::CornerstonePlaced { .. }
            | WorldEvent::CornerstoneReady { .. }
            | WorldEvent::CornerstoneLit { .. }
            | WorldEvent::CornerstoneDamage { .. }
            | WorldEvent::CornerstoneRemoved { .. } => self.cornerstone_frames(event, to),
            // On the chest service's entity, to the players who have the chest open; on the
            // chest's own entity where the entry has no chest service.
            WorldEvent::ChestChanged { chest, change } => {
                let target = match self.chest_service() {
                    Some(service) => {
                        let open = self
                            .members
                            .get(&to)
                            .is_some_and(|member| member.open_chest == Some(*chest));
                        if !open {
                            return Vec::new();
                        }
                        service
                    }
                    None => chest.0,
                };
                match protocol::chest_update(target, change, &self.registry.content().items) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        error!(%error, "a chest's change could not be built");
                        Vec::new()
                    }
                }
            }
            // On the club's service of its kind, to every player of the world, whose entry
            // showed it the club's slots whatever its rank (OBSERVED: 4 deltas to a player who
            // moved nothing; `WorldHost::club_entry_bodies`).
            WorldEvent::ClubChestChanged { kind, change } => {
                let Some(service) = self.club_chest_service(to, *kind) else {
                    return Vec::new();
                };
                match protocol::chest_update(service, change, &self.registry.content().items) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        error!(%error, "a club chest's change could not be built");
                        Vec::new()
                    }
                }
            }
            WorldEvent::ObjectRemoved { cell, entity, .. } => {
                // The cell as the world holds it, air, for a client that drew the item's block
                // there when it placed the object (the host's module docs); a block under it, a
                // station's with its record, stays as the client holds it ...
                let under = self.registry.world_of(to).and_then(|world| {
                    let instance = self.registry.instance(world)?;
                    Some(instance.cell_at(*cell, !self.protection(world))?.kind)
                });
                let mut frames = match under {
                    Some(kind) if kind != 0 => Vec::new(),
                    _ => cells(&[cell.to_array()]),
                };
                // ... and the object away: one nobody was shown has nothing to take away.
                if let Some(entity) = entity {
                    let at = protocol::placed_object_position(cell.to_array());
                    frames.extend(one(protocol::object_despawn(entity.0, at), world));
                }
                frames
            }
            // The map columns libretrv-world has due, each in a frame of its own, which the client
            // must not miss (the `mapdata` module's docs).
            WorldEvent::ColumnsDue { origins, open } => self
                .registry
                .world_of(to)
                .and_then(|world| self.registry.instance(world))
                .map(|instance| {
                    let block_entities = self.block_entities_of(instance.world().id);
                    origins
                        .iter()
                        .filter_map(|&origin| {
                            column_message(instance, block_entities, origin, *open)
                        })
                        .map(|column| (vec![column], map))
                        .collect()
                })
                .unwrap_or_default(),
            // A hit of the block tool, an attack or a trampling mount, with its power and the
            // hitter, which a client may miss ([`crate::world::build`]).
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power,
                hitter,
            } => match i32::try_from(*amount) {
                Ok(amount) => one(
                    protocol::block_damage(pos.to_array(), amount, Some((*power, hitter.0))),
                    Via::Map(Delivery::Lossy),
                ),
                Err(_) => Vec::new(),
            },
            // A worn block's regrowth: the negative damage alone, without power or hitter, which a
            // client may miss ([`crate::world::build`]).
            WorldEvent::BlockRegrown { pos, damage } => match i32::try_from(*damage) {
                Ok(amount) => one(
                    protocol::block_damage(pos.to_array(), -amount, None),
                    Via::Map(Delivery::Lossy),
                ),
                Err(_) => Vec::new(),
            },
            // Mobs and combat go as whole frames on the world connection.
            WorldEvent::MobSpawned(view) => self
                .mob_birth(to, view)
                .map_or_else(Vec::new, |birth| one(birth, world)),
            WorldEvent::MobActivated { mob, fighting } => {
                let activation = if self.stands(to, *mob) {
                    MobCatalog::standing_activation(*fighting, None)
                } else {
                    let wire = self.states_wire(to, *mob);
                    MobCatalog::activation_on(data, *fighting, wire, None)
                };
                one(protocol::object_activation(mob.0, activation), world)
            }
            WorldEvent::MobAwoke {
                mob,
                search,
                target,
            } => one(
                protocol::mob_awoke(
                    mob.0,
                    *search,
                    target.map(|target| target.0),
                    data.tuning().ai.walk_slow,
                ),
                world,
            ),
            // Its locomotion state goes when it changed for `to`'s client ([`WorldHost::note_told`]
            // gives 0 for the same one).
            WorldEvent::MobMoved {
                mob,
                position,
                yaw,
                look,
                velocity,
            } => {
                let changed = told_size != Some(0);
                let moved = (*yaw, *look, *velocity);
                vec![(mob_moves(mob.0, Some(*position), moved, changed), world)]
            }
            WorldEvent::MobSteered {
                mob,
                yaw,
                look,
                velocity,
            } => {
                let changed = told_size != Some(0);
                vec![(
                    mob_moves(mob.0, None, (*yaw, *look, *velocity), changed),
                    world,
                )]
            }
            WorldEvent::MobPosition {
                mob,
                position,
                velocity,
                yaw,
            } => one(
                protocol::mob_position(mob.0, *position, *velocity, *yaw),
                Via::World(Delivery::Lossy),
            ),
            WorldEvent::MobPlaced { mob, position } => one(
                protocol::transform_update(mob.0, *position, None, None),
                Via::World(Delivery::Lossy),
            ),
            WorldEvent::BulletStopped { bullet, velocity } => {
                one(protocol::set_velocity(bullet.0, *velocity), world)
            }
            WorldEvent::MobVelocity { mob, velocity } => {
                one(protocol::set_velocity(mob.0, *velocity), world)
            }
            WorldEvent::MobPushed { mob, velocity } => one(
                protocol::set_velocity(mob.0, *velocity),
                Via::World(Delivery::Lossy),
            ),
            // The count is the sheet's size as the event carries it, its effects' entries counted
            // (libretrv_world::mobs::sheet), never the sheet's as it stands now.
            WorldEvent::MobPace {
                mob, slow, size, ..
            } => one(protocol::mob_pace(mob.0, *slow, *size as u64), world),
            WorldEvent::MobCast {
                mob,
                ability,
                slow,
                size,
                ..
            } => one(
                protocol::mob_cast(mob.0, ability.0, *slow, *size as u64),
                world,
            ),
            WorldEvent::MobTurned { mob, yaw } => one(
                protocol::rotation_local(mob.0, *yaw),
                Via::World(Delivery::Lossy),
            ),
            WorldEvent::MobState { mob, state } => {
                let state = wire_state(*state, data.tuning().ai.walk_slow);
                let states = self.state_count(to, *mob);
                let told = if self.stands(to, *mob) {
                    protocol::standing_state(mob.0, states, state)
                } else {
                    let wire = self.states_wire(to, *mob);
                    protocol::mob_state_on(mob.0, wire, states, state)
                };
                one(told, world)
            }
            WorldEvent::MobAttack {
                mob, slot, touch, ..
            } => {
                let slot = u64::from(*slot);
                let mut frame = vec![protocol::mob_attack(mob.0, slot)];
                frame.extend(touch.filter(|_| slot < MOB_SLOTS).map(|touch| {
                    let group = (touch.component, touch.group);
                    protocol::slot_touch(mob.0, (slot, MOB_SLOTS), touch.item.0, group)
                }));
                vec![(frame, world)]
            }
            WorldEvent::MinionUsed { minion, slot } => {
                one(protocol::mob_attack(minion.0, u64::from(*slot)), world)
            }
            WorldEvent::MobLeapt {
                mob,
                item,
                velocity,
            } => one(protocol::leap_velocity(mob.0, item.0, *velocity), world),
            WorldEvent::MinionCooled { minion: mob, path }
            | WorldEvent::MobCooled { mob, path, .. } => {
                let sounds = matches!(
                    event,
                    WorldEvent::MobCooled {
                        effect: true,
                        silent: false,
                        ..
                    }
                );
                let sound = if sounds { protocol::COOLDOWN_SOUND } else { "" };
                let path = bytes::Bytes::copy_from_slice(path.as_bytes());
                one(protocol::cooldown_complete(mob.0, path, "", sound), world)
            }
            WorldEvent::MobHealing { mob, regen, size } => {
                one(protocol::mob_healing(mob.0, *regen, *size as u64), world)
            }
            WorldEvent::MobHealed { mob, health, size } => {
                let slow = data.tuning().ai.walk_slow;
                let frame = vec![
                    protocol::health_update(mob.0, *health),
                    protocol::mob_healed(mob.0, slow, *size as u64),
                ];
                vec![(frame, world)]
            }
            WorldEvent::MobHealth { mob, health } => {
                one(protocol::health_update(mob.0, *health), world)
            }
            WorldEvent::MobHit {
                mob,
                attacker,
                kind,
                health_after,
                died,
                provoked,
                amount,
                critical,
                text,
                yaw,
                stopped,
                form,
                owner,
                creature,
            } => {
                let shown = owner.is_some_and(own) || own(*attacker);
                let text = shown.then(|| protocol::CombatText::hit(*text, *critical));
                let states = if *died || *provoked {
                    self.state_count(to, *mob)
                } else {
                    protocol::MOB_STATES
                };
                let states = (self.states_wire(to, *mob), states);
                vec![(
                    mob_hit_frame(
                        mob.0,
                        attacker.0,
                        *kind,
                        *form,
                        *health_after,
                        *died,
                        *provoked,
                        *amount,
                        *yaw,
                        *stopped,
                        text,
                        *creature,
                        states,
                    ),
                    world,
                )]
            }
            WorldEvent::MobRemoved { mob, position } => {
                one(protocol::object_despawn(mob.0, *position), world)
            }
            WorldEvent::MobPartsLost {
                mob,
                parts,
                entries,
                pieces,
                now,
                dressed,
            } => {
                // A minion's pieces are those its owner's skin dressed it with at its birth (an
                // armed one's weapon part would count too, were an armed prefab breakable).
                let worn = dressed.as_ref().and_then(|dressed| {
                    let dressing = self.dressing(dressed.owner, &dressed.skeleton);
                    dressed_pieces(parts, &dressing, &dressed.off)
                });
                let (parts, pieces) = worn.unwrap_or_else(|| (parts.clone(), *pieces));
                let told = protocol::parts_lost(mob.0, &parts, (*entries, pieces), *now);
                vec![(told, world)]
            }
            WorldEvent::WorldHealthMobs { mobs } => self
                .world_health(mobs)
                .map(|message| one(message, world))
                .unwrap_or_default(),
            WorldEvent::NibbleRose { chance } => self
                .entry
                .service_holding(crate::world::content::FISHING_SERVICE)
                .map(|service| one(protocol::fishing_nibble(service, *chance), world))
                .unwrap_or_default(),
            WorldEvent::FishingAreaTag => one(protocol::fishing_area_tag(), world),
            WorldEvent::PropSpawned {
                entity,
                prop,
                position,
                yaw,
                health,
                quest,
                lock,
            } => {
                let asset = data.prop_prefab(*prop);
                let quest = quest.map(|quest| quest.0);
                if *prop == libretrv_world::dungeon_runs::Prop::Prism {
                    let last = data.tuning().dark_heart.last.as_secs_f64();
                    let yaw = yaw.unwrap_or(0.0);
                    let spawn = protocol::prism_spawn(entity.0, asset, *position, yaw);
                    let life = protocol::prism_lifetime(entity.0, last);
                    return vec![(vec![spawn, life], world)];
                }
                let spawn = match lock {
                    Some(lock) => {
                        protocol::vault_spawn(entity.0, asset, *position, lock, &begun(lock))
                    }
                    None => protocol::prop_spawn(entity.0, asset, *prop, *position, *health, quest),
                };
                one(spawn, world)
            }
            WorldEvent::KillQuestShown(quest) => {
                let trigger = data.prop_prefab(libretrv_world::dungeon_runs::Prop::Skulls);
                let own = quest.chest_prefab.as_deref();
                let chest = own.unwrap_or_else(|| data.prop_prefab(quest.chest));
                one(protocol::kill_spawn(quest, chest, trigger), world)
            }
            WorldEvent::KillQuestEnded { quest, granted } => {
                let mut frame = protocol::kill_end(quest, *granted);
                frame.extend(self.quest_done_insert(to, quest.quest.0));
                vec![(frame, world)]
            }
            WorldEvent::HeartShown(quest) => {
                let trigger = data.prop_prefab(libretrv_world::dungeon_runs::Prop::DarkHeart);
                let prism = data.prop_prefab(libretrv_world::dungeon_runs::Prop::Prism);
                let last = data.tuning().dark_heart.last.as_secs_f64();
                one(protocol::heart_spawn(quest, trigger, prism, last), world)
            }
            WorldEvent::HeartChanged {
                quest,
                trigger,
                change,
            } => {
                use libretrv_world::dark_hearts::HeartChange;
                let heart = data.prop_prefab(libretrv_world::dungeon_runs::Prop::DarkHeart);
                let heart = self.registry.content().prefabs.get(heart);
                let armed = heart.is_some_and(|heart| heart.rigid_body.is_some());
                let (started, ended) = match change {
                    HeartChange::Started(at) => (Some(self.world_time_at(to, *at)), None),
                    HeartChange::Ended { granted, portals } => (None, Some((*granted, *portals))),
                };
                let mut frame = protocol::heart_change(quest.0, trigger.0, (started, armed), ended);
                if let HeartChange::Ended {
                    granted: Some(_), ..
                } = change
                {
                    frame.extend(self.quest_done_insert(to, quest.0));
                }
                vec![(frame, world)]
            }
            WorldEvent::LockChanged { vault, lock } => {
                one(protocol::lock_update(vault.0, lock, &begun(lock)), world)
            }
            WorldEvent::LootItemSpawned {
                entity,
                prefab,
                owner,
                position,
            } => one(
                protocol::loot_item_spawn(entity.0, prefab, owner.0, *position),
                world,
            ),
            WorldEvent::QuestShown {
                quest,
                at,
                name,
                waves,
                titan,
            } => {
                let trigger = data.prop_prefab(libretrv_world::dungeon_runs::Prop::Skulls);
                let shown = protocol::Assaulted {
                    name: name.as_deref(),
                    waves,
                    titan: titan.as_ref(),
                };
                one(protocol::quest_spawn(quest.0, trigger, *at, &shown), world)
            }
            WorldEvent::QuestChanged {
                quest,
                totem,
                stage,
            } => {
                let armed = libretrv_world::skulls::armed_mask(self.registry.content());
                let mut frame = protocol::quest_change(quest.0, totem.0, stage, armed);
                if let libretrv_world::skulls::Stage::Ended { granted: Some(_) } = stage {
                    frame.extend(self.quest_done_insert(to, quest.0));
                }
                vec![(frame, world)]
            }
            WorldEvent::InvasionChanged {
                quest,
                totem,
                change,
            } => {
                let armed = libretrv_world::skulls::armed_mask(self.registry.content());
                let time = |at| self.world_time_at(to, at);
                let ids = (quest.0, totem.0);
                vec![(protocol::invasion_change(ids, change, time, armed), world)]
            }
            WorldEvent::Explored { regions } => one(protocol::zone_state(regions), world),
            WorldEvent::PropHit {
                entity,
                attacker,
                kind,
                health_after,
                critical,
                text,
                yaw,
            } => {
                let text = own(*attacker).then(|| protocol::CombatText::hit(*text, *critical));
                let hit = (*kind, *health_after, *yaw);
                vec![(prop_hit_frame(entity.0, attacker.0, hit, text), world)]
            }
            WorldEvent::DungeonsCleared => self
                .dungeon_marks(to)
                .map(|message| one(message, world))
                .unwrap_or_default(),
            WorldEvent::DungeonsFound { hexes } => self
                .dungeon_cells(to, hexes)
                .map(|message| one(message, world))
                .unwrap_or_default(),
            WorldEvent::QuestCompleted { player, .. } if own(*player) => {
                one(protocol::world_line(protocol::QUEST_COMPLETE_LINE), world)
            }
            WorldEvent::MagicFindTriggered { player } if own(*player) => {
                one(protocol::magic_find_line(), world)
            }
            WorldEvent::PropRemoved { entity, position } => {
                one(protocol::object_despawn(entity.0, *position), world)
            }
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                health_after,
                amount,
                critical,
                text,
                saved,
                form,
                push,
            } => {
                let mut frame = player_hurt_frame(
                    victim.0,
                    attacker.0,
                    *kind,
                    *form,
                    *health_after,
                    *amount,
                    protocol::CombatText::hit(*text, *critical),
                    saved.is_some(),
                    *push,
                    own(*victim),
                    own(*attacker),
                );
                if let Some(at) = saved
                    && own(*victim)
                {
                    let at = self.world_time_at(to, *at);
                    frame.push(protocol::death_save_update(victim.0, at));
                }
                vec![(frame, world)]
            }
            WorldEvent::HealthRegenerated {
                entity,
                health,
                full,
            } => {
                // The step to full health ends the updates, so it must arrive.
                let delivery = if *full {
                    Delivery::Reliable
                } else {
                    Delivery::Lossy
                };
                one(
                    protocol::health_update(entity.0, *health),
                    Via::World(delivery),
                )
            }
            WorldEvent::PlayerDied {
                victim,
                killer,
                away,
                tombstone,
                ..
            } => {
                let mut frame = vec![
                    protocol::player_dying_effects(victim.0, *away),
                    protocol::on_player_death(victim.0),
                ];
                // A delve's tombstone carries its epitaph (`delves::run`).
                frame.extend(tombstone.map(|stone| {
                    let sign = self.delve_epitaph(to, *victim, *killer);
                    let (id, at) = (stone.entity.0, stone.position);
                    protocol::tombstone_spawn(id, victim.0, at, stone.yaw, sign)
                }));
                frame.push(protocol::death_update(victim.0, own(*victim)));
                vec![(frame, world)]
            }
            WorldEvent::TombstoneGone {
                tombstone,
                position,
            } => one(protocol::object_despawn(tombstone.0, *position), world),
            WorldEvent::Knockout {
                victim,
                health,
                spawn,
            } => {
                let mut back = vec![protocol::health_update(victim.0, *health)];
                if own(*victim) {
                    back.push(protocol::set_health_local(victim.0, health.round() as i64));
                    back.push(protocol::teleport_to(victim.0, spawn.to_array()));
                }
                vec![(back, world)]
            }
            // The own client's experience goes out with the store's word on it
            // (`WorldHost::progress_made`); the others see a level up.
            WorldEvent::ExperienceGained {
                player,
                class,
                progress,
                levels,
                ..
            } if *levels > 0 && !own(*player) => {
                let mut frame = vec![protocol::apply_level_up_effects(player.0, progress.level)];
                if let Some(wire) = self.classes.wire(*class)
                    && let Some(update) = self.level_up_seen(*player, wire, *progress, *levels)
                {
                    frame.push(update);
                }
                vec![(frame, world)]
            }
            WorldEvent::RespawnAllowed { entity } if own(*entity) => {
                one(protocol::respawn_gate_open(entity.0), world)
            }
            WorldEvent::RespawnHeld { entity } if own(*entity) => {
                one(protocol::respawn_gate_held(entity.0), world)
            }
            WorldEvent::PlayerRespawned {
                entity,
                health,
                raised: true,
                ..
            } if own(*entity) => vec![(
                vec![
                    protocol::on_player_resurrect(entity.0),
                    protocol::set_health_local(entity.0, health.round() as i64),
                    protocol::alive_update(entity.0),
                ],
                world,
            )],
            WorldEvent::PlayerTaken { entity, spawn } if own(*entity) => {
                one(protocol::teleport_to(entity.0, spawn.to_array()), world)
            }
            WorldEvent::PlayerRespawned {
                entity,
                health,
                spawn,
                tombstone,
                ..
            } if own(*entity) => {
                let mut teleport: Vec<RawMessage> = tombstone
                    .iter()
                    .map(|stone| protocol::object_despawn(stone.entity.0, stone.position))
                    .collect();
                teleport.push(protocol::teleport_to(entity.0, spawn.to_array()));
                let back = vec![
                    protocol::on_player_resurrect(entity.0),
                    protocol::set_health_local(entity.0, health.round() as i64),
                    protocol::alive_update(entity.0),
                    protocol::health_update(entity.0, *health),
                ];
                vec![
                    (vec![protocol::respawn_gate_reset(entity.0)], world),
                    (teleport, world),
                    (back, world),
                ]
            }
            WorldEvent::PlayerRespawned { entity, health, .. } => vec![(
                vec![
                    protocol::on_player_resurrect(entity.0),
                    protocol::health_update(entity.0, *health),
                    protocol::alive_update(entity.0),
                ],
                world,
            )],
            WorldEvent::LiquidChanged { player, was, now } => {
                one(protocol::liquid_update(player.0, *was, *now), world)
            }
            WorldEvent::MobKnocked { mob, velocity } => {
                one(protocol::add_external_velocity(mob.0, *velocity), world)
            }
            // A cube of loot appears thrown up and flies to its owner, all in one frame; its
            // removal follows its flight; the owner's notice a second after its first item.
            WorldEvent::LootCollected(cube) | WorldEvent::LootSpawned(cube) => {
                let spawn = match protocol::loot_cube_spawn(cube, &self.registry.content().items) {
                    Ok(spawn) => spawn,
                    Err(error) => {
                        // The overrides are checked by the protocol's tests; this is a bug.
                        error!(%error, "a loot cube could not be built");
                        return Vec::new();
                    }
                };
                let mut frame = vec![spawn, protocol::set_velocity(cube.cube.0, cube.toss)];
                if matches!(event, WorldEvent::LootCollected(_)) {
                    frame.push(protocol::loot_cube_collected(
                        cube.cube.0,
                        cube.owner.0,
                        cube.flight,
                    ));
                }
                vec![(frame, world)]
            }
            // An ally comes from its NPC prefab beside its player, moves as mobs move at its pace
            // and goes from where it is; an attached familiar comes in its own form alone.
            WorldEvent::AllySpawned(ally) if ally.form == FamiliarForm::Attached => {
                one(self.familiar_birth(ally), world)
            }
            WorldEvent::AllySpawned(ally) => vec![(
                vec![
                    protocol::ally_spawn(
                        ally.ally.0,
                        ally.owner.0,
                        &ally.npc,
                        ally.position,
                        ally.yaw,
                        data.birth_stats(),
                        data.tuning().allies.health,
                    ),
                    protocol::ally_activation(ally.ally.0, data.tuning().ai.walk_slow),
                ],
                world,
            )],
            WorldEvent::AllyMoved {
                ally,
                position,
                velocity,
                yaw,
                pace,
                was,
            } => vec![(
                protocol::ally_motion(
                    ally.0,
                    *position,
                    *yaw,
                    *velocity,
                    *was,
                    *pace,
                    data.tuning().ai.walk_slow,
                ),
                world,
            )],
            // The face's element also holds a helmet's hide, which the look keeps, and the
            // weapon's the hides its own client set.
            WorldEvent::SlotHidden { player, slot, mask } => {
                let member = self.member_of(*player);
                let own = match *slot {
                    slot_type::FACE => member.and_then(|m| m.look.as_ref().map(Look::face_hide)),
                    slot_type::WEAPON => {
                        member.map(|member| member.weapon_hidden | self.pole_hides(*player))
                    }
                    _ => None,
                };
                let slot = u64::try_from(*slot).unwrap_or(0);
                one(
                    protocol::slot_hide_update(player.0, slot, *mask | own.unwrap_or(0)),
                    world,
                )
            }
            WorldEvent::RideBlocked { player, on } => {
                let barred = if *on {
                    libretrv_world::minigame::ALL_RIDES
                } else {
                    self.registry
                        .world_of(to)
                        .map_or(0, |at| self.rides_barred_for(to, at))
                };
                one(protocol::no_ride_update(player.0, barred), world)
            }
            WorldEvent::AllyGone { ally, position } => {
                one(protocol::object_despawn(ally.0, *position), world)
            }
            // A waiting cube looted flies to its collector.
            WorldEvent::LootPickedUp {
                cube,
                collector,
                flight,
            } => one(
                protocol::loot_cube_collected(cube.0, collector.0, *flight),
                world,
            ),
            WorldEvent::LootGone { cube, at } => {
                one(protocol::object_despawn(cube.0, [at.x, at.y, at.z]), world)
            }
            WorldEvent::LootNoticed { items } => {
                self.members.get(&to).map_or_else(Vec::new, |member| {
                    one(protocol::queued_text(member.entity.0, items), world)
                })
            }
            WorldEvent::ItemFound(found) => self.members.get(&to).map_or_else(Vec::new, |member| {
                one(protocol::apply_effects(member.entity.0, found), world)
            }),
            WorldEvent::InventoryChanged { player, update } => {
                match protocol::inventory_update(player.0, update, &self.registry.content().items) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "an inventory change could not be built");
                        Vec::new()
                    }
                }
            }
            // An equip, an unequip or another change of the active class's gear: its slots, its
            // bindings and its stats, in one update.
            WorldEvent::EquipmentChanged {
                player,
                update,
                bindings,
                stats,
            } => {
                let (extra, look) = looks.get(&player.0).cloned().unwrap_or_default();
                let items = &self.registry.content().items;
                match protocol::equipment_change(
                    player.0, update, bindings, stats, &extra, &look, items,
                ) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "an equipment change could not be built");
                        Vec::new()
                    }
                }
            }
            // The modifiers that changed, by their keys, and the context when it changed; a
            // summon's cast modifiers and a throw's slow in the effect form with their item as
            // source.
            WorldEvent::StatsChanged { player, change } => {
                let sheet = self
                    .session_of_entity(*player)
                    .and_then(|session| self.registry.stats(session));
                let cast = |key: u64| match sheet?.source_of(key)? {
                    Source::Cast(item) => Some(item),
                    _ => None,
                };
                match protocol::stats_update_sourced(player.0, change, cast) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a stats change could not be built");
                        Vec::new()
                    }
                }
            }
            WorldEvent::Deconstructed {
                player,
                update,
                log,
                held,
            } => {
                let items = &self.registry.content().items;
                match protocol::deconstructed_update(player.0, update, log, *held, items) {
                    Ok(Some(update)) => one(update, world),
                    Ok(None) => Vec::new(),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a Loot Collector's change could not be built");
                        Vec::new()
                    }
                }
            }
            WorldEvent::BuyBackFailed { player, bought } => {
                one(protocol::buy_back_failed(player.0, *bought), world)
            }
            WorldEvent::DeconstructFailed {
                player,
                collected,
                unknown,
                full,
            } => one(
                protocol::deconstruct_failed(player.0, *collected, *unknown, *full),
                world,
            ),
            WorldEvent::UpgradeFinished {
                player,
                container,
                item,
                result,
            } => one(
                protocol::upgrade_finished(player.0, *container, item.0, *result),
                world,
            ),
            WorldEvent::LockboxRefused {
                player,
                container,
                item,
            } => one(
                protocol::lockbox_refused(player.0, *container, item.0),
                world,
            ),
            WorldEvent::LockboxOpened {
                player,
                container,
                item,
                reward,
                update,
                karma,
            } => {
                let opened = protocol::lockbox_opened(player.0, *container, item.0, reward);
                let items = &self.registry.content().items;
                match protocol::lockbox_update(player.0, update, karma.as_ref(), items) {
                    Ok(update) => vec![(std::iter::once(opened).chain(update).collect(), world)],
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a lockbox's open could not be built");
                        one(opened, world)
                    }
                }
            }
            WorldEvent::BoxUsed {
                player,
                container,
                item,
                path,
                cube,
                update,
            } => {
                let items = &self.registry.content().items;
                let built = protocol::loot_cube_spawn(cube, items).and_then(|spawn| {
                    Ok((spawn, protocol::inventory_update(player.0, update, items)?))
                });
                let (spawn, update) = match built {
                    Ok(built) => built,
                    Err(error) => {
                        // The cube and the deltas are checked by the protocol's tests; a bug.
                        error!(%error, "a ring box's use could not be built");
                        return Vec::new();
                    }
                };
                // The ring's own name, its look's (OBSERVED, S1).
                let look = match &cube.data {
                    libretrv_world::ItemData::Gear(gear) => gear.look.as_ref(),
                    _ => None,
                };
                let name = look.map_or(&cube.prefab, |look| &look.name_key);
                // No toss: S1's frame held none.
                let frame = [
                    spawn,
                    protocol::box_consumed(player.0, *container, item.0),
                    protocol::queued_text(player.0, &[(name.clone(), cube.count, false)]),
                ];
                let collected =
                    protocol::loot_cube_collected(cube.cube.0, cube.owner.0, cube.flight);
                let frame = frame.into_iter().chain(update).chain([collected]).collect();
                let path = bytes::Bytes::copy_from_slice(path.as_bytes());
                let cooled =
                    protocol::cooldown_complete(player.0, path, "", protocol::COOLDOWN_SOUND);
                vec![(frame, world), (vec![cooled], world)]
            }
            WorldEvent::ConsumableUsed {
                player,
                container,
                item,
                path,
                update,
            } => {
                let items = &self.registry.content().items;
                let update = match protocol::inventory_update(player.0, update, items) {
                    Ok(update) => update,
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a consumable's use could not be built");
                        return Vec::new();
                    }
                };
                let consumed = protocol::box_consumed(player.0, *container, item.0);
                let frame = std::iter::once(consumed).chain(update).collect();
                let path = bytes::Bytes::copy_from_slice(path.as_bytes());
                let cooled =
                    protocol::cooldown_complete(player.0, path, "", protocol::COOLDOWN_SOUND);
                vec![(frame, world), (vec![cooled], world)]
            }
            WorldEvent::ConsumableBlocked {
                player,
                container,
                item,
                applied,
                reason,
            } => one(
                protocol::consumable_blocked(player.0, *container, item.0, *applied, reason),
                world,
            ),
            WorldEvent::UpgradePreviewed { player, preview } => {
                let items = &self.registry.content().items;
                match protocol::stored_item_update(player.0, preview.as_ref(), items) {
                    Ok(update) => one(update, world),
                    Err(error) => {
                        // The deltas are checked by the protocol's tests; this is a bug.
                        error!(%error, "a forge preview could not be built");
                        Vec::new()
                    }
                }
            }
            WorldEvent::CraftStarted { .. }
            | WorldEvent::Crafted { .. }
            | WorldEvent::CraftingReset { .. } => {
                let items = &self.registry.content().items;
                super::crafting::frame(event, items)
                    .map_or_else(Vec::new, |frame| vec![(frame, world)])
            }
            WorldEvent::TradePost { .. }
            | WorldEvent::TradeEnded { .. }
            | WorldEvent::EscrowPost { .. } => self.trade_frames(event, to).unwrap_or_default(),
            WorldEvent::Delve(delve) => self.delve_frames(delve, to),
            WorldEvent::Explorer(explorer) => super::geode::explorer::frames(explorer),
            // Outside an engine pass a cave claim's bag alone (`geode::gather::claimed` adds the
            // tome's charge).
            WorldEvent::Gather(libretrv_world::geode::gather::GatherEvent::Claimed {
                player,
                update,
                ..
            }) => {
                match protocol::inventory_update(player.0, update, &self.registry.content().items) {
                    Ok(Some(update)) => one(update, world),
                    Ok(_) | Err(_) => Vec::new(),
                }
            }
            WorldEvent::Hazard(hazard) => super::geode::hazards::frames(hazard),
            WorldEvent::Loadout(loadout) => {
                super::geode::loadout::frames(loadout, &self.registry.content().items)
            }
            WorldEvent::Companion(companion) => super::geode::companion::frames(companion, data),
            WorldEvent::Reveal(reveal) => super::geode::throws::frames(reveal),
            WorldEvent::Critter(critter) => super::geode::behaviours::frames(critter),
            WorldEvent::Invasion(invasion) => {
                use libretrv_world::invasions::InvasionEvent;
                match invasion {
                    InvasionEvent::Warned { point } => {
                        self.invasion_service.map_or_else(Vec::new, |service| {
                            one(protocol::will_spawn_invader(service, *point), world)
                        })
                    }
                    InvasionEvent::Exploded { entity, prefab, at } => {
                        one(protocol::explosion_spawn(entity.0, prefab, *at), world)
                    }
                }
            }
            // Deliberately unsent: `PowerRankChanged`, whose number the client computes from the
            // stats (0x0E) the change that raised it sends. Without a wire form: `Joined` (the
            // entry sends `WORLD_LOCAL_PLAYER_LOADED`).
            _ => Vec::new(),
        }
    }

    /// Whether the mob `mob` of `to`'s world has a brain that stands, a `turret`'s or an
    /// `immobile`'s ([`libretrv_world::MobView::stance`]): its activation and its states carry no
    /// walking slow ([`MobCatalog::standing_activation`], [`protocol::standing_state`]).
    fn stands(&self, to: SessionId, mob: EntityId) -> bool {
        let world = self.registry.world_of(to);
        let view = world.and_then(|world| self.registry.instance(world)?.mob(mob));
        view.is_some_and(|view| !view.stance.walks())
    }

    /// How many states the 0x76 map of the mob `mob` of `to`'s world holds, its birth's
    /// ([`MobCatalog::state_count`]); an ordinary mob's where that is not known.
    fn state_count(&self, to: SessionId, mob: EntityId) -> u64 {
        let data = &self.registry.content().data;
        let world = self.registry.world_of(to);
        let view = world.and_then(|world| self.registry.instance(world)?.mob(mob));
        // A delve mob's, over its own prefab (D3a).
        if let Some(view) = view.as_ref().filter(|view| view.delve.is_some()) {
            let prefab = self.registry.content().prefabs.get(&view.kind);
            return prefab.map_or(protocol::MOB_STATES, |prefab| {
                crate::world::content::delve_state_count(prefab, view.stance)
            });
        }
        let known = view.and_then(|view| {
            let mobs = self.mobs.as_deref()?;
            Some((mobs, data.find(&view.kind)?, view.stance))
        });
        known.map_or(protocol::MOB_STATES, |(mobs, id, stance)| {
            mobs.state_count(id, stance)
        })
    }

    /// The form-A `WORLD_SPAWN_ENTITY` of the mob `view` ([`protocol::object_spawn`]), its
    /// override list as the mob catalog builds it ([`MobCatalog::birth_at`]), its times in `to`'s
    /// world clock; `None`, logged, when it cannot.
    fn mob_birth(&self, to: SessionId, view: &MobView) -> Option<RawMessage> {
        let data = &self.registry.content().data;
        if view.delve.is_some() {
            return self.delve_mob_birth(view);
        }
        let Some(id) = data.find(&view.kind) else {
            warn!("a mob of a kind the data's roster lacks; nobody is shown it");
            return None;
        };
        let mob = data.mob(id);
        let Some(mobs) = self.mobs.as_deref() else {
            warn!(
                mob = mob.name.as_str(),
                "no mob catalog builds this birth; nobody is shown it"
            );
            return None;
        };
        let clock = |at| self.world_time_at(to, at);
        match mobs.birth_at(id, view, HUB_TAG, &clock) {
            Ok(overrides) => Some(protocol::object_spawn(
                view.entity.0,
                &mob.prefab,
                overrides,
                view.position,
            )),
            Err(error) => {
                warn!(mob = mob.name, %error, "a mob's birth was not built; nobody is shown it");
                None
            }
        }
    }

    /// The form-A `WORLD_SPAWN_ENTITY` of the delve mob `view` over its own prefab, `view.kind`
    /// ([`crate::world::content::delve_birth`]; D3a); `None`, logged, for a prefab the content lacks or
    /// no birth fits.
    fn delve_mob_birth(&self, view: &MobView) -> Option<RawMessage> {
        let content = self.registry.content();
        let Some(prefab) = content.prefabs.get(&view.kind) else {
            warn!(prefab = %view.kind, "a delve mob of a prefab the content lacks; nobody is shown it");
            return None;
        };
        match crate::world::content::delve_birth(&content.data, prefab, view) {
            // The whole-prefab full form where the capture shows it (path mobs, D3b), else the
            // asset form; a giver's offer in its 0x336 (`adventures`).
            Ok(mut overrides) => {
                let offer = self.delve_giver_offer(view);
                // A giver of another prefab's adventures (data/adventures.yaml `giver_as`) holds a
                // 0x336 its prefab lacks: its whole entity carries it.
                let data = libretrv_world::adventures::AdventuresData::builtin();
                let borrowed = offer.is_some() && data.giver_of(&view.kind) != view.kind;
                overrides.extend(offer.unwrap_or_default());
                let form = view.delve.as_ref().map(|birth| birth.form);
                let full = borrowed
                    || matches!(form, Some(SpawnForm::Full { .. } | SpawnForm::Awake { .. }));
                let whole = full.then(|| {
                    let mob = &protocol::delves::full::mob;
                    mob(view.entity.0, &view.kind, &overrides, view.position)
                });
                whole.flatten().or_else(|| {
                    Some(protocol::object_spawn(
                        view.entity.0,
                        &view.kind,
                        overrides,
                        view.position,
                    ))
                })
            }
            Err(error) => {
                warn!(prefab = %view.kind, %error, "a delve mob's birth was not built; nobody is shown it");
                None
            }
        }
    }

    /// The world map's dungeons of `to`'s world with its cleared ones marked
    /// ([`WorldEvent::DungeonsCleared`]): the service's whole body, as S1's update when its lair
    /// was cleared (OBSERVED); `None` without that service.
    fn dungeon_marks(&self, to: SessionId) -> Option<RawMessage> {
        let world = self.registry.world_of(to)?;
        let service = self
            .entry
            .service_holding(crate::world::content::DUNGEON_MAP)?;
        let body = super::marked_map_of(&self.registry, world)?;
        let mut run = libretrv_entity::UpdateBuilder::new();
        run.push_raw(crate::world::content::DUNGEON_MAP, body);
        Some(protocol::entity_update(service, &[run.bytes()]))
    }

    /// The world map's cells of `hexes` again, each whole with the dungeons found
    /// ([`WorldEvent::DungeonsFound`]): a change of the service, its cells inserted
    /// (`dungeon_map_cells`); `None` without that service.
    fn dungeon_cells(
        &self,
        to: SessionId,
        hexes: &[libretrv_world::zones::Hex],
    ) -> Option<RawMessage> {
        let world = self.registry.world_of(to)?;
        let service = self
            .entry
            .service_holding(crate::world::content::DUNGEON_MAP)?;
        let (mapped, cleared) = super::map_now(&self.registry, world)?;
        let cells = crate::world::content::dungeon_map_cells(&mapped, &cleared, hexes);
        let mut run = libretrv_entity::UpdateBuilder::new();
        run.push_delta(&cells);
        Some(protocol::entity_update(service, &[run.bytes()]))
    }

    /// The world health bar's list `mobs` ([`WorldEvent::WorldHealthMobs`]): `WORLD_ENTITY_UPDATE
    /// {0: the service entity that holds 0x2CE, 1: its whole body, f0 the ids}`, in the
    /// [`WorldHost::dungeon_marks`] form (INFERRED that the client takes it on a service entity;
    /// the exe's authority writes the list, FACT `FUN_1407c99a0`). `None` without that service.
    fn world_health(&self, mobs: &[EntityId]) -> Option<RawMessage> {
        let service = self.entry.service_holding(WORLD_HEALTH)?;
        let ids = mobs
            .iter()
            .map(|mob| Val::I64(mob.0.cast_signed()))
            .collect();
        let mut body = Body::new(WORLD_HEALTH).expect("in the schema");
        body.set(0, Val::List(ids)).expect("the list");
        let mut run = UpdateBuilder::new();
        run.push(&body);
        Some(protocol::entity_update(service, &[run.bytes()]))
    }

    /// The fishing service's body in `session`'s entry, f0 its world's nibble chance
    /// ([`WorldEvent::NibbleRose`]): the service's id, 0x7F4 and the body, for the entry's
    /// `service_bodies`; `None` without that service or world.
    pub(crate) fn fishing_entry_body(&self, session: SessionId) -> Option<(u64, u64, Vec<u8>)> {
        use crate::world::content::FISHING_SERVICE;
        let service = self.entry.service_holding(FISHING_SERVICE)?;
        let chance = self.registry.fishing_nibble(session)?;
        let mut body = Body::new(FISHING_SERVICE).expect("in the schema");
        body.set(0, Val::F32(chance)).expect("its field 0");
        Some((service, FISHING_SERVICE, body.encode()))
    }

    /// The member whose player is `entity`.
    fn member_of(&self, entity: EntityId) -> Option<&Member> {
        self.members.get(self.by_entity.get(&entity)?)
    }

    /// The ids the own entity of `entity`'s player got: its entity id and those of what it embeds.
    pub(super) fn own_ids(&self, entity: EntityId) -> OwnIds {
        OwnIds {
            entity: entity.0,
            embedded: self
                .member_of(entity)
                .map(|member| member.embedded.clone())
                .unwrap_or_default(),
        }
    }

    /// The session of `entity`'s player, when it is in a world.
    pub(super) fn session_of_entity(&self, entity: EntityId) -> Option<SessionId> {
        self.by_entity.get(&entity).copied()
    }

    /// libretrv-world's view of `entity`'s player, when it is in a world.
    pub(super) fn view_of(&self, entity: EntityId) -> Option<PlayerView> {
        let session = self.session_of_entity(entity)?;
        let world = self.registry.world_of(session)?;
        self.registry.instance(world)?.player(session)
    }

    /// The model of the pole `session`'s player fishes with, "" when it does not fish
    /// ([`PlayerProfile::pole`]).
    pub(super) fn pole_in_hand(&self, session: SessionId) -> &str {
        let pole = self.registry.fishing_pole(session);
        let pole = pole.and_then(|pole| self.registry.content().fishing.pole(pole));
        pole.map_or("", |pole| pole.blueprint.as_str())
    }

    /// The bit the pole in the hand of `entity`'s player sets in its weapon's hide element,
    /// [`POLE_HIDES_WEAPON`] while it fishes with one, else 0.
    fn pole_hides(&self, entity: EntityId) -> i64 {
        let session = self.session_of_entity(entity);
        let fishing = session.is_some_and(|session| !self.pole_in_hand(session).is_empty());
        if fishing { POLE_HIDES_WEAPON } else { 0 }
    }

    /// The player `view` as the others see it, in the class `class` (a wire number): the name
    /// they are shown ([`Join::shown_name`]), where it stands and faces, its health, progress,
    /// choices, what it holds and its stats sheet ([`Registry::stats`]; OBSERVED, S1), none of its
    /// slots, without what it does not own (`collections`), the pole in its hand while it fishes,
    /// what it rides ([`protocol::MountState`]).
    pub(super) fn shown_profile(&self, view: &PlayerView, class: i64) -> PlayerProfile {
        let member = self.member_of(view.entity);
        let session = self.session_of_entity(view.entity);
        let health = session
            .and_then(|session| self.registry.player_health(session))
            .map(|health| health.now);
        let inventory = session
            .and_then(|session| self.registry.inventory(session))
            .map(libretrv_world::inventory::Inventory::seen_by_others)
            .unwrap_or_default();
        let name = member
            .and_then(|member| member.shown_name.clone())
            .or_else(|| view.name.clone())
            .unwrap_or_default();
        let at = view.position;
        let progress = session
            .map(|session| self.wire_progress(session))
            .unwrap_or_default();
        let swaps = session
            .map(|session| self.swap_ins(session))
            .unwrap_or_default();
        let profile = PlayerProfile::new(name, class, [at.x, at.y, at.z])
            .facing(view.rotation.yaw)
            .with_health(health)
            .with_progress(progress)
            .with_selected(
                member
                    .map(|member| member.selected.clone())
                    .unwrap_or_default(),
            )
            .with_emblems(
                member
                    .map(|member| member.emblems.clone())
                    .unwrap_or_default(),
            )
            .with_collected(
                member
                    .map(|member| member.collected.clone())
                    .unwrap_or_default(),
            )
            .with_inventory(inventory)
            .with_stats(
                session
                    .and_then(|session| self.registry.stats(session))
                    .cloned(),
            )
            .with_unbound(
                session
                    .and_then(|session| self.registry.unbound_gear(session))
                    .cloned()
                    .unwrap_or_default(),
            )
            .with_styles(
                member
                    .map(|member| member.styles.clone())
                    .unwrap_or_default(),
            )
            .with_heads(
                member
                    .map(|member| member.heads.0.clone())
                    .unwrap_or_default(),
            )
            .with_weapon_hidden(member.map_or(0, |member| member.weapon_hidden))
            .with_pole(session.map_or("", |session| self.pole_in_hand(session)))
            .with_costumes(
                member
                    .map(|member| member.costumes.clone())
                    .unwrap_or_default(),
                member
                    .map(|member| member.secondary.clone())
                    .unwrap_or_default(),
            )
            .with_mastery(member.and_then(|member| self.shown_mastery(member.mastery)))
            .with_swaps(swaps)
            .with_tiers(session.is_some_and(|session| self.engine_class(session)))
            .with_picks(
                session
                    .map(|session| self.shown_picks(session))
                    .unwrap_or_default(),
            )
            .with_cornerstones(protocol::HeldCornerstones {
                placed: self.placed_plots(view.account),
                ..Default::default()
            })
            .with_fuel(
                session
                    .map(|session| self.fuel_shown(session))
                    .unwrap_or_default(),
            )
            .with_form(session.and_then(|session| self.registry.polymorph(session)))
            .with_club_badge(self.club_badge(view.account))
            .with_titles_shown(session.map_or_else(
                || (Vec::new(), (Vec::new(), protocol::NO_NAME_COLOUR)),
                |session| self.shown_titles(session),
            ))
            .with_mount(member.map_or(protocol::MountState::ON_FOOT, |member| member.mount))
            .with_flags(member.map(|member| member.flags).unwrap_or_default());
        let pin = member.map_or(&[][..], |member| member.ride_pin.as_slice());
        self.entry.players().owned_view(profile, pin)
    }

    /// The pools of `session`'s player as its own entity and the others' spawn of it show them,
    /// their times in its world's clock.
    pub(super) fn fuel_shown(&self, session: SessionId) -> Vec<protocol::FuelEntry> {
        let pools = self.registry.fuel(session).into_iter();
        let shown = |(kind, pool): (u32, libretrv_world::fuel::Pool)| protocol::FuelEntry {
            amount: Some(pool.amount),
            at: pool.changed.map(|at| self.world_time_at(session, at)),
            ..self.fuel_entry(kind)
        };
        pools.map(shown).collect()
    }

    /// An entry of a pool of `kind`, in its definition's map, with neither field.
    pub(super) fn fuel_entry(&self, kind: u32) -> protocol::FuelEntry {
        let def = self.registry.content().fuels.get(kind);
        protocol::FuelEntry {
            map: def.map_or(1, FuelDef::map),
            kind,
            amount: None,
            at: None,
        }
    }

    /// `WORLD_PLAYER_FULL_DATA` of the player `view`: the entity the hub entry builds for the
    /// others ([`HubEntry::others_entity`]) of the player as they see it
    /// ([`WorldHost::shown_profile`]); `None` for a class without a wire number and when the
    /// builder fails (logged).
    fn arrival(&self, view: &PlayerView) -> Option<RawMessage> {
        let built = self.arrival_of(view)?.build();
        if built.is_none() {
            debug!("the player's entity for the others was not built; the others are not shown it");
        }
        built
    }

    /// [`WorldHost::arrival`] before it is built, which may happen on another thread
    /// ([`super::Arrival::build`]).
    pub(super) fn arrival_of(&self, view: &PlayerView) -> Option<super::Arrival> {
        let Some(class) = self.classes.wire(view.class) else {
            debug!(
                class = %view.class,
                "the player's class has no wire number; the others are not shown it"
            );
            return None;
        };
        Some(super::Arrival {
            entry: Arc::clone(&self.entry),
            entity: view.entity.0,
            profile: self.shown_profile(view, class),
            ids: self.own_ids(view.entity),
            social_id: view.account.0,
        })
    }

    /// What the other players get of a level up of `entity`'s player, whose class `wire` is at
    /// `progress` now, `levels` higher: its view's changes in place ([`HubEntry::changes`]); `None`
    /// when nothing changes or the builder fails.
    fn level_up_seen(
        &self,
        entity: EntityId,
        wire: i64,
        progress: Progress,
        levels: u32,
    ) -> Option<RawMessage> {
        let after = self.shown_profile(&self.view_of(entity)?, wire);
        let before = super::before_level_up(&after, progress, levels);
        let ids = self.own_ids(entity);
        let before_ids = self
            .member_of(entity)
            .and_then(|member| member.level_up_ids.clone())
            .unwrap_or_else(|| ids.clone());
        let changes = self.entry.changes(&before, &before_ids, &after, &ids)?;
        (!changes.others.is_empty()).then(|| class_switch_update(entity.0, changes.others))
    }
}

// the ability engine's events

/// What a player's client was told of the maps whose deltas carry their size: its own 0x112
/// cooldowns and each holder's 0x102 maps, so that a delta's count is the size that client holds;
/// and each mob's locomotion state (0x58), which a move sends only when it changed (OBSERVED: the
/// official server sent it at starts and stops alone, 132 of 13,974 the same as the last, the aw
/// capture of 2026-11-26; s8-mob-motion 3.3).
#[derive(Debug, Default)]
pub(super) struct Told {
    cooldowns: BTreeSet<String>,
    effects: BTreeMap<(u64, u64), BTreeSet<u64>>,
    locomotion: BTreeMap<u64, i64>,
}

impl Told {
    /// The holder `holder` went: nothing more is told of its effects or its locomotion.
    fn forget(&mut self, holder: u64) {
        self.effects.retain(|(of, _), _| *of != holder);
        self.locomotion.remove(&holder);
    }
}

/// A mob's move `(yaw, look, velocity)` as the frame of [`protocol::mob_motion`]: its facing, its
/// velocity, its locomotion state when `changed`, and its transform from `position` when it goes
/// (a start or a steer of [`WorldEvent::MobSteered`] leaves it to the transform's timer).
fn mob_moves(
    mob: u64,
    position: Option<[f32; 3]>,
    (yaw, look, velocity): (f32, f32, [f32; 3]),
    changed: bool,
) -> Vec<RawMessage> {
    if let (true, Some(at)) = (changed, position) {
        return protocol::mob_motion(mob, at, yaw, look, velocity);
    }
    let mut frame = vec![
        protocol::rotation_local(mob, yaw),
        protocol::set_velocity(mob, velocity),
    ];
    if changed {
        let state = protocol::mob_locomotion(yaw, look, velocity);
        let update = protocol::mob_motion_component(state);
        frame.push(protocol::entity_update(mob, &[update]));
    }
    frame.extend(position.map(|at| protocol::mob_position(mob, at, velocity, yaw)));
    frame
}

/// The wire's map of an effect map of libretrv-world's.
fn wire_map(map: libretrv_world::effects::EffectMap) -> protocol::EffectMap {
    match map {
        libretrv_world::effects::EffectMap::F0 => protocol::EffectMap::F0,
        libretrv_world::effects::EffectMap::F1 => protocol::EffectMap::F1,
    }
}

/// The add `event` is, an [`WorldEvent::EffectAdded`], as an ability entity's birth carries one.
pub(super) fn birth_effect(event: &WorldEvent) -> Option<BirthEffect> {
    let WorldEvent::EffectAdded {
        effect,
        map,
        prefab,
        component,
        source,
        caster,
        team,
        start,
        transient,
        next_tick,
        from,
        ..
    } = event
    else {
        return None;
    };
    Some(BirthEffect {
        effect: *effect,
        map: *map,
        prefab: prefab.clone(),
        component: *component,
        source: *source,
        caster: *caster,
        team: *team,
        from: *from,
        start: *start,
        transient: *transient,
        next_tick: *next_tick,
    })
}

/// A mob's sheet entry in the modifier form (`protocol::modifier_entry`).
fn sheet_entry(key: u64, entry: &MobModifier) -> protocol::ModifierEntry<'_> {
    protocol::ModifierEntry {
        key,
        stat: entry.modifier.stat,
        op: entry.modifier.op,
        amount: entry.modifier.amount,
        label: &entry.modifier.label,
        source: entry.source,
        flags: entry.modifier.flags,
    }
}

impl WorldHost {
    /// Notes what `event` tells `to`'s client of a counted map ([`Told`]) and gives the map's
    /// size after it; `None` for any other event and for one `to` was never told of.
    pub(super) fn note_told(&mut self, to: SessionId, event: &WorldEvent) -> Option<u64> {
        let told = &mut self.members.get_mut(&to)?.told;
        let size = |set: &BTreeSet<u64>| set.len() as u64;
        match event {
            // 1 when its locomotion state changed for this client, 0 when it holds it already.
            WorldEvent::MobMoved {
                mob,
                yaw,
                look,
                velocity,
                ..
            }
            | WorldEvent::MobSteered {
                mob,
                yaw,
                look,
                velocity,
            } => {
                let state = protocol::mob_locomotion(*yaw, *look, *velocity);
                let was = told.locomotion.insert(mob.0, state);
                Some(u64::from(was != Some(state)))
            }
            WorldEvent::CooldownStarted { started, .. } => {
                told.cooldowns.insert(started.path.clone());
                Some(told.cooldowns.len() as u64)
            }
            WorldEvent::CooldownChanged { path, .. } => told
                .cooldowns
                .contains(path)
                .then_some(told.cooldowns.len() as u64),
            WorldEvent::CooldownCompleted { completion, .. } => told
                .cooldowns
                .remove(&completion.path)
                .then_some(told.cooldowns.len() as u64),
            WorldEvent::EffectAdded {
                holder,
                effect,
                map,
                ..
            } => {
                let set = told
                    .effects
                    .entry((holder.0, wire_map(*map).field()))
                    .or_default();
                set.insert(effect.0);
                Some(size(set))
            }
            WorldEvent::EffectRefreshed {
                holder,
                effect,
                map,
                ..
            } => told
                .effects
                .get(&(holder.0, wire_map(*map).field()))
                .filter(|set| set.contains(&effect.0))
                .map(size),
            WorldEvent::EffectRemoved {
                holder,
                effect,
                map,
            } => {
                let set = told.effects.get_mut(&(holder.0, wire_map(*map).field()))?;
                set.remove(&effect.0).then(|| size(set))
            }
            WorldEvent::EffectMarked {
                holder,
                effect,
                map,
            } => told
                .effects
                .get(&(holder.0, wire_map(*map).field()))
                .filter(|set| set.contains(&effect.0))
                .map(size),
            WorldEvent::AbilityEntitySpawned(view) if !view.effects.is_empty() => {
                // What its spawn holds, map by map, in place of what was told of it before.
                told.forget(view.entity.0);
                for effect in &view.effects {
                    let key = (view.entity.0, wire_map(effect.map).field());
                    told.effects.entry(key).or_default().insert(effect.effect.0);
                }
                None
            }
            WorldEvent::MobRemoved { mob: gone, .. }
            | WorldEvent::PlayerDespawned { entity: gone }
            | WorldEvent::AbilityEntityGone { entity: gone, .. } => {
                told.forget(gone.0);
                None
            }
            _ => None,
        }
    }

    /// The encode table's rows of the ability engine's events ([`WorldHost::encode`]),
    /// `looks` and `told_size` as in [`WorldHost::encode`]; the owner alone gets its energy and
    /// cooldowns.
    fn encode_engine(
        &self,
        event: &WorldEvent,
        to: SessionId,
        looks: &Looks,
        told_size: Option<u64>,
    ) -> Option<Vec<(Vec<RawMessage>, Via)>> {
        let own = |entity: EntityId| {
            self.members
                .get(&to)
                .is_some_and(|member| member.entity == entity)
        };
        let world = Via::World(Delivery::Reliable);
        let one = |message: RawMessage| vec![(vec![message], world)];
        let at = |instant| self.world_time_at(to, instant);
        let data = &self.registry.content().data;
        let effects = |holder: EntityId, map, change, size| {
            let change = protocol::EffectMapChange {
                map: wire_map(map),
                changes: vec![change],
                size,
            };
            protocol::effects_update(holder.0, &[change])
                .inspect_err(|error| error!(%error, "an effect's change could not be built"))
                .ok()
        };
        let mut frames = match event {
            WorldEvent::InteractionStarted { player, item } if !own(*player) => {
                // The id's eight bytes as they are.
                one(protocol::begin_interaction(player.0, *item as i64))
            }
            WorldEvent::InteractionEnded { player } if !own(*player) => {
                one(protocol::end_interaction(player.0))
            }
            WorldEvent::DashAimed {
                player,
                item,
                target,
                position,
            } if !own(*player) => one(protocol::dash_aim(player.0, *item, *target, *position)),
            WorldEvent::DashLeapt {
                player,
                item,
                velocity,
            } if !own(*player) => one(protocol::dash_leap(player.0, *item, *velocity)),
            WorldEvent::InteractionStarted { .. }
            | WorldEvent::InteractionEnded { .. }
            | WorldEvent::DashAimed { .. }
            | WorldEvent::DashLeapt { .. } => Vec::new(),
            WorldEvent::InteractionCancelled {
                player, counter, ..
            } => one(protocol::cancel_interaction(player.0, *counter)),
            // A cast's begin and its reset carry the pole's look ([`WorldHost::route`]).
            WorldEvent::FishingState { player, state } if !own(*player) => {
                let look = looks.get(&player.0).filter(|_| matches!(state, 0 | 1));
                let rig = look.and_then(|(_, delta)| delta.rig.clone());
                let hide = look.map(|_| {
                    let member = self.member_of(*player);
                    member.map_or(0, |member| member.weapon_hidden) | self.pole_hides(*player)
                });
                one(protocol::fishing_state_update(player.0, *state, rig, hide))
            }
            WorldEvent::LureSpawned { player, lure } => {
                one(protocol::spawned_lure(player.0, lure.0))
            }
            WorldEvent::FishingCancelled { player } => one(protocol::cancel_fishing(player.0)),
            WorldEvent::FishCaught { player, rarity } if own(*player) => {
                one(protocol::spawned_loot(player.0, *rarity))
            }
            // An explorer's energy in mode 3 is its N-Charge (G2c).
            WorldEvent::EnergySet { player, energy } if own(*player) => one(
                super::geode::ncharge::energy_set(&self.registry, to, player.0, *energy),
            ),
            WorldEvent::NChargeSet { player, ncharge } if own(*player) => {
                one(protocol::set_ncharge_local(player.0, i64::from(*ncharge)))
            }
            WorldEvent::SaveRearmed { player } if own(*player) => {
                one(protocol::death_save_update(player.0, SAVE_REARMED))
            }
            WorldEvent::CooldownStarted { player, started } if own(*player) => {
                let Some(size) = told_size else {
                    return Some(Vec::new());
                };
                let cooldown = &started.cooldown;
                let entry = protocol::CooldownEntry {
                    path: &started.path,
                    duration: cooldown.duration,
                    vfx: &cooldown.vfx,
                    sound: &cooldown.sound,
                    remaining: cooldown.remaining,
                    charges: i64::from(cooldown.charges),
                    max_charges: i64::from(cooldown.maximum),
                    no_reduction: cooldown.no_reduction,
                };
                let change = [protocol::CooldownChange::Started(entry)];
                one(protocol::cooldowns_update(player.0, &change, size))
            }
            WorldEvent::CooldownChanged {
                player,
                path,
                remaining,
                charges,
            } if own(*player) => {
                let Some(size) = told_size else {
                    return Some(Vec::new());
                };
                let change = [protocol::CooldownChange::Remaining {
                    path,
                    remaining: *remaining,
                    charges: charges.map(i64::from),
                }];
                one(protocol::cooldowns_update(player.0, &change, size))
            }
            // The ready VFX and sound, then the entry gone, in one frame.
            WorldEvent::CooldownCompleted { player, completion } if own(*player) => {
                let mut frame = vec![protocol::cooldown_complete(
                    player.0,
                    bytes::Bytes::copy_from_slice(completion.path.as_bytes()),
                    &completion.vfx,
                    &completion.sound,
                )];
                if let Some(size) = told_size {
                    let change = [protocol::CooldownChange::Removed(&completion.path)];
                    frame.push(protocol::cooldowns_update(player.0, &change, size));
                }
                vec![(frame, world)]
            }
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } => one(protocol::on_fuel_changed(entity.0, *kind, *old, *new)),
            WorldEvent::EnergySet { .. }
            | WorldEvent::NChargeSet { .. }
            | WorldEvent::SaveRearmed { .. }
            | WorldEvent::FuelDropped { .. }
            | WorldEvent::CooldownStarted { .. }
            | WorldEvent::CooldownChanged { .. }
            | WorldEvent::CooldownCompleted { .. } => Vec::new(),
            WorldEvent::EffectAdded { holder, map, .. } => {
                let Some(size) = told_size else {
                    return Some(Vec::new());
                };
                let Some(added) = birth_effect(event) else {
                    return Some(Vec::new());
                };
                let add = self.effect_add(to, *holder, &added);
                effects(*holder, *map, protocol::EffectChange::Added(add), size)
                    .map_or_else(Vec::new, one)
            }
            // The patch to everyone, and its `ResetActivationTime` on a player holder to that
            // player alone (INFERRED, libretrv-world's events.rs module docs); without the patch,
            // the RPC alone (OBSERVED).
            WorldEvent::EffectRefreshed {
                holder,
                effect,
                map,
                component,
                source,
                start,
                grown,
                patch,
                ..
            } => {
                if !patch {
                    return Some(one(protocol::effect_refresh_rpc(
                        holder.0, effect.0, *component,
                    )));
                }
                let Some(size) = told_size else {
                    return Some(Vec::new());
                };
                let refresh = protocol::EffectRefresh {
                    id: effect.0,
                    component: *component,
                    source: source.map(|source| source as u64),
                    start: at(*start),
                    grown,
                };
                let Some(patch) = effects(
                    *holder,
                    *map,
                    protocol::EffectChange::Refreshed(refresh),
                    size,
                ) else {
                    return Some(Vec::new());
                };
                let mut frame = vec![patch];
                if own(*holder) || self.session_of_entity(*holder).is_none() {
                    frame.push(protocol::effect_refresh_rpc(holder.0, effect.0, *component));
                }
                vec![(frame, world)]
            }
            WorldEvent::EffectMarked {
                holder,
                effect,
                map,
            } => told_size
                .and_then(|size| {
                    effects(
                        *holder,
                        *map,
                        protocol::EffectChange::Marked(effect.0),
                        size,
                    )
                })
                .map_or_else(Vec::new, one),
            WorldEvent::EffectRemoved {
                holder,
                effect,
                map,
            } => told_size
                .and_then(|size| {
                    effects(
                        *holder,
                        *map,
                        protocol::EffectChange::Removed(effect.0),
                        size,
                    )
                })
                .map_or_else(Vec::new, one),
            // An effect's mods on a player, in the effect form with their source.
            WorldEvent::EffectStatsChanged {
                player,
                source,
                change,
                ..
            } => match protocol::stats_update_sourced(player.0, change, |_| Some(source.0)) {
                Ok(update) => update.map_or_else(Vec::new, one),
                Err(error) => {
                    error!(%error, "an effect's mods could not be built");
                    Vec::new()
                }
            },
            // A mob's sheet: the entries an effect's mods added and removed, the count the
            // event's.
            WorldEvent::MobSheetChanged { mob, change } => {
                let added: Vec<protocol::ModifierEntry<'_>> = change
                    .added
                    .iter()
                    .map(|(key, entry)| sheet_entry(*key, entry))
                    .collect();
                one(protocol::modifiers_update(
                    mob.0,
                    &added,
                    &change.removed,
                    change.size as u64,
                ))
            }
            WorldEvent::NothingDealt { attacker, target } if own(*attacker) => {
                one(protocol::nothing_dealt(attacker.0, target.0))
            }
            WorldEvent::NothingDealt { .. } => Vec::new(),
            WorldEvent::DamageModified { holder, effect } => {
                one(protocol::on_damage_modified(holder.0, effect.0))
            }
            WorldEvent::Healed {
                target,
                healer,
                amount,
                health_after,
            } => {
                let mut frame = vec![protocol::set_health_local(
                    target.0,
                    health_after.round() as i64,
                )];
                if own(*healer) {
                    let text = protocol::CombatText::Heal;
                    let amount = amount.round() as i64;
                    frame.push(protocol::queue_combat_text(
                        healer.0, target.0, amount, text,
                    ));
                }
                vec![(frame, world)]
            }
            WorldEvent::MobAiFlags { mob, flags } => one(protocol::mob_ai_flags(mob.0, *flags)),
            WorldEvent::BulletFired {
                bullet,
                owner,
                team,
                draw,
                prefab,
                origin,
                flies: false,
                ..
            } => one(protocol::predicted_spawn_of(
                bullet.0, owner.0, *team, *draw, prefab, *origin,
            )),
            WorldEvent::BulletFired {
                bullet,
                owner,
                team,
                draw,
                prefab,
                origin,
                velocity,
                gravity,
                yaw,
                pitch,
                life,
                mask,
                start,
                returner,
                unpredicted,
                ..
            } => one(protocol::bullet_spawn_of(&protocol::BulletSpawn {
                bullet: bullet.0,
                owner: owner.0,
                team: *team,
                draw: *draw,
                path: prefab,
                origin: *origin,
                velocity: *velocity,
                gravity: *gravity,
                yaw: *yaw,
                pitch: *pitch,
                world_time: at(*start),
                lifetime: *life,
                mask: *mask,
                returner: *returner,
                unclaimed: *unpredicted && own(*owner),
            })),
            WorldEvent::BulletTurned {
                bullet,
                pierce,
                from,
                to: hit,
            } => one(protocol::bullet_turned(bullet.0, *pierce, from, hit)),
            WorldEvent::AbilityEntitySpawned(view) => self
                .ability_entity_birth(view, to)
                .map_or_else(Vec::new, |frame| vec![(frame, world)]),
            WorldEvent::AbilityEntityGone { entity, position } => {
                one(protocol::object_despawn(entity.0, *position))
            }
            WorldEvent::MinionSpawned(view) => one(self.minion_birth(view, to)),
            WorldEvent::MinionActivated { minion } => one(protocol::object_activation(
                minion.0,
                MobCatalog::minion_activation(),
            )),
            WorldEvent::WalkerActivated { minion, brain } => one(protocol::object_activation(
                minion.0,
                MobCatalog::walker_activation(data, brain),
            )),
            WorldEvent::WalkerState {
                minion,
                brain,
                state,
            } => one(protocol::walker_state(
                minion.0,
                minion_states_wire(brain),
                wire_state(*state, data.tuning().ai.walk_slow),
            )),
            WorldEvent::Scaled {
                entity,
                scale,
                capsule,
                bounds,
            } => one(protocol::scale_update(entity.0, *scale, *capsule, *bounds)),
            WorldEvent::Reshaped {
                entity,
                scale,
                radius,
                height,
                bounds,
            } => {
                let size = protocol::Size {
                    scale: *scale,
                    radius: *radius,
                    height: *height,
                    bounds: *bounds,
                };
                one(protocol::size_update(entity.0, &size))
            }
            WorldEvent::PlayerResized { player, factor } => one(protocol::scale_update(
                player.0,
                data.player_scale() * factor,
                None,
                Some(crate::world::content::PLAYER_BOUNDS.map(|side| side * factor)),
            )),
            WorldEvent::PlayerHeadResized { player, factor } => {
                let view = self.view_of(*player);
                let class = view.as_ref().and_then(|view| self.classes.wire(view.class));
                let head = view.zip(class).map_or(1.0, |(view, class)| {
                    let profile = self.shown_profile(&view, class);
                    self.entry.players().head_scale(&profile)
                });
                one(protocol::head_scale_update(player.0, head * factor))
            }
            WorldEvent::MinionTargeted { minion, target } => one(protocol::minion_target(
                minion.0,
                target.map(|target| target.0),
            )),
            WorldEvent::MinionTurned { minion, yaw } => vec![(
                vec![
                    protocol::rotation_local(minion.0, *yaw),
                    protocol::facing_update(minion.0, *yaw),
                ],
                world,
            )],
            _ => return None,
        };
        // A launcher's shot leads its spawn's frame for the others with its aim.
        if let WorldEvent::BulletFired {
            owner,
            aim: Some((item, aim)),
            ..
        } = event
            && !own(*owner)
            && let Some((frame, _)) = frames.first_mut()
        {
            // The id's eight bytes as they are.
            frame.insert(0, protocol::aim_direction(owner.0, *item as i64, *aim));
        }
        Some(frames)
    }

    /// The birth of the ability entity `view`, as `to` is told it, in one frame
    /// ([`protocol::ability_entity_spawn`]) with its stats and the effects it holds from its birth;
    /// `None`, logged, when it cannot be built.
    fn ability_entity_birth(
        &self,
        view: &AbilityEntityView,
        to: SessionId,
    ) -> Option<Vec<RawMessage>> {
        let listed: Vec<(u64, f32)> = view
            .stats
            .iter()
            .flat_map(|stats| {
                stats.listed.iter().filter_map(|&stat| {
                    let value = *stats.values.get(usize::try_from(stat).ok()?)?;
                    Some((u64::try_from(stat).ok()?, value))
                })
            })
            .collect();
        let whole = view.stats.as_ref().filter(|stats| stats.whole);
        let sheet = whole.map(|stats| stats.sheet());
        let stats = view.stats.as_ref().map(|_| match &sheet {
            Some(sheet) => protocol::InheritedStats::All(sheet),
            None => protocol::InheritedStats::Some(&listed),
        });
        let effects: Vec<(protocol::EffectMap, protocol::EffectAdd<'_>)> = view
            .effects
            .iter()
            .map(|effect| {
                // A grapple's attach goes in f0 (OBSERVED 4 of 4), as `effect_add` tells it.
                let map = match effect.component {
                    GRAPPLE_ATTACH_COMPONENT => protocol::EffectMap::F0,
                    _ => wire_map(effect.map),
                };
                (map, self.effect_add(to, view.entity, effect))
            })
            .collect();
        // Its team where its prefab holds another (OBSERVED: S1's seed, team 1 over its prefab's
        // 0; the icicle and the bloom's explosion, whose prefabs hold 1, have none).
        let prefabs = &self.registry.content().prefabs;
        let prefab = prefabs.get(&view.prefab);
        let held = prefab.and_then(|prefab| prefab.team);
        let capped = prefab.is_some_and(|prefab| prefab.area_cap.is_some());
        let spawn = protocol::AbilityEntitySpawn {
            entity: view.entity.0,
            prefab: &view.prefab,
            position: view.position,
            rotation: view.rotation(),
            world_time: view.flies.then(|| self.world_time_at(to, view.start)),
            velocity: view.velocity,
            model: None,
            caster: view.caster.0,
            team: (view.team != held.unwrap_or(0)).then_some(view.team),
            health: view.health,
            capped_at: capped.then(|| self.world_time_at(to, view.start)),
            parent: view.parent.map(|parent| parent.0),
            stats,
            effects: &effects,
            scale: view.scale,
            mask: view.mask,
            life: view.life,
            trap: view.trap,
            fishing: view.fishing,
            gravity: view.gravity,
        };
        protocol::ability_entity_spawn(&spawn)
            .inspect_err(|error| error!(%error, "an ability entity's birth could not be built"))
            .ok()
    }

    /// The form-A spawn of the attached familiar `ally` ([`familiar_birth`]), dressed by its
    /// owner's skin as a minion is ([`WorldHost::minion_birth`]).
    fn familiar_birth(&self, ally: &AllyView) -> RawMessage {
        let prefabs = &self.registry.content().prefabs;
        let skeleton = prefabs.get(&ally.npc).and_then(|npc| npc.rig.as_ref());
        let parts = skeleton
            .map(|rig| self.dressing(ally.owner, &rig.skeleton))
            .unwrap_or_default();
        let birth = familiar_birth(ally.position, ally.owner.0, &parts);
        protocol::object_spawn(ally.ally.0, &ally.npc, birth, ally.position)
    }

    /// The parts the worn skin of `owner`, a player present, hangs on a creature of `skeleton`;
    /// none for one gone.
    fn dressing(&self, owner: EntityId, skeleton: &str) -> Vec<Part> {
        let dressing = self.view_of(owner).and_then(|owner| {
            let class = self.classes.wire(owner.class)?;
            let profile = self.shown_profile(&owner, class);
            Some(self.entry.players().creature_parts(&profile, skeleton))
        });
        dressing.unwrap_or_default()
    }

    /// The part an armed minion of `owner`, a player present, carries
    /// ([`crate::world::content::PlayerBuilder::summoned_weapon`]).
    fn summoned_weapon(&self, owner: EntityId) -> Option<Part> {
        let owner = self.view_of(owner)?;
        let class = self.classes.wire(owner.class)?;
        let profile = self.shown_profile(&owner, class);
        self.entry.players().summoned_weapon(&profile)
    }

    /// The birth of the minion `view`, as `to` is told it ([`crate::world::content::minion_birth`]).
    fn minion_birth(&self, view: &MinionView, to: SessionId) -> RawMessage {
        let listed: Vec<(u64, f32)> = view
            .stats
            .iter()
            .flat_map(|stats| {
                stats.listed.iter().filter_map(|&stat| {
                    let value = *stats.values.get(usize::try_from(stat).ok()?)?;
                    Some((u64::try_from(stat).ok()?, value))
                })
            })
            .collect();
        // Its owner's skin dresses its skeleton (`MinionBirth::parts`).
        let parts = view
            .skeleton
            .as_deref()
            .map(|skeleton| self.dressing(view.owner, skeleton))
            .unwrap_or_default();
        let weapon = view
            .armed
            .then(|| self.summoned_weapon(view.owner))
            .flatten();
        let items: Vec<(&str, u64)> = view
            .items
            .iter()
            .map(|(id, path)| (path.as_str(), id.0))
            .collect();
        // Its team where its prefab holds another, as an ability entity's (OBSERVED: the decoys
        // 99 of 99 and the phoenix 2 of 2 leave out their prefab's 1).
        let prefab = self.registry.content().prefabs.get(&view.prefab);
        let held = prefab.and_then(|prefab| prefab.team).unwrap_or(0);
        let birth = MinionBirth {
            position: view.position,
            velocity: view.velocity,
            yaw: view.yaw,
            items: &items,
            slots: view.slots as u64,
            home: view.home,
            owner: view.owner.0,
            team: (view.team != held).then_some(view.team),
            parent: view.parent.map(|parent| parent.0),
            stats: &listed,
            brain: &view.brain,
            born: view.start.map(|start| self.world_time_at(to, start)),
            health: view.health,
            parts: &parts,
            weapon: weapon.as_ref(),
            prefab,
            tags: &view.tags,
        };
        protocol::object_spawn(
            view.entity.0,
            &view.prefab,
            minion_birth(&birth),
            view.position,
        )
    }

    /// The activation of `mob`, born fighting or not ([`WorldEvent::MobActivated`]), carrying
    /// `adds`, the adds its birth's batch made on it, each with its map's size as `to` was told it
    /// (`WorldHost::route`): one 0x102 delta, its maps in order, after the 0x26
    /// ([`MobCatalog::activation_with`]); `None`, logged, when the delta cannot be built.
    pub(super) fn activation_with_adds(
        &self,
        to: SessionId,
        mob: EntityId,
        fighting: bool,
        adds: &[(BirthEffect, u64)],
    ) -> Option<RawMessage> {
        let mut maps: Vec<protocol::EffectMapChange<'_>> = Vec::new();
        for (added, size) in adds {
            let map = wire_map(added.map);
            let change = protocol::EffectChange::Added(self.effect_add(to, mob, added));
            match maps.iter_mut().find(|change| change.map == map) {
                Some(changes) => {
                    changes.changes.push(change);
                    changes.size = *size;
                }
                None => maps.push(protocol::EffectMapChange {
                    map,
                    changes: vec![change],
                    size: *size,
                }),
            }
        }
        maps.sort_by_key(|change| change.map.field());
        let delta = protocol::effects_delta(&maps)
            .inspect_err(|error| error!(%error, "a birth's adds could not ride its activation"))
            .ok()?;
        let data = &self.registry.content().data;
        let activation = if self.stands(to, mob) {
            MobCatalog::standing_activation(fighting, Some(&delta))
        } else {
            let wire = self.states_wire(to, mob);
            MobCatalog::activation_on(data, fighting, wire, Some(&delta))
        };
        Some(protocol::object_activation(mob.0, activation))
    }

    /// The 0x102 add of `effect` on `holder` ([`protocol::effects_update`]), its times in `to`'s
    /// world clock; a grapple's attach as the official told it (OBSERVED 4 of 4).
    fn effect_add<'a>(
        &'a self,
        to: SessionId,
        holder: EntityId,
        effect: &'a BirthEffect,
    ) -> protocol::EffectAdd<'a> {
        let at = |instant| self.world_time_at(to, instant);
        let prefabs = &self.registry.content().prefabs;
        let forms = &self.registry.content().forms;
        let found = (effect.component == GRAPPLE_ATTACH_COMPONENT)
            .then(|| prefabs.get(&effect.prefab))
            .flatten();
        if let Some(EffectDetail::GrappleAttach(attach)) =
            found.and_then(|found| Some(&found.effect.as_ref()?.detail))
        {
            return protocol::EffectAdd {
                id: effect.effect.0,
                prefab: GRAPPLE_CARRIER,
                component: effect.component,
                holder: holder.0,
                source: Some(holder.0),
                start: at(effect.start),
                next_tick: None,
                swapped_from: None,
                slot_types: &attach.slot_types,
                transient: false,
                caster: None,
                rode: false,
                look_of: None,
                factor: None,
                shown: None,
            };
        }
        protocol::EffectAdd {
            id: effect.effect.0,
            prefab: &effect.prefab,
            component: effect.component,
            holder: holder.0,
            // The id's eight bytes as they are.
            source: effect.source.map(|source| source as u64),
            start: at(effect.start),
            next_tick: effect.next_tick.map(at),
            swapped_from: (effect.component == SLOT_SWAP_COMPONENT)
                .then(|| self.swapped_from(holder, &effect.prefab))
                .flatten(),
            slot_types: &[],
            transient: effect.transient,
            // Only with a non-zero caster, team or origin (FACT `FUN_1406c20d0`): a worn item's
            // with 0x12A f1 false has none.
            caster: (effect.caster.0 != 0 || effect.team != 0 || effect.from.0 != 0).then_some(
                protocol::Allegiance {
                    caster: effect.caster.0,
                    team: effect.team,
                    origin: effect.from.0,
                },
            ),
            // A conveyance form's no-ride mounts nothing again at its end (`forms`).
            rode: effect.component == NO_RIDE_COMPONENT
                && !forms.is_no_ride(&effect.prefab)
                && self.session_of_entity(holder) == Some(to)
                && self
                    .members
                    .get(&to)
                    .is_some_and(|own| own.riding.is_some()),
            // A conveyance form's polymorph copies its look, and its scale its size (`forms`).
            look_of: (effect.component == POLYMORPH_COMPONENT)
                .then(|| forms.look_of(&effect.prefab))
                .flatten(),
            factor: (effect.component == RESIZE_COMPONENT)
                .then(|| forms.scale_of(&effect.prefab))
                .flatten(),
            // A conveyance form's cooldown shows the row's duration, icon and the mount's name
            // (`forms`).
            shown: forms.showing_cooldown(&effect.prefab).and_then(|row| {
                let content = self.registry.content();
                let base = &prefabs.get(&effect.prefab)?.effect.as_ref()?.base;
                let shown = row.throw.cooldown_shown.as_ref()?;
                Some(protocol::EffectShown {
                    duration: base.duration,
                    icon: shown.icon.as_deref(),
                    name: (content.items.get(&row.mount))
                        .map(|mount| mount.name_key.as_str())
                        .filter(|key| !key.is_empty()),
                })
            }),
        }
    }
}
