//! Gathering in a cave (G5): the omni tool's pulses on blocks, the breaks and their yields, the
//! reliquary charge and the tome points of a claim, the toast; and the one way other owners drop
//! loot, [`drop_request`]. data/geode/gathering.yaml holds every value; the omni tool's own are
//! its prefab's (`libretrv_content::tables::omni`).
//!
//! A pulse (`OnPulseDamage`, every 0.25 s while the beam is held) reaches `maxRange` plus the
//! data's pad from the holder; it hits each cell whose unit box lies within the shape's radius of
//! the hit point (OBSERVED gap-1-7 §1.3) that the client's gates let a tool of its power hit
//! (FACT, [`crate::motion`]'s `tool_max_health`: hardness, protected bit 30). Only when one passed
//! does it cost `ceil(useCost)` N-Charge, once, and each hit cell takes `trunc(Mining × f12 × 0.1)
//! + f31` (FACT); the `BLOCK_DAMAGE` answers go `omni.answer_ms` later (OBSERVED 110-125 ms). A
//! pulse while N-Charge is below 0 does nothing. One message pays for one hit (FACT
//! `FUN_1405f88b0`: 0.3 s of credit a message, the interval a hit).
//!
//! A cell breaks on the server's own tally, `omni.break_after_ms` after the pulse that wore it out;
//! the client's `ConfirmBlockDestruction` ([`confirm`]) breaks one within `confirm_slack` hits of
//! its end, and a confirm past that is refused (the cell shown again). A break gives one yield
//! a cell ([`yields`]): an ore's item, a cave plant's, a grass tuft's roll of the cave's row, else
//! the block's own item or primal (`crate::drops::block_item`). The drop falls at the cell's centre
//! and collects itself (`Registry::drop_loot`).
//!
//! A claim of tagged loot (ores, plants, coins, blast yields) charges: each cube by its item's own
//! 0xD4 value tag (`charge.points`, FACT the tags), summed in one own update with the bag's deltas
//! ([`GatherEvent::Claimed`]): the equipped reliquary (0x3AA, slot type 48) gains the points up to its 0x386 f0,
//! and the tome on the bar ten times them (trvd's tome bars, `world/host/tomes.rs`). Notices go
//! out as a cave's toast (`crate::loot::LootClock::toast_every`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_store::WorldId;
use serde::Deserialize;
use tracing::debug;

use super::events::CaveEvent;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;
use crate::inventory::{ContainerKind, InventoryUpdate, ItemData, ReliquaryData};
use crate::loot::{ItemStack, LootDrop};
use crate::loot_tags::{LootTags, Roll, RollAt};
use crate::registry::Registry;
use crate::wear::BlockTool;
use crate::{WorldContent, block_kinds};

/// data/geode/gathering.yaml. Its file holds each value's source.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct GatheringData {
    pub src: String,
    pub omni: OmniData,
    pub charge: ChargeData,
    pub yields: YieldData,
    pub toast: ToastData,
}

/// gathering.yaml `omni`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct OmniData {
    pub prefab: String,
    pub stat: usize,
    pub answer_ms: [u64; 2],
    pub reach_pad: f32,
    pub credit_s: f32,
    pub break_after_ms: u64,
    pub confirm_slack: u32,
    pub src: String,
}

/// gathering.yaml `charge`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ChargeData {
    pub slot: i64,
    pub points: BTreeMap<String, u32>,
    pub tome_per_point: u32,
    pub src: String,
}

/// gathering.yaml `yields`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct YieldData {
    pub plant_kind: u16,
    pub plant_prefix: String,
    pub plant_items: String,
    pub grass_kinds: Vec<u16>,
    pub grass: BTreeMap<char, Vec<Roll>>,
    pub src: String,
}

/// gathering.yaml `toast`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ToastData {
    pub flush_ms: u64,
    pub src: String,
}

fn data() -> &'static GatheringData {
    &super::GeodeData::builtin().gathering
}

