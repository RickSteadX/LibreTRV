//! What a projectile's steps meet do on the sim (FACT `FUN_1408bd970`; docs/research/
//! abilities-icemage.md section 3.7): each step's contacts ([`super::sweep`]) are handled in
//! order, and the first that stops it ends the walk. It rests at that contact, [`REST_OFFSET`] off
//! along its normal (a zero normal leaves it on the contact: the fallback vector `DAT_1413e3810`
//! is zeroed at 0x140056930); the contacts past it are never handled. [`Flown`] says how its
//! steps ended.
//!
//! A body (`FUN_1407851a0`): the body's direct hit, then the area of the projectile's 0xAE f18
//! about the contact point (`FUN_140784dc0`: the point the impact gets, turned by the bullet's
//! rotation, identity by default): at most [`MAX_AREA_TARGETS`] hostile bodies the pair test
//! passes, in target order, a sphere tested against their capsules or boxes, any other shape as
//! a sphere of its extent (ours: which builder the area takes is UNKNOWN), in one landing, the
//! direct target first. It is pierced when its group shares a bit with the projectile's 0xAE f7 or
//! it holds the tag `pierce` (`FUN_1407843d0`), asked before the hit lands as the walk's listener
//! asks it (`FUN_140783fb0`; the handler's second ask after the hit is taken as the same, ours),
//! up to [`MAX_PIERCED`] (past it the stop is ours: the exe walks on, the projectile marked
//! stopped); else the projectile stops, its impact at the body with 0xAE f16, else where it
//! rests with f27, else none. Each body is hit once a projectile (its hit set): one hit
//! already stops it bare when it does not pierce, and troved takes it away at the next tick (ours).
//!
//! A 0x22A's body (the same handler, its tests `FUN_1406318b0`, `FUN_140631920`, `FUN_140631850`):
//! nothing for a body it hit already; a hostile one is hit by the hit in force, f3 and from the
//! turn on s1.f1, none that deals nothing and carries no effect (OBSERVED: a melee boomerang's pass
//! shows no hit), and then turns it when its f7 does not hold the group and its f11 does, at the
//! contact, else it flies on. Its owner stops it once it has turned, else it passes; its impact as
//! a body's. Friends it never meets (`Sim::fly` lists hostile bodies and the owner). Its contact
//! with the owner is the swept point against the body as any other's (FACT `FUN_1408bde30`: its
//! f18 is of type 0, no shape, X2); `Chunk`'s test comes at the catch.
//!
//! A block (`FUN_140785650`): skipped when pierced already; worn when the hit's f31 is above 0,
//! by the block tool's gates and its tally ([`crate::wear`]) with the hitter's stat 14
//! (`FUN_140765c00`), never by a summon's (`Sim::wear_from`); pierced when f7 holds bit 0 (the
//! world flag `FUN_14092d550` taken as clear, ours) or its hardness is a plant's
//! (`FUN_1407842c0`), up to [`MAX_PIERCED`]; else a 0x22A with bit 0 in its f11 turns
//! (`FUN_1407844d0`), else the projectile stops, its impact where it rests (FACT `FUN_140784670`).
//!
//! A friend (`FUN_140784200`), met only by a projectile whose f17 heals: healed once, its f17's
//! effects first, its caster the healer (`FUN_140784a00`), and the projectile flies on.
//!
//! A turn ends its step's walk (`FUN_1408bd970`), and its update waits for its time
//! ([`super::HeldTurn`]). A flown 0x22A goes at life's end like any other, with no impact unless
//! f20 (0 on all three), not at f2 + 1 s (the exe's fallback). Its passes hold no cap of 100 as the
//! exe's do (ours: a hit set that size takes 100 bodies in one flight).
//!
//! Left out: a 0xAE's bounce (f11 to f13, 0 in all 484 ability prefabs); f19 (−1 in 483 of 484, and
//! iceshards' 1 names a 0x0C f2 no shot spawn carries); the wear of a projectile no player's chain
//! owns (the manager's actor 0, a mob's bullets).

use std::time::Instant;

use trove_content::tables::{
    BlockAttack, DamageInfo, DamageParameters, MeleeShape, Prefab, Projectile,
};

use crate::block_kinds::PLANT_HARDNESS;
use crate::effects::Via;
use crate::entities::Spawned;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Sim;
use crate::motion::Blocks;
use crate::wear::BlockTool;

use super::sweep::{self, Body, Contact, FALL_OUT_Y, Met};
use super::{Flight, HeldTurn, ShotHit, TERRAIN_MASK, Target, root_of, spare_of};

