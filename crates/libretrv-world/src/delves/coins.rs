//! Delve coins (D6b; gap-2-3 §6): the crystal coins D1b lays in each tier's spans
//! ([`super::ground::coins`]), taken by walking over them. What each coin gives is
//! data/delves/coins.yaml's.
//!
//! No client message takes a coin: a move whose segment, the feet lifted by `lift`, passes within
//! `reach` of a coin's centre claims it for its player (ours on OBSERVED: the claim follows the
//! move). A claim is its player's alone: the cell stays a coin, another player may still take it
//! (INFERRED), and its block entity names each player who took it (`body`), so that a column
//! sent again hides it from them. The claimer alone is told the claim, the drops and their
//! pickups (OBSERVED for loot: in run 4 every drop the client saw was its own, its claims 1:1 to
//! its drops; INFERRED for coins).
//!
//! The chain, timed from the move (OBSERVED run 1; coins.yaml `delays_ms`):
//!
//! | when | what |
//! |---|---|
//! | `claim`, +28 ms | a body-only map change of the coin's cell, its body naming the takers (76 bytes for one) |
//! | `spawn`, +29 ms | the drops in the data's order, one kind-46 cube each at the cell's centre, ids in a row, that collect themselves, with no particles or sound |
//! | `own`, +70 ms | the items in the bag ([`Registry::credit_loot`]: 0x368, the notice after); the player's 0x26 {160, 2} when its feet stand in the coin's cell (OBSERVED 15 of 24 claims; its next move's sets it back); each item cube flown to its player (0x0 s1) |
//! | `gone`, +189 ms | the item cubes go |
//! | the powerup's spawn + tuning `loot.pickup_after_ms` | the powerup taken ([`crate::effects`]' pickups): its item's 0x1D8 effects on its player as a hit's (the hookshot's fuel; the rest gated by tags, FACT their 0x1DE), then gone after its flight |
//!
//! On a Delve Day (Monday) the items' counts take data/loot.yaml's daily_bonus row of the day:
//! crystals and shadowshards ×2, ×3 for a Patron ([`RollAt::boost`]).
//!
//! Not here: the coins Shadow Flip turns Gold into (a converter's transient cells, whose revert a
//! claim would have to follow), the vacuum's claim in a 15.74 sphere, and the tome's 0x66 +10 a
//! crystal (a tomes rule of the geode bag's items).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_store::WorldId;
use serde::Deserialize;
use tracing::debug;

use super::DelveData;
use crate::ColumnTerrain;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;
use crate::inventory::ItemData;
use crate::liquids::{Liquid, PROBE_LIFT};
use crate::loot::{ItemStack, LootCube, flight, toss};
use crate::loot_tags::{RollAt, Source};
use crate::minigame::COIN_KIND;
use crate::registry::Registry;

/// data/delves/coins.yaml. Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinsData {
    pub src: String,
    pub reach: f32,
    pub lift: f32,
    pub longest: f32,
    pub delays_ms: Delays,
    pub prefix: String,
    pub powerup: String,
    pub coins: BTreeMap<String, CoinRow>,
}

/// coins.yaml `delays_ms`: each step's time after the move.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Delays {
    pub claim: u64,
    pub spawn: u64,
    pub own: u64,
    pub gone: u64,
}

/// A coin's row: its drops in spawn order.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinRow {
    pub src: String,
    pub drops: Vec<CoinDrop>,
}

/// One cube of a coin: its item and count.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CoinDrop {
    pub item: String,
    pub count: u32,
}

impl CoinsData {
    /// The prefabs the coins read (`content::world_prefabs`' roots): the powerup, whose 0x1D8 its
    /// pickup applies.
    #[must_use]
    pub fn prefabs(&self) -> Vec<String> {
        vec![self.powerup.clone()]
    }
}

/// The coins data, built in.
fn data() -> &'static CoinsData {
    &DelveData::builtin().coins
}

/// `ms` milliseconds.
fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// A world's coins (module docs): each tier's once indexed, who took which, and the chain's steps
/// waiting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoinsState {
    /// The tiers whose coins are in `cells`.
    indexed: BTreeSet<u32>,
    /// Each coin's name (its prefab past coins.yaml's `prefix`) by its cell.
    cells: BTreeMap<[i32; 3], String>,
    /// Each taken cell's takers, player entities in the order they took it.
    takers: BTreeMap<[i32; 3], Vec<EntityId>>,
    /// The chain's steps waiting.
    due: Vec<Due>,
}

