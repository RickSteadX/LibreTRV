//! A player who falls out of the world is put back where it last stood.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use serde::Deserialize;
use tracing::debug;

use crate::adventure::sky::AIR_CURRENT;
use crate::block_kinds;
use crate::converters::MINIGAME_WORLD_TYPE;
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;
use crate::worlds::adventure2::Adventure2;

/// What a move below the world does (trvd's `world.void_rescue`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoidRescue {
    /// The player is put back where it last stood.
    #[default]
    Teleport,
    /// Nothing: it falls on.
    Off,
}

/// A world file's kill plane (its `void` block): below `below` a player dies, its
/// `DamageReceived`'s fourth int `cause`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct KillPlane {
    /// The height a move is reported below to die.
    pub below: f32,
    /// The fourth int of its death's `DamageReceived` (4).
    pub cause: i64,
}

/// A `void` block as written: its rule (`kill`, the only one), its plane and its source.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoidRow {
    rule: VoidRule,
    below: f32,
    cause: i64,
    #[serde(default, rename = "src")]
    _src: String,
}

/// What a `void` block's fall does.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum VoidRule {
    /// It kills.
    Kill,
}

impl KillPlane {
    /// The kill plane of the built-in adventure2 file `file`, read once; `None` where its `void`
    /// block is empty.
    #[must_use]
    pub fn of_file(file: &'static Adventure2) -> Option<Self> {
        type Read = Vec<(&'static Adventure2, Option<KillPlane>)>;
        static READ: OnceLock<Mutex<Read>> = OnceLock::new();
        let mut read =
            (READ.get_or_init(Mutex::default).lock()).unwrap_or_else(PoisonError::into_inner);
        if let Some(&(_, plane)) = read.iter().find(|(at, _)| std::ptr::eq(*at, file)) {
            return plane;
        }
        let empty = file
            .void
            .as_mapping()
            .is_none_or(serde_norway::Mapping::is_empty);
        let plane = (!empty).then(|| {
            let row: VoidRow = serde_norway::from_value(file.void.clone())
                .unwrap_or_else(|e| panic!("{} void: {e}", file.key));
            let VoidRule::Kill = row.rule;
            Self {
                below: row.below,
                cause: row.cause,
            }
        });
        read.push((file, plane));
        plane
    }
}

/// Where a player last stood, and when the void last let it go.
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

    /// The rescue of `session`'s player, reported at `position` at `now`: `None`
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
            || self.kill_plane().is_some()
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

    /// The fall of `session`'s player out of its minigame's map or below its world's kill plane,
    /// reported at `position` at `now`. `None` when the move goes on as any other, a dead
    /// player's too. Else its death or knockout, the move dropped.
    pub(crate) fn fall_out_of_map(
        &mut self,
        session: SessionId,
        position: Position,
        now: Option<Instant>,
    ) -> Option<Vec<Outgoing>> {
        let (floor, plane) = match self.map_floor() {
            Some(floor) => (floor, None),
            None => {
                let plane = self.kill_plane()?;
                (plane.below, Some(plane))
            }
        };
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
        Some(match plane {
            Some(plane) => self.sim.fall_into_void(session, now, plane.cause),
            None => self.sim.fall_out(session, now),
        })
    }

    /// Its world's kill plane, an adventure2 world's whose file names one.
    fn kill_plane(&self) -> Option<KillPlane> {
        KillPlane::of_file(self.adventure2()?.file())
    }

    /// Below what height a minigame's player falls out of its map; `None` in any
    /// other world.
    fn map_floor(&self) -> Option<f32> {
        if self.sim.world_type != MINIGAME_WORLD_TYPE {
            return None;
        }
        let (low, _) = self.pads()?.rooms().first()?.bounds();
        let below = self.content().data.tuning().void.below_map;
        Some(low[1] as f32 - below)
    }

    /// Keeps `session`'s player's place when it stands on a block there.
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

    /// Whether feet at `at` stand on a block.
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