/// How far off its contact a stopped projectile rests, along the contact's normal (FACT
/// `FUN_1408bd970`).
pub(crate) const REST_OFFSET: f32 = 0.001;

/// A projectile pierces no more once its hit set or its pierced blocks hold more than this (FACT
/// `FUN_1407851a0`, `FUN_140785650`).
pub(crate) const MAX_PIERCED: usize = 99;

/// The most bodies one area hit takes (FACT `FUN_140784dc0`).
pub(crate) const MAX_AREA_TARGETS: usize = 100;

/// The tag a body is pierced through (FACT `FUN_1407843d0`).
pub(crate) const PIERCE_TAG: &str = "pierce";

/// The stat a projectile's wear on a block adds by (FACT `FUN_140765c00`: 14, the exe's Mining).
pub(crate) const MINING_STAT: usize = 14;

/// One sweep of a projectile: what its walk reads beside the sim.
pub(crate) struct Walk<'a> {
    /// The projectile.
    pub(crate) id: EntityId,
    /// Its caster.
    pub(crate) caster: EntityId,
    /// How many spawns deep its birth is, 0 at the tick.
    pub(crate) depth: u8,
    /// The sweep's time.
    pub(crate) now: Instant,
    /// The world's blocks.
    pub(crate) blocks: &'a Blocks<'a>,
    /// The bodies it may meet: the hostile targets with a body, and its friends when it heals.
    pub(crate) targets: &'a [Target],
    /// Whether it heals its friends (module docs).
    pub(crate) heals: bool,
    /// Its prefab.
    pub(crate) prefab: &'a Prefab,
    /// Its prefab's 0xAE.
    pub(crate) projectile: &'a Projectile,
}

impl Walk<'_> {
    /// Whether `target` is a friend it heals (module docs).
    fn heals_friend(&self, target: &Target) -> bool {
        self.heals && !target.hostile
    }
}

/// Where a projectile stopped (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stop {
    /// Where it rests.
    pub(crate) rest: [f32; 3],
    /// Where its impact goes; `None` for none.
    pub(crate) impact_at: Option<[f32; 3]>,
    /// Whether a block stopped it, else a body.
    pub(crate) on_block: bool,
}

/// How a projectile's sweep ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Flown {
    /// It flies on.
    On,
    /// It flew its life out.
    Expired,
    /// It stopped.
    Stopped(Stop),
    /// A step ended below [`FALL_OUT_Y`], here.
    Fell([f32; 3]),
}

impl Sim {
    /// Sweeps the steps of `flight` that begin before the next tick, `elapsed` seconds after its
    /// birth (module docs): what their contacts tell, and how it ended.
    pub(crate) fn sweep_steps(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        elapsed: f32,
    ) -> (Vec<Outgoing>, Flown) {
        let (mut events, flown) = self.walk_steps(walk, flight, elapsed);
        // A turn swept ahead is told at its time, or at the end of what turned.
        let until = if flown == Flown::On {
            elapsed
        } else {
            f32::INFINITY
        };
        let (due, held) = std::mem::take(&mut flight.held_turns)
            .into_iter()
            .partition(|turn| turn.at <= until);
        flight.held_turns = held;
        for turn in due {
            events.extend(self.tell_turn(walk, turn));
        }
        (events, flown)
    }

    /// The steps of `flight` that begin before the next tick ([`Sim::sweep_steps`]).
    fn walk_steps(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        elapsed: f32,
    ) -> (Vec<Outgoing>, Flown) {
        let ahead = elapsed + crate::mobs::TICK.as_secs_f32();
        let mut events = Vec::new();
        while let Some(step) = flight.next_step(ahead) {
            let contacts = sweep::contacts(&step, flight, walk.targets, walk.blocks);
            let (told, stop) = self.handle_contacts(walk, flight, contacts);
            events.extend(told);
            if let Some(stop) = stop {
                return (events, Flown::Stopped(stop));
            }
            if step.to[1] < FALL_OUT_Y {
                return (events, Flown::Fell(step.to));
            }
            if let Some((at, normal)) = flight.distance_turn() {
                turn(walk, flight, at, normal);
            }
        }
        if elapsed > flight.life {
            return (events, Flown::Expired);
        }
        (events, Flown::On)
    }

