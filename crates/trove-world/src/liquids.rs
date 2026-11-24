//! A player's liquid state, its component 0x26, which the authority keeps (FACT `FUN_1408f80a0`,
//! `FUN_1408f7dc0`): at each move, and when a flow changes that cell or the one below it
//! ([`crate::flow`]), the cell at its feet + 0.05 gives f1 its kind and f2 its data
//! word when it holds a liquid ([`block_kinds::liquid`]), else 0 and 0 (ours: troved names
//! liquids alone; the client rewrites f1 and f2 every frame). A change of kind whose environment
//! effect differs ends the old effect and starts the new one, its id in f0, 0 for none; so water
//! and flowing water keep theirs, and a change of data alone sends f2 alone (OBSERVED, the ship
//! capture of 2026-11-01: 19 entries into water, 18 exits, 27 changes of f2 alone). Only water's
//! and acid's effects are read ([`WATER_VFX`], [`PLASMA_VFX`]); acid's damage is a touch row's
//! ([`crate::traps`]). No gravity goes out: the client sets its own on a new swim mode, and only
//! then (FACT `FUN_140776e70`). A dismount takes nothing more, the rider's next
//! move telling its cell; a dead player's state waits for its respawn, which puts it back to none,
//! its death having ended its effect.

use std::time::Instant;

use crate::block_kinds;
use crate::effects::{Outcome, Via};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::instance::Instance;

/// How far above a player's feet its cell is read (FACT `FUN_1408f7ac0`).
pub(crate) const PROBE_LIFT: f32 = 0.05;

/// Water's environment effect: the water's loop sound and the wading and splash particles (FACT,
/// the exe's table `FUN_1400574c0`, and the install's prefab).
pub const WATER_VFX: &str = "abilities/environment/water_vfx";

/// Plasma's environment effect, which acid's cells give too: plasma's loop sound and wading
/// particle (FACT, the exe's table `FUN_1400574c0`; OBSERVED on the hub's acid).
pub const PLASMA_VFX: &str = "abilities/environment/plasma_vfx";

/// The environment effect of a cell of `kind` (FACT, `FUN_1400574c0`): water's for water and
/// flowing water (19, 65), plasma's for acid and flowing acid (83, 84); the other liquids' are
/// not read yet.
fn environment(kind: u16) -> Option<&'static str> {
    match kind {
        19 | 65 => Some(WATER_VFX),
        83 | 84 => Some(PLASMA_VFX),
        _ => None,
    }
}

/// A player's liquid state, as its 0x26 last went out (module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Liquid {
    /// The liquid's kind, f1; 0 out of any.
    pub kind: u16,
    /// Its cell's data word, bits 0 to 23, f2; 0 out of any.
    pub data: u32,
    /// The environment effect the player holds there, f0; 0 on the wire for none.
    pub effect: Option<EntityId>,
}

impl Instance {
    /// The liquid state of `session`'s live player where it stands, at `now` (module docs): its
    /// change, then the environment effect's end and start, to every player present; nothing when
    /// the cell's kind and data are the ones it had.
    pub(crate) fn follow_liquid(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let player = self.sim.players.get(&session);
        let Some(player) = player.filter(|player| player.death.is_none()) else {
            return Vec::new();
        };
        let (entity, was, feet) = (player.entity, player.liquid, player.position);
        let cell = Position::new(feet.x, feet.y + PROBE_LIFT, feet.z)
            .block()
            .and_then(|pos| self.cell_at(pos, self.is_open()))
            .filter(|cell| block_kinds::liquid(cell.kind));
        let (kind, data) = cell.map_or((0, 0), |cell| (cell.kind, block_kinds::variant(cell.data)));
        if (kind, data) == (was.kind, was.data) {
            return Vec::new();
        }
        let mut effect = was.effect;
        let mut effects = Vec::new();
        if environment(kind) != environment(was.kind) {
            effects = self.sim.end_effects(was.effect.into_iter().collect(), true);
            effect = None;
            if let Some(prefab) = environment(kind) {
                // Cast by the player, without a source: the official add's prefab reference is
                // 89 bytes long, the size with a 0x0C and no source (OBSERVED, the ship capture).
                let applied = self
                    .sim
                    .apply((entity, entity, None), prefab, Via::Applier, now);
                if let Some(&Outcome::Added(id)) = applied.outcome() {
                    effect = Some(id);
                }
                effects.extend(applied.events);
                effects.extend(self.run_spawns(applied.spawns, now));
            }
        }
        let state = Liquid { kind, data, effect };
        if let Some(player) = self.sim.players.get_mut(&session) {
            player.liquid = state;
        }
        let mut events = self.to_all(&WorldEvent::LiquidChanged {
            player: entity,
            was,
            now: state,
        });
        events.extend(effects);
        events
    }
}
