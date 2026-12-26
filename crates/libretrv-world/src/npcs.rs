//! The placed NPC creatures that walk about. A placed object whose prefab is a creature of the
//! `wanderer` brain (the tutorial village's chickens, a Good Karma monkey) walks about where it
//! was placed. The official server walked them so. One of the `immobile` brain, or any other,
//! stands. In na the six `chicken_wanderer_01` got 643 `SetVelocity`s, the rooster and the idle
//! Sebastians none.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use libretrv_store::ObjectId;
use tracing::debug;

use crate::Registry;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::mobs::{WANDER_RADIUS, WANDER_TURNS, WANDER_WALKS};
use crate::objects::{ObjectSpec, ObjectView};
use crate::spawner::{Ground, OpenGround, Place};

/// The brain of a placed creature that walks (the prefabs' 0xDE).
pub const WANDERER: &str = "wanderer";

/// How fast a placed creature walks, in blocks a second (the village chickens'
/// pace).
pub const WALK_SPEED: f32 = 2.72;

/// How fast a captured entry's creature walks, in blocks a second (cl: the December hub's
/// penguins' walks at 2.04; the official server then slowed each to about 0.2 before it stopped,
/// which trvd leaves out).
pub const HUB_WALK_SPEED: f32 = 2.04;

/// How often a wandering store turns, in seconds, at least.
pub const MERCHANT_TURN: f32 = 3.0;

/// How much later than [`MERCHANT_TURN`] a wandering store's turn may come, in seconds, drawn.
pub const MERCHANT_TURN_SPREAD: f32 = 0.04;

/// A walk shorter than this, in blocks, is not made.
const SHORTEST_WALK: f32 = 0.5;

/// The steps a walk's way is looked at, in blocks.
const LOOK_STEP: f32 = 0.25;

/// One placed creature's walking.
#[derive(Debug, Clone, PartialEq)]
struct Walker {
    entity: EntityId,
    /// Where it was placed: its cell's floor centre.
    home: [f32; 3],
    /// Where it stands, or set off from.
    at: [f32; 3],
    yaw: f32,
    /// A walk under way: where it ends and when.
    walk: Option<([f32; 3], Instant)>,
    next_think: Instant,
    draws: Draws,
    /// Its walk's speed, in blocks a second.
    speed: f32,
    /// A store: it turns and never walks.
    turns: bool,
}

/// A walker's or a placing's draws: splitmix64 from a seed.
#[derive(Debug, Clone, PartialEq)]
struct Draws(u64);

impl Draws {
    /// The next draw in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (crate::worldgen::mix(self.0) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The placed creatures that walk in one instance, by their objects' ids, and its entry's.
#[derive(Debug, Default)]
pub(crate) struct Walkers {
    by_object: BTreeMap<ObjectId, Walker>,
    /// The objects shown that do not walk.
    standing: BTreeSet<ObjectId>,
    /// The entry's creatures not yet walking, which the next tick sets walking.
    entry_due: Vec<(EntityId, [f32; 3])>,
    /// The entry's creatures, by entity.
    by_entry: BTreeMap<EntityId, Walker>,
    /// The stores held still, each by the players who have it open ([`Registry::hold_merchant`]).
    held: BTreeMap<EntityId, BTreeSet<SessionId>>,
}

/// The cell of the point `at`.
fn cell_of(at: [f32; 3]) -> BlockPos {
    BlockPos::new(
        at[0].floor() as i32,
        at[1].floor() as i32,
        at[2].floor() as i32,
    )
}

/// The floor centre of `cell`, where a placed object stands.
fn floor_centre(cell: BlockPos) -> [f32; 3] {
    [cell.x as f32 + 0.5, cell.y as f32, cell.z as f32 + 0.5]
}

impl Walkers {
    /// The walkers of an instance whose entry's creatures `entry` walk.
    pub(crate) fn with_entry(entry: &[(EntityId, [f32; 3])]) -> Self {
        Self {
            entry_due: entry.to_vec(),
            ..Self::default()
        }
    }

