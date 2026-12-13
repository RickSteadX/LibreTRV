//! The explorer (G2a, plan §2): a player in a world of `explorer.yaml worlds` (the caves, type 16).
//!
//! - **Join.** Its sheet's maximum health becomes the G.A.S. battery, stat 36 (FACT `FUN_1408c0ff0`),
//!   over the base array's G.A.S., N-Charge and N-Charge regen, with the two `discoverymod` rows;
//!   its health is the whole battery. Nothing is told: its own entity, built after the join, shows
//!   it all ([`own_parts`], the parts trvd's builder puts on it, the fixed module slots bound by
//!   item).
//! - **What it goes without** ([`stripped`]): the bar's items at the slot types its 0x14 f7 locks
//!   (shown locked where they have an item core, never begun nor worn) and the worn sources of
//!   `strip` (its class's own, its equipment's, its gems' and their swaps); trvd's worn list and
//!   usable bar leave them out (OBSERVED entry.md §7.5-§7.6).
//! - **SetMode 3** (FACT exe.md §2.1: it cannot be left in a cave) is answered by one own update
//!   `setmode.answer_ms` after the tick that saw it, no event ([`tick`]).
//! - **G.A.S. as health.** No regen (its HealthRegen row), no save, no knockout refill
//!   (`instance::hits`); a stat-36 change rescales it to `floor(h × new / old)`, at least 1, one
//!   `SetHealthLocal` for the removals' step and one for the additions' (`restated`, FACT
//!   `FUN_1408c25c0`), and a stat-42 change rescales N-Charge ([`super::ncharge::rescale`]). The
//!   current N-Charge and G.A.S. go out in its own 0x02 f21 and f22 every `publish_ms`, each only
//!   when it changed.
//! - **Death.** [`gas_damage`] at or below 0 is the drain kind's frame (`death.drain_kind`) and its
//!   next one `death.next_frame_ms` later, or another kind's one frame; a hit's death in a cave
//!   (`Sim::fell`, `death_handling`) gets the hit kind's tail at the next tick ([`died`]). Each
//!   tells the cave [`CaveEvent::Died`] and calls `visits::cave_exit(Death)` (G1 sends it home).
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use libretrv_content::tables::Modifier;

use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Death, Instance, Sim};
use crate::inventory::ContainerKind;
use crate::stats::{MAX_EXPLORATION, Source, StatChange};

use super::events::{CaveEvent, CaveExit};
use super::hooks::DeathHandling;
use super::ncharge::NCHARGE_STAT;

/// data/geode/explorer.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplorerData {
    /// Where its values come from.
    pub src: String,
    /// The world types whose players explore.
    pub worlds: Vec<i64>,
    /// The base array's values an explorer's sheet takes, by stat.
    pub base: BTreeMap<usize, f32>,
    /// The `discoverymod` rows, in key order.
    pub rows: Vec<Row>,
    /// The own entity's parts.
    pub parts: PartsData,
    /// The fixed module slot types and where each finds its module.
    pub fixed_types: FixedTypes,
    /// SetMode's answer.
    pub setmode: SetModeData,
    /// The cadence of the 0x02 f21/f22 publish.
    pub publish_ms: u64,
    /// The death frames.
    pub death: DeathData,
    /// The worn sources an explorer goes without.
    pub strip: Vec<Stripped>,
}

/// A source of worn effects an explorer goes without (explorer.yaml `strip`; the bar's items at
/// `parts.locked_slots` go too, [`stripped`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stripped {
    /// The class's own effects (its f30).
    Class,
    /// The equipment's effects.
    Equipment,
    /// The socketed gems' abilities.
    Gems,
}

/// A stat row of 0x0E (the exe's `ModData`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// Field 0, the stat.
    pub stat: i64,
    /// Field 1, the operation.
    pub op: i64,
    /// Field 2, the amount.
    pub value: f32,
    /// Field 3, the label.
    pub label: String,
    /// The context flags, field 5.
    pub f5: i64,
}

impl Row {
    fn modifier(&self) -> Modifier {
        Modifier {
            stat: self.stat,
            op: self.op,
            amount: self.value,
            label: self.label.clone(),
            flags: self.f5,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }
    }
}

