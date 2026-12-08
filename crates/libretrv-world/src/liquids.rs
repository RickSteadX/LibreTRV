//! A body in a liquid, three parts of component 0x26 and the block types, all the authority's (FACT
//! 103-457).
//!
//! **The environment** (`FUN_1408f80a0`, `FUN_1408f7dc0`). At each move, and when a flow changes
//! that cell or the one below it ([`crate::flow`]), the cell at a player's feet + 0.05 gives f1 its
//! kind and f2 its data word when it holds a liquid ([`block_kinds::liquid`]), an air current (159;
//! OBSERVED, the Radiant Ruins capture: f1 159 six times, f2 the current's value, as for water) or
//! an anti-gravity block ([`ANTI_GRAVITY`], whose effect the exe's table names; OBSERVED its adds,
//! aw 1 and tf 5), else 0 and 0 (ours: the client rewrites f1 and f2 every frame). A change of kind
//! whose environment effect (`environment`) differs ends the old effect and starts the new one,
//! cast by the player, its id in f0; a change of data alone sends f2 alone and keeps the effect
//! (FACT `FUN_1408f80a0` looks at the effect on a change of kind alone; OBSERVED, the ship
//! capture). No gravity goes out: the client sets its own on a new swim mode, and only then (FACT
//! `FUN_140776e70`). A dead player's state waits for its respawn, which resets it. A mob's
//! environment effect is left out (ours: the official gives one, OBSERVED plasma's on robots, but
//! its only use is the look, at an add and an end each time a mob wades).
//!
//! **The contact** (the touch path, `FUN_1408f6ea0`). The cells a body's box, grown by
//! [`TOUCH_SKIN`], meets are looked at every frame for a player and every 0.1 s for another body
//! (`FUN_1408f7070`, `DAT_141364108`). A liquid cell newly met runs its type's enter hook (vtable
//! +0x28), and every [`STAY`] each cell still met its stay hook (+0x30; `FUN_1408f6da0`,
//! `DAT_141364100`). Each gives the body its row of data/liquids.yaml's `contact`: a player's or a
//! mob's, the variant's where the cell's value holds its bits (`Contact`), started by no one where
//! its requirements allow it (`FUN_1406bbd80` then `FUN_1406c2720` with no caster), here also where
//! the body holds no copy and the engine runs its chain whole. A copy that ended is given again at
//! the next stay (ours: the tick ends it first; OBSERVED tf, pain water's 3 s copies re-added 3.1 to
//! 4.1 s apart, n=10). Any world, the living alone (FACT: no hook reads the world). A lava-proof
//! mount's or hull's intercept, which its 0x5A ride trigger puts on, turns lava's damage into
//! nothing (FACT, `mount_lavaimmunity_effect` and `boat_lavaimmunity_effect`, 0x1B4).
//!
//! A player is looked at when it moves, at its stay, and when a flow changes a cell its box meets.
//! A mob is looked at every [`MOB_LOOK`] when it moved since its last look, else at its stay or a
//! [`STAY`] after its last look (ours: a still mob's cells are the same but for an edit or a flow).
//!
//! **Transmute blocks** (kinds 161 and 162, `FUN_140582ac0` and the targets `FUN_140582c60`
//! registers). A press (`InteractWithBlock`, the Loot key) on the authority, by a player who may
//! build there (the can-interact slot 12, `FUN_140582ba0`, a permission check; ours, a placement's
//! rules, and no protected cell), turns the cell and every cell joined to it face to face of the
//! same kind and value, at most [`TRANSMUTE_MOST`] ([`transmuted`]): the Hatch (161 value 1) opens
//! to 162 value 0 and back, the Scaffold (value 2) goes, and Melty Ice (value 3) melts into water,
//! which flows. The official marks the pressed cell and turns it 150 ms later (slot 14,
//! `FUN_140582ca0`, the map's +0xF8 with 0x96); how far the turn spreads is UNKNOWN (ours: the
//! joined cells at once, as the item texts say they go together). Where the player may not build,
//! or no block holds the target, its cell as shown goes to that player again, nothing changed.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::time::{Duration, Instant};

use libretrv_content::tables::{Readiness, prefab_key};
use serde::Deserialize;
use tracing::debug;

use crate::adventure::sky::AIR_CURRENT;
use crate::block::Block;
use crate::block_kinds;
use crate::columns::PROTECTED_CELL_BIT;
use crate::effects::{NO_CASTER, Outcome, Via};
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::guard::{self, EditCause};
use crate::instance::Instance;
use crate::motion::{PLAYER_BOUNDS, body_box};
use crate::traps::TOUCH_SKIN;