    /// What the player of `session` is told after the spawn of `object`: where its creature stands
    /// when it is not at home.
    pub(crate) fn shown(&self, session: SessionId, object: &ObjectView) -> Option<Outgoing> {
        let walker = self.by_object.get(&object.id)?;
        walker.away().map(|moved| Outgoing::new(session, moved))
    }

    /// What the player of `session` is told after its join: where each of the entry's creatures
    /// stands that is not at home.
    pub(crate) fn shown_entry(&self, session: SessionId) -> impl Iterator<Item = Outgoing> + '_ {
        let away = self.by_entry.values().filter_map(Walker::away);
        away.map(move |moved| Outgoing::new(session, moved))
    }
}

impl Walker {
    /// Where it stands when it stands away from home, a newcomer's to be told; `None` at home or
    /// on a walk, whose end tells it.
    fn away(&self) -> Option<WorldEvent> {
        (self.walk.is_none() && self.at != self.home).then_some(WorldEvent::MobMoved {
            mob: self.entity,
            position: self.at,
            yaw: self.yaw,
            look: self.yaw,
            velocity: [0.0; 3],
        })
    }
}

impl Instance {
    /// Whether the placed object at `path` is a creature that walks.
    fn walks(&self, path: &str) -> bool {
        self.content().npc_brains.brain(path) == Some(WANDERER)
    }

    /// One tick of the placed creatures that walk at `now`. The objects shown so far that walk
    /// get their walker, and those gone lose it. Each one due thinks or ends its walk. The
    /// entry's the same, from its first tick.
    pub(crate) fn tick_walkers(&mut self, now: Instant) -> Vec<Outgoing> {
        let think = self.content().data.tuning().ai.wander_think;
        let mut walkers = std::mem::take(&mut self.walkers);
        let objects = &self.objects;
        walkers.by_object.retain(|id, _| objects.contains_key(id));
        walkers.standing.retain(|id| objects.contains_key(id));
        // Each object is looked at once, when it was first shown (it has an entity then).
        for object in objects.values() {
            let known =
                walkers.by_object.contains_key(&object.id) || walkers.standing.contains(&object.id);
            let Some(entity) = object.entity.filter(|_| !known) else {
                continue;
            };
            if !self.walks(&object.path) {
                walkers.standing.insert(object.id);
                continue;
            }
            let home = floor_centre(object.cell);
            let turns = self.content().npc_stores.catalogs(&object.path).is_some();
            let walker = Walker {
                entity,
                home,
                at: home,
                yaw: 0.0,
                walk: None,
                next_think: now + if turns { merchant_turn(0.0) } else { think },
                draws: Draws(object.id.0.cast_unsigned() ^ entity.0.rotate_left(32)),
                speed: WALK_SPEED,
                turns,
            };
            debug!(mob = %entity, path = %object.path, "a placed creature walks about");
            walkers.by_object.insert(object.id, walker);
        }
        for (entity, home) in std::mem::take(&mut walkers.entry_due) {
            let walker = Walker {
                entity,
                home,
                at: home,
                yaw: 0.0,
                walk: None,
                next_think: now + think,
                draws: Draws(entity.0.rotate_left(32) ^ 0x5741_4E44),
                speed: HUB_WALK_SPEED,
                turns: false,
            };
            walkers.by_entry.insert(entity, walker);
        }
        // A store is held while a player present has it open.
        walkers.held.retain(|_, open| {
            open.retain(|session| self.player(*session).is_some());
            !open.is_empty()
        });
        let mut events = Vec::new();
        for walker in walkers.by_object.values_mut() {
            let told = if walker.turns {
                let held = walkers.held.contains_key(&walker.entity);
                Self::turn(walker, now, held)
            } else {
                self.step(walker, now, think)
            };
            let home = cell_of(walker.home);
            events.extend(told.iter().flat_map(|told| self.to_holders(home, told)));
        }
        for walker in walkers.by_entry.values_mut() {
            let told = self.step(walker, now, think);
            events.extend(told.iter().flat_map(|told| self.to_all(told)));
        }
        self.walkers = walkers;
        events
    }

