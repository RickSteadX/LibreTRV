//! The dungeons' trap blocks the server runs (FACT, exe 103-457: each trap's code returns at once
//! off the authority), by their rows of data/traps.yaml ([`Trap`]).
//!
//! A player touches a cell of a touch row when its box, grown by [`TOUCH_SKIN`], meets the cell's
//! own box ([`block_kinds::touch_box`]), looked at each of its moves and at the tick (FACT,
//! component 0x26: `FUN_1408f7070` at each update, the cells still met again every second by
//! `FUN_1408f6da0`). Only a living player in an adventure world or a Shadow Tower run's touches
//! (ours; a mob neither, as the exe's spikes skip anything with a brain). A hit row's cell hurts
//! it by its share of its most health (`Sim::spiked`), at most once a `repeat` whatever it
//! touches, and again each `repeat` while it touches one, the largest share of those it meets
//! (ours: the client's hit window is UNKNOWN; OBSERVED two hits 0.98 s apart while crossing a
//! spike field for 1.2 s). An effect row's cell, acid, gives it by no one the effect its value
//! picks when it first meets that cell, and every `repeat` on the grid of its first meeting of any
//! while it meets one, unless it holds that effect, or at such a repeat its last copy lasted to it
//! (FACT `FUN_140554ae0`; ours the hold test, as lava's copies were OBSERVED one at a time, 3 s
//! apart), its damage over time running its own rules (`crate::effects`); one whose chain the
//! engine cannot run whole is not. No
//! bounce is sent: the player's own client works it out (INFERRED, the exe's code path). A vanish
//! row's cell of the ground goes to air `after` its first touch, from any side, keeping its value
//! (OBSERVED; FACT that the client runs nothing for it); each cell on its own (ours, U2), and one a
//! player placed stands (ours).
//!
//! A woken dungeon's line and aimed rows shoot (FACT, exe 103-457 `FUN_14055cf30`,
//! `FUN_14055ce00`; `FUN_140555740`, `FUN_1405555f0`). Each that stands when it wakes first looks
//! at its next slot on the clock, value × `step` into each `period` (an aimed row's value & 3, and
//! only below its `values_below`: ours, the others only draw), the clock counting from the
//! instance's first tick (ours); one whose prefab's chain the engine cannot run whole only draws
//! ([`Readiness::chain_ready`]). A look that finds no player, dead or not, within `reach` of its
//! centre looks again `idle_look` later; else it looks next at its next slot, and shoots now unless
//! the cell in front of it is not air (ours, the owner's choice of 2026-11-02: the exe's client
//! hits that block): its prefab from `muzzle` out of its front ([`crate::dungeons::turn`] of +z by
//! its quarter turn), at `speed` along it, facing it, for `life` seconds, its mask `mask`, cast by
//! no one with its prefab's team. An aimed row's goes at `speed` at the nearest such player
//! holding no `noaggro` whose lob passes near: aimed at its box's middle as its last move carries
//! it on, under the prefab's gravity, the first of the exe solver's ways whose path, flown through
//! the blocks, passes within `near` of where it will be; with none, no shot (FACT `FUN_140554fd0`,
//! `lob`). A shot hurts players alone, as a trap ([`crate::ability_entities`]; OBSERVED the form
//! (0, 0, 0, 0), and a `SetVelocity` before its removal on a block alone), as do a flame, which
//! stands and burns them by its 0x158 (OBSERVED the form (0, 0, the player, 1)), and a bomb's
//! blast, of the bomb's team, in its own name (OBSERVED (0, the blast, the blast, 0) and its 0x0C
//! f1 2). A trap switched off or gone looks no more.
//!
//! A woken dungeon's falling row first looks `look` after it wakes (FACT `FUN_1405588e0`,
//! `FUN_1405589b0`). At value 1 its cell goes to air, keeping that value (OBSERVED), and its
//! prefab drops from the middle of the cell's bottom face, facing its front and drifting `drift`
//! along it, cast by no one with its prefab's team and life. At any other value it looks again
//! `idle_look` later with no player within `reach`, else `look` later, unless a player's box, dead
//! or not, meets the cell grown `side` in x and z and `below` down: then the value goes to 1, the
//! warning, and it looks again `drop_after` later. A player's edit that takes such a cell away
//! drops its bomb, on or off (FACT `FUN_140558cd0`), in an adventure world alone (ours: traps in
//! club worlds wait for them). The exe's splash at the warning is not sent
//! (UNKNOWN how it reaches the client).
//!
//! When a dungeon is cleared, its switched traps still standing as placed are switched off
//! ([`block_kinds::SWITCHED_OFF`]; FACT, they then do nothing) and its gate rows' cells go to air
//! (ours, the owner's choice of 2026-11-02), in one block change to every player present
//! (OBSERVED: the official batches came 0 to 80 ms after the quest's rewards). Spikes stay. The
//! changes live in the world's transient cells while it is loaded, never saved.
//!
//! A part of a dungeon, one of its layout's pieces, opens its gate rows' cells earlier, in one
//! block change the same way, once the quests of its quest spots (tag 3) have all ended (WEB
//! BIO26: "completing the minor quest removes it"): in a Shadow Tower room at their Cursed Skulls'
//! last wave ([`crate::skulls`]), in an adventure world's shadow dungeon, a kit of
//! data/shadow_tower.yaml's `kits`, once the elite standing there is gone (the owner's Q8,
//! 2026-11-02, which names those alone; another kit's open at the clear). A part with no quest
//! spot opens with the dungeon's last, none earlier in a dungeon without one (ours: such a gate
//! may stand before the boss spot).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::debug;