/// How far above a player's feet its cell is read (FACT `FUN_1408f7ac0`).
pub(crate) const PROBE_LIFT: f32 = 0.05;

/// The anti-gravity block's kind, which is no liquid but has an environment effect (FACT, the
/// exe's table `FUN_1400574c0`).
pub const ANTI_GRAVITY: u16 = 174;

/// Water's environment effect: the water's loop sound and the wading and splash particles (FACT,
/// the exe's table `FUN_1400574c0`, and the install's prefab).
pub const WATER_VFX: &str = "abilities/environment/water_vfx";

/// Plasma's environment effect, which acid's cells give too: plasma's loop sound and wading
/// particle (FACT, the exe's table `FUN_1400574c0`; OBSERVED on the hub's acid).
pub const PLASMA_VFX: &str = "abilities/environment/plasma_vfx";

/// The bit of a chocolate cell's value that makes it honey (FACT `FUN_1400574c0` and
/// `FUN_140557010`, the in-client word's bit 13).
const HONEY: u32 = 0x20;

/// The environment effect of a cell of `kind` and value `data` (FACT, the exe's table
/// `FUN_1400574c0`): water's for water and flowing water (19, 65); lava's for lava (67), none for
/// its flowing kind (69); pain water's (68); plasma's for plasma (70, 71) and acid (83, 84); pain
/// lava's (73); chocolate's (80, 81), honey's where the value holds [`HONEY`]; balefire's (86, 87);
/// milk's (95, 96); anti-gravity's ([`ANTI_GRAVITY`]).
fn environment(kind: u16, data: u32) -> Option<&'static str> {
    Some(match kind {
        19 | 65 => WATER_VFX,
        67 => "abilities/environment/lava_vfx",
        68 => "abilities/environment/painwater_vfx",
        70 | 71 | 83 | 84 => PLASMA_VFX,
        73 => "abilities/environment/painlava_vfx",
        80 | 81 if data & HONEY != 0 => "abilities/environment/honey_vfx",
        80 | 81 => "abilities/environment/chocolate_vfx",
        86 | 87 => "abilities/environment/balefire_vfx",
        95 | 96 => "abilities/environment/milk_vfx",
        ANTI_GRAVITY => "abilities/environment/antigravity_vfx",
        _ => return None,
    })
}

/// A player's liquid state, as its 0x26 last went out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Liquid {
    /// The liquid's kind, f1; 0 out of any.
    pub kind: u16,
    /// Its cell's data word, bits 0 to 23, f2; 0 out of any.
    pub data: u32,
    /// The environment effect the player holds there, f0; 0 on the wire for none.
    pub effect: Option<EntityId>,
}

/// How often the cells a body meets give their effects again (FACT `DAT_141364100`).
pub const STAY: Duration = Duration::from_secs(1);

/// How often the mobs' boxes are looked at (FACT `DAT_141364108`; module docs).
pub const MOB_LOOK: Duration = Duration::from_millis(100);

/// The most cells one press of a transmute block turns (ours).
pub const TRANSMUTE_MOST: usize = 1_024;

/// A liquid's row of data/liquids.yaml's `contact` (its comments say what each key is).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Contact {
    kinds: Vec<u16>,
    player: String,
    #[serde(default)]
    npc: Option<String>,
    #[serde(default)]
    variant: Option<Variant>,
    src: String,
}

/// A contact row's effects for the cells whose value holds `bits`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    bits: u32,
    player: String,
    #[serde(default)]
    npc: Option<String>,
}

impl Contact {
    /// Whether it is whole: its kinds liquids, its bits within a value's 24, every effect and the
    /// src named.
    pub(crate) fn fits(&self) -> bool {
        let named = |path: &Option<String>| path.as_ref().is_none_or(|path| !path.is_empty());
        let variant = self.variant.as_ref().is_none_or(|variant| {
            (1..=block_kinds::variant(u32::MAX)).contains(&variant.bits)
                && !variant.player.is_empty()
                && named(&variant.npc)
        });
        !self.kinds.is_empty()
            && self.kinds.iter().all(|&kind| block_kinds::liquid(kind))
            && !self.player.is_empty()
            && named(&self.npc)
            && variant
            && !self.src.is_empty()
    }