/// The own entity's explorer parts (explorer.yaml `parts`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartsData {
    /// 0x02 f5.
    pub energy: f32,
    /// 0x02 f12.
    pub death_save_off: i64,
    /// 0x22 f2.
    pub fall_check: i64,
    /// 0xA2 f6.
    pub conveyance: Vec<i64>,
    /// The keys of 0x14 f7, each `{f0: 1}`.
    pub locked_slots: Vec<i64>,
    /// 0x35C.
    pub loadout: LoadoutPart,
    /// 0x37C f0 and f1.
    pub tier: [i64; 2],
}

/// 0x35C's fields 0, 4 and 5.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadoutPart {
    /// Field 0, explorer on.
    pub on: bool,
    /// Field 4.
    pub f4: bool,
    /// Field 5, the unlocked module slots.
    pub slots: i64,
}

/// The fixed module slot types of 0x84 f0 (explorer.yaml `fixed_types`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedTypes {
    /// Bound from the discovery bag (0x374).
    pub from_discovery: Vec<i64>,
    /// Bound from the equipped modules (0x3AA).
    pub from_equipped: Vec<i64>,
    /// Bound by the loadout's choice ([`super::loadout::bindings`]).
    pub from_loadout: Vec<i64>,
}

/// SetMode's answer (explorer.yaml `setmode`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetModeData {
    /// The mode answered and kept.
    pub mode: i64,
    /// How long after the tick that saw it the answer goes.
    pub answer_ms: u64,
    /// The 0x50 f1 keys it removes.
    pub attachments: Vec<u64>,
    /// 0x84 f2 element 0.
    pub hide: i64,
}

/// The death frames (explorer.yaml `death`).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeathData {
    /// The drain's hit kind.
    pub drain_kind: i64,
    /// How long after the drain death its tail goes.
    pub next_frame_ms: u64,
    /// The dead bit of 0x84 f2 element 0.
    pub hide: i64,
    /// 0x0A f11.
    pub collision: i64,
}

fn data() -> &'static ExplorerData {
    &super::GeodeData::builtin().explorer
}

/// A player's explorer state, on its record while it explores.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Explorer {
    /// Its battery and tier ([`super::drain`], G2b).
    pub(crate) battery: super::drain::Battery,
    /// The tick that first saw its mode at SetMode's, until the answer went.
    mode_seen: Option<Instant>,
    /// Whether SetMode was answered.
    answered: bool,
    /// Its 0x84 f2 element 0 as last told.
    hide: i64,
    /// When the next publish is due.
    publish_at: Option<Instant>,
    /// The N-Charge and the G.A.S. its client was last told (0x02 f21, f22).
    published: (f32, f64),
    /// Its thrust while its Rocket Boots run (G2c, [`super::ncharge`]).
    pub(crate) thrust: Option<super::ncharge::Thrust>,
    /// Its fall's start and footing (G2c, [`super::falls`]).
    pub(crate) fall: super::falls::Fall,
    /// When the drain death's next frame is due.
    after_death: Option<Instant>,
    /// Whether its death was told.
    dead: bool,
}

/// An explorer's own wire item ([`WorldEvent::Explorer`]).
#[derive(Debug, Clone, PartialEq)]
pub enum ExplorerEvent {
    /// `SetHealthLocal` of `player`'s G.A.S., whole (to every player present).
    Health {
        /// The explorer.
        player: EntityId,
        /// Its G.A.S.
        health: i64,
    },
    /// A hit of `kind` on `player` (to every player present): `DamageReceived (0, 0, source,
    /// kind)`, `source` the player itself, or 0 when `drained`, then the drain's
    /// `SetHitInvincibility (2)`, then `CancelFishing`.
    Hit {
        /// The explorer.
        player: EntityId,
        /// The hit's kind.
        kind: i64,
        /// Whether the drain's.
        drained: bool,
    },
    /// One update of `player`'s own entity (to the player).
    Own {
        /// The explorer.
        player: EntityId,
        /// Its parts.
        update: OwnUpdate,
    },
}