use trove_content::kiwi::Cell;
use trove_content::tables::{Readiness, prefab_key};
use trove_store::WorldKind;

use crate::ability_entities::{EntitySpawn, NO_AGGRO, distance};
use crate::block_kinds;
use crate::columns::{AIR_CELL, column_origin, index_in_column};
use crate::data::{Aimed, Falling, Touch, Trap};
use crate::dungeon_runs::Gated;
use crate::dungeons::{DungeonCells, PlacedDungeon, Spot};
use crate::effects::{NO_CASTER, Outcome, Via};
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::motion::{PLAYER_BOUNDS, body_box};

pub(crate) mod lob;

/// The cells the server changed while the world is loaded, never saved (module docs): over its
/// ground, under a player's edit or a cornerstone ([`crate::motion::Blocks::cell_at`]), by map
/// column and index in it ([`index_in_column`]).
#[derive(Debug, Default)]
pub(crate) struct Transient(HashMap<[i32; 2], BTreeMap<u32, Cell>>);

impl Transient {
    /// The cell changed at `pos`, if one is.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<Cell> {
        let origin = column_origin(pos.x, pos.z);
        self.0
            .get(&origin)?
            .get(&index_in_column(origin, pos)?)
            .copied()
    }

    /// The cells changed in the column at `origin`, by index, rising.
    pub(crate) fn in_column(&self, origin: [i32; 2]) -> impl Iterator<Item = (u32, Cell)> + '_ {
        let cells = self.0.get(&origin).into_iter().flatten();
        cells.map(|(&index, &cell)| (index, cell))
    }

    pub(crate) fn set(&mut self, pos: BlockPos, cell: Cell) {
        let origin = column_origin(pos.x, pos.z);
        if let Some(index) = index_in_column(origin, pos) {
            self.0.entry(origin).or_default().insert(index, cell);
        }
    }

    /// The cell at `pos` is the world's own again.
    pub(crate) fn remove(&mut self, pos: BlockPos) {
        let origin = column_origin(pos.x, pos.z);
        if let (Some(cells), Some(index)) = (self.0.get_mut(&origin), index_in_column(origin, pos))
        {
            cells.remove(&index);
        }
    }
}

/// How far beyond a player's box a touch reaches, in blocks (FACT, `FUN_1408f7070`).
pub const TOUCH_SKIN: f32 = 0.01;