    /// Its cells' kinds.
    pub(crate) fn kinds(&self) -> &[u16] {
        &self.kinds
    }

    /// Every effect it gives, a player's and a mob's.
    pub(crate) fn effects(&self) -> impl Iterator<Item = &str> {
        let variant = self
            .variant
            .iter()
            .flat_map(|variant| [Some(&variant.player), variant.npc.as_ref()]);
        let own = [Some(&self.player), self.npc.as_ref()];
        own.into_iter().chain(variant).flatten().map(String::as_str)
    }

    /// What a cell of value `value` gives a body: a mob's when `npc`, none where the row gives
    /// mobs none.
    fn effect(&self, value: u32, npc: bool) -> Option<&str> {
        let picked = self
            .variant
            .as_ref()
            .filter(|variant| value & variant.bits != 0);
        let (player, mob) = match picked {
            Some(variant) => (&variant.player, &variant.npc),
            None => (&self.player, &self.npc),
        };
        if npc { mob.as_deref() } else { Some(player) }
    }
}

/// The contact cells a body's box meets (module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wading {
    /// The cells its box met at its last look.
    cells: BTreeSet<BlockPos>,
    /// When the cells it meets next give their effects: [`STAY`] apart from its first meeting,
    /// `None` while it meets none.
    stay_after: Option<Instant>,
}

impl Wading {
    /// Whether the cells it meets give their effects again at `now`.
    fn stays(&self, now: Instant) -> bool {
        self.stay_after.is_some_and(|at| at <= now)
    }

    /// The look at `now` that found `met`, each cell with the effect it gives: the effects of the
    /// cells it first meets, and at a stay of all it meets.
    fn look(&mut self, met: Vec<(BlockPos, String)>, now: Instant) -> BTreeSet<String> {
        let stays = self.stays(now);
        let given = met
            .iter()
            .filter(|(pos, _)| stays || !self.cells.contains(pos));
        let given = given.map(|(_, effect)| effect.clone()).collect();
        self.stay_after = match self.stay_after {
            _ if met.is_empty() => None,
            None => Some(now + STAY),
            Some(mut next) => {
                while next <= now {
                    next += STAY;
                }
                Some(next)
            }
        };
        self.cells = met.into_iter().map(|(pos, _)| pos).collect();
        given
    }
}

/// The mobs' contact cells (module docs).
#[derive(Debug, Default)]
pub(crate) struct Waders {
    /// When the mobs are next looked at.
    look_after: Option<Instant>,
    /// Each mob's cells, where its feet stood at its last look, and when it is looked at again
    /// though it stands still.
    mobs: BTreeMap<EntityId, (Wading, [f32; 3], Instant)>,
}

/// The kind and value a transmute block of `kind` and value `value` turns into, kind 0 for air
/// (FACT, the targets `FUN_140582c60` registers in `FUN_14056eca0`); `None` for any other block.
#[must_use]
pub fn transmuted(kind: u16, value: u32) -> Option<(u16, u32)> {
    match (kind, value) {
        (161, 1) => Some((162, 0)),
        (161, 2) => Some((0, 0)),
        (161, 3) => Some((19, 0)),
        (162, 0) => Some((161, 1)),
        _ => None,
    }
}