impl CoinsState {
    /// A coin `name` lies at `at` (the tiers' dressing's, as [`moved`] indexes them).
    pub(crate) fn place(&mut self, at: [i32; 3], name: impl Into<String>) {
        self.cells.insert(at, name.into());
    }

    /// The earliest step due at `now`, taken out; in push order at one time.
    fn take_due(&mut self, now: Instant) -> Option<Due> {
        let due = self.due.iter().enumerate().filter(|(_, due)| due.at <= now);
        let (first, _) = due.min_by_key(|&(i, due)| (due.at, i))?;
        Some(self.due.remove(first))
    }
}

/// The cubes of `session`'s claims in `instance` that it was told of and that have not gone, and
/// where each appeared: its `gone` steps' waiting.
pub(crate) fn cubes_of(instance: &Instance, session: SessionId) -> Vec<(EntityId, Position)> {
    let Some(delve) = instance.delve() else {
        return Vec::new();
    };
    let mine = delve.coins.due.iter().filter(|due| due.session == session);
    let cubes = mine.filter_map(|due| match &due.step {
        Step::Gone(cubes) => Some(cubes.iter().copied()),
        _ => None,
    });
    cubes.flatten().collect()
}

/// A step of one claim's chain.
#[derive(Debug, Clone, PartialEq)]
struct Due {
    at: Instant,
    /// When the claiming move came.
    moved: Instant,
    session: SessionId,
    cell: [i32; 3],
    step: Step,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Claim,
    Spawn,
    /// The items given, and their cubes in the same order.
    Own(Vec<ItemStack>, Vec<LootCube>),
    Gone(Vec<(EntityId, Position)>),
}

/// The block entity of the coin `prefab` the players of `takers` took, in the order they did
/// ([`crate::minigame::coin_body`]). With none, D1b's ground body.
pub(crate) fn body(prefab: &str, takers: &[EntityId]) -> Vec<u8> {
    crate::minigame::coin_body(prefab, takers)
}

/// A cell's centre.
fn centre(cell: [i32; 3]) -> [f32; 3] {
    cell.map(|axis| axis as f32 + 0.5)
}

/// The distance from `a` to `b`.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f32>().sqrt()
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

/// Indexes the coins of the tiers the move from `from` to `to` crosses, from the ground's dressing
/// (D1b's `Dressing::coins`), once each. Nothing without a delve's ground.
fn index(instance: &mut Instance, from: [f32; 3], to: [f32; 3]) {
    let tiers = [
        super::types::region_of(from[0]),
        super::types::region_of(to[0]),
    ];
    let Some(state) = instance.delve().map(|delve| &delve.coins) else {
        return;
    };
    let new: Vec<u32> = (tiers.into_iter())
        .filter(|n| !state.indexed.contains(n))
        .collect();
    if new.is_empty() {
        return;
    }
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve());
    let Some(ground) = ground else {
        return;
    };
    let coins: Vec<(u32, Vec<_>)> = (new.into_iter())
        .map(|n| (n, ground.dressing(n).map(|dress| dress.coins.clone())))
        .map(|(n, coins)| (n, coins.unwrap_or_default()))
        .collect();
    let Some(state) = instance.delve_mut().map(|delve| &mut delve.coins) else {
        return;
    };
    for (n, coins) in coins {
        state.indexed.insert(n);
        for coin in coins {
            state.place(coin.at, coin.name);
        }
    }
}