/// The install's omni tool, the prefab gathering.yaml names (`WorldContent::omni`).
pub(crate) fn read_omni(
    install: &libretrv_content::Install,
) -> Option<libretrv_content::tables::Omni> {
    let bytes = install.read(&data().omni.prefab).ok()?;
    libretrv_content::tables::omni(&bytes)
}

/// What a player's omni tool upgrades add to its prefab's values (G8a's; none by default).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OmniMods {
    /// The "hardness" modifier: added to the power.
    pub hardness: f32,
    /// The "radius" modifier.
    pub radius: f32,
    /// The "maxRange" modifier.
    pub max_range: f32,
    /// The "useCost" modifier.
    pub use_cost: f32,
}

/// A cave claim's own wire item ([`WorldEvent::Gather`]), to its player.
#[derive(Debug, Clone, PartialEq)]
pub enum GatherEvent {
    /// One own update of `player`: its bag's deltas `update`, its reliquary's charge among them,
    /// then `tome` charge for the tome on its bar (0x66 f0), which trvd keeps.
    Claimed {
        /// The player entity.
        player: EntityId,
        /// The bag's deltas.
        update: InventoryUpdate,
        /// The tome charge.
        tome: u32,
    },
}

/// A drop another owner asks for (G6 blasts, G7b critters): `count` of `item` at `at`, for `by`.
#[derive(Debug, Clone, PartialEq)]
pub struct DropRequest {
    /// Where it falls.
    pub at: [f32; 3],
    /// The item's prefab path.
    pub item: String,
    /// How many.
    pub count: u32,
    /// Whose it is, `None` for the nearest player's.
    pub by: Option<SessionId>,
}

/// A cave's gathering clock (kept on its [`super::coins::CoinState`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatherState {
    /// Each player's pulse credit, in seconds.
    credit: BTreeMap<SessionId, f32>,
    /// Each player's omni upgrades.
    mods: BTreeMap<SessionId, OmniMods>,
    /// Each player's last pulse's tool, which its confirm reads.
    last: BTreeMap<SessionId, BlockTool>,
    /// The cells whose break is due.
    breaking: BTreeSet<BlockPos>,
    /// The pulses so far, which spread the answers.
    pulses: u64,
    /// The steps waiting, in push order.
    due: Vec<Due>,
}

#[derive(Debug, Clone, PartialEq)]
struct Due {
    at: Instant,
    step: Step,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// A pulse's `BLOCK_DAMAGE` answers.
    Answer(Vec<Outgoing>),
    /// A worn cell breaks for its player.
    Break {
        session: SessionId,
        pos: BlockPos,
        tool: BlockTool,
    },
    /// A drop, tagged or not.
    Drop { request: DropRequest, tagged: bool },
    /// A coin's spawn for its claimer ([`super::coins`]).
    Coin { session: SessionId, cell: [i32; 3] },
    /// Reliquary charge ([`super::timed_loot::reliquary_xp`]).
    Charge { session: SessionId, points: u32 },
}

impl GatherState {
    fn push(&mut self, at: Instant, step: Step) {
        self.due.push(Due { at, step });
    }

    /// The earliest step due at `now`, taken out; in push order at one time.
    fn take_due(&mut self, now: Instant) -> Option<Step> {
        let due = self.due.iter().enumerate().filter(|(_, due)| due.at <= now);
        let (first, _) = due.min_by_key(|&(i, due)| (due.at, i))?;
        Some(self.due.remove(first).step)
    }
}

/// The cave's gathering clock, `None` outside a cave.
fn clock(instance: &mut Instance) -> Option<&mut GatherState> {
    instance.geode.as_mut().map(|cave| &mut cave.coins.gather)
}

/// `session`'s omni upgrades from now on (G8a).
pub fn set_mods(instance: &mut Instance, session: SessionId, mods: OmniMods) {
    if let Some(state) = clock(instance) {
        state.mods.insert(session, mods);
    }
}