    /// Handles `contacts` of one step of `flight` in order (module docs): what they tell, and
    /// where it stopped, `None` while it flies on.
    fn handle_contacts(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        contacts: Vec<Contact>,
    ) -> (Vec<Outgoing>, Option<Stop>) {
        let mut events = Vec::new();
        let made = flight.returner.as_ref().map(|turning| turning.made);
        for contact in contacts {
            let (told, stop) = match contact.met.clone() {
                Met::Body { target, body } => self.touch_body(walk, flight, &contact, target, body),
                Met::Block { cell, hardness } => {
                    self.touch_block(walk, flight, &contact, cell, hardness)
                }
            };
            events.extend(told);
            if stop.is_some() {
                return (events, stop);
            }
            // A turn ends the walk (module docs).
            if flight.returner.as_ref().map(|turning| turning.made) != made {
                break;
            }
        }
        (events, None)
    }

    /// A contact with `body` of `target` (module docs).
    fn touch_body(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        contact: &Contact,
        target: Target,
        body: Body,
    ) -> (Vec<Outgoing>, Option<Stop>) {
        if walk.heals_friend(&target) {
            if !flight.touched.bodies.insert(target.entity) {
                return (Vec::new(), None);
            }
            return (self.heal_friend(walk, target.entity), None);
        }
        if flight.returner.is_some() {
            return self.touch_as_returner(walk, flight, contact, target, body);
        }
        // Asked before the hit lands (module docs).
        let pierces = flight.pierce & body.group != 0 || self.holds_tag(target.entity, PIERCE_TAG);
        // Hit already: no second hit, and a bare stop unless it pierces.
        if flight.touched.bodies.contains(&target.entity) {
            let stop = (!pierces).then(|| stop_at(contact, None, false));
            return (Vec::new(), stop);
        }
        let events = self.hit_at_contact(walk, flight, contact, &target);
        if pierces && flight.touched.bodies.len() <= MAX_PIERCED {
            return (events, None);
        }
        (events, Some(body_stop(walk, contact, &target)))
    }

    /// A 0x22A's contact with `body` of `target` (module docs).
    fn touch_as_returner(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        contact: &Contact,
        target: Target,
        body: Body,
    ) -> (Vec<Outgoing>, Option<Stop>) {
        if target.entity == walk.caster {
            let stop = flight
                .has_turned()
                .then(|| body_stop(walk, contact, &target));
            return (Vec::new(), stop);
        }
        if flight.touched.bodies.contains(&target.entity) {
            return (Vec::new(), None);
        }
        let in_force = in_force(walk.projectile, flight);
        let effects = !in_force.on_hit.is_empty() || !in_force.second_effect.is_empty();
        let events = if in_force.hit.deals_damage() || effects {
            self.hit_at_contact(walk, flight, contact, &target)
        } else {
            flight.touched.bodies.insert(target.entity);
            Vec::new()
        };
        if flight.pierce & body.group == 0 && flight.turns_on(body.group) {
            turn(walk, flight, contact.point, contact.normal);
        }
        (events, None)
    }

    /// The hit of the projectile of `walk` on `target`, the body it met at `contact`, and on those
    /// the area there takes, each once (module docs).
    fn hit_at_contact(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        contact: &Contact,
        target: &Target,
    ) -> Vec<Outgoing> {
        // Where its hits are dealt from.
        if let Some(place) = self.ents.place.get_mut(&walk.id) {
            place.at = contact.point;
        }
        flight.touched.bodies.insert(target.entity);
        let area = area_targets(walk, flight, contact.point);
        flight
            .touched
            .bodies
            .extend(area.iter().map(|hit| hit.entity));
        let hits: Vec<Target> = std::iter::once(target.clone()).chain(area).collect();
        let parameters = landed(walk.projectile, flight);
        let who = (walk.id, walk.caster, spare_of(walk.id));
        self.hit_targets(walk.blocks, who, (&hits, &parameters), walk.now, walk.depth)
    }

    /// The update `walk`'s viewers are told of `turn`.
    fn tell_turn(&self, walk: &Walk<'_>, turn: HeldTurn) -> Vec<Outgoing> {
        let event = WorldEvent::BulletTurned {
            bullet: walk.id,
            pierce: turn.pierce,
            from: turn.from,
            to: turn.to,
        };
        let told = self.ents.told.get(&walk.id).map_or(&[][..], Vec::as_slice);
        self.to_told(told, &event)
    }

    /// The heal of the projectile of `walk` on its friend `target` (module docs): the effect its
    /// f17 puts on the target, then the healer's, as a hit's f16 with its source, then the health.
    fn heal_friend(&mut self, walk: &Walk<'_>, target: EntityId) -> Vec<Outgoing> {
        let heal = &walk.projectile.heal;
        let mut events = Vec::new();
        for (holder, path) in [(target, &heal.on_target), (walk.caster, &heal.on_healer)] {
            if path.is_empty() {
                continue;
            }
            let who = (holder, walk.caster, spare_of(walk.id));
            let applied = self.apply(who, path, Via::Hit, walk.now);
            events.extend(applied.events);
            events.extend(self.run_spawns_at(
                walk.blocks,
                applied.spawns,
                walk.now,
                walk.depth + 1,
            ));
        }
        events.extend(self.heal(target, walk.caster, heal, walk.now));
        events
    }

