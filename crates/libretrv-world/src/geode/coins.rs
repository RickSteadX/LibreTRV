//! A cave's crystal coins (G5): G3's coin sites ([`super::ground::CaveSites`]), taken by walking
//! over them, and their reveal entries. What a coin gives is data/delves/coins.yaml's row of its
//! prefab past the file's `prefix`, the powerup's pickup tuning.yaml's.
//!
//! A coin's block entity holds an entry per player entity, `{f0 shown, f1 collectable}` (FACT the
//! element, `FUN_140557250`): with none a coin is shown and collectable unless hidden (its value's
//! bits 22-23), `(1, 1)` is a revealed hidden coin (the Thumper's, G10b, [`reveal`]) and `(0, 0)`
//! one taken (FACT `FUN_140557840`; OBSERVED gap-2-9 §9.3: 29 of 29 unrevealed hidden coins
//! stayed untaken). A move whose segment, the feet lifted by coins.yaml's `lift`, passes within
//! `reach` of a coin's centre that the rule lets its player take claims it; coins.yaml's
//! `delays_ms.spawn` later its drops fall at the cell's centre and collect themselves, the
//! claim's charge counted ([`super::gather`]), the powerup held for its pickup, and the coin's
//! entry for the player becomes `(0, 0)` in that tick, told to the claimer alone.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::binfab::{self, Element, Field, Object, Value};
use libretrv_store::WorldId;

use super::gather::GatherState;
use crate::delves::DelveData;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;
use crate::inventory::ItemData;
use crate::loot::{ItemStack, LootCube, toss};
use crate::registry::Registry;

/// One player's entry on a coin: whether it is shown and collectable to it.
type Entry = (EntityId, bool, bool);

/// What a cave keeps of its coins, and its gathering's clock ([`GatherState`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoinState {
    /// Whether `cells` holds the sites.
    indexed: bool,
    /// Each coin by its cell: its prefab and whether it is hidden.
    cells: BTreeMap<[i32; 3], (String, bool)>,
    /// Each coin's entries, in the order they were written.
    entries: BTreeMap<[i32; 3], Vec<Entry>>,
    /// Each player's last place, the start of its next move's segment.
    last: BTreeMap<SessionId, [f32; 3]>,
    /// The gathering's clock (G5).
    pub(crate) gather: GatherState,
}

impl CoinState {
    /// The entry of `player` on the coin at `cell`, `None` for none.
    #[must_use]
    pub fn entry(&self, cell: [i32; 3], player: EntityId) -> Option<(bool, bool)> {
        let entries = self.entries.get(&cell)?;
        let entry = entries.iter().find(|(who, ..)| *who == player)?;
        Some((entry.1, entry.2))
    }

    /// Writes `player`'s entry on the coin at `cell`.
    fn set(&mut self, cell: [i32; 3], player: EntityId, (shown, collectable): (bool, bool)) {
        let entries = self.entries.entry(cell).or_default();
        match entries.iter_mut().find(|(who, ..)| *who == player) {
            Some(entry) => *entry = (player, shown, collectable),
            None => entries.push((player, shown, collectable)),
        }
    }

    /// Whether `player` may take the coin at `cell` (module docs).
    fn takes(&self, cell: [i32; 3], player: EntityId) -> bool {
        let Some((_, hidden)) = self.cells.get(&cell) else {
            return false;
        };
        match self.entry(cell, player) {
            Some((shown, collectable)) => shown && collectable,
            None => !hidden,
        }
    }

    /// The coin's block entity: its prefab, then its entries.
    fn body(&self, cell: [i32; 3]) -> Option<Vec<u8>> {
        let (prefab, _) = self.cells.get(&cell)?;
        let entries = self.entries.get(&cell).map_or(&[][..], Vec::as_slice);
        Some(coin_body(prefab, entries))
    }
}