/// [`set_mods`] for `session`'s player wherever it is (trvd, G8a's upgrades, tests).
pub fn set_omni_mods(registry: &mut Registry, session: SessionId, mods: OmniMods) {
    if let Ok(instance) = registry.located_mut(session) {
        set_mods(instance, session, mods);
    }
}

/// The cells whose unit box lies within `radius` of `hit`.
fn cells_near(hit: [f32; 3], radius: f32) -> Vec<BlockPos> {
    let low = hit.map(|v| (v - radius).floor() as i32);
    let high = hit.map(|v| (v + radius).floor() as i32);
    let mut cells = Vec::new();
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            for z in low[2]..=high[2] {
                let off = |v: f32, c: i32| {
                    let c = c as f32;
                    (c - v).max(v - (c + 1.0)).max(0.0)
                };
                let d = [off(hit[0], x), off(hit[1], y), off(hit[2], z)];
                if d.iter().map(|d| d * d).sum::<f32>() <= radius * radius {
                    cells.push(BlockPos::new(x, y, z));
                }
            }
        }
    }
    cells
}

/// `session`'s `OnPulseDamage` on blocks at `hits` at `now` (module docs): the N-Charge it costs
/// now, its answers and breaks due. Nothing outside a cave or without the install's omni tool.
pub fn pulse(
    registry: &mut Registry,
    session: SessionId,
    hits: &[[f32; 3]],
    now: Instant,
) -> Vec<Outgoing> {
    let data = &data().omni;
    let mining = registry
        .stats(session)
        .map_or(0.0, |sheet| sheet.value(data.stat));
    let Ok(instance) = registry.located_mut(session) else {
        return Vec::new();
    };
    let Some(omni) = instance.content().omni else {
        return Vec::new();
    };
    let Some(feet) = instance.sim.players.get(&session).map(|p| p.position) else {
        return Vec::new();
    };
    let below = super::ncharge::current(instance, session) < 0.0;
    let Some(state) = clock(instance) else {
        return Vec::new();
    };
    let mods = state.mods.get(&session).copied().unwrap_or_default();
    let credit = state.credit.entry(session).or_default();
    *credit += data.credit_s;
    let mut paid = 0;
    while paid < hits.len() && omni.interval > 0.0 && *credit >= omni.interval {
        *credit -= omni.interval;
        paid += 1;
    }
    *credit = (*credit - data.credit_s).max(0.0);
    let power = (omni.attack.power as f32 + mods.hardness).max(0.0) as u32;
    let tool = BlockTool {
        power,
        damage: omni.attack.hit(f64::from(mining)),
        damage_type: omni.attack.damage_type,
    };
    state.last.insert(session, tool);
    if below {
        return Vec::new();
    }
    let reach = omni.max_range + mods.max_range + data.reach_pad;
    let radius = omni.radius + mods.radius;
    let mut passed = false;
    for hit in hits.iter().take(paid) {
        let off = [hit[0] - feet.x, hit[1] - feet.y, hit[2] - feet.z];
        if off.iter().map(|v| v * v).sum::<f32>() > reach * reach {
            continue;
        }
        let cells = cells_near(*hit, radius);
        let Ok(struck) = instance.hit_blocks(session, &cells, tool, now) else {
            continue;
        };
        if struck.events.is_empty() && struck.worn_out.is_empty() {
            continue;
        }
        passed = true;
        let Some(state) = clock(instance) else {
            return Vec::new();
        };
        let [low, high] = data.answer_ms;
        let spread = state.pulses % (high.saturating_sub(low) + 1);
        state.pulses += 1;
        let answer = now + Duration::from_millis(low + spread);
        state.push(answer, Step::Answer(struck.events));
        for pos in struck.worn_out {
            if state.breaking.insert(pos) {
                let at = now + Duration::from_millis(data.break_after_ms);
                state.push(at, Step::Break { session, pos, tool });
            }
        }
    }
    if !passed {
        return Vec::new();
    }
    let cost = f64::from(omni.use_cost + mods.use_cost).ceil();
    super::ncharge::nc_change(instance, session, -cost, now)
}