/// `session`'s player moved from `from` to `to` at `now` (module docs): each coin its segment
/// passes that it has not taken is claimed, its chain's first steps due.
pub(crate) fn moved(
    instance: &mut Instance,
    session: SessionId,
    from: [f32; 3],
    to: [f32; 3],
    now: Instant,
) {
    let data = data();
    let player = instance.sim.players.get(&session);
    let Some(entity) = (player.filter(|player| player.in_play())).map(|player| player.entity)
    else {
        return;
    };
    index(instance, from, to);
    let lift = |p: [f32; 3]| [p[0], p[1] + data.lift, p[2]];
    let (mut a, b) = (lift(from), lift(to));
    if apart(a, b) > data.longest {
        a = b;
    }
    let Some(state) = instance.delve_mut().map(|delve| &mut delve.coins) else {
        return;
    };
    // Cells are ordered by x first: those of the segment's x span, then each one's centre.
    let edge = |x: f32| x.floor() as i32;
    let west = edge(a[0].min(b[0]) - data.reach) - 1;
    let east = edge(a[0].max(b[0]) + data.reach) + 1;
    let span = state
        .cells
        .range([west, i32::MIN, i32::MIN]..=[east, i32::MAX, i32::MAX]);
    let met: Vec<[i32; 3]> = span
        .map(|(&cell, _)| cell)
        .filter(|&cell| off_segment(a, b, centre(cell)) <= data.reach)
        .filter(|cell| !(state.takers.get(cell)).is_some_and(|takers| takers.contains(&entity)))
        .collect();
    for cell in met {
        state.takers.entry(cell).or_default().push(entity);
        let due = |after, step| Due {
            at: now + ms(after),
            moved: now,
            session,
            cell,
            step,
        };
        state.due.push(due(data.delays_ms.claim, Step::Claim));
        state.due.push(due(data.delays_ms.spawn, Step::Spawn));
    }
}

/// The claim (module docs): the coin's body names its takers, the claimer told.
fn claim(instance: &mut Instance, due: &Due) -> Vec<Outgoing> {
    let Some(state) = instance.delve().map(|delve| &delve.coins) else {
        return Vec::new();
    };
    let Some(name) = state.cells.get(&due.cell) else {
        return Vec::new();
    };
    let takers = state.takers.get(&due.cell).map_or(&[][..], Vec::as_slice);
    let body = body(&format!("{}{name}", data().prefix), takers);
    let name = name.clone();
    super::collect::credit(instance, &name, due.at);
    let [x, y, z] = due.cell;
    let pos = BlockPos::new(x, y, z);
    instance.set_bodies.set(pos, Arc::from(body));
    // A body-only map change, as a garden plant's in place.
    let changed = WorldEvent::PlantsChanged(vec![(pos, None)]);
    vec![Outgoing::new(due.session, changed)]
}

/// The player of `session` stands in `cell`, a coin's, out of any liquid: its 0x26 the cell's
/// kind and variant (module docs), to every player present as a liquid's.
fn stand_in(instance: &mut Instance, session: SessionId, cell: [i32; 3]) -> Vec<Outgoing> {
    let open = instance.is_open();
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let (entity, was, feet) = (player.entity, player.liquid, player.position);
    let probe = Position::new(feet.x, feet.y + PROBE_LIFT, feet.z).block();
    let [x, y, z] = cell;
    let pos = BlockPos::new(x, y, z);
    if probe != Some(pos) || was.kind != 0 {
        return Vec::new();
    }
    let Some(shown) = (instance.cell_at(pos, open)).filter(|shown| shown.kind == COIN_KIND) else {
        return Vec::new();
    };
    let now = Liquid {
        kind: shown.kind,
        data: crate::block_kinds::variant(shown.data),
        effect: was.effect,
    };
    if let Some(player) = instance.sim.players.get_mut(&session) {
        player.liquid = now;
    }
    instance.to_all(&WorldEvent::LiquidChanged {
        player: entity,
        was,
        now,
    })
}

impl Registry {
    /// The coins' steps due in `world` at `now` (module docs), earliest first, a step's own
    /// follow-ups too when they are due. Nothing outside a delve.
    pub(crate) fn delve_coins_due(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        loop {
            let instance = self.instance_mut(world);
            let state = instance.and_then(|instance| instance.delve_mut());
            let Some(due) = state.and_then(|delve| delve.coins.take_due(now)) else {
                return events;
            };
            let present = self.instance(world).map(|instance| &instance.sim.players);
            if !present.is_some_and(|players| players.contains_key(&due.session)) {
                continue;
            }
            match &due.step {
                Step::Claim => {
                    if let Some(instance) = self.instance_mut(world) {
                        events.extend(claim(instance, &due));
                    }
                }
                Step::Spawn => events.extend(self.spawn_coin(world, &due, now)),
                Step::Own(items, cubes) => {
                    events.extend(self.own_coin(world, &due, items.clone(), cubes, now));
                }
                Step::Gone(cubes) => {
                    let gone = cubes
                        .iter()
                        .map(|&(cube, at)| WorldEvent::LootGone { cube, at });
                    events.extend(gone.map(|event| Outgoing::new(due.session, event)));
                }
            }
        }
    }