    /// A contact with the block `cell` of `hardness` (module docs).
    fn touch_block(
        &mut self,
        walk: &Walk<'_>,
        flight: &mut Flight,
        contact: &Contact,
        cell: BlockPos,
        hardness: u32,
    ) -> (Vec<Outgoing>, Option<Stop>) {
        if flight.touched.blocks.contains(&cell) {
            return (Vec::new(), None);
        }
        let attack = in_force(walk.projectile, flight).hit.block_attack();
        let (blocks, now) = (walk.blocks, walk.now);
        let events = attack.map_or_else(Vec::new, |attack| {
            self.wear_from(blocks, walk.id, cell, attack, now)
        });
        let pierces = flight.pierce & TERRAIN_MASK != 0 || hardness == PLANT_HARDNESS;
        if pierces && flight.touched.blocks.len() <= MAX_PIERCED {
            flight.touched.blocks.insert(cell);
            return (events, None);
        }
        if flight.turns_on(TERRAIN_MASK) {
            turn(walk, flight, contact.point, contact.normal);
            return (events, None);
        }
        (events, Some(stop_at(contact, Some(rest_at(contact)), true)))
    }

    /// One hit of `attack` at `now` on the block at `pos` by `entity`, a bullet, a blast, a beam,
    /// a swinger or a shaped hit's caster (module docs): none by a summon
    /// ([`crate::entities::Chain::Summon`]); by its f31 alone, as its mob's, by a mob, a mob's
    /// minion or what a mob's chain casts but its bullets, while that mob is in the world; else as
    /// [`Sim::wear_cell`] by its root.
    pub(super) fn wear_from(
        &mut self,
        blocks: &Blocks<'_>,
        entity: EntityId,
        pos: BlockPos,
        attack: BlockAttack,
        now: Instant,
    ) -> Vec<Outgoing> {
        let ents = &self.ents;
        if ents.is_summon(entity) {
            return Vec::new();
        }
        let root = root_of(ents, entity);
        let mob = ents.brain.contains_key(&entity)
            || ents.minion.contains_key(&entity)
            || ents.spawned.get(&entity).is_some_and(Spawned::mob);
        if mob && ents.brain.contains_key(&root) {
            self.wear_by(blocks, (root, None), pos, (attack, attack.damage), now)
        } else {
            self.wear_cell(blocks, root, pos, attack, now)
        }
    }

    /// One hit of `attack` at `now` on the block at `pos` by the chain `root` roots, a bullet's
    /// or a blast's (module docs): through the block tool's gates into its tally, at most what the
    /// block has left; its [`WorldEvent::BlockDamaged`] to every player present, and a
    /// [`WorldEvent::BlockWornOut`] to the root's player alone when the block is worn out. A
    /// mining attack adds the root's stat 14 (`FUN_140765c00`); a caller passes a plain amount as
    /// an attack without a mining factor. Only a chain a player roots wears a block.
    pub(super) fn wear_cell(
        &mut self,
        blocks: &Blocks<'_>,
        root: EntityId,
        pos: BlockPos,
        attack: BlockAttack,
        now: Instant,
    ) -> Vec<Outgoing> {
        if attack.damage == 0 {
            return Vec::new();
        }
        let Some((session, player)) = self.player_of(root) else {
            return Vec::new();
        };
        let hitter = (player.entity, Some(session));
        let damage = attack.hit(f64::from(player.stats.value(MINING_STAT)));
        self.wear_by(blocks, hitter, pos, (attack, damage), now)
    }