/// What a confirm did ([`confirm`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmed {
    /// The cell breaks (or already was to).
    Breaks,
    /// Refused: its player is shown the cell again.
    Refused,
}

/// `session`'s `ConfirmBlockDestruction` of `pos` at `now` (module docs); `None` outside a cave.
pub fn confirm(
    registry: &mut Registry,
    session: SessionId,
    pos: [i32; 3],
    now: Instant,
) -> Option<Confirmed> {
    let slack = data().omni.confirm_slack;
    let after = Duration::from_millis(data().omni.break_after_ms);
    let instance = registry.located_mut(session).ok()?;
    instance.geode.as_ref()?;
    let pos = BlockPos::new(pos[0], pos[1], pos[2]);
    let hitter = instance.sim.players.get(&session).map(|p| p.entity)?;
    let tally = instance.sim.wear.damage(pos);
    let state = clock(instance)?;
    if state.breaking.contains(&pos) {
        return Some(Confirmed::Breaks);
    }
    let Some(tool) = state.last.get(&session).copied() else {
        return Some(Confirmed::Refused);
    };
    let Some(max) = instance.blocks().tool_max_health(pos, hitter, tool) else {
        return Some(Confirmed::Refused);
    };
    if max.saturating_sub(tally) > slack.saturating_mul(tool.damage) {
        return Some(Confirmed::Refused);
    }
    let state = clock(instance)?;
    state.breaking.insert(pos);
    state.push(now + after, Step::Break { session, pos, tool });
    Some(Confirmed::Breaks)
}

/// `request` carried out at the next tick: tagged loot (a blast's yield), its charge counted.
pub fn drop_request(instance: &mut Instance, request: &DropRequest, now: Instant) -> Vec<Outgoing> {
    queue_drop(instance, request, true, now);
    Vec::new()
}

/// `request` carried out at the next tick, untagged: it charges nothing (critters' streams,
/// spawner loot; OBSERVED gap-1-10 §1).
pub fn drop_untagged(
    instance: &mut Instance,
    request: &DropRequest,
    now: Instant,
) -> Vec<Outgoing> {
    queue_drop(instance, request, false, now);
    Vec::new()
}

fn queue_drop(instance: &mut Instance, request: &DropRequest, tagged: bool, now: Instant) {
    if let Some(state) = clock(instance) {
        let request = request.clone();
        state.push(now, Step::Drop { request, tagged });
    }
}

/// `points` of reliquary charge for `session`'s player at the next tick
/// ([`super::timed_loot::reliquary_xp`]).
pub(crate) fn queue_charge(instance: &mut Instance, session: SessionId, points: u32, now: Instant) {
    if let Some(state) = clock(instance) {
        state.push(now, Step::Charge { session, points });
    }
}

/// A coin `cell` of `session`'s claim spawns at `at` ([`super::coins`]).
pub(crate) fn queue_coin(instance: &mut Instance, session: SessionId, cell: [i32; 3], at: Instant) {
    if let Some(state) = clock(instance) {
        state.push(at, Step::Coin { session, cell });
    }
}

/// The gathering steps due in `world` at `now`, earliest first (Registry's tick). Nothing outside
/// a cave.
pub(crate) fn due(registry: &mut Registry, world: WorldId, now: Instant) -> Vec<Outgoing> {
    let Some(instance) = registry.instance_mut(world) else {
        return Vec::new();
    };
    if instance.geode.is_none() {
        return Vec::new();
    }
    let period = Duration::from_millis(data().toast.flush_ms);
    instance.loot_clock().toast_every(period);
    let mut events = Vec::new();
    loop {
        let step = registry
            .instance_mut(world)
            .and_then(clock)
            .and_then(|state| state.take_due(now));
        let Some(step) = step else {
            return events;
        };
        match step {
            Step::Answer(answers) => events.extend(answers),
            Step::Break { session, pos, tool } => {
                events.extend(break_cell(registry, world, (session, pos), tool, now));
            }
            Step::Drop { request, tagged } => {
                events.extend(drop_now(registry, world, &request, tagged, now));
            }
            Step::Coin { session, cell } => {
                events.extend(super::coins::spawn(registry, world, session, cell, now));
            }
            Step::Charge { session, points } => {
                let mut charged = Vec::new();
                charge(registry, session, points, &mut charged);
                events.extend(charged);
            }
        }
    }
}