/// What a player touches (module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Touching {
    /// Whether its box met a hit row's cell at its last look.
    hit: bool,
    /// When such a cell may next hurt it; `None` before its first.
    hurt_after: Option<Instant>,
    /// The effect rows' cells its box met at its last look.
    cells: BTreeSet<BlockPos>,
    /// The next repeat of its grid from its first meeting of any such cell, when those it still
    /// meets give their effects; `None` while it meets none.
    effects_after: Option<Instant>,
    /// The end of the last copy of each effect these cells gave it, which a repeat at or before it
    /// counts as held though the tick may have ended it.
    ends: BTreeMap<String, Instant>,
}

impl Touching {
    /// Whether such a cell may hurt it at `now`.
    fn due(&self, now: Instant) -> bool {
        self.hurt_after.is_none_or(|at| at <= now)
    }

    /// Whether the effect rows' cells it meets give their effects again at `now`.
    fn effects_due(&self, now: Instant) -> bool {
        self.effects_after.is_some_and(|at| at <= now)
    }

    /// The repeat due by `now` on its grid, `repeat` apart from its first meeting, the latest
    /// past any it missed; the grid then moves on past `now`, and goes with no `repeat`, when it
    /// meets no effect row's cell.
    fn effects_repeat(&mut self, repeat: Option<Duration>, now: Instant) -> Option<Instant> {
        let Some(repeat) = repeat else {
            self.effects_after = None;
            return None;
        };
        let mut next = self.effects_after.unwrap_or(now + repeat);
        let mut due = None;
        while next <= now && due != Some(next) {
            due = Some(next);
            next += repeat;
        }
        self.effects_after = Some(next);
        due
    }
}

/// What a player's box meets of the touch rows (module docs).
#[derive(Default)]
struct Met {
    /// The largest share a hit row's cell hurts it by, and that row's repeat.
    hurt: Option<(f32, Duration)>,
    /// The vanish rows' cells, each with its row's `after`.
    vanish: Vec<(BlockPos, Duration)>,
    /// The effect rows' cells, each with the effect its value picks and its row's repeat.
    effects: Vec<(BlockPos, String, Duration)>,
}

impl Instance {
    /// What the player of `session` touches at `now` (module docs): the hit it takes, if one is
    /// due, and the effects it is given, to every player present, and the vanish rows' cells it
    /// first touches.
    pub(crate) fn follow_touches(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.sim.players.get(&session) else {
            return Vec::new();
        };
        let (entity, feet) = (player.entity, player.position.to_array());
        let kind = self.kind();
        let touches = player.in_play() && matches!(kind, WorldKind::Adventure | WorldKind::Run);
        let Met {
            hurt,
            vanish,
            effects,
        } = if touches {
            self.touches(entity, feet)
        } else {
            Met::default()
        };
        for (pos, after) in vanish {
            if self.is_generated(pos) {
                self.runs.vanishing.entry(pos).or_insert(now + after);
            }
        }
        let Some(player) = self.sim.players.get_mut(&session) else {
            return Vec::new();
        };
        let touching = &mut player.touching;
        // The effects of the cells it first meets, and at a repeat those of all it meets whose
        // last copy did not last to it; no grid while it meets none.
        let again = touching.effects_repeat(effects.first().map(|&(.., repeat)| repeat), now);
        let lasted = |effect: &String| {
            let end = touching.ends.get(effect);
            again.is_some_and(|again| end.is_some_and(|&end| end >= again))
        };
        let given = effects.iter().filter(|(pos, effect, _)| {
            (again.is_some() && !lasted(effect)) || !touching.cells.contains(pos)
        });
        let given: BTreeSet<String> = given.map(|(_, effect, _)| effect.clone()).collect();
        touching.cells = effects.into_iter().map(|(pos, ..)| pos).collect();
        touching.hit = hurt.is_some();
        let mut events = Vec::new();
        if let Some((share, repeat)) = hurt.filter(|_| touching.due(now)) {
            touching.hurt_after = Some(now + repeat);
            events = self.sim.spiked(entity, share, now);
        }
        events.extend(self.give_touched(session, entity, given, now));
        events
    }

