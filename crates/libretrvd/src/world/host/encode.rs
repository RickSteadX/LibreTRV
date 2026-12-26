//! The encode table of the world host: the frames that send a player each libretrv-world event, and
//! what the other players see of a player and of its class switches.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    Category, EffectDetail, FamiliarForm, FuelDef, GRAPPLE_ATTACH_COMPONENT,
    INTERACTION_REQUIREMENT_COMPONENT, NO_RIDE_COMPONENT, POLYMORPH_COMPONENT, RESIZE_COMPONENT,
    SLOT_SWAP_COMPONENT, slot_type,
};
use libretrv_entity::{Body, UpdateBuilder, Val};
use libretrv_world::ability_entities::{AbilityEntityView, BirthEffect, MinionView};
use libretrv_world::allies::AllyView;
use libretrv_world::delves::types::SpawnForm;
use libretrv_world::mobs::sheet::MobModifier;
use libretrv_world::stats::Source;
use libretrv_world::tower::{Portal, TowerData};
use libretrv_world::{
    BlockChange, EntityId, HitForm, MobView, ObjectView, PlayerView, PlotView, Progress, SessionId,
    WorldContent, WorldEvent,
};
use tracing::{debug, error, warn};

use super::mapdata::{PlantForm, column_message};
use super::outbox::SharedFrame;
use super::{ById, Delivery, Member, WorldHost};

/// The world service component of the world health bar's list, `worldhealthservice`'s.
const WORLD_HEALTH: u64 = 0x2CE;

/// The 0x02 f11 of a death save forgotten: no save for long (`FUN_1408c1be0`, the respawn's
/// value too).
const SAVE_REARMED: f64 = -10.0;

/// The prefab that a grapple attach's 0x27E is sent over.
const GRAPPLE_CARRIER: &str = "abilities/npc/affixes/affix";

/// What each player's equip changed of its look, by its entity id: the overrides of its styled
/// class inventory pieces and its look's deltas (`WorldHost::look_change`), worked out once before
/// the equip's events are encoded for their recipients.
pub(super) type Looks =
    std::collections::BTreeMap<u64, (protocol::SlotOverrides, protocol::LookDelta)>;