/// The break of `pos` for `session`'s player (module docs): the drop, then the block's change.
fn break_cell(
    registry: &mut Registry,
    world: WorldId,
    (session, pos): (SessionId, BlockPos),
    tool: BlockTool,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(instance) = registry.instance_mut(world) else {
        return Vec::new();
    };
    if let Some(state) = clock(instance) {
        state.breaking.remove(&pos);
    }
    if !instance.sim.players.contains_key(&session) {
        return Vec::new();
    }
    let cell = instance.cell_at(pos, instance.is_open());
    let body = instance.body_at(pos);
    let letter = instance.geode.as_ref().map_or('a', |cave| cave.letter);
    let applied = match instance.break_block(session, pos, tool) {
        Ok(applied) if applied.change.is_some() => applied,
        Ok(_) => return Vec::new(),
        Err(error) => {
            debug!(%session, ?pos, %error, "a cave cell did not break");
            return Vec::new();
        }
    };
    let Some(cell) = cell else {
        return applied.events;
    };
    let seed = registry.loot_seed();
    let content = Arc::clone(registry.content());
    let items = yields(&content, cell, body.as_deref(), letter, seed);
    let source = format!("{}:{}", cell.kind, block_kinds::variant(cell.data));
    let at = Position::centre_of(pos);
    let mut events = claim(registry, world, (session, at), items, (true, &source), now);
    events.extend(applied.events);
    events
}

/// What breaking `cell` (carrying `body`) in cave `letter` gives (module docs), a roll drawn from
/// `seed`.
#[must_use]
pub fn yields(
    content: &WorldContent,
    cell: Cell,
    body: Option<&[u8]>,
    letter: char,
    seed: u64,
) -> Vec<ItemStack> {
    let data = &data().yields;
    if cell.kind == block_kinds::RESOURCE_KIND {
        let ore_items = &content.data.loot().blocks.ore_items;
        return crate::drops::of_ore(cell, &content.items, ore_items);
    }
    if cell.kind == data.plant_kind {
        let plant = body.and_then(crate::adventure::decorations::body_prefab);
        let name = plant.and_then(|plant| plant.strip_prefix(data.plant_prefix.as_str()));
        let item = name.map(|name| format!("{}{name}", data.plant_items));
        let item = item.filter(|item| content.items.get(item).is_some());
        return item
            .map(|item| ItemStack::new(item, 1))
            .into_iter()
            .collect();
    }
    if data.grass_kinds.contains(&cell.kind) {
        let rows = data.grass.get(&letter).into_iter().flatten();
        return LootTags::roll_each(rows, RollAt::new(0, 0), seed, content).items;
    }
    let item = crate::drops::block_item(cell, &content.blocks);
    item.map(|item| ItemStack::new(item, 1))
        .into_iter()
        .collect()
}

/// `request` given now (module docs): to its player, or the nearest one present.
fn drop_now(
    registry: &mut Registry,
    world: WorldId,
    request: &DropRequest,
    tagged: bool,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(instance) = registry.instance(world) else {
        return Vec::new();
    };
    let [x, y, z] = request.at;
    let at = Position::new(x, y, z);
    let owner = request
        .by
        .filter(|by| instance.sim.players.contains_key(by));
    let nearest = || {
        let players = instance.sim.players.iter();
        let away = |p: &Position| (p.x - x).powi(2) + (p.y - y).powi(2) + (p.z - z).powi(2);
        let near = players.map(|(session, player)| (away(&player.position), *session));
        near.min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, session)| session)
    };
    let Some(owner) = owner.or_else(nearest) else {
        return Vec::new();
    };
    let items = vec![ItemStack::new(request.item.clone(), request.count)];
    claim(
        registry,
        world,
        (owner, at),
        items,
        (tagged, &request.item),
        now,
    )
}