/// The block entity of a coin of `prefab` with `entries` (module docs; the layout
/// [`crate::minigame::coin_body`] writes, each entry's two bools its own).
fn coin_body(prefab: &str, entries: &[Entry]) -> Vec<u8> {
    let flag = |number, on: bool| Field {
        number,
        value: Value::Varint(u64::from(on)),
    };
    let entry = |&(who, shown, collectable): &Entry| {
        let id = i64::try_from(who.0).unwrap_or(i64::MAX);
        let element = Object {
            fields: vec![flag(0, shown), flag(1, collectable)],
        };
        (
            ((id << 1) ^ (id >> 63)).cast_unsigned(),
            Value::Object(element),
        )
    };
    let s0 = Object {
        fields: vec![Field {
            number: 6,
            value: Value::Bytes(prefab.as_bytes()),
        }],
    };
    let s1 = Object {
        fields: vec![Field {
            number: 0,
            value: Value::IntMap {
                entries: entries.iter().map(entry).collect(),
                element: Element::Composite(2),
                header_extra: [0, 0],
            },
        }],
    };
    binfab::encode_sections(&[s0, s1])
}

/// The cave's coin state, its sites indexed; `None` outside a cave.
fn state(instance: &mut Instance) -> Option<&mut CoinState> {
    let cave = instance.geode.as_mut()?;
    if !cave.coins.indexed {
        // The crystal coins: those coins.yaml has a row for (the eggs are G7b's).
        let data = &DelveData::builtin().coins;
        let row = |prefab: &str| {
            prefab
                .strip_prefix(data.prefix.as_str())
                .is_some_and(|name| data.coins.contains_key(name))
        };
        let coins = cave.sites.coins.iter().filter(|site| row(&site.prefab));
        let coins = coins.map(|site| (site.cell, (site.prefab.clone(), site.hidden)));
        cave.coins.cells.extend(coins);
        cave.coins.indexed = true;
    }
    Some(&mut cave.coins)
}

