//! A delve's world rules on the world host (D10; plan §1.6 and D10, data/delves/rules.yaml):
//!
//! - **Rides.** At the join its player's 0xA2 f6 bars `barred_rides` (`protocol::no_ride_update`),
//!   so its client dismounts and begins none of them (FACT `FUN_140771e20`, `FUN_140772da0`), and
//!   its connection answers a `SetClientMounted` of one on foot (the inbox's bar,
//!   `crate::world::actions`). The world's bar is also what an ended no-ride gives back
//!   (`WorldHost::barred_rides`). A begin of a conveyance that moves as a barred kind is cancelled
//!   to its player and counted, [`Refusal::MountInDelve`], and its connection tells the others
//!   nothing of it (`crate::world::actions`). Wings and glides stay.
//! - **Placing.** With `placing` false a block, an object or a framework is refused silently, the
//!   editor given its cells back, and counted, [`Refusal::PlaceInDelve`]. Digging is the world's
//!   as anywhere: the ground's cells carry their own protection.
//!
//! The ally comes along a tier start's move as it follows any move: one left farther than
//! tuning.yaml's `allies.catch_up` behind its player in the air is made anew beside it
//! (`libretrv_world::allies`). The Depth Charge is the generic thrower's, all of it from its
//! prefabs (`libretrv_world::ability_entities`).

use std::sync::LazyLock;

use libretrv_store::WorldId;
use libretrv_world::SessionId;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::delves::Refusal;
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
    /// Whether a player places anything.
    placing: bool,
}

impl RulesData {
    /// [`RulesData::barred_rides`], a bit each (bit `kind`, as 0xA2 f6 and the inbox take them).
    fn barred(&self) -> u8 {
        (self.barred_rides.iter()).fold(0, |barred, ride| barred | 1 << *ride as u8)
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

    /// `session`'s player, just joined to `world`: in a delve's, its rides barred, to its client
    /// (0xA2 f6) and its connection (module docs).
    pub(in crate::world::host) fn delve_rules_joined(
        &mut self,
        session: SessionId,
        world: WorldId,
    ) {
        let barred = self.delve_barred_rides(world);
        let Some(member) = self.members.get(&session).filter(|_| barred != 0) else {
            return;
        };
        member.inbox.bar_rides(barred);
        let bar = protocol::no_ride_update(member.entity.0, barred);
        self.deliver_frame(session, vec![bar], Delivery::Reliable);
    }

    /// Whether `input` of `session`'s player is the begin of a conveyance its delve's world bars
    /// (module docs): then `CancelInteractionRPC (counter)` to its player, the refusal counted.
    pub(in crate::world::host) fn delve_ride_refused(
        &mut self,
        session: SessionId,
        input: &AbilityInput,
    ) -> bool {
        let AbilityInput::Other { counter, path, .. } = input else {
            return false;
        };
        let world = self.registry.world_of(session);
        let barred = world.map_or(0, |world| self.delve_barred_rides(world));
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