/// `items` claimed by `session`'s player, falling at `at` (module docs): they collect themselves,
/// a tagged claim's points charge, its gains told to the cave's metrics as from `source`.
pub(crate) fn claim(
    registry: &mut Registry,
    world: WorldId,
    (session, at): (SessionId, Position),
    items: Vec<ItemStack>,
    (tagged, source): (bool, &str),
    now: Instant,
) -> Vec<Outgoing> {
    if items.is_empty() {
        return Vec::new();
    }
    let drop = LootDrop {
        owner: session,
        at,
        items,
    };
    let outcome = match registry.drop_loot(world, drop, now) {
        Ok(outcome) => outcome,
        Err(error) => {
            debug!(%session, %error, "a cave's drop found nobody");
            return Vec::new();
        }
    };
    let content = Arc::clone(registry.content());
    let points: u32 = (outcome.given.iter())
        .filter(|_| tagged)
        .map(|stack| points_of(&content, &stack.prefab))
        .sum();
    if let Some(cave) = registry.instance_mut(world).and_then(|i| i.geode.as_mut()) {
        for stack in &outcome.given {
            let gathered = CaveEvent::Gathered {
                item: stack.prefab.clone(),
                count: stack.count,
                source: source.to_owned(),
            };
            cave.tell(session, gathered);
        }
    }
    let mut events = outcome.events;
    charge(registry, session, points, &mut events);
    events
}

/// The charge a cube of `prefab` gives: its item's value tag's points (module docs), 0 for none.
fn points_of(content: &WorldContent, prefab: &str) -> u32 {
    let points = &data().charge.points;
    let tags = content.items.get(prefab).map(|def| def.tags.as_slice());
    let tags = tags.unwrap_or_default().iter();
    tags.filter_map(|tag| points.get(tag))
        .copied()
        .max()
        .unwrap_or(0)
}

/// `points` of charge for `session`'s player (module docs): its reliquary's and its tome's, in
/// the own update of its claim among `events` (its `InventoryChanged`, which becomes a
/// [`GatherEvent::Claimed`]), else in one of its own.
pub(crate) fn charge(
    registry: &mut Registry,
    session: SessionId,
    points: u32,
    events: &mut Vec<Outgoing>,
) {
    let data = &data().charge;
    let Some(player) = registry.player(session) else {
        return;
    };
    let (entity, account) = (player.entity, player.account);
    if points == 0 {
        return;
    }
    let own = |out: &Outgoing| {
        out.to == session
            && matches!(&out.event, WorldEvent::InventoryChanged { player, .. } if *player == entity)
    };
    let (change, full) = charge_reliquary(registry, session, points);
    if !change.is_empty() {
        registry.note_inventory(account, &change, None);
    }
    let at = events.iter().position(own);
    let mut update = match at.map(|at| events.remove(at).event) {
        Some(WorldEvent::InventoryChanged { update, .. }) => update,
        _ => InventoryUpdate::default(),
    };
    update.merge(change);
    let claimed = GatherEvent::Claimed {
        player: entity,
        update,
        tome: points.saturating_mul(data.tome_per_point),
    };
    let claimed = Outgoing::new(session, WorldEvent::Gather(claimed));
    events.insert(at.unwrap_or(events.len()), claimed);
    if full
        && let Ok(instance) = registry.located_mut(session)
        && let Some(cave) = instance.geode.as_mut()
    {
        cave.tell(session, CaveEvent::ReliquaryFull);
    }
}