    /// Each of `effects` on the player `entity` of `session` at `now`, by no one, that it does not
    /// hold and whose chain the engine runs whole (module docs): what the players are told.
    fn give_touched(
        &mut self,
        session: SessionId,
        entity: EntityId,
        effects: BTreeSet<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for effect in effects {
            let key = prefab_key(&effect);
            let held = self.sim.effects.on(entity).any(|held| held.prefab == key);
            if held || !Readiness::of_chain(&key, &self.content().prefabs).chain_ready() {
                continue;
            }
            let applied = self
                .sim
                .apply((entity, NO_CASTER, None), &key, Via::Applier, now);
            let mut own = Vec::new();
            if let Some(&Outcome::Added(id)) = applied.outcome() {
                self.sim.run_own_rules(id, &mut own);
                let end = self.sim.effects.get(id).and_then(|added| added.end);
                if let (Some(end), Some(player)) = (end, self.sim.players.get_mut(&session)) {
                    player.touching.ends.insert(effect, end);
                }
            }
            events.extend(applied.events);
            events.extend(own);
            events.extend(self.run_spawns(applied.spawns, now));
        }
        events
    }

    /// The touches of the players whose box met a hit row's cell and who may be hurt again by
    /// `now`, or whose effect rows' cells give theirs again (module docs).
    pub(crate) fn tick_touches(&mut self, now: Instant) -> Vec<Outgoing> {
        let players = self.sim.players.iter();
        let due = players.filter(|(_, player)| {
            let touching = &player.touching;
            (touching.hit && touching.due(now)) || touching.effects_due(now)
        });
        let due: Vec<SessionId> = due.map(|(&session, _)| session).collect();
        due.into_iter()
            .flat_map(|session| self.follow_touches(session, now))
            .collect()
    }

    /// The touched vanish rows' cells due by `now` go to air keeping their value, where the
    /// ground still holds them (module docs): one block change, to every player present.
    pub(crate) fn tick_vanishing(&mut self, now: Instant) -> Vec<Outgoing> {
        let due = self.runs.vanishing.extract_if(.., |_, at| *at <= now);
        let due: Vec<BlockPos> = due.map(|(pos, _)| pos).collect();
        let mut changes = Vec::new();
        for pos in due {
            let Some(cell) = self.cell_at(pos, false).filter(|_| self.is_generated(pos)) else {
                continue;
            };
            if let Some(Trap::Touch(Touch::Vanish { .. })) = self.content().data.trap(cell.kind) {
                let data = block_kinds::variant(cell.data);
                self.transient.set(pos, Cell { data, ..AIR_CELL });
                let block = self.block_at(pos);
                changes.push(BlockChange { pos, block });
            }
        }
        if changes.is_empty() {
            return Vec::new();
        }
        self.to_all(&WorldEvent::BlocksChanged(changes))
    }

    /// When each shooting or falling row among the trap cells at `traps` of a dungeon woken at
    /// `now` first looks, one whose chain the engine runs whole (module docs).
    pub(crate) fn schedule_shots(
        &mut self,
        traps: &[BlockPos],
        now: Instant,
    ) -> BTreeMap<BlockPos, Instant> {
        let clock = self.trap_clock(now);
        let content = Arc::clone(self.content());
        let mut ready: BTreeMap<&str, bool> = BTreeMap::new();
        let mut shots = BTreeMap::new();
        for &pos in traps {
            let Some(cell) = self.cell_at(pos, false) else {
                continue;
            };
            let first = match content.data.trap(cell.kind) {
                Some(Trap::Falling(falling)) => Some((falling.prefab.as_str(), falling.look)),
                trap => trap
                    .and_then(|trap| shot_of(trap, cell.data))
                    .map(|shot| (shot.0, next_slot(shot, clock))),
            };
            let Some((prefab, first)) = first else {
                continue;
            };
            let runs = *ready.entry(prefab).or_insert_with(|| {
                let runs = Readiness::of_chain(prefab, &content.prefabs).chain_ready();
                if !runs {
                    debug!(prefab = %prefab, "a trap the engine cannot run whole; it only draws");
                }
                runs
            });
            if runs {
                shots.insert(pos, now + first);
            }
        }
        shots
    }