    /// The drops of the coin `due` claimed (module docs), their items' counts on a Delve Day's,
    /// told its claimer; the powerup's pickup and the rest of the chain due.
    fn spawn_coin(&mut self, world: WorldId, due: &Due, now: Instant) -> Vec<Outgoing> {
        let data = data();
        let (days, patron) = self.loot_days(due.session, now);
        let seed = self.loot_seed();
        let Some(instance) = self.instance_mut(world) else {
            return Vec::new();
        };
        let name = instance
            .delve()
            .and_then(|delve| delve.coins.cells.get(&due.cell));
        let Some(row) = name.and_then(|name| data.coins.get(name)) else {
            debug!(world = %world, cell = ?due.cell, ?name, "a delve coin the data lacks gives nothing");
            return Vec::new();
        };
        let Some(owner) = instance.sim.players.get(&due.session).map(|p| p.entity) else {
            return Vec::new();
        };
        let content = Arc::clone(instance.content());
        let mut items: Vec<ItemStack> = (row.drops.iter())
            .filter(|drop| drop.item != data.powerup)
            .map(|drop| ItemStack::new(drop.item.clone(), drop.count))
            .collect();
        let at = RollAt {
            days,
            patron,
            source: Some(Source::Coin),
            ..RollAt::new(0, 0)
        };
        at.boost(&content, &mut items, seed);
        let ids = instance.ids().clone();
        let run = ids.next_run(row.drops.len() as u64);
        let [x, y, z] = centre(due.cell);
        let mut counts = items.iter().map(|stack| stack.count);
        let (mut cubes, mut powerup, mut events) = (Vec::new(), None, Vec::new());
        for (drop, cube) in row.drops.iter().zip(run.iter()) {
            let is_powerup = drop.item == data.powerup;
            let count = if is_powerup {
                1
            } else {
                counts.next().unwrap_or(1)
            };
            let made = LootCube {
                cube,
                item: ids.next(),
                owner,
                prefab: drop.item.clone(),
                count,
                data: ItemData::Plain,
                collects_itself: true,
                at: Position::new(x, y, z),
                toss: toss(cube),
                flight: 0.0,
                particles: String::new(),
                sound: String::new(),
            };
            let told = WorldEvent::LootSpawned(made.clone());
            events.push(Outgoing::new(due.session, told));
            if is_powerup {
                powerup = Some(made);
            } else {
                cubes.push(made);
            }
        }
        if let Some(cube) = powerup {
            let picked = now + content.data.tuning().loot.pickup_after;
            instance.sim.hold_pickup(cube, due.session, picked);
        }
        let gone = cubes.iter().map(|cube| (cube.cube, cube.at)).collect();
        if let Some(state) = instance.delve_mut().map(|delve| &mut delve.coins) {
            let after = |delay, step| Due {
                at: due.moved + ms(delay),
                step,
                ..due.clone()
            };
            let delays = data.delays_ms;
            state.due.push(after(delays.own, Step::Own(items, cubes)));
            state.due.push(after(delays.gone, Step::Gone(gone)));
        }
        events
    }