/// `points` into the reliquary `session`'s player wears: the first equipped module (0x3AA) of the
/// data's slot type, up to its prefab's capacity. The bag's change, and whether it filled now.
fn charge_reliquary(
    registry: &mut Registry,
    session: SessionId,
    points: u32,
) -> (InventoryUpdate, bool) {
    let slot = data().charge.slot;
    let none = (InventoryUpdate::default(), false);
    let found = {
        let Some(player) = registry.player(session) else {
            return none;
        };
        let items = &registry.content().items;
        let held = player.inventory.container(ContainerKind::Modules);
        let worn = held.into_iter().flat_map(|held| held.slots()).enumerate();
        let mut worn = worn.filter_map(|(at, held)| Some((at, held?)));
        worn.find_map(|(at, held)| {
            let def = items.get(&held.item.prefab)?;
            def.equip.as_ref().filter(|equip| equip.slot_type == slot)?;
            Some((at, def.reliquary?, held.item.data.clone()))
        })
    };
    let Some((at, required, data)) = found else {
        return none;
    };
    let old = match data {
        ItemData::Reliquary(reliquary) => reliquary.charge,
        _ => 0,
    };
    let charge = old.saturating_add(points).min(required);
    if charge == old {
        return none;
    }
    let data = ItemData::Reliquary(ReliquaryData { charge });
    let Some(player) = registry.player_mut(session) else {
        return none;
    };
    match player
        .inventory
        .replace_data(ContainerKind::Modules, at, data)
    {
        Ok(update) => (update, charge >= required),
        Err(_) => none,
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::{ClassInfo, ItemCatalog, ItemDef};

    use super::*;
    use crate::adventure::decorations::prefab_body;
    use crate::adventure::ore_cell;
    use crate::{BlockCatalog, ClassCatalog};

    /// A cave's yields: an ore's crafting item (an adventure ore's unchanged), a plant's, a dirt's
    /// primal, the grass's warpseed at its row's rate; the omni's cells are those within its
    /// radius.
    #[test]
    fn a_cave_cell_yields_its_ore_plant_primal_or_grass_roll() {
        let class = ClassInfo {
            id: "zq".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let paths = [
            "item/crafting/gleamstone",
            "item/crafting/ore_common",
            "item/crafting/daydrop",
            "item/crafting/warpseed",
        ];
        let items = ItemCatalog::from_items(paths.map(ItemDef::new).to_vec());
        let classes = ClassCatalog::from_classes(&[class]).unwrap();
        let content = WorldContent::new(BlockCatalog::default(), classes).with_items(items);
        let one = |item: &str| vec![ItemStack::new(item, 1)];
        let at = |cell, body: Option<&[u8]>, seed| yields(&content, cell, body, 'a', seed);
        assert_eq!(at(ore_cell(11), None, 0), one("item/crafting/gleamstone"));
        assert_eq!(at(ore_cell(0), None, 0), one("item/crafting/ore_common"));
        let box_cell = at(ore_cell(23), None, 0);
        assert_eq!(box_cell, one("item/lootbox/geode/builders_box"));
        let daydrop = prefab_body("plant/geode_cave_daydrop");
        let plant = Cell {
            kind: 63,
            data: 0,
            light: 0,
        };
        assert_eq!(at(plant, Some(&daydrop), 0), one("item/crafting/daydrop"));
        let dirt = Cell {
            kind: 1,
            data: 13,
            light: 0,
        };
        assert_eq!(at(dirt, None, 0), one("placeable/block/primal/purple"));
        let grass = Cell {
            kind: 8,
            data: 26,
            light: 0,
        };
        let seeds = (0..200).filter(|&seed| at(grass, None, seed) == one("item/crafting/warpseed"));
        let rate = seeds.count() as f64 / 200.0;
        assert!((rate - 0.57).abs() <= 0.08, "{rate}");

        let cells = cells_near([33.5, 218.5, 31.5], 0.45);
        assert_eq!(cells, [BlockPos::new(33, 218, 31)]);
        assert_eq!(cells_near([34.0, 218.5, 31.5], 0.45).len(), 2);
    }
}