    /// The looks of the woken dungeons' shooting traps due at `now` (module docs): their shots,
    /// to every player present.
    pub(crate) fn tick_traps(&mut self, now: Instant) -> Vec<Outgoing> {
        let clock = self.trap_clock(now);
        let due: Vec<([i32; 3], BlockPos)> = self
            .runs
            .runs
            .iter()
            .flat_map(|(&origin, run)| {
                let due = run.shots.iter().filter(|&(_, &at)| at <= now);
                due.map(move |(&pos, _)| (origin, pos))
            })
            .collect();
        let mut events = Vec::new();
        for (origin, pos) in due {
            let next = self.look(pos, clock, now, &mut events);
            let Some(run) = self.runs.runs.get_mut(&origin) else {
                continue;
            };
            match next {
                Some(at) => run.shots.insert(pos, at),
                None => run.shots.remove(&pos),
            };
        }
        events
    }

    /// The look at `now` of the shooting or falling trap at `pos` (module docs), its events into
    /// `events`: when it looks next, `None` once it is off or gone.
    fn look(
        &mut self,
        pos: BlockPos,
        clock: u128,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) -> Option<Instant> {
        let content = Arc::clone(self.content());
        let cell = self.cell_at(pos, false)?;
        let trap = content.data.trap(cell.kind)?;
        if cell.data & block_kinds::SWITCHED_OFF == block_kinds::SWITCHED_OFF {
            return None;
        }
        let shared = content.data.trap_shared();
        let centre = pos.to_array().map(|at| at as f32 + 0.5);
        let near = |at: [f32; 3]| distance(at, centre) <= shared.reach;
        let mut players = self.sim.players.values();
        let anyone = players.any(|p| near(p.position.to_array()));
        let shot = match trap {
            Trap::Falling(falling) => return self.fall(pos, cell, falling, anyone, now, events),
            trap => shot_of(trap, cell.data)?,
        };
        let prefab = shot.0;
        if !anyone {
            return Some(now + shared.idle_look);
        }
        let turns = (cell.data >> 27 & 3) as u8;
        let front = crate::dungeons::turn([0, 0, 1], turns);
        let muzzle = BlockPos::new(pos.x + front[0], pos.y + front[1], pos.z + front[2]);
        let blocked = self
            .cell_at(muzzle, self.is_open())
            .is_some_and(|cell| cell.is_solid());
        let front = front.map(|axis| axis as f32);
        let from = [0, 1, 2].map(|axis| centre[axis] + front[axis] * shared.muzzle);
        let flight = if blocked {
            None
        } else {
            match trap {
                Trap::Line(line) => Some((front.map(|axis| axis * line.speed), line.life)),
                Trap::Aimed(aimed) => self.lob(aimed, from, centre).map(|v| (v, Some(aimed.life))),
                Trap::Touch(_) | Trap::Falling(_) | Trap::Gate => None,
            }
        };
        if let Some((velocity, life)) = flight {
            let spawn = EntitySpawn {
                yaw: Some(f32::from(turns) * FRAC_PI_2),
                team: content.prefabs.get(prefab).and_then(|prefab| prefab.team),
                velocity,
                life,
                mask: Some(shared.mask),
                trap: true,
                ..EntitySpawn::new(prefab, from, NO_CASTER)
            };
            let (sim, blocks) = self.sim_and_blocks();
            events.extend(sim.spawn_at(&blocks, spawn, now, 0));
        }
        Some(now + next_slot(shot, clock))
    }

