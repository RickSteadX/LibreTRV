//! Cornerstones on the wire (`trove_world::cornerstone`, the builders of `crate::protocol`'s
//! `cornerstones` module): a player's claim of a plot and what each player is told of it.
//!
//! A claim is the client's `BeginOrQueueInteraction` on the plot ([`WorldHost::world_interaction`],
//! OBSERVED, every claim of the goldens). One from beyond [`build::BUILD_REACH`] of the plot
//! (ours), or one trove-world refuses, gets no answer at all (OBSERVED: a refused claim got none,
//! not even a cancel). The plot's events and updates go to the players who hold its lot's column,
//! and the owner's 0x96 to every player in the world (OBSERVED: the claims of the goldens reached
//! a watcher who held the plot, other players' 0x96 every player).
//!
//! The cornerstone window's slot events ([`WorldHost::slot_event`]) change what the store keeps of
//! the player's slots, and trove-world the cornerstone standing in its world: a choice of slot
//! claims its plot again with that slot's content, a slot cleared while it stands claims it again
//! empty, and the damage setting goes to its plot's 0x92 f9. The player's own 0x96 answers each
//! (INFERRED, no golden holds one).

use std::time::Instant;

use tracing::{debug, error, warn};
use trove_codec::RawMessage;
use trove_store::{AccountId, SLOT_NAME_MAX, Store, WorldKind};
use trove_world::{
    BlockPos, CornerstoneSettings, EntityId, PlotSpec, PlotState, PlotView, SLOTS, SessionId,
    WorldEvent,
};

use super::encode::Via;
use super::{Delivery, WorldHost};
use crate::protocol::{self, HeldCornerstones, PlotInfo, SlotAnswer};
use crate::world::build;
use crate::world::net_event::SlotEvent;

/// `plot` as an event leaves it: in `state`, the cornerstone of `owner` on it.
fn info<'a>(plot: &PlotView, state: PlotState, owner: Option<&'a (u64, String)>) -> PlotInfo<'a> {
    PlotInfo {
        id: plot.id.0,
        spec: plot.spec,
        state,
        owner: owner.map(|(entity, name)| (*entity, name.as_str())),
        damageable: plot.damageable,
    }
}