/// The parts of one own update, in its wire order: 0x02, 0x50, 0x84, 0x5E, 0x0A, 0x37C.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnUpdate {
    /// 0x02 f12.
    pub death_save_off: Option<i64>,
    /// 0x02 f21, the current N-Charge.
    pub ncharge: Option<f32>,
    /// 0x02 f22, the current G.A.S.
    pub gas: Option<f64>,
    /// 0x50 f1 keys removed.
    pub detached: Vec<u64>,
    /// 0x84 f2 element 0.
    pub hide: Option<i64>,
    /// 0x5E f1.
    pub mode: Option<i64>,
    /// 0x0A f11.
    pub collision: Option<i64>,
    /// 0x37C f0 and f1, the tier and the one before (G2b's tier frame).
    pub tier: Option<[i64; 2]>,
}

/// The own entity's explorer parts ([`own_parts`]), for trvd's builder to put on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnParts {
    /// 0x02 f5 (f22 is its health).
    pub energy: f32,
    /// 0x02 f12.
    pub death_save_off: i64,
    /// 0x02 f21, the current N-Charge.
    pub ncharge: f32,
    /// 0x22 f2.
    pub fall_check: i64,
    /// 0xA2 f6.
    pub conveyance: Vec<i64>,
    /// 0x14 f7's keys.
    pub locked_slots: Vec<i64>,
    /// 0x35C f0, f4, f5.
    pub loadout: (bool, bool, i64),
    /// 0x37C f0, f1.
    pub tier: [i64; 2],
    /// 0x84 f0's fixed slot types and the global slot each binds (−1 for none), in type order; a
    /// discovery type with no held item is not among them ([`own_parts`]).
    pub bindings: Vec<(usize, i64)>,
    /// The bound 0x374 items as the entry shows them over their prefabs: 0x82 f0 and the 0x382
    /// entries ([`super::loadout::entry_modules`], G8a).
    pub modules: Vec<super::loadout::ModulePatch>,
    /// The companion's 0x3AA slot and its follower, the item's 0x378 f1
    /// ([`super::companion::entry_named`], G8b).
    pub companion: Option<(usize, EntityId)>,
}

/// What `session`'s explorer goes without in its cave: the bar's items at the slot types its 0x14
/// f7 locks (`parts.locked_slots`, FACT `FUN_140670a60`) and the worn sources of `strip`; `None`
/// for a player not exploring.
#[must_use]
pub fn stripped(
    instance: &Instance,
    session: SessionId,
) -> Option<(&'static [i64], &'static [Stripped])> {
    let player = instance.sim.players.get(&session)?;
    player.explorer.as_ref()?;
    let data = data();
    Some((&data.parts.locked_slots, &data.strip))
}

/// `session`'s player joined at `now`: in a world of `worlds`, an explorer, whole.
pub fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let data = data();
    if !data.worlds.contains(&instance.sim.world_type) {
        return Vec::new();
    }
    let sim = &mut instance.sim;
    let Some(player) = sim.players.get_mut(&session) else {
        return Vec::new();
    };
    player.stats.explore(true);
    for (&stat, &value) in &data.base {
        player.stats.set_base(stat, value);
    }
    let rows = data.rows.iter().map(Row::modifier).collect();
    player.stats.set(Source::Explorer, rows);
    let max = player.stats.max_health();
    let ncharge = player.stats.value(NCHARGE_STAT);
    if let Some(vitals) = sim.ents.vitals.get_mut(&player.entity) {
        vitals.set_gas(max, max);
    }
    player.explorer = Some(Explorer {
        publish_at: Some(now + Duration::from_millis(data.publish_ms)),
        published: (ncharge, max),
        ..Explorer::default()
    });
    Vec::new()
}

/// Whether `session`'s player, killed in a cave, dies the cave's way: an explorer's.
pub(crate) fn death_handling(sim: &mut Sim, session: SessionId, at: [f32; 3]) -> DeathHandling {
    let _ = at;
    match sim.players.get(&session) {
        Some(player) if player.explorer.is_some() => DeathHandling::Handled,
        _ => DeathHandling::Default,
    }
}

