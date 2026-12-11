//! A delve's world rules on the world host (D10; plan §1.6 and D10, data/delves/rules.yaml):
//!
//! - **Rides.** At the join its player's 0xA2 f6 bars `barred_rides` (`protocol::no_ride_update`),
//!   so its client dismounts and begins none of them (FACT `FUN_140771e20`, `FUN_140772da0`), and
//!   its connection answers a `SetClientMounted` of one on foot (the inbox's bar,
//!   `crate::world::actions`). In a delve of `usable_in` a delve-usable ride on the player's bar
//!   (its prefab's 0x68 f4,
//!   [`libretrv_content::tables::ItemDef::delve_usable`]) takes its bar slot's kind out of the
//!   player's own bar, worked out again when it chooses another conveyance there, so its client
//!   greys out every other ride of a barred kind and lets that one go. The player's bar is also what an ended no-ride gives back
//!   ([`WorldHost::rides_barred_for`]). A begin of a conveyance that moves as a kind of the
//!   player's bar is cancelled to its player and counted, [`Refusal::MountInDelve`], and its
//!   connection tells the others nothing of it (`crate::world::actions`). Wings and glides stay.
//! - **Placing.** With `placing` false a block, an object or a framework is refused silently, the
//!   editor given its cells back, and counted, [`Refusal::PlaceInDelve`]. Digging is the world's
//!   as anywhere: the ground's cells carry their own protection.
//!
//! The ally comes along a tier start's move as it follows any move: one left farther than
//! tuning.yaml's `allies.catch_up` behind its player in the air is made anew beside it
//! (`libretrv_world::allies`). The Depth Charge is the generic thrower's, all of it from its
//! prefabs (`libretrv_world::ability_entities`).

use std::sync::LazyLock;

use libretrv_content::tables::ItemCatalog;
use libretrv_store::{Store, WorldId};
use libretrv_world::abilities::AbilityInput;
use libretrv_world::delves::Refusal;
use libretrv_world::{DelveKind, SessionId};
use serde::Deserialize;
use tracing::debug;

use super::super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::actions;
use crate::world::build::{self, BuildRequest};

/// data/delves/rules.yaml, built into the binary.
const RULES_YAML: &str = include_str!("../../../../../../data/delves/rules.yaml");

/// data/delves/rules.yaml: a delve's world rules no prefab gives. Its file holds each value's
/// source.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RulesData {
    #[allow(dead_code, reason = "the file's provenance line")]
    src: String,
    /// The conveyance kinds the world bars.
    barred_rides: Vec<Ride>,
    /// The delve kinds where delve-usable rides pass the bar.
    usable_in: Vec<DelveKind>,
    /// Whether a player places anything.
    placing: bool,
}

impl RulesData {
    /// [`RulesData::barred_rides`], a bit each (bit `kind`, as 0xA2 f6 and the inbox take them).
    fn barred(&self) -> u8 {
        (self.barred_rides.iter()).fold(0, |barred, ride| barred | 1 << *ride as u8)
    }

    /// The conveyance kinds a player of a `mode` delve rides whatever the bar, a bit each: the bar
    /// slot's kind of each ride of `items` on its bar (`on_bar`: prefab and slot type) that is
    /// delve usable, in a delve of [`RulesData::usable_in`]; none elsewhere.
    pub(in crate::world::host) fn passed(
        &self,
        mode: DelveKind,
        on_bar: &[(&str, usize)],
        items: &ItemCatalog,
    ) -> u8 {
        if !self.usable_in.contains(&mode) {
            return 0;
        }
        let usable = |path: &str| items.get(path).is_some_and(|item| item.delve_usable);
        (on_bar.iter())
            .filter(|(path, _)| usable(path))
            .filter_map(|(_, slot)| protocol::conveyance_kind(i64::try_from(*slot).ok()?))
            .filter_map(|kind| u32::try_from(kind).ok())
            .fold(0, |passed, kind| passed | 1 << kind)
    }
}

/// A conveyance kind, as the exe's enum names and numbers it (FACT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Ride {
    Mount = 0,
    Cart = 1,
    Wings = 2,
    Boat = 3,
}

/// The rules, parsed once.
pub(crate) fn data() -> &'static RulesData {
    static DATA: LazyLock<RulesData> = LazyLock::new(|| {
        serde_norway::from_str(RULES_YAML).expect("built-in data/delves/rules.yaml")
    });
    &DATA
}

impl WorldHost {
    /// The conveyance kinds the delve `world` bars, a bit each; none outside a delve's world.
    pub(in crate::world::host) fn delve_barred_rides(&self, world: WorldId) -> u8 {
        match self.registry.delve(world) {
            Some(_) => data().barred(),
            None => 0,
        }
    }