/// The distance from `p` to the segment from `a` to `b`.
fn off_segment(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> f32 {
    let ab = [0, 1, 2].map(|i| b[i] - a[i]);
    let ap = [0, 1, 2].map(|i| p[i] - a[i]);
    let dot = |u: [f32; 3], v: [f32; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let long = dot(ab, ab);
    let t = if long > 0.0 {
        (dot(ap, ab) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let off = [0, 1, 2].map(|i| ap[i] - ab[i] * t);
    dot(off, off).sqrt()
}

/// `session`'s player walked to `to` at `now` (module docs): each coin its move passes that it may
/// take is claimed, its spawn due.
pub fn walked(
    instance: &mut Instance,
    session: SessionId,
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let data = &DelveData::builtin().coins;
    let player = instance.sim.players.get(&session);
    let Some(entity) = player.filter(|p| p.in_play()).map(|p| p.entity) else {
        return Vec::new();
    };
    let Some(state) = state(instance) else {
        return Vec::new();
    };
    let lift = |p: [f32; 3]| [p[0], p[1] + data.lift, p[2]];
    let b = lift(to);
    let a = state.last.insert(session, to).map_or(b, lift);
    let a = if off_segment(a, a, b) > data.longest {
        b
    } else {
        a
    };
    let west = (a[0].min(b[0]) - data.reach).floor() as i32 - 1;
    let east = (a[0].max(b[0]) + data.reach).floor() as i32 + 1;
    let span = state
        .cells
        .range([west, i32::MIN, i32::MIN]..=[east, i32::MAX, i32::MAX]);
    let centre = |cell: [i32; 3]| cell.map(|v| v as f32 + 0.5);
    let met: Vec<[i32; 3]> = span
        .map(|(&cell, _)| cell)
        .filter(|&cell| off_segment(a, b, centre(cell)) <= data.reach)
        .filter(|&cell| state.takes(cell, entity))
        .collect();
    let spawn = now + Duration::from_millis(data.delays_ms.spawn);
    // Taken now, so that the next move does not take it again; told with the spawn.
    for &cell in &met {
        state.set(cell, entity, (false, false));
    }
    for cell in met {
        super::gather::queue_coin(instance, session, cell, spawn);
    }
    Vec::new()
}

/// `session`'s player's Thumper revealed the hidden coin at `cell` (G10b): its entry `(1, 1)`,
/// told to it. Nothing for a coin it has an entry on or that is no coin of the cave.
pub fn reveal(instance: &mut Instance, session: SessionId, cell: [i32; 3]) -> Vec<Outgoing> {
    let Some(entity) = instance.sim.players.get(&session).map(|p| p.entity) else {
        return Vec::new();
    };
    let Some(state) = state(instance) else {
        return Vec::new();
    };
    if !state.cells.contains_key(&cell) || state.entry(cell, entity).is_some() {
        return Vec::new();
    }
    state.set(cell, entity, (true, true));
    show(instance, session, cell)
}

/// The coin at `cell`'s body set, as a body-only map change to `session`'s player.
fn show(instance: &mut Instance, session: SessionId, cell: [i32; 3]) -> Vec<Outgoing> {
    let Some(body) = state(instance).and_then(|state| state.body(cell)) else {
        return Vec::new();
    };
    let pos = BlockPos::new(cell[0], cell[1], cell[2]);
    instance.set_bodies.set(pos, Arc::from(body));
    let changed = WorldEvent::PlantsChanged(vec![(pos, None)]);
    vec![Outgoing::new(session, changed)]
}

/// The coins of the cave within `radius` of `centre`, by the distance to their cell's box (G10b's
/// Thumper; OBSERVED gap-1-7 §7.3).
pub(crate) fn near(instance: &mut Instance, centre: [f32; 3], radius: f32) -> Vec<[i32; 3]> {
    let Some(state) = state(instance) else {
        return Vec::new();
    };
    let west = (centre[0] - radius).floor() as i32 - 1;
    let east = (centre[0] + radius).floor() as i32 + 1;
    let span = state
        .cells
        .range([west, i32::MIN, i32::MIN]..=[east, i32::MAX, i32::MAX]);
    let near = |cell: &[i32; 3]| super::reveal::box_distance(centre, *cell) <= radius;
    span.map(|(&cell, _)| cell).filter(near).collect()
}

/// A revealed coin's cell, with each player entity and whether its entry is `(1, 1)`.
pub(crate) type Seen = ([i32; 3], Vec<(EntityId, bool)>);

/// G10b's Thumper revealed the coins at `cells` to every player in the instance: `(1, 1)` for each
/// player with no entry, the bodies changed in one map change told to every player. Each coin
/// seen, and what the players are told.
pub(crate) fn reveal_all(
    instance: &mut Instance,
    cells: &[[i32; 3]],
) -> (Vec<Seen>, Vec<Outgoing>) {
    let players: Vec<EntityId> = instance.sim.players.values().map(|p| p.entity).collect();
    let Some(state) = state(instance) else {
        return (Vec::new(), Vec::new());
    };
    let mut seen = Vec::new();
    let mut written = Vec::new();
    let coins: Vec<[i32; 3]> = (cells.iter().copied())
        .filter(|cell| state.cells.contains_key(cell))
        .collect();
    for cell in coins {
        let new: Vec<EntityId> = (players.iter().copied())
            .filter(|&player| state.entry(cell, player).is_none())
            .collect();
        for &player in &new {
            state.set(cell, player, (true, true));
        }
        if !new.is_empty() {
            written.push(cell);
        }
        let sees = |&player: &EntityId| (player, state.entry(cell, player) == Some((true, true)));
        seen.push((cell, players.iter().map(sees).collect()));
    }
    let bodies: Vec<(BlockPos, Vec<u8>)> = (written.iter())
        .filter_map(|&cell| Some((BlockPos::new(cell[0], cell[1], cell[2]), state.body(cell)?)))
        .collect();
    let mut changed = Vec::new();
    for (pos, body) in bodies {
        instance.set_bodies.set(pos, Arc::from(body));
        changed.push((pos, None));
    }
    let told = if changed.is_empty() {
        Vec::new()
    } else {
        instance.to_all(&WorldEvent::PlantsChanged(changed))
    };
    (seen, told)
}

/// [`reveal`] for `session`'s player wherever it is (G10b's Thumper through trvd, tests).
pub fn reveal_coin(registry: &mut Registry, session: SessionId, cell: [i32; 3]) -> Vec<Outgoing> {
    registry
        .located_mut(session)
        .map(|instance| reveal(instance, session, cell))
        .unwrap_or_default()
}

/// A coin of `prefab` laid at `cell` of the cave `world`, `hidden` or not, beside G3's sites (an
/// admin's or a test's); nothing outside a cave.
pub fn lay_coin(
    registry: &mut Registry,
    world: WorldId,
    cell: [i32; 3],
    prefab: &str,
    hidden: bool,
) {
    let cave = registry
        .instance_mut(world)
        .and_then(|instance| instance.geode.as_mut());
    if let Some(cave) = cave {
        cave.coins.cells.insert(cell, (prefab.to_owned(), hidden));
    }
}

/// The coins' clock at `now`: their steps run on the cave's gathering clock.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, now);
    Vec::new()
}

/// The spawn of the coin at `cell` that `session`'s player claimed (module docs): its drops, its
/// powerup held for the pickup, its entry told.
pub(crate) fn spawn(
    registry: &mut Registry,
    world: WorldId,
    session: SessionId,
    cell: [i32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let data = &DelveData::builtin().coins;
    let Some(instance) = registry.instance_mut(world) else {
        return Vec::new();
    };
    let Some(owner) = instance.sim.players.get(&session).map(|p| p.entity) else {
        return Vec::new();
    };
    let prefab = state(instance).and_then(|state| state.cells.get(&cell).cloned());
    let Some((prefab, _)) = prefab else {
        return Vec::new();
    };
    let name = prefab.strip_prefix(data.prefix.as_str()).unwrap_or(&prefab);
    let Some(row) = data.coins.get(name) else {
        return Vec::new();
    };
    let [x, y, z] = cell.map(|v| v as f32 + 0.5);
    let at = Position::new(x, y, z);
    let items: Vec<ItemStack> = (row.drops.iter())
        .filter(|drop| drop.item != data.powerup)
        .map(|drop| ItemStack::new(drop.item.clone(), drop.count))
        .collect();
    let mut events = Vec::new();
    if row.drops.iter().any(|drop| drop.item == data.powerup) {
        let ids = instance.ids().clone();
        let cube = ids.next();
        let made = LootCube {
            cube,
            item: ids.next(),
            owner,
            prefab: data.powerup.clone(),
            count: 1,
            data: ItemData::Plain,
            collects_itself: true,
            at,
            toss: toss(cube),
            flight: 0.0,
            particles: String::new(),
            sound: String::new(),
        };
        events.push(Outgoing::new(
            session,
            WorldEvent::LootSpawned(made.clone()),
        ));
        let picked = now + instance.content().data.tuning().loot.pickup_after;
        instance.sim.hold_pickup(made, session, picked);
    }
    events.extend(show(instance, session, cell));
    let claimed = (session, at);
    let given = super::gather::claim(registry, world, claimed, items, (true, &prefab), now);
    given.into_iter().chain(events).collect()
}

/// `session`'s player's crystal harvester (G10a's Vaca-matic) at `now`: each coin whose centre lies
/// within `radius` of `centre` that the rule lets it take is claimed as a walk-over's, its spawn
/// due at `now`. How many it claimed.
pub(crate) fn harvest(
    instance: &mut Instance,
    session: SessionId,
    (centre, radius): ([f32; 3], f32),
    now: Instant,
) -> usize {
    let player = instance.sim.players.get(&session);
    let Some(entity) = player.filter(|p| p.in_play()).map(|p| p.entity) else {
        return 0;
    };
    let Some(state) = state(instance) else {
        return 0;
    };
    let west = (centre[0] - radius).floor() as i32 - 1;
    let east = (centre[0] + radius).floor() as i32 + 1;
    let span = state
        .cells
        .range([west, i32::MIN, i32::MIN]..=[east, i32::MAX, i32::MAX]);
    let near = |cell: [i32; 3]| off_segment(centre, centre, cell.map(|v| v as f32 + 0.5)) <= radius;
    let met: Vec<[i32; 3]> = span
        .map(|(&cell, _)| cell)
        .filter(|&cell| near(cell) && state.takes(cell, entity))
        .collect();
    for &cell in &met {
        state.set(cell, entity, (false, false));
    }
    let claimed = met.len();
    for cell in met {
        super::gather::queue_coin(instance, session, cell, now);
    }
    claimed
}