/// `session`'s player died of a hit at `at` (`Sim::fell`; its `PlayerHurt` told the hit), noted
/// before the tick at `now`: the hit kind's tail, the dead hide bit and collision mask.
pub fn died(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = at;
    let Some((entity, hide)) = dying(instance, session) else {
        return Vec::new();
    };
    let tail = dead_tail(hide);
    let mut events = vec![own(session, entity, tail)];
    events.extend(gone(instance, session, "hit", now));
    events
}

/// `amount` of G.A.S. taken from `session`'s player by a hit of `kind` at `now` (G2b's drain,
/// G2c's falls, G6's clouds): its `SetHealthLocal`, with `DamageReceived` and `CancelFishing`
/// unless the drain's; at or below 0 its death frame instead. Nothing for one not exploring or
/// dead.
pub fn gas_damage(
    instance: &mut Instance,
    session: SessionId,
    amount: f64,
    kind: i64,
    now: Instant,
) -> Vec<Outgoing> {
    let data = data();
    let present: Vec<SessionId> = instance.sessions().collect();
    let sim = &mut instance.sim;
    let Some(player) = sim.players.get_mut(&session) else {
        return Vec::new();
    };
    let Some(explorer) = player.explorer.as_ref().filter(|e| !e.dead) else {
        return Vec::new();
    };
    let Some(vitals) = sim.ents.vitals.get_mut(&player.entity) else {
        return Vec::new();
    };
    let entity = player.entity;
    let hide = explorer.hide;
    let left = (vitals.now() - amount.max(0.0)).max(0.0);
    vitals.set_gas(left, vitals.max);
    let drained = kind == data.death.drain_kind;
    let to_all = |event: ExplorerEvent| {
        (present.iter()).map(move |&to| Outgoing::new(to, WorldEvent::Explorer(event.clone())))
    };
    let mut events: Vec<Outgoing> = to_all(ExplorerEvent::Health {
        player: entity,
        health: left as i64,
    })
    .collect();
    if left > 0.0 {
        if !drained {
            events.extend(to_all(ExplorerEvent::Hit {
                player: entity,
                kind,
                drained,
            }));
        }
        return events;
    }
    player.death = Some(Death::at(now));
    player.died_at = Some(now);
    events.extend(to_all(ExplorerEvent::Hit {
        player: entity,
        kind,
        drained,
    }));
    if drained {
        // The drain's: f12 again, the tail at the next frame (`tick`).
        let f12 = OwnUpdate {
            death_save_off: Some(data.parts.death_save_off),
            ..OwnUpdate::default()
        };
        events.push(own(session, entity, f12));
    } else {
        events.push(own(session, entity, dead_tail(hide)));
    }
    if let Some(explorer) = player.explorer.as_mut() {
        explorer.dead = true;
        let next = Duration::from_millis(data.death.next_frame_ms);
        explorer.after_death = drained.then_some(now + next);
    }
    events.extend(gone(
        instance,
        session,
        if drained { "gas" } else { "hit" },
        now,
    ));
    events
}

/// The explorers' clock at `now`: SetMode's answer, the drain death's next frame, the publish.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let data = data();
    let sessions: Vec<SessionId> = instance.sessions().collect();
    let mut events = Vec::new();
    for session in sessions {
        let gas = (instance.sim.players.get(&session))
            .and_then(|player| instance.sim.ents.vitals.get(&player.entity))
            .map(|vitals| vitals.now());
        let ncharge = super::ncharge::current(instance, session) as f32;
        let Some(player) = instance.sim.players.get_mut(&session) else {
            continue;
        };
        let (entity, mode) = (player.entity, player.mode);
        let Some(explorer) = player.explorer.as_mut() else {
            continue;
        };
        if !explorer.answered && !explorer.dead && mode == data.setmode.mode {
            let seen = *explorer.mode_seen.get_or_insert(now);
            if now >= seen + Duration::from_millis(data.setmode.answer_ms) {
                explorer.answered = true;
                explorer.hide = data.setmode.hide;
                let answer = OwnUpdate {
                    detached: data.setmode.attachments.clone(),
                    hide: Some(data.setmode.hide),
                    mode: Some(data.setmode.mode),
                    ..OwnUpdate::default()
                };
                events.push(own(session, entity, answer));
            }
        }
        if explorer.after_death.is_some_and(|at| now >= at) {
            explorer.after_death = None;
            events.push(own(session, entity, dead_tail(explorer.hide)));
        }
        if explorer.publish_at.is_some_and(|at| now >= at) {
            explorer.publish_at = Some(now + Duration::from_millis(data.publish_ms));
            let gas = gas.unwrap_or(explorer.published.1);
            let told = OwnUpdate {
                ncharge: (ncharge != explorer.published.0).then_some(ncharge),
                gas: (gas != explorer.published.1).then_some(gas),
                ..OwnUpdate::default()
            };
            if told != OwnUpdate::default() {
                explorer.published = (ncharge, gas);
                events.push(own(session, entity, told));
            }
        }
    }
    events
}