    /// The conveyance kinds `session`'s player may not ride in `world`, a bit each: its delve's
    /// bar but the kinds its bar's delve-usable rides pass (module docs); none outside a delve's
    /// world.
    fn delve_rides_of(&self, store: &mut Store, session: SessionId, world: WorldId) -> u8 {
        let Some(delve) = self.registry.delve(world) else {
            return 0;
        };
        let barred = data().barred();
        let mode = delve.order().mode;
        let items = &self.registry.content().items;
        let passed = self.player_profile(store, session).map_or(0, |profile| {
            data().passed(mode, &self.entry.players().chosen_on_bar(&profile), items)
        });
        barred & !passed
    }

    /// The conveyance kinds `session`'s player may not ride in `world` once no no-ride holds, a
    /// bit each: in a delve's its own bar (module docs), else the world's
    /// ([`WorldHost::barred_rides`]).
    pub(in crate::world::host) fn rides_barred_for(
        &self,
        session: SessionId,
        world: WorldId,
    ) -> u8 {
        let own = (self.registry.delve(world))
            .and_then(|_| self.members.get(&session))
            .map(|member| member.inbox.world_barred());
        own.unwrap_or_else(|| self.barred_rides(world))
    }

    /// `session`'s player, just joined to `world`: in a delve's, its rides barred, to its client
    /// (0xA2 f6) and its connection (module docs).
    pub(in crate::world::host) fn delve_rules_joined(
        &mut self,
        store: &mut Store,
        session: SessionId,
        world: WorldId,
    ) {
        let barred = self.delve_rides_of(store, session, world);
        let Some(member) = self.members.get(&session).filter(|_| barred != 0) else {
            return;
        };
        member.inbox.bar_rides(barred);
        let bar = protocol::no_ride_update(member.entity.0, barred);
        self.deliver_frame(session, vec![bar], Delivery::Reliable);
    }

    /// `session`'s player chose another conveyance in a delve's world: its own bar worked out
    /// again (module docs) and, when it changed, to its connection and its client, which keeps
    /// every kind barred while a no-ride holds.
    pub(in crate::world::host) fn delve_rides_rechosen(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let barred = self.delve_rides_of(store, session, world);
        let Some(member) = self.members.get(&session).filter(|_| data().barred() != 0) else {
            return;
        };
        if self.registry.delve(world).is_none() || member.inbox.world_barred() == barred {
            return;
        }
        member.inbox.bar_rides(barred);
        let bar = protocol::no_ride_update(member.entity.0, member.inbox.barred_rides());
        self.deliver_frame(session, vec![bar], Delivery::Reliable);
    }

    /// Whether `input` of `session`'s player is the begin of a conveyance its own bar in a delve's
    /// world bars (module docs): then `CancelInteractionRPC (counter)` to its player, the refusal
    /// counted.
    pub(in crate::world::host) fn delve_ride_refused(
        &mut self,
        session: SessionId,
        input: &AbilityInput,
    ) -> bool {
        let AbilityInput::Other { counter, path, .. } = input else {
            return false;
        };
        let world = self.registry.world_of(session);
        let delve = world.filter(|&world| self.registry.delve(world).is_some());
        let barred = delve.map_or(0, |world| self.rides_barred_for(session, world));
        let def = (barred != 0).then(|| self.registry.content().items.get(path));
        let rides = def
            .flatten()
            .is_some_and(|def| actions::rides_barred(def, barred));
        let Some(entity) = self
            .members
            .get(&session)
            .map(|member| member.entity)
            .filter(|_| rides)
        else {
            return false;
        };
        debug!(session = %session, "a mount begun in a delve's world; cancelled");
        let cancel = protocol::cancel_interaction(entity.0, *counter);
        self.deliver_frame(session, vec![cancel], Delivery::Reliable);
        self.count_refused(&Refusal::MountInDelve);
        true
    }

    /// Whether `request` of `session`'s player in `world` is a placement its delve's world refuses
    /// (module docs): then the editor gets the cells back as the world holds them, no text (plan
    /// §1.6), the refusal counted.
    pub(in crate::world::host) fn delve_place_refused(
        &mut self,
        world: WorldId,
        session: SessionId,
        request: &BuildRequest,
    ) -> bool {
        if data().placing || self.registry.delve(world).is_none() {
            return false;
        }
        let cells = match request {
            BuildRequest::Place { pos, to, .. } => to
                .and_then(|to| build::line_cells(*pos, to, build::MAX_LINE))
                .unwrap_or_else(|| vec![*pos]),
            BuildRequest::PlaceObject { pos, .. } | BuildRequest::Framework { pos, .. } => {
                vec![*pos]
            }
            BuildRequest::Damage { .. } | BuildRequest::Destroy { .. } => return false,
        };
        debug!(session = %session, request = request.name(), "a placement in a delve's world; the editor gets the cells back");
        self.show_cells(&[session], world, &cells);
        self.count_refused(&Refusal::PlaceInDelve);
        true
    }
}
