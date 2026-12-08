//! A player who falls out of the world is put back where it last stood.
//!
//! The Sky Realm's islands float over nothing (OBSERVED, the Radiant Ruins capture: no solid cell
//! below y 20, only falling water below it), and the client falls on at 30 blocks a second for
//! as long as nothing stops it. What the official server does then is UNKNOWN: the capture holds
//! no such fall. trvd's rule is ours (`world.void_rescue` in its config, tuning.yaml's `void`):
//! - each move of a living player that stands on a block keeps that place: its feet at most
//!   `void.stand_slack` above a whole block height, on a cell that stops a player
//!   ([`block_kinds::collides`]; an air current does not count), in one that does not;
//! - a move of a living player reported below `void.below`, within the world's width and its
//!   movement margin, puts it back there with a
//!   `TeleportTo` ([`WorldEvent::PlayerTaken`]), or at the world's spawn when it has not stood
//!   yet or that ground has gone since. The move itself is dropped, and the next rescue waits `void.again_after_ms`, while the
//!   client takes the first.
//!
//! `off` leaves the player falling, as before. A kill instead of the rescue is not offered: a
//! death from no hit has no official form to copy, and the world's `respawn_releasable` respawn
//! is UNKNOWN (no death in the capture).
//!
//! A minigame's map floats too (a coin game's or a PvP match's, [`crate::minigame`]), and there a
//! fall out of it kills: a move of a living player reported `void.below_map` below the map's
//! lowest cell takes all its health, hit by no one and never saved, and its death follows as a
//! hit's would, or with the deaths switch off its knockout to its comeback (`Sim::fall_out`); the
//! rest of the move is not run. No fall kills it again until it has stood on a block, so a late
//! move of its fall after its respawn does not. Its respawn is then any death's, at its side's
//! spawn or the map's arrival. The kill is FACT for the game (the client's PvP feed has "{0} fell
//! to their doom! How clumsy.", `$PVP_OtherFell`, a death cause of its own) and the height ours
//! (UNKNOWN).

use std::time::Instant;

use serde::Deserialize;
use tracing::debug;

use crate::adventure::sky::AIR_CURRENT;
use crate::block_kinds;
use crate::converters::MINIGAME_WORLD_TYPE;
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;

/// What a move below the world does (trvd's `world.void_rescue`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoidRescue {
    /// The player is put back where it last stood (module docs).
    #[default]
    Teleport,
    /// Nothing: it falls on.
    Off,
}

/// Where a player last stood, and when the void last let it go (module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Footing {
    /// Its last standing place.
    pub(crate) stood: Option<Position>,
    /// When it was last put back.
    pub(crate) rescued: Option<Instant>,
    /// Whether it fell out of its minigame's map and has stood nowhere since: no fall kills it
    /// again until it stands, so that a late move of its fall after its respawn does not.
    pub(crate) fell: bool,
}

impl Instance {
    /// Sets what a move below the world does ([`crate::Registry::set_void_rescue`]).
    pub(crate) fn set_void_rescue(&mut self, rescue: VoidRescue) {
        self.void_rescue = rescue;
    }

    /// The rescue of `session`'s player, reported at `position` at `now` (module docs): `None`
    /// when the move goes on as any other; else what the rescue tells, the move dropped.
    pub(crate) fn rescue_from_void(
        &mut self,
        session: SessionId,
        position: Position,
        now: Option<Instant>,
    ) -> Option<Vec<Outgoing>> {
        let tuning = self.content().data.tuning().void;
        let spawn = self.spawn();
        let bounds = &self.config().bounds;
        let margin = self.config().movement_margin;
        let across = Position::new(position.x, bounds.min()[1] as f32, position.z);
        if self.void_rescue == VoidRescue::Off
            || !position.is_finite()
            || position.y >= tuning.below
            || !across.is_near(bounds, margin)
        {
            return None;
        }
        let player = self.sim.players.get(&session)?;
        let waits = match (player.footing.rescued, now) {
            (Some(at), Some(now)) => now.saturating_duration_since(at) < tuning.again_after,
            _ => false,
        };
        if player.death.is_some() || waits {
            return None;
        }
        // A place whose ground has gone since sends it to the spawn instead.
        let stood = player.footing.stood.filter(|&at| self.stands_at(at));
        let to = stood.unwrap_or(spawn);
        let player = self.sim.players.get_mut(&session)?;
        player.position = to;
        player.velocity = [0.0; 3];
        player.footing.rescued = now;
        let entity = player.entity;
        debug!(world = %self.id(), player = %entity, "a player below the world is put back");
        Some(self.to_all(&WorldEvent::PlayerTaken { entity, spawn: to }))
    }

    /// The fall of `session`'s player out of its minigame's map, reported at `position` at `now`
    /// (module docs): `None` when the move goes on as any other, a dead player's too; else its
    /// death or knockout, the move dropped.
    pub(crate) fn fall_out_of_map(
        &mut self,
        session: SessionId,
        position: Position,
        now: Option<Instant>,
    ) -> Option<Vec<Outgoing>> {
        let floor = self.map_floor()?;
        if !position.is_finite() || position.y >= floor {
            return None;
        }
        let now = now?;
        let player = self.sim.players.get_mut(&session)?;
        if player.death.is_some() || player.footing.fell {
            return None;
        }
        player.position = position;
        player.footing.fell = true;
        let entity = player.entity;
        debug!(world = %self.id(), player = %entity, "a player fell out of the map");
        Some(self.sim.fall_out(session, now))
    }

    /// Below what height a minigame's player falls out of its map (module docs); `None` in any
    /// other world.
    fn map_floor(&self) -> Option<f32> {
        if self.sim.world_type != MINIGAME_WORLD_TYPE {
            return None;
        }
        let (low, _) = self.pads()?.rooms().first()?.bounds();
        let below = self.content().data.tuning().void.below_map;
        Some(low[1] as f32 - below)
    }

    /// Keeps `session`'s player's place when it stands on a block there (module docs).
    pub(crate) fn keep_footing(&mut self, session: SessionId) {
        let Some(player) = self.sim.players.get(&session) else {
            return;
        };
        let (at, alive) = (player.position, player.death.is_none());
        if alive
            && self.stands_at(at)
            && let Some(player) = self.sim.players.get_mut(&session)
        {
            player.footing.stood = Some(at);
            player.footing.fell = false;
        }
    }

    /// Whether feet at `at` stand on a block (module docs).
    fn stands_at(&self, at: Position) -> bool {
        let slack = self.content().data.tuning().void.stand_slack;
        let Some(feet) = at.block().filter(|_| at.y - at.y.floor() <= slack) else {
            return false;
        };
        let open = self.is_open();
        let collides = |pos| {
            self.cell_at(pos, open)
                .is_some_and(|cell| block_kinds::collides(cell.kind) && cell.kind != AIR_CURRENT)
        };
        collides(BlockPos::new(feet.x, feet.y - 1, feet.z)) && !collides(feet)
    }
}