/// What a stat-36 or stat-42 change of `session`'s explorer is measured from
/// ([`before_restat`], [`restated`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Before {
    max: f64,
    health: f64,
    ncharge: f32,
}

/// [`Before`] of `session`'s player, `None` for one not exploring.
pub(crate) fn before_restat(instance: &Instance, session: SessionId) -> Option<Before> {
    let player = instance.sim.players.get(&session)?;
    player.explorer.as_ref()?;
    let vitals = instance.sim.ents.vitals.get(&player.entity)?;
    Some(Before {
        max: player.stats.max_health(),
        health: vitals.now(),
        ncharge: player.stats.value(NCHARGE_STAT),
    })
}

/// `session`'s explorer's stats changed by `change` from `before`, at `now` (the stat listener,
/// FACT `FUN_1408c25c0`): a new stat 36 rescales its living G.A.S. by `new / old`, floored and
/// at least 1, one `SetHealthLocal` after the removals and one after the additions (a companion
/// swap's two, OBSERVED A1); a new stat 42 is N-Charge's to rescale.
pub(crate) fn restated(
    instance: &mut Instance,
    session: SessionId,
    before: Before,
    change: &StatChange,
    now: Instant,
) -> Vec<Outgoing> {
    let present: Vec<SessionId> = instance.sessions().collect();
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let (entity, max, ncharge) = (
        player.entity,
        player.stats.max_health(),
        player.stats.value(NCHARGE_STAT),
    );
    let added: Vec<u64> = change.added.iter().map(|(key, _)| *key).collect();
    let between = f64::from(player.stats.value_without(MAX_EXPLORATION, &added));
    let mut events = Vec::new();
    if max != before.max && before.health > 0.0 {
        let (mut health, mut was) = (before.health, before.max);
        for step in [between, max] {
            if step == was || step <= 0.0 || was <= 0.0 {
                continue;
            }
            health = (health * step / was).floor().max(1.0);
            was = step;
            let event = ExplorerEvent::Health {
                player: entity,
                health: health as i64,
            };
            events.extend(
                (present.iter()).map(|&to| Outgoing::new(to, WorldEvent::Explorer(event.clone()))),
            );
        }
        if let Some(vitals) = instance.sim.ents.vitals.get_mut(&entity) {
            vitals.set_gas(health, max);
        }
    }
    if ncharge != before.ncharge {
        let (old, new) = (f64::from(before.ncharge), f64::from(ncharge));
        events.extend(super::ncharge::rescale(instance, session, old, new, now));
    }
    events
}