    /// One hit of `attack`, `damage` with its hitter's part, at `now` on the block at `pos` by
    /// `hitter`, of the player of `session` if any ([`Sim::wear_cell`]): told to every player
    /// present, its wearing out to that player alone.
    pub(super) fn wear_by(
        &mut self,
        blocks: &Blocks<'_>,
        (hitter, session): (EntityId, Option<SessionId>),
        pos: BlockPos,
        (attack, damage): (BlockAttack, u32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let tool = BlockTool {
            power: attack.power,
            damage,
            damage_type: attack.damage_type,
        };
        // Not modelled: the type's +0xD0 damage gate.
        let Some(max) = blocks.tool_max_health(pos, hitter, tool) else {
            return Vec::new();
        };
        let Some((damaged, worn)) = self.wear.strike(pos, max, tool, hitter, now) else {
            return Vec::new();
        };
        let mut events = self.to_all(&damaged);
        if let Some(session) = session.filter(|_| worn) {
            let worn_out = WorldEvent::BlockWornOut { pos, tool };
            events.push(Outgoing::new(session, worn_out));
        }
        events
    }
}

/// Turns the 0x22A of `walk` at `at`, whose normal is `normal`: at its owner's body's centre as
/// that stands now (FACT `FUN_140785e70`), and its update held for its time ([`HeldTurn`]).
fn turn(walk: &Walk<'_>, flight: &mut Flight, at: [f32; 3], normal: [f32; 3]) {
    let owner = walk
        .targets
        .iter()
        .find(|target| target.entity == walk.caster);
    let aim = owner.map(|owner| {
        let [x, y, z] = owner.feet;
        let centre = owner.body.as_ref().map_or(0.0, Body::centre);
        [x, y + centre, z]
    });
    let from = in_force(walk.projectile, flight).hit;
    flight.turn(at, normal, aim);
    // The owner's body group joins its mask (FACT `FUN_1406319e0`).
    if let Some(body) = owner.and_then(|owner| owner.body.as_ref()) {
        flight.mask |= body.group;
    }
    flight.held_turns.push(HeldTurn {
        at: flight.since,
        pierce: flight.pierce,
        from,
        to: in_force(walk.projectile, flight).hit,
    });
}

/// The hostile bodies the area of `flight` about `centre` takes (module docs), none it has hit.
fn area_targets(walk: &Walk<'_>, flight: &Flight, centre: [f32; 3]) -> Vec<Target> {
    let Some(shape) = flight.area else {
        return Vec::new();
    };
    let radius = match shape {
        MeleeShape::Sphere { radius } => radius,
        other => other.extent(),
    };
    walk.targets
        .iter()
        .filter(|target| {
            target.entity != walk.caster
                && !walk.heals_friend(target)
                && target.body.as_ref().is_some_and(|body| {
                    body.meets(flight.mask, flight.group)
                        && target.gap(centre).is_some_and(|gap| gap <= radius)
                })
        })
        .take(MAX_AREA_TARGETS)
        .filter(|target| !flight.touched.bodies.contains(&target.entity))
        .cloned()
        .collect()
}

/// The hit of `projectile` in force on `flight` (module docs): a 0x22A's s1.f1 from its turn on.
fn in_force<'a>(projectile: &'a Projectile, flight: &Flight) -> &'a DamageParameters {
    match &projectile.returner {
        Some(returner) if flight.has_turned() => &returner.back_hit,
        _ => &projectile.hit,
    }
}

/// The hit a contact of `flight` lands of `projectile` (module docs), a mob's bullet's its swing.
fn landed(projectile: &Projectile, flight: &Flight) -> DamageParameters {
    let in_force = in_force(projectile, flight);
    let hit = flight.swing.unwrap_or(in_force.hit);
    match flight.hit {
        ShotHit::Full => DamageParameters {
            hit,
            ..in_force.clone()
        },
        // A class's basic shot before its step, and every mob's bullet (`Sim::mob_shot`).
        ShotHit::DamageOnly => DamageParameters {
            hit: DamageInfo {
                fuel_type: 0,
                ..hit
            },
            on_hit: String::new(),
            second_effect: String::new(),
        },
    }
}

/// The stop of the projectile of `walk` on the body of `target` at `contact`, its impact by its
/// f16 and f27 (module docs).
fn body_stop(walk: &Walk<'_>, contact: &Contact, target: &Target) -> Stop {
    let projectile = walk.projectile;
    let impact_at = if projectile.impact_at_target {
        Some(target.feet)
    } else {
        projectile.impact_at_contact.then(|| rest_at(contact))
    };
    stop_at(contact, impact_at, false)
}

/// A stop at `contact`, its impact at `impact_at`, on a block or a body (module docs).
fn stop_at(contact: &Contact, impact_at: Option<[f32; 3]>, on_block: bool) -> Stop {
    Stop {
        rest: rest_at(contact),
        impact_at,
        on_block,
    }
}

/// Where a projectile stopped at `contact` rests, and an impact there is born (FACT
/// `FUN_1408bd970`, `FUN_140784670`).
fn rest_at(contact: &Contact) -> [f32; 3] {
    [0, 1, 2].map(|axis| contact.point[axis] + REST_OFFSET * contact.normal[axis])
}