    /// The claimer of `due` gets `items` (module docs): into its bag, its 0x26 where it stands in
    /// the coin, `cubes` flown to it.
    fn own_coin(
        &mut self,
        world: WorldId,
        due: &Due,
        items: Vec<ItemStack>,
        cubes: &[LootCube],
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = match self.credit_loot(world, due.session, items, now) {
            Ok(outcome) => outcome.events,
            Err(error) => {
                debug!(world = %world, %error, "a delve coin's items found nobody");
                return Vec::new();
            }
        };
        let Some(instance) = self.instance_mut(world) else {
            return events;
        };
        events.extend(stand_in(instance, due.session, due.cell));
        let Some(player) = instance.sim.players.get(&due.session) else {
            return events;
        };
        let (standing, collector) = (player.position, player.entity);
        for cube in cubes {
            let flown = WorldEvent::LootPickedUp {
                cube: cube.cube,
                collector,
                flight: flight(standing, cube.at),
            };
            events.push(Outgoing::new(due.session, flown));
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_content::kiwi::Cell;
    use libretrv_content::tables::{DailyBonuses, ItemCatalog, Modifier};
    use libretrv_store::{Store, WorldId, WorldKind};

    use super::super::chests::testing::{ALICE, BOB, CAROL, entity, installed, item, put};
    use super::super::service::SVal;
    use super::super::{DelveData, DelveOrder, hooks};
    use super::*;
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{BlockCatalog, ClassCatalog, PlayerSeed, WorldContent, WorldFactory, WorldSpec};

    const CRYSTAL: &str = "item/crafting/crystal";
    const SHARD: &str = "item/crafting/shadowshard";
    /// 2026-12-08 15:00 UTC, the capture's Tuesday, and the Monday before it.
    const TUESDAY_MS: i64 = 1_796_742_000_000;
    const MONDAY_MS: i64 = 1_796_655_600_000;

    /// A depth-23 private delve on flat ground whose Monday is Delve Day, alice, bob and carol in
    /// it, carol a Patron.
    fn world() -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let items = ItemCatalog::from_items(vec![item(CRYSTAL), item(SHARD)]);
        let mut content = WorldContent::new(blocks, classes).with_items(items);
        content.daily_bonus = DailyBonuses {
            tables: BTreeMap::from([(0, vec!["LootTable_Global_Mon".to_owned()])]),
            ..DailyBonuses::default()
        };
        let content = Arc::new(content);
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let members: Vec<_> = (1..=3).map(|n| account(&mut store, n)).collect();
        let order = DelveOrder::private(&DelveData::builtin().world, 23, members.clone());
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (n, member) in members.into_iter().enumerate() {
            let mut seed = PlayerSeed::new(member);
            if n == 2 {
                seed.patron = vec![Modifier {
                    stat: 0,
                    op: 1,
                    amount: 1.0,
                    label: "patron".into(),
                    flags: Modifier::DEFAULT_FLAGS,
                    depth_factor: 0.0,
                    depth_mode: 0,
                    added: 0.0,
                }];
            }
            let session = SessionId(n as u64 + 1);
            (registry.join(&mut store, world, session, seed)).unwrap();
        }
        (store, registry, world)
    }

    /// What a coin's chain tells, by its time after the move.
    type Chain = BTreeMap<u64, Vec<Outgoing>>;

    /// `session`'s player walks from `from` to `to` at `t0`; the world ticks at each of the chain's
    /// times after (the powerup's spawn + 527 ms, its flight's end at +700), each one's coin events.
    fn walk(
        registry: &mut Registry,
        world: WorldId,
        session: SessionId,
        [from, to]: [[f32; 3]; 2],
        t0: Instant,
    ) -> Chain {
        put(registry, world, session, to);
        let instance = registry.instance_mut(world).unwrap();
        assert!(hooks::on_move(instance, session, from, to, t0).is_empty());
        let coin = |out: &Outgoing| {
            matches!(
                out.event,
                WorldEvent::PlantsChanged(_)
                    | WorldEvent::LootSpawned(_)
                    | WorldEvent::LootPickedUp { .. }
                    | WorldEvent::LootGone { .. }
                    | WorldEvent::InventoryChanged { .. }
                    | WorldEvent::LiquidChanged { .. }
            )
        };
        let mut chain = Chain::new();
        for after in [27, 28, 29, 69, 70, 188, 189, 555, 556, 700] {
            let told = registry.tick(t0 + Duration::from_millis(after));
            let told: Vec<Outgoing> = told.into_iter().filter(coin).collect();
            if !told.is_empty() {
                chain.insert(after, told);
            }
        }
        chain
    }

    /// The cubes `told` spawns: prefab and count, in order.
    fn spawned(told: &[Outgoing]) -> Vec<(&str, u32)> {
        let cubes = told.iter().filter_map(|out| match &out.event {
            WorldEvent::LootSpawned(cube) => Some((cube.prefab.as_str(), cube.count)),
            _ => None,
        });
        cubes.collect()
    }

    fn held(registry: &Registry, world: WorldId, session: SessionId, prefab: &str) -> u64 {
        let player = &registry.instance(world).unwrap().sim.players[&session];
        crate::item_limits::kept(&player.inventory, prefab)
    }

    /// Walking over a small geode coin, a small delve coin and a large one (gap-2-3 §6): the claim
    /// at +28 ms (the cell's body naming its takers, 76 bytes for one), the drops at +29 (the
    /// items', the powerup second, a cube each in a row at the cell's centre, collecting
    /// themselves), the items in the bag and their cubes flown at +70 with the 0x26 {160, 2} where
    /// the feet stand in the coin, the item cubes gone at +189, the powerup taken 527 ms after its
    /// spawn and gone after its flight; all of it to the claimer alone. A coin is taken once a
    /// player, a second player takes it too, and on Monday the items are doubled, tripled for a
    /// Patron.
    #[test]
    fn walking_over_coins_claims_them_and_pays_their_drops_as_observed() {
        let (_store, mut registry, world) = world();
        let t0 = Instant::now();
        registry.set_wall_clock(t0, TUESDAY_MS);
        let (y, feet) = (32, 32.0);
        let [geode, small, large] = [[10, y, 10], [14, y, 10], [18, y, 10]];
        let instance = registry.instance_mut(world).unwrap();
        let state = &mut instance.delve_mut().unwrap().coins;
        state.place(geode, "geode_crystal_small");
        state.place(small, "delve_crystal_small");
        state.place(large, "delve_crystal_large");
        // The geode coin's cell as the ground shows it: kind 160, value 2, bit 30.
        let shown = Cell {
            kind: COIN_KIND,
            data: 2 | 2 << 29,
            light: 0x20,
        };
        instance.transient.set(BlockPos::new(10, y, 10), shown);
        let alice = entity(&registry, ALICE);
        let prefix = &data().prefix;
        // A walk on the ground from (x0, z0) to (x1, z1).
        let on = |[x0, z0, x1, z1]: [f32; 4]| [[x0, feet, z0], [x1, feet, z1]];

        let chain = walk(&mut registry, world, ALICE, on([8.5, 10.5, 10.5, 10.5]), t0);
        assert_eq!(
            chain.keys().copied().collect::<Vec<_>>(),
            [28, 29, 70, 189, 556, 700]
        );
        let told: Vec<&Outgoing> = chain.values().flatten().collect();
        // The claim, the cubes and their pickups; the bag's change and the 0x26 go as theirs do.
        let mine = |out: &Outgoing| {
            !matches!(
                out.event,
                WorldEvent::LiquidChanged { .. } | WorldEvent::InventoryChanged { .. }
            )
        };
        assert!(
            told.iter()
                .filter(|out| mine(out))
                .all(|out| out.to == ALICE),
            "{told:#?}"
        );
        // +28: the body-only change of the cell, its body naming alice.
        let pos = BlockPos::new(10, y, 10);
        assert_eq!(chain[&28].len(), 1);
        assert!(
            matches!(&chain[&28][0].event, WorldEvent::PlantsChanged(cells) if cells == &[(pos, None)])
        );
        let instance = registry.instance(world).unwrap();
        let body = instance.body_at(pos).unwrap();
        let prefab = format!("{prefix}geode_crystal_small");
        assert_eq!(body[..], super::body(&prefab, &[alice])[..]);
        // The capture's taker, entity 20451: its claim's 76 bytes; none, D1b's ground body.
        assert_eq!(super::body(&prefab, &[EntityId(20_451)]).len(), 76);
        let rules = &DelveData::builtin().dressing.coins;
        assert_eq!(
            super::body(&prefab, &[]),
            rules.body("geode_crystal_small")[..]
        );
        // +29: the crystal then the powerup, ids in a row, at the centre, collecting themselves.
        assert_eq!(
            spawned(&chain[&29]),
            [(CRYSTAL, 1), (data().powerup.as_str(), 1)]
        );
        let cubes: Vec<&LootCube> = (chain[&29].iter())
            .filter_map(|out| match &out.event {
                WorldEvent::LootSpawned(cube) => Some(cube),
                _ => None,
            })
            .collect();
        assert_eq!(cubes[1].cube.0, cubes[0].cube.0 + 1);
        for cube in &cubes {
            assert_eq!(cube.at, Position::new(10.5, 32.5, 10.5));
            assert!(cube.collects_itself && cube.particles.is_empty() && cube.sound.is_empty());
            assert_eq!(cube.owner, alice);
        }
        // +70: the crystal in the bag, the 0x26 and the crystal's cube flown (0.5 / 20 s).
        let own = &chain[&70];
        assert!(matches!(own[0].event, WorldEvent::InventoryChanged { .. }));
        let liquid = own.iter().find_map(|out| match out.event {
            WorldEvent::LiquidChanged { now, .. } => Some((now.kind, now.data)),
            _ => None,
        });
        assert_eq!(liquid, Some((COIN_KIND, 2)));
        let flown = |told: &[Outgoing]| -> Vec<(EntityId, f32)> {
            let flown = told.iter().filter_map(|out| match out.event {
                WorldEvent::LootPickedUp { cube, flight, .. } => Some((cube, flight)),
                _ => None,
            });
            flown.collect()
        };
        assert_eq!(flown(own), [(cubes[0].cube, 0.025)]);
        assert_eq!(held(&registry, world, ALICE, CRYSTAL), 1);
        // +189 the crystal's cube goes; the powerup is taken at +556 and goes after its flight.
        let gone = |told: &[Outgoing]| -> Vec<EntityId> {
            let gone = told.iter().filter_map(|out| match out.event {
                WorldEvent::LootGone { cube, .. } => Some(cube),
                _ => None,
            });
            gone.collect()
        };
        assert_eq!(gone(&chain[&189]), [cubes[0].cube]);
        assert_eq!(flown(&chain[&556]), [(cubes[1].cube, 0.025)]);
        assert_eq!(gone(&chain[&700]), [cubes[1].cube]);

        // The small delve coin, then the large one: the shard after the powerup.
        let t1 = t0 + Duration::from_secs(2);
        let chain = walk(
            &mut registry,
            world,
            ALICE,
            on([10.5, 10.5, 14.5, 10.5]),
            t1,
        );
        let powerup = (data().powerup.as_str(), 1);
        assert_eq!(spawned(&chain[&29]), [(CRYSTAL, 1), powerup, (SHARD, 1)]);
        let t2 = t1 + Duration::from_secs(2);
        let chain = walk(
            &mut registry,
            world,
            ALICE,
            on([14.5, 10.5, 18.5, 10.5]),
            t2,
        );
        assert_eq!(spawned(&chain[&29]), [(CRYSTAL, 15), powerup, (SHARD, 5)]);
        assert_eq!(gone(&chain[&189]).len(), 2);
        assert_eq!(held(&registry, world, ALICE, CRYSTAL), 17);
        assert_eq!(held(&registry, world, ALICE, SHARD), 6);
        // Alice crossing them again takes none; bob takes the geode coin too, its body both.
        let t3 = t2 + Duration::from_secs(2);
        let back = on([14.5, 10.5, 8.5, 10.5]);
        assert!(walk(&mut registry, world, ALICE, back, t3).is_empty());
        let bob = entity(&registry, BOB);
        let chain = walk(&mut registry, world, BOB, on([10.5, 12.5, 10.5, 10.5]), t3);
        assert!(
            chain
                .values()
                .flatten()
                .filter(|out| mine(out))
                .all(|out| out.to == BOB)
        );
        assert_eq!(spawned(&chain[&29]), [(CRYSTAL, 1), powerup]);
        let body = registry.instance(world).unwrap().body_at(pos).unwrap();
        assert_eq!(body[..], super::body(&prefab, &[alice, bob])[..]);

        // Delve Day: bob's crystals and shards doubled, carol's (a Patron) tripled.
        let t4 = t3 + Duration::from_secs(2);
        registry.set_wall_clock(t4, MONDAY_MS);
        let across = on([14.5, 12.5, 14.5, 8.5]);
        let chain = walk(&mut registry, world, BOB, across, t4);
        assert_eq!(spawned(&chain[&29]), [(CRYSTAL, 2), powerup, (SHARD, 2)]);
        let chain = walk(&mut registry, world, CAROL, across, t4);
        assert_eq!(spawned(&chain[&29]), [(CRYSTAL, 3), powerup, (SHARD, 3)]);
        assert_eq!(held(&registry, world, CAROL, SHARD), 3);
    }

    /// The install's: each coin's items are items, and the powerup's 0x1D8 holds the hookshot's
    /// fuel, the effect the capture saw it give (gap-2-3 §6.2).
    /// The loot objective (`collect`): a tier whose path wants 5 crystals a player, its three
    /// players each wholly present (no span yet): 15. Alice's small coin makes its f3 node 1/15,
    /// her large one 16/15 and met, the objective with it; Bob's claim after that leaves the met
    /// node as it was.
    #[test]
    fn claimed_coins_fill_the_loot_objective() {
        use super::super::path;
        use super::super::plan::{self, Objective};
        let (_store, mut registry, world) = world();
        let t0 = Instant::now();
        registry.set_wall_clock(t0, TUESDAY_MS);
        let (y, feet) = (32, 32.0);
        let instance = registry.instance_mut(world).unwrap();
        let data = &DelveData::builtin().plan;
        let delve = instance.delve_mut().unwrap();
        let mut made = delve.plans_mut().get(data, 0).clone();
        made.objective = Objective::Loot {
            key: "crystals".into(),
            name: "$DelveRequirement_Goal_Crystals".into(),
            per_player: 5,
        };
        delve.plans_mut().set(data, made.clone());
        let state = delve.service_mut().state_mut();
        state.requirement = Some(plan::requirement(data, &made));
        (state.scalars.index, state.scalars.path_phase) = (0, true);
        delve.coins.place([10, y, 10], "delve_crystal_small");
        delve.coins.place([14, y, 10], "delve_crystal_large");
        let node = |registry: &Registry| {
            let state = registry
                .instance(world)
                .unwrap()
                .delve()
                .unwrap()
                .service()
                .state();
            let tree = state.requirement.clone().unwrap();
            let loot = tree
                .children
                .into_iter()
                .find(|child| child.key == "loot")
                .unwrap();
            let field = |n: u64| {
                loot.fields
                    .iter()
                    .find(|(at, _)| *at == n)
                    .unwrap()
                    .1
                    .clone()
            };
            (field(3), field(4), field(5))
        };
        let met = |registry: &Registry| path::objective_met(registry.instance(world).unwrap(), 0);
        // The tier start's node: f1 its target until the first credit or heartbeat.
        assert_eq!(
            node(&registry),
            (SVal::Bool(false), SVal::Int(5), SVal::Int(0))
        );
        let on = |[x0, z0, x1, z1]: [f32; 4]| [[x0, feet, z0], [x1, feet, z1]];

        walk(&mut registry, world, ALICE, on([8.5, 10.5, 10.5, 10.5]), t0);
        assert_eq!(
            node(&registry),
            (SVal::Bool(false), SVal::Int(15), SVal::Int(1))
        );
        assert!(!met(&registry));
        let t1 = t0 + Duration::from_secs(1);
        walk(
            &mut registry,
            world,
            ALICE,
            on([12.5, 10.5, 14.5, 10.5]),
            t1,
        );
        assert_eq!(
            node(&registry),
            (SVal::Bool(true), SVal::Int(15), SVal::Int(16))
        );
        assert!(met(&registry));
        let t2 = t1 + Duration::from_secs(1);
        walk(&mut registry, world, BOB, on([12.5, 10.5, 14.5, 10.5]), t2);
        assert_eq!(
            node(&registry),
            (SVal::Bool(true), SVal::Int(15), SVal::Int(16))
        );
    }

    #[test]
    fn the_coins_items_and_powerup_are_the_installs() {
        let Some(content) = installed() else {
            return;
        };
        let data = data();
        for (name, row) in &data.coins {
            let prefab = format!("{}{name}", data.prefix);
            assert!(content.blocks.item_block(&prefab).is_some(), "{prefab}");
            for drop in row.drops.iter().filter(|drop| drop.item != data.powerup) {
                assert!(
                    content.items.get(&drop.item).is_some(),
                    "{name}: {}",
                    drop.item
                );
            }
        }
        let powerup = content.prefabs.get(&data.powerup).unwrap();
        let fuel = "abilities/discovery/hookshot/hookshot_effect_add_fuel_01";
        assert!(
            powerup.pickup_effects.iter().any(|effect| effect == fuel),
            "{:?}",
            powerup.pickup_effects
        );
    }
}