    /// One walker's tick at `now`, thinking every `think`: what its client is told, if anything.
    fn step(&self, walker: &mut Walker, now: Instant, think: Duration) -> Option<WorldEvent> {
        if let Some((to, ends)) = walker.walk {
            if now < ends {
                return None;
            }
            walker.walk = None;
            walker.at = to;
            walker.next_think = now + think;
            return Some(WorldEvent::MobMoved {
                mob: walker.entity,
                position: to,
                yaw: walker.yaw,
                look: walker.yaw,
                velocity: [0.0; 3],
            });
        }
        if now < walker.next_think {
            return None;
        }
        walker.next_think = now + think;
        if walker.draws.unit() < WANDER_WALKS {
            let bearing = walker.draws.unit() * std::f32::consts::TAU;
            let reach = walker.draws.unit() * WANDER_RADIUS;
            let [x, y, z] = walker.home;
            let goal = [x + bearing.sin() * reach, y, z + bearing.cos() * reach];
            let to = self.walkable_to(walker.at, goal);
            let [dx, dz] = [to[0] - walker.at[0], to[2] - walker.at[2]];
            let length = dx.hypot(dz);
            if length < SHORTEST_WALK {
                debug!(mob = %walker.entity, ?goal, "a placed creature's walk is blocked");
                return None;
            }
            debug!(mob = %walker.entity, ?to, "a placed creature walks");
            walker.yaw = dx.atan2(dz);
            let speed = walker.speed;
            let velocity = [dx / length * speed, 0.0, dz / length * speed];
            walker.walk = Some((to, now + Duration::from_secs_f32(length / speed)));
            Some(WorldEvent::MobSteered {
                mob: walker.entity,
                yaw: walker.yaw,
                look: walker.yaw,
                velocity,
            })
        } else if walker.draws.unit() < WANDER_TURNS {
            walker.yaw = walker.draws.unit() * std::f32::consts::TAU - std::f32::consts::PI;
            Some(WorldEvent::MobTurned {
                mob: walker.entity,
                yaw: walker.yaw,
            })
        } else {
            None
        }
    }

    /// A wandering store's tick at `now`, `held` while its store is open: its turn when due and not
    /// held.
    fn turn(walker: &mut Walker, now: Instant, held: bool) -> Option<WorldEvent> {
        if now < walker.next_think {
            return None;
        }
        walker.next_think = now + merchant_turn(walker.draws.unit());
        if held {
            return None;
        }
        walker.yaw = walker.draws.unit() * std::f32::consts::TAU - std::f32::consts::PI;
        Some(WorldEvent::MinionTurned {
            minion: walker.entity,
            yaw: walker.yaw,
        })
    }

    /// Holds the store `merchant` still while the player of `session` has it open, or lets it
    /// turn again once `open` is false and no other player has it open.
    pub(crate) fn hold_merchant(&mut self, session: SessionId, merchant: EntityId, open: bool) {
        let held = &mut self.walkers.held;
        if open {
            held.entry(merchant).or_default().insert(session);
        } else if let Some(players) = held.get_mut(&merchant) {
            players.remove(&session);
            if players.is_empty() {
                held.remove(&merchant);
            }
        }
    }

    /// How far toward `goal` a creature standing at `from` walks on its level.
    fn walkable_to(&self, from: [f32; 3], goal: [f32; 3]) -> [f32; 3] {
        let [dx, dz] = [goal[0] - from[0], goal[2] - from[2]];
        let length = dx.hypot(dz);
        let steps = (length / LOOK_STEP).floor() as u32;
        let mut reached = from;
        for step in 1..=steps {
            let along = step as f32 * LOOK_STEP / length;
            let at = [from[0] + dx * along, from[1], from[2] + dz * along];
            let feet = cell_of(at);
            let up = |by: i32| BlockPos::new(feet.x, feet.y + by, feet.z);
            let free = self.block_at(feet).is_air() && self.block_at(up(1)).is_air();
            if !free || self.block_at(up(-1)).is_air() {
                break;
            }
            reached = at;
        }
        reached
    }
}

/// The time to a wandering store's next turn, `draw` in `[0, 1)`.
fn merchant_turn(draw: f32) -> Duration {
    Duration::from_secs_f32(MERCHANT_TURN + draw * MERCHANT_TURN_SPREAD)
}