use crate::net::lock;
use crate::protocol::{self, PlotInfo};
use crate::world::content::{
    HUB_TAG, Look, MOB_SLOTS, MinionBirth, MobCatalog, OwnIds, POLE_HIDES_WEAPON, Part,
    PlayerProfile, Standing, dressed_pieces, familiar_birth, minion_birth, minion_states_wire,
    no_requirements, placed_npc_behaviour,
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

/// An event encoded for a player, for the next of its world ([`WorldHost::encode_shared`]).
pub(super) struct Encoded {
    event: WorldEvent,
    /// The player's world, and the size its client was told.
    of: (Option<libretrv_store::WorldId>, Option<u64>),
    frames: Vec<(Arc<SharedFrame>, Via)>,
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
/// ability is a melee hit, a shot or a mob's swing the other kind.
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

/// Returns whether a hit in `form` opens its target's hit window, with `SetHitInvincibility` right
/// after its `DamageReceived`: an effect's hit whose rec+0x38 is 0. Its place in the frame is a
/// guess.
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
/// `PlayDyingEffects`, then its updates; the attacker's own client gets the numbers between.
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

/// Builds the frame of a player's hit on a dungeon chest ([`WorldEvent::PropHit`]) as the official
/// server sends it. Every player gets `SetHealthLocal` and `DamageReceived` on the chest, and at 0
/// `PlayDyingEffects` towards the attacker. The attacker's own client gets its number 1, with
/// `text`, and `OnDamageDealt`, which tell the client its hit counted. Its own melee shows its
/// tick by itself (`FUN_14076e410`).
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

/// Builds the frame of a hit on the player `victim` ([`WorldEvent::PlayerHurt`];
/// [`WorldHost::encode`]). `SetHealthLocal`, `DamageReceived` and `CancelFishing` go to every
/// player who sees the victim. The rest goes as the `PlayerHurt` rows of the encode table say.
/// Those rows match the official server for a mob's hit, a death save and a push.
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

/// The components of the official update of a class switch, in its order. To the switcher and to
/// the others alike: the ability bar 0x194, the class inventory 0x1C0, the animation player 0x52
/// and the model rig 0x50. Also the equipment 0x84 and the class progression 0x14. Then, to the
/// switcher: the head 0xDC, the effects 0x102, the costume 0x1AC, the attachments 0x178, the
/// costume's effects 0x1CA, the fuel 0x1CC and the stats 0x0E. Seen aw, 1 switch on 103-473. A
/// subclass change's answer held 0x194, 0x84, 0x14, 0x102 and 0x0E in this order.
const CLASS_CHANGE_ORDER: [u64; 14] = [
    0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0x1b6, 0xdc, 0x102, 0x1ac, 0x178, 0x1ca, 0x1cc, 0x0e,
];

/// `components` in the order of [`CLASS_CHANGE_ORDER`], those it does not name after them in the
/// order they came: in the official update they follow the leading ones, in an order nobody
/// recorded.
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

/// Builds the form-A spawn of the placed object `object` ([`protocol::placed_object_spawn`]) with
/// the entity id libretrv-world gave it when it first showed it ([`ObjectView::entity`]).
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
    // A stand-in of the archive's hub, as `HubEntry::with_requirements_open` has the entry's.
    let stand_ins = &libretrv_world::golden_thread::ThreadData::builtin().stand_ins;
    if (stand_ins.iter()).any(|row| row.npc.eq_ignore_ascii_case(path)) {
        let mut run = UpdateBuilder::new();
        run.push_raw(INTERACTION_REQUIREMENT_COMPONENT, no_requirements());
        more.extend(run.bytes());
    }
    Some(protocol::placed_object_spawn_with(
        entity.0, path, cell, turns, &more,
    ))
}

/// The town portal component 0xAA's wire (registry 85).
const PORTAL_COMPONENT: u64 = 0xaa;

/// Builds the form-A spawn of an Origin Portal Potion's portal (`libretrv_world::town_portal`), the
/// way out or the way back. It holds its prefab at `position` (a cell's floor centre), only the
/// position in its transform. 0xAA holds s1.2 its owner `owner` and s1.3 the owner's `name`. This
/// matches the official ways out and a stranger's view of a way back. The owner-only s1.0 of a way
/// back is left out.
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

    /// [`WorldHost::encode`] of the next of the events a route sends. The players of a world are told
    /// of a mob's move, an effect's change or a block's one after the other, the same to each but an
    /// effect's holder, so it is made for the first of them and kept in `last` for the others. `None` for an
    /// event that is each player's own.
    pub(super) fn encode_shared<'l>(
        &self,
        event: &WorldEvent,
        to: SessionId,
        looks: &Looks,
        told_size: Option<u64>,
        last: &'l mut Option<Encoded>,
    ) -> Option<&'l [(Arc<SharedFrame>, Via)]> {
        let holder = match event {
            WorldEvent::EffectAdded { holder, .. }
            | WorldEvent::EffectRefreshed { holder, .. }
            | WorldEvent::EffectMarked { holder, .. }
            | WorldEvent::EffectRemoved { holder, .. }
            | WorldEvent::EffectStatsChanged { player: holder, .. } => Some(*holder),
            WorldEvent::MobMoved { .. }
            | WorldEvent::MobSteered { .. }
            | WorldEvent::MobPosition { .. }
            | WorldEvent::MobVelocity { .. }
            | WorldEvent::MobPushed { .. }
            | WorldEvent::MobTurned { .. }
            | WorldEvent::MobRemoved { .. }
            | WorldEvent::BulletStopped { .. }
            | WorldEvent::AbilityEntityGone { .. }
            | WorldEvent::BlockDamaged { .. }
            | WorldEvent::BlockRegrown { .. }
            | WorldEvent::LiquidChanged { .. }
            | WorldEvent::LootSpawned(_)
            | WorldEvent::LootCollected(_)
            | WorldEvent::LootGone { .. } => None,
            // A plant's stage goes only to those who hold its column ([`WorldHost::cell_changes`]).
            WorldEvent::BlocksChanged(changes) => {
                let world = self.registry.world_of(to)?;
                let instance = self.registry.instance(world)?;
                let planted = |change: &BlockChange| instance.plant_state(change.pos).is_some();
                if changes.iter().any(planted) {
                    return None;
                }
                None
            }
            _ => return None,
        };
        if self.members.get(&to).map(|member| member.entity) == holder {
            return None;
        }
        // Its times are in the world's clock, its size of what `to` was told.
        let of = (self.registry.world_of(to), told_size);
        let same = |last: &Encoded| last.of == of && last.event == *event;
        if !last.as_ref().is_some_and(same) {
            let frames = self.encode(event, to, looks, told_size).into_iter();
            *last = Some(Encoded {
                event: event.clone(),
                of,
                frames: (frames.map(|(frame, via)| (SharedFrame::new(frame), via))).collect(),
            });
        }
        last.as_ref().map(|last| &last.frames[..])
    }

    /// The encode table: the frames that send the player of `to` the event `event`, in order, each
    /// with the connection it takes and how it is delivered; none for an event without a wire form.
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
            // `to` came into range of the player `entity`: where it is and where it faces. The
            // mover's own update is its tick's ([`WorldHost::tick`]).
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
                        // A store's catalogs stay pre-reset until its reset has been sent
                        // (`merchants`, whose `store_shown` adds what follows a store's spawn).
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
            // showed it the club's slots whatever its rank (4 deltas to a player who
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
                // there when it placed the object (the host's module docs). A block under it, a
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
            // The map columns libretrv-world has due, each in its own frame, which the client must
            // not miss (see the `mapdata` module docs).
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
            // The count is the size of the sheet as the event carries it, with its effects' entries
            // counted (libretrv_world::mobs::sheet), never the size of the sheet as it is now.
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
                // armed minion's weapon part would count too, if an armed prefab were breakable).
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
            WorldEvent::TombstoneShown {
                victim,
                killer,
                tombstone: stone,
            } => {
                let sign = self.delve_epitaph(to, *victim, *killer);
                let (id, at) = (stone.entity.0, stone.position);
                one(
                    protocol::tombstone_spawn(id, victim.0, at, stone.yaw, sign),
                    world,
                )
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
            // A cube of loot appears thrown up and flies to its owner, all in one frame. Its
            // removal follows its flight, and the owner's notice comes a second after its first
            // item.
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
            // An ally comes from its NPC prefab beside its player, moves at its own pace the way
            // mobs move, and leaves from where it is; an attached familiar comes only in its own
            // form.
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
            // The face's element also holds a helmet's hide, which the look keeps, and the weapon's
            // element holds the hides the player's own client set.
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
                // The ring's own name, its look's.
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
                match protocol::stored_item_update(player.0, preview.as_deref(), items) {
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

    /// Returns whether the mob `mob` in `to`'s world has a stationary brain, a `turret` or an
    /// `immobile` ([`libretrv_world::MobView::stance`]): its activation and its states carry no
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
        // A delve mob uses its own prefab.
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

    /// Builds the form-A `WORLD_SPAWN_ENTITY` of the delve mob `view` over its prefab, `view.kind`
    /// ([`crate::world::content::delve_birth`]); `None`, logged, for a prefab the content lacks or
    /// when no birth fits.
    fn delve_mob_birth(&self, view: &MobView) -> Option<RawMessage> {
        let content = self.registry.content();
        let Some(prefab) = content.prefabs.get(&view.kind) else {
            warn!(prefab = %view.kind, "a delve mob of a prefab the content lacks; nobody is shown it");
            return None;
        };
        match crate::world::content::delve_birth(&content.data, prefab, view) {
            // The whole-prefab full form where the capture shows it (path mobs), else the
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
    /// was cleared; `None` without that service.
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
    /// [`WorldHost::dungeon_marks`] form. That the client takes it on a service entity is a
    /// guess. The exe's authority writes the list (`FUN_1407c99a0`). `None` without that service.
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

    /// Returns the body of the fishing service in `session`'s entry, with f0 the nibble chance of
    /// its world ([`WorldEvent::NibbleRose`]): the service's id, 0x7F4 and the body, for the
    /// entry's `service_bodies`; `None` without that service or world.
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

    /// The ids the player's own entity of `entity`'s player got: its entity id and those of what it
    /// embeds.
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

    /// Builds the player `view` as the others see it, in the class `class` (a wire number). It
    /// holds the name they are shown ([`Join::shown_name`]), its position and facing, health,
    /// progress, choices, what it holds and its stats sheet ([`Registry::stats`]; seen, S1). It is
    /// without its slots and without what it does not own (`collections`). Also the pole in its
    /// hand while it fishes, and what it rides ([`protocol::MountState`]).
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

    /// Returns the pools of `session`'s player as the player's own entity and the others' spawn of
    /// the player show them, with their times in the world's clock.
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
        let mut profile = self.shown_profile(view, class);
        let at = Standing {
            position: std::mem::take(&mut profile.position),
            facing: std::mem::take(&mut profile.facing),
            health: profile.health.take(),
        };
        let (ids, social_id) = (self.own_ids(view.entity), view.account.0);
        let mut seen = (self.member_of(view.entity)).map(|member| lock(&member.seen));
        let same = |look: &&Arc<super::SeenLook>| {
            look.profile == profile && look.ids == ids && look.social_id == social_id
        };
        let kept = seen.as_ref().and_then(|seen| seen.as_ref().filter(same));
        let look = kept.cloned().unwrap_or_else(|| {
            Arc::new(super::SeenLook {
                entry: Arc::clone(&self.entry),
                profile,
                ids,
                social_id,
                parts: OnceLock::new(),
            })
        });
        if let Some(seen) = &mut seen {
            **seen = Some(Arc::clone(&look));
        }
        Some(super::Arrival {
            entity: view.entity.0,
            look,
            at,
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

/// What a player's client was sent of the maps whose deltas carry their size. That's the
/// player's own 0x112 cooldowns and each holder's 0x102 maps, so that a delta's count is the
/// size that client holds. Also each mob's locomotion state (0x58), which a move sends only when
/// it changed. The official server sends it at starts and stops alone.
#[derive(Debug, Default)]
pub(super) struct Told {
    cooldowns: BTreeSet<String>,
    /// Each holder's effects, each with its map's field. In a crowd it holds every player's, asked at
    /// each of their effects' changes, so a holder's lie together.
    effects: ById<u64, Vec<(u64, u64)>>,
    locomotion: ById<u64, i64>,
}

impl Told {
    /// Forgets the holder `holder`: nothing more is sent about its effects or its locomotion.
    fn forget(&mut self, holder: u64) {
        self.effects.remove(&holder);
        self.locomotion.remove(&holder);
    }

    /// The size of `holder`'s map `field`, when it holds `effect`.
    fn size_with(&self, holder: u64, field: u64, effect: u64) -> Option<u64> {
        let held = self.effects.get(&holder)?;
        held.contains(&(field, effect)).then(|| size(held, field))
    }

    /// Puts `effect` in `holder`'s map `field`; its size then.
    fn put(&mut self, holder: u64, field: u64, effect: u64) -> u64 {
        let held = self.effects.entry(holder).or_default();
        if !held.contains(&(field, effect)) {
            held.push((field, effect));
        }
        size(held, field)
    }

    /// Takes `effect` out of `holder`'s map `field`; its size then, `None` when it held none.
    fn take(&mut self, holder: u64, field: u64, effect: u64) -> Option<u64> {
        let held = self.effects.get_mut(&holder)?;
        let at = held.iter().position(|of| *of == (field, effect))?;
        held.swap_remove(at);
        Some(size(held, field))
    }
}

/// How many of `held` are of the map `field` ([`Told::effects`]).
fn size(held: &[(u64, u64)], field: u64) -> u64 {
    held.iter().filter(|(of, _)| *of == field).count() as u64
}

/// A mob's move `(yaw, look, velocity)` as the frame of [`protocol::mob_motion`]: its facing, its
/// velocity, its locomotion state when `changed`, and its transform from `position` when it goes.
/// A start or a steer of [`WorldEvent::MobSteered`] leaves it to the transform's timer.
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
    /// Notes what `event` sends `to`'s client about a counted map ([`Told`]) and returns the map's
    /// size after it; `None` for any other event and for a map `to` was never sent.
    pub(super) fn note_told(&mut self, to: SessionId, event: &WorldEvent) -> Option<u64> {
        let told = &mut self.members.get_mut(&to)?.told;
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
            } => Some(told.put(holder.0, wire_map(*map).field(), effect.0)),
            WorldEvent::EffectRefreshed {
                holder,
                effect,
                map,
                ..
            } => told.size_with(holder.0, wire_map(*map).field(), effect.0),
            WorldEvent::EffectRemoved {
                holder,
                effect,
                map,
            } => told.take(holder.0, wire_map(*map).field(), effect.0),
            WorldEvent::EffectMarked {
                holder,
                effect,
                map,
            } => told.size_with(holder.0, wire_map(*map).field(), effect.0),
            WorldEvent::AbilityEntitySpawned(view) if !view.effects.is_empty() => {
                // What its spawn holds, map by map, replacing what was sent of it before.
                told.forget(view.entity.0);
                for effect in &view.effects {
                    let field = wire_map(effect.map).field();
                    told.put(view.entity.0, field, effect.effect.0);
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
            // An explorer's energy in mode 3 is its N-Charge.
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
            // player alone; without the patch,
            // the RPC alone.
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
                returner: returner.as_deref().copied(),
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

    /// Builds the birth of the ability entity `view` as `to` receives it, in one frame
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
                // A grapple's attach goes in f0, as `effect_add` tells it.
                let map = match effect.component {
                    GRAPPLE_ATTACH_COMPONENT => protocol::EffectMap::F0,
                    _ => wire_map(effect.map),
                };
                (map, self.effect_add(to, view.entity, effect))
            })
            .collect();
        // Its team where its prefab holds another (S1's seed, team 1 over its prefab's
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

    /// Builds the birth of the minion `view` as `to` receives it
    /// ([`crate::world::content::minion_birth`]).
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
        // Its team where its prefab holds another, as an ability entity's. The decoys
        // and the phoenix leave out their prefab's 1.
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

    /// Builds the activation of `mob`, born fighting or not ([`WorldEvent::MobActivated`]). It
    /// carries `adds`, the adds that its birth's batch made on it, each with the size of its map as
    /// `to` was sent it (`WorldHost::route`). That is one 0x102 delta, its maps in order, after the
    /// 0x26 ([`MobCatalog::activation_with`]). `None`, logged, when the delta cannot be built.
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

    /// Builds the 0x102 add of `effect` on `holder` ([`protocol::effects_update`]), with its times
    /// in the clock of `to`'s world; a grapple's attach as the official server sends it.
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
            // Only with a non-zero caster, team or origin (`FUN_1406c20d0`): a worn item's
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
            // A conveyance form's cooldown shows the row's duration and icon and the mount's name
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