    /// The look at `now` of the falling trap of `falling`'s row at `pos`, of `cell`, `anyone` within
    /// reach or not (module docs), its block change and bomb into `events`: when it looks next,
    /// `None` once it fell.
    fn fall(
        &mut self,
        pos: BlockPos,
        cell: Cell,
        falling: &Falling,
        anyone: bool,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) -> Option<Instant> {
        let next = match block_kinds::variant(cell.data) {
            1 => None,
            _ if !anyone => return Some(now + self.content().data.trap_shared().idle_look),
            _ if !self.anyone_under(pos, falling) => return Some(now + falling.look),
            _ => Some(now + falling.drop_after),
        };
        // Its warning, value 1, or air keeping that value (OBSERVED).
        let mut after = if next.is_some() { cell } else { AIR_CELL };
        after.data = (after.data & !0x00FF_FFFF) | 1;
        self.transient.set(pos, after);
        let block = self.block_at(pos);
        events.extend(self.to_all(&WorldEvent::BlocksChanged(vec![BlockChange { pos, block }])));
        if next.is_none() {
            events.extend(self.drop_bomb(pos, cell, now));
        }
        next
    }

    /// The bomb of the falling trap whose cell `cell` at `pos` goes at `now`, as its look drops it
    /// or a player's edit takes it away (module docs): none for another cell, or for one whose
    /// chain the engine cannot run whole.
    pub(crate) fn drop_bomb(&mut self, pos: BlockPos, cell: Cell, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(Trap::Falling(falling)) = content.data.trap(cell.kind) else {
            return Vec::new();
        };
        if !Readiness::of_chain(&falling.prefab, &content.prefabs).chain_ready() {
            return Vec::new();
        }
        let turns = (cell.data >> 27 & 3) as u8;
        let front = crate::dungeons::turn([0, 0, 1], turns);
        let [x, y, z] = pos.to_array().map(|at| at as f32);
        let spawn = EntitySpawn {
            yaw: Some(f32::from(turns) * FRAC_PI_2),
            team: content.prefabs.get(&falling.prefab).and_then(|p| p.team),
            velocity: front.map(|axis| axis as f32 * falling.drift),
            mask: Some(content.data.trap_shared().mask),
            trap: true,
            ..EntitySpawn::new(&falling.prefab, [x + 0.5, y, z + 0.5], NO_CASTER)
        };
        let (sim, blocks) = self.sim_and_blocks();
        sim.spawn_at(&blocks, spawn, now, 0)
    }

    /// Whether a player's box, dead or not, meets the box under the falling trap of `falling`'s row
    /// at `pos`, edges included (module docs).
    fn anyone_under(&self, pos: BlockPos, falling: &Falling) -> bool {
        let [x, y, z] = pos.to_array().map(|at| at as f32);
        let (side, below) = (falling.side, falling.below);
        let low = [x - side, y - below, z - side];
        let high = [x + 1.0 + side, y + 1.0, z + 1.0 + side];
        self.sim.players.values().any(|p| {
            let factor = self.sim.size_factor(p.entity);
            let (from, to) = body_box(p.position.to_array(), PLAYER_BOUNDS.map(|k| k * factor));
            (0..3).all(|k| from[k] <= high[k] && low[k] <= to[k])
        })
    }

    /// The velocity of `aimed`'s lob from `from` at the nearest player within reach of `centre`
    /// holding no [`NO_AGGRO`] whose lob passes near (module docs); `None` with none, or for a
    /// prefab that does not fall (the exe's flat shot, not built).
    fn lob(&self, aimed: &Aimed, from: [f32; 3], centre: [f32; 3]) -> Option<[f32; 3]> {
        let content = self.content();
        let prefab = content.prefabs.get(&aimed.prefab)?;
        let gravity = prefab.gravity.filter(|g| *g != 0.0 && g.is_finite())?;
        let reach = content.data.trap_shared().reach;
        let mut players: Vec<(f32, [f32; 3], [f32; 3])> = self
            .sim
            .players
            .values()
            .filter(|p| distance(p.position.to_array(), centre) <= reach)
            .filter(|p| !self.sim.holds_tag(p.entity, NO_AGGRO))
            .map(|p| {
                let feet = p.position.to_array();
                let factor = self.sim.size_factor(p.entity);
                let (low, high) = body_box(feet, PLAYER_BOUNDS.map(|side| side * factor));
                let middle = [0, 1, 2].map(|k| (low[k] + high[k]) / 2.0);
                (distance(from, feet), middle, p.velocity)
            })
            .collect();
        players.sort_by(|a, b| a.0.total_cmp(&b.0));
        let blocks = self.blocks();
        players.into_iter().find_map(|(_, middle, moving)| {
            let lobs = lob::lobs(from, middle, moving, aimed.speed, gravity).into_iter();
            let mut lobs = lobs.map(|(_, there, way)| (there, way.map(|k| k * aimed.speed)));
            let passes = |&(there, v): &([f32; 3], [f32; 3])| {
                lob::reaches(&blocks, (from, v, gravity), there, aimed.near)
            };
            lobs.find(passes).map(|(_, velocity)| velocity)
        })
    }