impl Registry {
    /// Holds the store `merchant` of `session`'s player's world still while that player has its
    /// store open, or lets it turn again when `open` is false; nothing out of a
    /// world.
    pub fn hold_merchant(&mut self, session: SessionId, merchant: EntityId, open: bool) {
        let world = self.world_of(session);
        if let Some(instance) = world.and_then(|world| self.instance_mut(world)) {
            instance.hold_merchant(session, merchant, open);
        }
    }
}

/// The share of the hexes of a Good Karma NPC's zones near the spawn that bear one. An
/// official world shows 1 to 5 in a visit, never two in one place.
pub const GOOD_KARMA_SHARE: f32 = 0.1;

/// How far from its hex's site a Good Karma NPC stands at most, in blocks.
const GOOD_KARMA_REACH: f32 = 40.0;

/// How near a dungeon or a shrine one may stand, in blocks: the open ground's points' (data/
/// spawn_layers.yaml `points.clear`).
const GOOD_KARMA_CLEAR: i32 = 8;

/// The tries a Good Karma NPC makes for ground to stand on (the spawner's `points.tries`).
const GOOD_KARMA_TRIES: u32 = 6;

/// The Good Karma NPCs the adventure world of `ground` within `bounds` places, drawn from its seed.
/// They go in each hex within the map's rings of the spawn whose zone lists a spawn layer of a row
/// of `data`, with chance [`GOOD_KARMA_SHARE`]. Each is one of those rows at a point within
/// `GOOD_KARMA_REACH` of the hex's site where the open ground holds one, turned by a draw.
#[must_use]
pub fn good_karma(
    ground: &crate::AdventureGround,
    bounds: &libretrv_store::Aabb,
    data: &crate::data::Data,
) -> Vec<ObjectSpec> {
    use crate::adventure::dungeons::MAP_RINGS;
    let open = OpenGround { ground, bounds };
    let recipe = ground.recipe();
    let rings = (1..=MAP_RINGS).flat_map(|ring| ground.spawn_hex().ring(ring));
    let mut placed = Vec::new();
    for hex in rings {
        let zone = ground
            .layout()
            .zone_of(hex)
            .and_then(|at| recipe.zones.get(at));
        let Some(zone) = zone else {
            continue;
        };
        // A zone names its layers under `biome/gen/` (WORLD_DATA f9).
        let lists = |layer: &String| {
            let listed = zone.layers.iter();
            listed
                .map(|of| of.trim_start_matches("biome/gen/"))
                .any(|of| of == layer)
        };
        let rows: Vec<&crate::data::GoodKarma> = (data.good_karma().iter())
            .filter(|row| row.layers.iter().any(lists))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let [q, r] = [hex.q, hex.r].map(|v| u64::from(v.cast_unsigned()));
        let mut draws = Draws(u64::from(ground.world().seed) ^ (q << 32) ^ r ^ 0x600D_CA72);
        if draws.unit() >= GOOD_KARMA_SHARE {
            continue;
        }
        let row = rows[(draws.unit() * rows.len() as f32) as usize % rows.len()];
        // On the ground, or where its layer's points stand when that is a spawn layer (the
        // pirate-hat pebble's sea floor).
        let layer = row.layers.iter().find(|layer| lists(layer));
        let stand = layer.and_then(|layer| data.spawn_layers().stand(layer));
        let (place, band) = stand.unwrap_or((Place::Ground, [i32::MIN, i32::MAX]));
        let [sx, sz] = ground.layout().site(hex);
        for _ in 0..GOOD_KARMA_TRIES {
            let (bearing, reach) = (draws.unit() * std::f32::consts::TAU, draws.unit());
            let x = (sx + bearing.sin() * reach * GOOD_KARMA_REACH).floor() as i32;
            let z = (sz + bearing.cos() * reach * GOOD_KARMA_REACH).floor() as i32;
            if let Some(y) = open.floor(x, z, GOOD_KARMA_CLEAR, place, band) {
                placed.push(ObjectSpec {
                    path: row.prefab.clone(),
                    cell: BlockPos::new(x, y, z),
                    rotation: (draws.unit() * 4.0) as u8 % 4,
                    tilt: 0,
                });
                break;
            }
        }
    }
    placed
}