/// The own entity's explorer parts of `session`'s player, `None` for one not exploring: the
/// fixed module slots bound to the global slot of the item whose 0x82 is their type, in the
/// discovery bag or the equipped modules, and the loadout's own (G8a). A discovery type no held
/// item has is left out, so it keeps the binding the entity has: the exe's re-registration binds
/// only the discovery items it finds (FACT `FUN_14066ff10`), so a player without Rocket Boots
/// keeps its jump (slot type 40) on the bar's jump.
#[must_use]
pub fn own_parts(instance: &Instance, session: SessionId) -> Option<OwnParts> {
    let data = data();
    let player = instance.sim.players.get(&session)?;
    player.explorer.as_ref()?;
    let items = &instance.content().items;
    let held = |kind: ContainerKind, slot_type: i64| -> Option<i64> {
        let (base, _) = kind.global_range()?;
        let held = player
            .inventory
            .container(kind)
            .into_iter()
            .flat_map(|c| c.slots());
        let found = held.enumerate().find(|(_, slot)| {
            let def = slot.and_then(|slot| items.get(&slot.item.prefab));
            let equip = def.and_then(|def| def.equip.as_ref());
            equip.is_some_and(|equip| equip.slot_type == slot_type)
        });
        found.map(|(at, _)| base + at as i64)
    };
    let bound = |kind: ContainerKind, slot_type: i64| held(kind, slot_type).unwrap_or(-1);
    let chosen = super::loadout::bindings(instance, session);
    let fixed = &data.fixed_types;
    let mut bindings: Vec<(usize, i64)> = Vec::new();
    for &slot_type in &fixed.from_discovery {
        if let Some(global) = held(ContainerKind::Discovery, slot_type) {
            bindings.push((slot_type as usize, global));
        }
    }
    for &slot_type in &fixed.from_equipped {
        bindings.push((slot_type as usize, bound(ContainerKind::Modules, slot_type)));
    }
    for &slot_type in &fixed.from_loadout {
        let at = usize::try_from(slot_type - 40).ok();
        let global = at.and_then(|at| chosen.get(at)).copied().unwrap_or(-1);
        bindings.push((slot_type as usize, global));
    }
    bindings.sort_unstable();
    let parts = &data.parts;
    Some(OwnParts {
        energy: parts.energy,
        death_save_off: parts.death_save_off,
        ncharge: super::ncharge::current(instance, session) as f32,
        fall_check: parts.fall_check,
        conveyance: parts.conveyance.clone(),
        locked_slots: parts.locked_slots.clone(),
        loadout: (
            parts.loadout.on,
            parts.loadout.f4,
            super::loadout::reliquary_slots(instance, session).unwrap_or(parts.loadout.slots),
        ),
        tier: parts.tier,
        bindings,
        modules: super::loadout::entry_modules(instance, session),
        companion: super::companion::entry_named(instance, session),
    })
}

/// The tail of a death: the dead hide bit over `hide`, the dead collision mask.
fn dead_tail(hide: i64) -> OwnUpdate {
    let death = &data().death;
    OwnUpdate {
        hide: Some(hide | death.hide),
        collision: Some(death.collision),
        ..OwnUpdate::default()
    }
}

fn own(session: SessionId, player: EntityId, update: OwnUpdate) -> Outgoing {
    Outgoing::new(
        session,
        WorldEvent::Explorer(ExplorerEvent::Own { player, update }),
    )
}

/// `session`'s explorer marked dead once: its entity and hide mask, `None` for one not
/// exploring or already dead.
fn dying(instance: &mut Instance, session: SessionId) -> Option<(EntityId, i64)> {
    let player = instance.sim.players.get_mut(&session)?;
    let entity = player.entity;
    let explorer = player.explorer.as_mut()?;
    if explorer.dead {
        return None;
    }
    explorer.dead = true;
    Some((entity, explorer.hide))
}

/// The cave told of `session`'s death of `cause`, then its exit by death (G1's to carry out).
fn gone(instance: &mut Instance, session: SessionId, cause: &str, now: Instant) -> Vec<Outgoing> {
    if let Some(cave) = instance.geode_mut() {
        cave.tell(
            session,
            CaveEvent::Died {
                cause: cause.to_owned(),
            },
        );
    }
    super::visits::cave_exit(instance, session, CaveExit::Death, now)
}

/// [`gas_damage`] of `session`'s player in its world: trvd's door (G2b, G2c and G6 call
/// [`gas_damage`] from their own ticks); nothing for a player in no world.
pub fn take_gas(
    registry: &mut crate::Registry,
    session: SessionId,
    amount: f64,
    kind: i64,
    now: Instant,
) -> Vec<Outgoing> {
    match registry.located_mut(session) {
        Ok(instance) => gas_damage(instance, session, amount, kind, now),
        Err(_) => Vec::new(),
    }
}