    /// The traps' clock at `now`, in milliseconds from the first tick (module docs).
    fn trap_clock(&mut self, now: Instant) -> u128 {
        let epoch = *self.runs.epoch.get_or_insert(now);
        now.saturating_duration_since(epoch).as_millis()
    }

    /// A cleared dungeon's trap cells at `traps` switch off or go (module docs): one block change
    /// for those still standing as placed, to every player present.
    pub(crate) fn clear_traps(&mut self, traps: &[BlockPos]) -> Vec<Outgoing> {
        let mut changes = Vec::new();
        for &pos in traps {
            let Some(cell) = self.cell_at(pos, false).filter(|_| self.is_generated(pos)) else {
                continue;
            };
            let after = match self.content().data.trap(cell.kind) {
                Some(Trap::Gate) => AIR_CELL,
                _ if block_kinds::SWITCHED_TRAPS.contains(&cell.kind) => Cell {
                    data: cell.data | block_kinds::SWITCHED_OFF,
                    ..cell
                },
                _ => continue,
            };
            if after != cell {
                self.transient.set(pos, after);
                changes.push(BlockChange {
                    pos,
                    block: self.block_at(pos),
                });
            }
        }
        if changes.is_empty() {
            return Vec::new();
        }
        self.to_all(&WorldEvent::BlocksChanged(changes))
    }

    /// The parts of `dungeon`, the run's room `room` or without one an adventure dungeon, that
    /// hold gate rows' cells among its `cells` (module docs): those cells, and its quest spots, or
    /// the dungeon's for a part with none; none for an adventure dungeon whose kit
    /// data/shadow_tower.yaml's `kits` lacks.
    pub(crate) fn gates_of(
        &self,
        dungeon: &PlacedDungeon,
        cells: &DungeonCells,
        room: Option<usize>,
    ) -> Vec<Gated> {
        let shadow = &crate::tower::TowerData::builtin().kits;
        if room.is_none() && !shadow.contains(&dungeon.kit.name) {
            return Vec::new();
        }
        let data = &self.content().data;
        let mut parts: BTreeMap<usize, Vec<BlockPos>> = BTreeMap::new();
        for &([x, y, z], part) in cells.traps() {
            let cell = cells.at(x, y, z).flatten();
            if cell.is_some_and(|cell| matches!(data.trap(cell.kind), Some(Trap::Gate))) {
                parts.entry(part).or_default().push(BlockPos::new(x, y, z));
            }
        }
        let quests = |spots: Vec<(Spot, [i32; 3])>| -> Vec<[i32; 3]> {
            let spots = spots.into_iter().filter(|(spot, _)| *spot == Spot::Quest);
            spots.map(|(_, at)| at).collect()
        };
        let all = quests(dungeon.spots());
        let parts = parts.into_iter().map(|(part, cells)| {
            let own = quests(dungeon.spots_of(part));
            let quests = if own.is_empty() { all.clone() } else { own };
            Gated { cells, quests }
        });
        parts.collect()
    }