impl WorldHost {
    /// `session`'s player's claim of the plot shown as `subject`, when `subject` is one of its
    /// world's plots: within reach, trove-world claims it ([`WorldHost::claim_plot`]); a refusal
    /// is logged and answered with nothing. `false` when `subject` is no plot.
    pub(super) fn claim_on_wire(
        &mut self,
        store: &mut Store,
        session: SessionId,
        subject: i64,
    ) -> bool {
        let Some(instance) = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world))
        else {
            return false;
        };
        let Some(plot) = instance
            .plots()
            .find(|plot| i64::try_from(plot.id.0) == Ok(subject))
        else {
            return false;
        };
        let at = instance
            .player(session)
            .map(|view| [view.position.x, view.position.y, view.position.z]);
        let stand = plot.spec.stand().map(|v| v.floor() as i32);
        if !at.is_some_and(|at| build::within_reach(at, stand)) {
            debug!(session = %session, plot = %plot.id, "a claim from beyond reach, not answered");
            return true;
        }
        if let Err(error) = self.claim_plot(store, session, plot.id) {
            debug!(session = %session, plot = %plot.id, %error, "a claim refused, not answered");
        }
        true
    }

    /// `session`'s player's slot event `event` at `now` (module docs): what trove-world sends
    /// goes out, then the 0x96 answer. A slot out of range, a name the store cannot keep and a
    /// failure are logged; a refused choice of slot or damage setting is answered with the
    /// setting kept, since the client changed its own.
    pub(crate) fn slot_event(
        &mut self,
        store: &mut Store,
        session: SessionId,
        event: SlotEvent,
        now: Instant,
    ) {
        let Some((account, entity)) = self
            .members
            .get(&session)
            .map(|member| (member.account, member.entity.0))
        else {
            return;
        };
        let in_range = |slot: i64| u8::try_from(slot).ok().filter(|&s| usize::from(s) < SLOTS);
        let settings = CornerstoneSettings::load(store, account).unwrap_or_else(|error| {
            warn!(%account, %error, "the cornerstone settings could not be read");
            CornerstoneSettings::default()
        });
        let mut change = |store: &mut Store, wanted: CornerstoneSettings| {
            let changed = self
                .registry
                .set_cornerstone_settings(store, session, wanted, now);
            match changed {
                // Another slot's pick-up and claim: their upkeep entities go joined.
                Ok(events) => {
                    self.route_joined(events);
                    wanted
                }
                Err(error) => {
                    debug!(%session, %error, "a cornerstone setting refused");
                    settings
                }
            }
        };
        let answer = match &event {
            SlotEvent::Rename(slot, name) => {
                let name = Some(name.as_str()).filter(|name| !name.is_empty());
                let Some(slot) = in_range(*slot)
                    .filter(|_| name.is_none_or(|name| name.chars().count() <= SLOT_NAME_MAX))
                else {
                    debug!(%session, "a slot's name refused");
                    return;
                };
                if let Err(error) = store.cornerstones().set_name(account, slot, name) {
                    warn!(%account, %error, "a slot's name could not be stored");
                    return;
                }
                SlotAnswer::Named(slot, name)
            }
            SlotEvent::Select(slot) => {
                let slot = in_range(*slot).unwrap_or(settings.slot);
                SlotAnswer::Selected(change(store, CornerstoneSettings { slot, ..settings }).slot)
            }
            &SlotEvent::Damageable(damageable) => {
                let wanted = CornerstoneSettings {
                    damageable,
                    ..settings
                };
                SlotAnswer::Damageable(change(store, wanted).damageable)
            }
            SlotEvent::Clear(slot) => {
                let Some(slot) = in_range(*slot) else {
                    debug!(%session, "a clear of no slot refused");
                    return;
                };
                match self
                    .registry
                    .clear_cornerstone_slot(store, session, slot, now)
                {
                    Ok(events) => self.route_joined(events),
                    Err(error) => {
                        warn!(%session, %error, "a cornerstone slot could not be cleared");
                        return;
                    }
                };
                SlotAnswer::Named(slot, None)
            }
        };
        let update = protocol::slot_answer(entity, answer);
        self.deliver_frame(session, vec![update], Delivery::Reliable);
    }

    /// The entity and the name the others know the player of `account` by, while it is in a
    /// world.
    pub(super) fn shown_owner(&self, account: AccountId) -> Option<(u64, String)> {
        let session = self.session_of_account(account)?;
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let name = self
            .members
            .get(&session)
            .and_then(|member| member.shown_name.clone())
            .or(view.name);
        Some((view.entity.0, name.unwrap_or_default()))
    }

    /// The plots the cornerstones of `account`'s player stand on in its world, by entity id, and
    /// whether each is damageable.
    pub(super) fn placed_plots(&self, account: AccountId) -> Vec<(u64, PlotSpec, bool)> {
        let instance = self
            .session_of_account(account)
            .and_then(|session| self.registry.world_of(session))
            .and_then(|world| self.registry.instance(world));
        instance.map_or_else(Vec::new, |instance| {
            instance
                .plots()
                .filter(|plot| plot.owner == Some(account))
                .map(|plot| (plot.id.0, plot.spec, plot.damageable))
                .collect()
        })
    }

    /// `account`'s cornerstones as its own entity shows them: those standing in its world, and
    /// its slots' names and settings from the store (the defaults, logged, where it fails).
    pub(super) fn held_cornerstones(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> HeldCornerstones {
        let settings = CornerstoneSettings::load(store, account).unwrap_or_else(|error| {
            warn!(%account, %error, "the cornerstone settings could not be read");
            CornerstoneSettings::default()
        });
        let names = store.cornerstones().names(account).unwrap_or_else(|error| {
            warn!(%account, %error, "the cornerstone slots' names could not be read");
            Default::default()
        });
        HeldCornerstones {
            placed: self.placed_plots(account),
            names,
            settings,
        }
    }

    /// The sign the entry's plot on the lot of `spec` shows ([`crate::HubEntry::plots`]) to the
    /// player of `to` in a hub. None in an adventure world, whose plots show the prefab's own
    /// (ours: the official spawns there carry one too, 154 of 154 in the goldens' seven adventure
    /// worlds, but its path stays masked in them).
    pub(super) fn plot_sign(&self, to: SessionId, spec: &PlotSpec) -> Option<&str> {
        let world = self.registry.world_of(to)?;
        if self.registry.instance(world)?.kind() != WorldKind::Hub {
            return None;
        }
        self.entry
            .plots()
            .iter()
            .find(|captured| captured.spec.origin == spec.origin)
            .and_then(|captured| captured.sign.as_deref())
    }

    /// The frames that tell the player of `to` of the cornerstone event `event`
    /// ([`WorldHost::encode`], its rows on cornerstones): a claim's effects and the plot's updates
    /// to a player who holds the plot's column, the owner's 0x96 to every player; the ready's and
    /// the lights' to those trove-world sends them to, the holders.
    pub(super) fn cornerstone_frames(
        &self,
        event: &WorldEvent,
        to: SessionId,
    ) -> Vec<(Vec<RawMessage>, Via)> {
        let world = Via::World(Delivery::Reliable);
        let Some(instance) = self
            .registry
            .world_of(to)
            .and_then(|world| self.registry.instance(world))
        else {
            return Vec::new();
        };
        let plot_of = |id: EntityId| instance.plots().find(|plot| plot.id == id);
        let holds = |plot: &PlotView| {
            let [x, z] = plot.spec.origin;
            instance.has_column(to, BlockPos::new(x, plot.spec.floor, z))
        };
        let mut frame = Vec::new();
        match *event {
            WorldEvent::CornerstonePlaced {
                plot,
                owner,
                moved_from,
            } => {
                let (Some(plot), Some(shown)) = (plot_of(plot), self.shown_owner(owner)) else {
                    error!(%plot, "a claim of a plot or by a player troved does not show");
                    return Vec::new();
                };
                let (placed, holder) =
                    (info(&plot, PlotState::Building, Some(&shown)), holds(&plot));
                if holder {
                    frame.extend(protocol::claim_effects(plot.id.0));
                }
                let gone = moved_from.map(|plot| plot.0);
                frame.push(protocol::owner_update(shown.0, Some(&placed), gone));
                if holder {
                    frame.push(protocol::plot_update(
                        &placed,
                        self.plot_sign(to, &plot.spec),
                    ));
                }
            }
            WorldEvent::CornerstoneReady { plot } => {
                let Some(plot) = plot_of(plot) else {
                    return Vec::new();
                };
                frame.extend(protocol::ready_lights(plot.id.0));
                let ready = info(&plot, PlotState::Ready, None);
                frame.push(protocol::plot_update(
                    &ready,
                    self.plot_sign(to, &plot.spec),
                ));
            }
            WorldEvent::CornerstoneLit { plot, chunk } => {
                frame.push(protocol::chunk_lit(plot.0, chunk));
            }
            WorldEvent::CornerstoneDamage {
                plot,
                owner,
                damageable,
            } => {
                if let Some((entity, _)) = self.shown_owner(owner) {
                    frame.push(protocol::owner_damage(entity, plot.0, damageable));
                }
                if plot_of(plot).is_some_and(|plot| holds(&plot)) {
                    frame.push(protocol::plot_damage(plot.0, damageable));
                }
            }
            WorldEvent::CornerstoneRemoved {
                plot,
                owner,
                part_of_move,
            } => {
                // A move's 0x96 rides its claim; a player gone from the world has no entity left.
                if !part_of_move && let Some((entity, _)) = self.shown_owner(owner) {
                    frame.push(protocol::owner_update(entity, None, Some(plot.0)));
                }
                if let Some(plot) = plot_of(plot).filter(|plot| holds(plot)) {
                    let free = info(&plot, PlotState::Free, None);
                    frame.push(protocol::plot_update(&free, None));
                }
            }
            _ => {}
        }
        if frame.is_empty() {
            Vec::new()
        } else {
            vec![(frame, world)]
        }
    }
}
