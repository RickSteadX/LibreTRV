//! The explorer on the wire (G2a; `libretrv_world::geode::explorer` keeps its state): `SetMode`
//! in a cave, the own entity's explorer parts ([`dress`] and [`dress_items`], for
//! `content/built.rs`), what it goes without ([`WorldHost::stripped`]) and the frames of its
//! events ([`frames`]).

use std::collections::BTreeMap;

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};
use libretrv_world::SessionId;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::geode::explorer::{ExplorerEvent, OwnParts, OwnUpdate, Stripped};
use libretrv_world::inventory::ContainerKind;
use tracing::{debug, error};

use super::Route;
use crate::protocol;
use crate::world::actions::{Answer, Context};
use crate::world::host::{Delivery, Via, WorldHost};
use crate::world::net_event::Param;

/// The character motion, whose f2 2 turns the fall check off (FACT exe.md §2.2).
const MOTION: u64 = 0x22;
/// The part attachments, f1 a map ([`OwnUpdate::detached`]).
const ATTACHMENTS: u64 = 0x50;
/// The suit's module slots (index 430).
const LOADOUT: u64 = 0x35C;
/// The G.A.S. battery's tiers (G2b's).
const TIERS: u64 = 0x37C;
/// The mode SetMode keeps in a cave (explorer.yaml `setmode.mode`).
const DISCOVERY_MODE: i64 = 3;

/// `SetMode (int mode)` in a cave: 3 goes to the player's inbox, whose world answers it
/// (`libretrv_world::geode::explorer::tick`); any other is refused, nothing told, for mode 3 cannot
/// be left there (FACT exe.md §2.1).
pub(in crate::world) fn set_mode(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = context;
    let asked = params.first().and_then(Param::as_i64);
    let inputs = match asked {
        Some(DISCOVERY_MODE) => vec![AbilityInput::Mode(DISCOVERY_MODE)],
        _ => Vec::new(),
    };
    Route::Handled(Answer {
        inputs,
        ..Answer::default()
    })
}

impl WorldHost {
    /// The own entity's explorer parts of `session`'s player, `None` outside a cave.
    pub(in crate::world) fn explorer_parts(&self, session: SessionId) -> Option<OwnParts> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        libretrv_world::geode::explorer::own_parts(instance, session)
    }

    /// What `session`'s explorer goes without in its cave: the slot types its 0x14 f7 locks, whose
    /// bar items it neither begins nor wears, and the worn sources it is stripped of
    /// (`libretrv_world::geode::explorer::stripped`); `None` for a player not exploring.
    pub(in crate::world::host) fn stripped(
        &self,
        session: SessionId,
    ) -> Option<(&'static [i64], &'static [Stripped])> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        libretrv_world::geode::explorer::stripped(instance, session)
    }
}

/// `body`, the own entity's container, with an explorer's items as its entry shows them over their
/// prefabs: in 0x374 the bound modules' 0x82 and 0x382 (G8a, `super::loadout::module_changes`), in
/// 0x3AA the companion's 0x378 f1 its follower (G8b, `super::companion::named`); OBSERVED entry.md
/// §7.2 and companions-eggs §2. Any other container is left as it is.
///
/// # Errors
///
/// [`BuildError`] when a body does not fit the client's class, a bug here.
pub(in crate::world) fn dress_items(parts: &OwnParts, body: &mut Body) -> Result<(), BuildError> {
    let wire = body.wire();
    let mut more: BTreeMap<usize, Vec<(u64, Vec<u8>)>> = BTreeMap::new();
    if wire == protocol::container_wire(ContainerKind::Discovery) {
        for patch in &parts.modules {
            more.insert(patch.slot, super::loadout::module_changes(patch)?);
        }
    } else if wire == protocol::container_wire(ContainerKind::Modules)
        && let Some((slot, npc)) = parts.companion
    {
        more.insert(slot, vec![super::companion::named(npc)?]);
    }
    if more.is_empty() {
        return Ok(());
    }
    let Some(Val::List(slots)) = body.get(0, 0) else {
        return Ok(());
    };
    let mut slots = slots.clone();
    for (at, changes) in more {
        let Some(Val::Obj(slot)) = slots.get_mut(at) else {
            continue;
        };
        match slot.get(0, 0).cloned() {
            Some(Val::Prefab {
                path,
                id,
                mut overrides,
            }) => {
                overrides.extend(changes);
                slot.put(
                    0,
                    0,
                    Val::Prefab {
                        path,
                        id,
                        overrides,
                    },
                );
            }
            // A whole item (one no install prefab holds) is not a module.
            _ => debug!(
                slot = at,
                "an explorer's item is not over its prefab; left as it is"
            ),
        }
    }
    body.set(0, Val::List(slots))?;
    Ok(())
}