    /// The parts of the dungeon woken at `origin` whose quests have all ended open (module docs),
    /// its elites gone ending theirs: one block change, to every player present.
    pub(crate) fn open_gates(&mut self, origin: [i32; 3]) -> Vec<Outgoing> {
        let run = self.runs.runs.get_mut(&origin);
        let Some(run) = run.filter(|run| !run.gates.is_empty()) else {
            return Vec::new();
        };
        let ents = &self.sim.ents;
        let elites = run.elites.iter();
        let gone = elites.filter(|&&(_, mob)| !ents.brain.contains_key(&mob) || ents.dead(mob));
        self.runs.ended.extend(gone.map(|&(at, _)| at));
        let ended = &self.runs.ended;
        let open = run.gates.extract_if(.., |gated| {
            !gated.quests.is_empty() && gated.quests.iter().all(|at| ended.contains(at))
        });
        let cells: Vec<BlockPos> = open.flat_map(|gated| gated.cells).collect();
        if cells.is_empty() {
            return Vec::new();
        }
        debug!(world = %self.id(), ?origin, cells = cells.len(), "a part's gates open");
        self.clear_traps(&cells)
    }

    /// What the box of the player `entity` on `feet` meets of the touch rows (module docs).
    fn touches(&self, entity: EntityId, feet: [f32; 3]) -> Met {
        let factor = self.sim.size_factor(entity);
        let (low, high) = body_box(feet, PLAYER_BOUNDS.map(|side| side * factor));
        let [low, high] = [
            low.map(|at| at - TOUCH_SKIN),
            high.map(|at| at + TOUCH_SKIN),
        ];
        let span = |axis: usize| (low[axis].floor() as i32)..=(high[axis].floor() as i32);
        let near = span(0)
            .flat_map(|x| span(1).flat_map(move |y| span(2).map(move |z| BlockPos::new(x, y, z))));
        let (blocks, open, data) = (self.blocks(), self.is_open(), &self.content().data);
        let (mut hurt, mut vanish): (Option<(f32, Duration)>, _) = (None, Vec::new());
        let mut effects = Vec::new();
        for pos in near {
            let Some(cell) = blocks.cell_at(pos, open) else {
                continue;
            };
            let Some(Trap::Touch(touch)) = data.trap(cell.kind) else {
                continue;
            };
            let (from, to) = block_kinds::touch_box(cell.kind, cell.data);
            let corner = pos.to_array().map(|at| at as f32);
            let meets = (0..3).all(|i| low[i] < corner[i] + to[i] && corner[i] + from[i] < high[i]);
            let value = block_kinds::variant(cell.data) & 7;
            match touch {
                Touch::Hit { share, repeat } => {
                    if let Some(&share) = share.get(value as usize).filter(|_| meets)
                        && hurt.is_none_or(|(most, _)| share > most)
                    {
                        hurt = Some((share, *repeat));
                    }
                }
                Touch::Vanish { after } => vanish.extend(meets.then_some((pos, *after))),
                Touch::Effect {
                    value_mask,
                    effects: by_value,
                    repeat,
                } => {
                    let picked = block_kinds::variant(cell.data) & value_mask;
                    if let Some(effect) = by_value.get(&picked).filter(|_| meets) {
                        effects.push((pos, effect.clone(), *repeat));
                    }
                }
            }
        }
        Met {
            hurt,
            vanish,
            effects,
        }
    }
}

/// What a cell of data `data` of the shooting row `trap` shoots (module docs): its prefab, the
/// period and its value's slot in it; `None` for a row or a value that shoots nothing.
fn shot_of(trap: &Trap, data: u32) -> Option<(&str, Duration, Duration)> {
    let value = block_kinds::variant(data);
    match trap {
        Trap::Line(line) => Some((&line.prefab, line.period, line.step * value)),
        Trap::Aimed(aimed) if value < aimed.values_below => {
            Some((&aimed.prefab, aimed.period, aimed.step * (value & 3)))
        }
        _ => None,
    }
}

/// How long after the clock reads `clock` the cell whose `shot` it is comes to its slot in the
/// next period (module docs).
fn next_slot((_, period, slot): (&str, Duration, Duration), clock: u128) -> Duration {
    let period = period.as_millis().max(1);
    let ms = period - clock % period + slot.as_millis();
    Duration::from_millis(u64::try_from(ms).unwrap_or(u64::MAX))
}