impl Instance {
    /// The liquid state of `session`'s live player where it stands, at `now`: its
    /// change, then the environment effect's end and start, to every player present; nothing when
    /// the cell's kind and data are the ones it had.
    pub(crate) fn follow_liquid(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let player = self.sim.players.get(&session);
        let Some(player) = player.filter(|player| player.death.is_none()) else {
            return Vec::new();
        };
        let (entity, was, feet) = (player.entity, player.liquid, player.position);
        let read =
            |kind: u16| block_kinds::liquid(kind) || [AIR_CURRENT, ANTI_GRAVITY].contains(&kind);
        let cell = Position::new(feet.x, feet.y + PROBE_LIFT, feet.z)
            .block()
            .and_then(|pos| self.cell_at(pos, self.is_open()))
            .filter(|cell| read(cell.kind));
        let (kind, data) = cell.map_or((0, 0), |cell| (cell.kind, block_kinds::variant(cell.data)));
        if (kind, data) == (was.kind, was.data) {
            return Vec::new();
        }
        let mut effect = was.effect;
        let mut effects = Vec::new();
        let swaps = environment(kind, data) != environment(was.kind, was.data);
        if kind != was.kind && swaps {
            effects = self.sim.end_effects(was.effect.into_iter().collect(), true);
            effect = None;
            if let Some(prefab) = environment(kind, data) {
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

    /// The contact cells the box of `session`'s player meets at `now` (module docs): the effects
    /// they give it, to every player present.
    pub(crate) fn follow_wading(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.sim.players.get(&session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let met = if player.in_play() {
            self.wades(self.player_box(entity, player.position), false)
        } else {
            Vec::new()
        };
        let Some(player) = self.sim.players.get_mut(&session) else {
            return Vec::new();
        };
        let given = player.wading.look(met, now);
        self.give_wading(entity, given, now)
    }

    /// The box of the player `entity` with its feet on `feet`, its size's.
    fn player_box(&self, entity: EntityId, feet: Position) -> ([f32; 3], [f32; 3]) {
        let factor = self.sim.size_factor(entity);
        body_box(feet.to_array(), PLAYER_BOUNDS.map(|side| side * factor))
    }

    /// The players whose box, grown by [`TOUCH_SKIN`], meets one of `changed` (a flow's cells).
    pub(crate) fn wading_into(&self, changed: &HashSet<BlockPos>) -> Vec<SessionId> {
        let players = self.sim.players.iter().filter(|(_, player)| {
            let (low, high) = self.player_box(player.entity, player.position);
            let meets = |pos: &BlockPos| {
                let corner = pos.to_array().map(|at| at as f32);
                (0..3).all(|i| {
                    low[i] - TOUCH_SKIN < corner[i] + 1.0 && corner[i] < high[i] + TOUCH_SKIN
                })
            };
            changed.iter().any(meets)
        });
        players.map(|(&session, _)| session).collect()
    }

    /// The stays due by `now` of the players, and the mobs' looks (module docs): the effects
    /// their cells give them.
    pub(crate) fn tick_wading(&mut self, now: Instant) -> Vec<Outgoing> {
        let players = self.sim.players.iter();
        let due = players.filter(|(_, player)| player.wading.stays(now));
        let due: Vec<SessionId> = due.map(|(&session, _)| session).collect();
        let mut events: Vec<Outgoing> = (due.into_iter())
            .flat_map(|session| self.follow_wading(session, now))
            .collect();
        if self.waders.look_after.is_some_and(|at| at > now) {
            return events;
        }
        self.waders.look_after = Some(now + MOB_LOOK);
        let ents = &self.sim.ents;
        let living = |id: &EntityId| ents.brain.contains_key(id) && !ents.dead(*id);
        self.waders.mobs.retain(|id, _| living(id));
        let mobs = ents.brain.iter().filter(|&(id, _)| living(id));
        let looks = mobs.filter_map(|(&id, mind)| {
            let feet = mind.ai.position(now);
            let kept = self.waders.mobs.get(&id);
            let due = kept.is_none_or(|(wading, was, again)| {
                *was != feet || *again <= now || wading.stays(now)
            });
            due.then(|| (id, feet, mind.ai.bounds()))
        });
        let looks: Vec<_> = looks.collect();
        for (id, feet, bounds) in looks {
            let met = self.wades(body_box(feet, bounds), true);
            let (wading, was, again) = self
                .waders
                .mobs
                .entry(id)
                .or_insert_with(|| (Wading::default(), feet, now));
            (*was, *again) = (feet, now + STAY);
            let given = wading.look(met, now);
            events.extend(self.give_wading(id, given, now));
        }
        events
    }

    /// The contact cells the box from `low` to `high` meets, grown by [`TOUCH_SKIN`], each with
    /// the effect it gives a player, or a mob's where `npc`.
    fn wades(&self, (low, high): ([f32; 3], [f32; 3]), npc: bool) -> Vec<(BlockPos, String)> {
        let [low, high] = [
            low.map(|at| at - TOUCH_SKIN),
            high.map(|at| at + TOUCH_SKIN),
        ];
        let span = |axis: usize| (low[axis].floor() as i32)..=(high[axis].floor() as i32);
        let near = span(0)
            .flat_map(|x| span(1).flat_map(move |y| span(2).map(move |z| BlockPos::new(x, y, z))));
        let (blocks, open) = (self.blocks(), self.is_open());
        let liquids = self.content().data.liquids();
        let mut met = Vec::new();
        for pos in near {
            let corner = pos.to_array().map(|at| at as f32);
            let meets = (0..3).all(|i| low[i] < corner[i] + 1.0 && corner[i] < high[i]);
            let Some(cell) = blocks.cell_at(pos, open).filter(|_| meets) else {
                continue;
            };
            let value = block_kinds::variant(cell.data);
            let effect = liquids
                .contact(cell.kind)
                .and_then(|row| row.effect(value, npc));
            met.extend(effect.map(|effect| (pos, effect.to_owned())));
        }
        met
    }

    /// Each of `effects` on `holder` at `now`, by no one, that it does not hold and whose chain
    /// the engine runs whole: what the players are told.
    fn give_wading(
        &mut self,
        holder: EntityId,
        effects: BTreeSet<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for effect in effects {
            let key = prefab_key(&effect);
            let held = self.sim.effects.on(holder).any(|held| held.prefab == key);
            if held || !Readiness::of_chain(&key, &self.content().prefabs).chain_ready() {
                continue;
            }
            let applied = self
                .sim
                .apply((holder, NO_CASTER, None), &key, Via::Applier, now);
            let mut own = Vec::new();
            if let Some(&Outcome::Added(id)) = applied.outcome() {
                self.sim.run_own_rules(id, &mut own);
            }
            events.extend(applied.events);
            events.extend(own);
            events.extend(self.run_spawns(applied.spawns, now));
        }
        events
    }

    /// `session`'s player pressed the cell at `pos` (module docs): where a transmute block shows
    /// there, it and the cells joined to it turned, told to every player present, or where it may
    /// not be turned, its cell as shown sent to that player again; `None` for any other cell, or
    /// a player not here.
    pub(crate) fn press_transmute(
        &mut self,
        session: SessionId,
        pos: BlockPos,
    ) -> Option<Vec<Outgoing>> {
        let account = self.sim.players.get(&session)?.account;
        let open = self.is_open();
        let cell = self.cell_at(pos, open)?;
        let value = block_kinds::variant(cell.data);
        let (kind, to_value) = transmuted(cell.kind, value)?;
        let to = self.block_of(kind, to_value);
        let joins = |instance: &Self, at: BlockPos| {
            let cell = instance.cell_at(at, open);
            let same = cell.filter(|joined| {
                joined.kind == cell.map_or(0, |cell| cell.kind)
                    && block_kinds::variant(joined.data) == value
                    && joined.data & PROTECTED_CELL_BIT == 0
            });
            let rules = instance.rules();
            same.and_then(|_| guard::authorize_block(&rules, account, at, EditCause::Place).ok())
        };
        let (Some(to), Some(_)) = (to, joins(self, pos)) else {
            debug!(world = %self.id(), %pos, "a transmute block pressed where it may not turn; sent again");
            let change = BlockChange {
                pos,
                block: self.block_at(pos),
            };
            return Some(vec![Outgoing::new(
                session,
                WorldEvent::BlocksChanged(vec![change]),
            )]);
        };
        let (mut seen, mut queue) = (BTreeSet::from([pos]), VecDeque::from([pos]));
        let mut changes = Vec::new();
        while let Some(at) = queue.pop_front() {
            let Some(permit) = joins(self, at) else {
                continue;
            };
            if !self.write_block(&permit, to) {
                continue;
            }
            changes.push(BlockChange { pos: at, block: to });
            let [x, y, z] = [at.x, at.y, at.z];
            let faces = [
                (x - 1, y, z),
                (x + 1, y, z),
                (x, y - 1, z),
                (x, y + 1, z),
                (x, y, z - 1),
                (x, y, z + 1),
            ];
            for (x, y, z) in faces {
                let next = BlockPos::new(x, y, z);
                if seen.len() < TRANSMUTE_MOST && seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        debug!(world = %self.id(), %pos, cells = changes.len(), kind, "transmute blocks turned");
        Some(self.tell_changes(changes, None))
    }

    /// The block whose cell is of `kind` and `value`, air for kind 0: the palette's, else the
    /// first block item's.
    pub(crate) fn block_of(&self, kind: u16, value: u32) -> Option<Block> {
        if kind == 0 {
            return Some(Block::Air);
        }
        let blocks = &self.content().blocks;
        let found = blocks
            .palette_block(kind.into(), 0, value.into())
            .or_else(|| {
                let cell = |id| blocks.material(id).and_then(crate::columns::material_cell);
                let fits =
                    |id| cell(id).is_some_and(|cell| (cell.kind, cell.data) == (kind, value));
                blocks.iter().map(|entry| entry.id).find(|&id| fits(id))
            });
        found.map(Block::Palette)
    }
}