/// The body of component `wire` of an explorer's own entity with `parts` on it, its health
/// `health`, taking the class's body of `by_class` it dresses; `None` for a component it leaves to
/// the builder.
///
/// # Errors
///
/// [`BuildError`] when a body does not fit the client's class, a bug here.
pub(in crate::world) fn dress(
    parts: &OwnParts,
    wire: u64,
    by_class: &mut BTreeMap<u64, Body>,
    health: f64,
) -> Result<Option<Body>, BuildError> {
    let mut body = match wire {
        wires::CLASS | wires::EQUIPMENT => match by_class.remove(&wire) {
            Some(body) => body,
            None => return Ok(None),
        },
        wires::HEALTH | MOTION | wires::CONVEYANCE | LOADOUT | TIERS => Body::new(wire)?,
        _ => return Ok(None),
    };
    match wire {
        wires::HEALTH => {
            body.set(5, Val::F32(parts.energy))?
                .set(12, Val::Int(parts.death_save_off))?
                .set(21, Val::F32(parts.ncharge))?
                .set(22, Val::F64(health))?;
        }
        MOTION => {
            body.set(2, Val::Int(parts.fall_check))?;
        }
        wires::CONVEYANCE => {
            body.set(6, ints(&parts.conveyance))?;
        }
        wires::CLASS => {
            let locked = parts
                .locked_slots
                .iter()
                .filter_map(|&slot| u64::try_from(slot).ok());
            let locked = locked.map(|slot| (slot, Val::Obj(Obj::new().with(0, Val::Int(1)))));
            body.set(7, Val::Map(locked.collect()))?;
        }
        wires::EQUIPMENT => {
            if let Some(Val::List(slots)) = body.get(0, 0) {
                let mut slots = slots.clone();
                for &(slot_type, global) in &parts.bindings {
                    if let Some(slot) = slots.get_mut(slot_type) {
                        *slot = Val::Int(global);
                    }
                }
                body.set(0, Val::List(slots))?;
            }
        }
        LOADOUT => {
            let (on, f4, slots) = parts.loadout;
            body.set(0, Val::Bool(on))?
                .set(4, Val::Bool(f4))?
                .set(5, Val::Int(slots))?;
        }
        _ => {
            body.set(0, Val::Int(parts.tier[0]))?
                .set(1, Val::Int(parts.tier[1]))?;
        }
    }
    Ok(Some(body))
}

/// The frames of `event`: the net events to every player present, an own update to its player.
pub(in crate::world::host) fn frames(event: &ExplorerEvent) -> Vec<(Vec<RawMessage>, Via)> {
    let messages = match event {
        ExplorerEvent::Health { player, health } => {
            vec![protocol::set_health_local(player.0, *health)]
        }
        // DamageReceived (0, 0, the player or 0 for the drain's, kind), the drain's
        // SetHitInvincibility, CancelFishing (OBSERVED gap-1-3 §2, §5).
        ExplorerEvent::Hit {
            player,
            kind,
            drained,
        } => {
            let hit = protocol::effect_damage_received(player.0, 0, !drained, *kind);
            let invincible = drained.then(|| protocol::set_hit_invincibility(player.0));
            let fishing = protocol::cancel_fishing(player.0);
            [Some(hit), invincible, Some(fishing)]
                .into_iter()
                .flatten()
                .collect()
        }
        ExplorerEvent::Own { player, update } => match own_update(player.0, update) {
            Ok(message) => vec![message],
            Err(error) => {
                // The parts' types rule this out; a bug.
                error!(%error, "an explorer's own update could not be built");
                Vec::new()
            }
        },
    };
    vec![(messages, Via::World(Delivery::Reliable))]
}

/// `update` of `player`'s own entity, its parts in their wire order.
fn own_update(player: u64, update: &OwnUpdate) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    if update.death_save_off.is_some() || update.ncharge.is_some() || update.gas.is_some() {
        let mut health = Body::new(wires::HEALTH)?;
        if let Some(f12) = update.death_save_off {
            health.set(12, Val::Int(f12))?;
        }
        if let Some(ncharge) = update.ncharge {
            health.set(21, Val::F32(ncharge))?;
        }
        if let Some(gas) = update.gas {
            health.set(22, Val::F64(gas))?;
        }
        run.push(&health);
    }
    if !update.detached.is_empty() {
        let mut attachments = Delta::new(ATTACHMENTS)?;
        for &key in &update.detached {
            attachments.remove_entry(1, key)?;
        }
        run.push_delta(&attachments);
    }
    let mut components = vec![run.bytes()];
    if let Some(hide) = update.hide {
        components.push(protocol::hide_mask_component(hide));
    }
    let mut run = UpdateBuilder::new();
    if let Some(mode) = update.mode {
        let mut quick_slots = Body::new(wires::QUICK_SLOT)?;
        quick_slots.set(1, Val::Int(mode))?;
        run.push(&quick_slots);
    }
    if let Some(collision) = update.collision {
        let mut rigid = Body::new(wires::RIGID_BODY)?;
        rigid.set(11, Val::Int(collision))?;
        run.push(&rigid);
    }
    if let Some(tier) = update.tier {
        run.push(&super::drain::tiers(tier)?);
    }
    components.push(run.bytes());
    Ok(protocol::entity_update(player, &components))
}

fn ints(values: &[i64]) -> Val {
    Val::List(values.iter().map(|&v| Val::Int(v)).collect())
}
