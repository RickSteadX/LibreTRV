//! Blastflowers (G6, plan §2), and the hazards' data (data/geode/hazards.yaml).
//!
//! - **Birth** ([`spawn`], G7a's spawners call it): a mob of the flower's prefab with the file's
//!   health, its brain standing still (`Stance::Immobile`: the engine never targets, turns or
//!   swings with it; this file does), slot 0 its explode item (the flower's id + 1, `Sim::born`),
//!   its own death trigger held back (`EffectStore::held_births`: this file makes the blast);
//!   born in milk it holds `milk_vfx` from its birth. Milk heals it by the engine's liquid contact
//!   (liquids.yaml's `milk_effect_npc`, +1 each 0.5 s: OBSERVED +1 a pulse).
//! - **Aggro**: the nearest living player not `noaggro` within the prefab's aggro (0x56 f6) is its
//!   target (`MinionTargeted`: 0x56 f8 and f18, 0x76 attack); it is cleared and set again every
//!   `repick_ms` while it holds.
//! - **Gate**: every `gate_ms` from the pick, the explode ability's finder sphere about the flower
//!   meets the target's box (x and z ± `gate_box_half`, its height, moved on by its velocity for
//!   one look; ours): the trigger ([`HazardEvent::Lit`], then the 0x102 add of the fuse effect).
//! - **Fuse**: every interval of the fuse effect (0x138, 0.5 s) from the trigger, trunc(max ×
//!   its tick's share) (183 of 1100) as an effect's hit (`DamageReceived (0, 0, self, 1)`); at 0
//!   or less it dies: the death frame (health 0, `PlayDyingEffects`, the dead state), then the
//!   next tick its explosion (an ability entity of 0x2E and 0x0C alone, the colour the file
//!   names), the tick after it the flower's removal, the explosion's, and the blast.
//! - **Blast**: one `BLOCK_DAMAGE` (actor the flower, the explosion's power) for each cell the
//!   explosion's sphere about the flower + its offset meets (the cell's nearest point), of
//!   floor(`blast_fit.amount` × (1 − d / `falloff`)), d from the foot to the cell's centre, none
//!   under 1, of air, protected, or harder than the power, at most what the cell has left; a cell
//!   worn out goes to air in the same frame, an ore's item asked of G5 for the target's player
//!   ([`super::gather::drop_request`]). A living explorer in the sphere, not dodging (an immunity
//!   held, INFERRED), loses the explosion's share of its most G.A.S. (owner question 6: 25 %).
//! - A flower a player kills (the engine's death, [`died`]) blasts the same way; flowers drop no
//!   loot of their own. Clouds take 2 and 6 energy a tick ([`super::clouds`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{EffectDetail, Prefab};

use crate::ability_entities::{AbilityEntityView, NO_AGGRO, distance};
use crate::columns::AIR_CELL;
use crate::combat::{HitForm, HitKind};
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::mobs::{MobSeed, Stance};
use crate::motion::PLAYER_BOUNDS;
use crate::wear::BlockTool;

use super::gather::DropRequest;

/// data/geode/hazards.yaml (G6; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HazardsData {
    /// Where the values come from.
    pub src: String,
    /// The blastflowers.
    pub flower: FlowerData,
    /// The turrets' clouds.
    pub cloud: super::clouds::CloudData,
    /// The wall turrets.
    pub turret: super::turrets::TurretData,
    /// The temporary blocks' restores.
    pub restores: super::clouds::RestoreData,
}

/// hazards.yaml `flower`.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowerData {
    /// Its health at birth.
    pub health: f64,
    /// How long a target holds before it is cleared and set again.
    pub repick_ms: u64,
    /// How often the gate looks while a target holds.
    pub gate_ms: u64,
    /// Half the target's box in x and z.
    pub gate_box_half: f32,
    /// The explode ability, whose finder is the gate.
    pub ability: String,
    /// The fuse effect the trigger adds.
    pub fuse: String,
    /// How often its health goes out (0x02 f22) while it changes.
    pub publish_ms: u64,
    /// Each flower prefab's explosion.
    pub explosions: BTreeMap<String, String>,
    /// How long the explosion stands.
    pub explosion_ms: u64,
    /// The effect a flower born in milk holds.
    pub milk_vfx: String,
    /// The milk cells' kinds.
    pub milk_kinds: Vec<u16>,
    /// The blast's block damage.
    pub blast_fit: BlastFit,
}

/// hazards.yaml `flower.blast_fit`.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlastFit {
    /// The damage at the foot.
    pub amount: f64,
    /// The distance at which it reaches 0.
    pub falloff: f64,
    /// Where they come from.
    pub src: String,
}

/// The hazards' data.
pub(crate) fn data() -> &'static HazardsData {
    &super::GeodeData::builtin().hazards
}

/// A cave hazard's own wire item ([`WorldEvent::Hazard`]), to every player present.
#[derive(Debug, Clone, PartialEq)]
pub enum HazardEvent {
    /// A flower's trigger: `SetRotationLocal (yaw)` when it turned, `UseItemInSlot (0)`, its 0x16
    /// touch of slot 0 (OBSERVED, gap-2-10 §2).
    Lit {
        /// The flower.
        flower: EntityId,
        /// Its new facing, toward its target.
        yaw: Option<f32>,
    },
    /// `SetCombatEnergyLocal` of an entity standing in a cloud (OBSERVED ncharge-fuel §8).
    Energy {
        /// The flower or the creature.
        entity: EntityId,
        /// Its energy now, whole.
        energy: i32,
    },
    /// A flower's 0x02 f22, its health, about every `publish_ms` while it changes.
    Health {
        /// The flower.
        entity: EntityId,
        /// Its health.
        health: f64,
    },
}

/// A cave's blastflowers: the blasts under way, and the drops they asked for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flowers {
    blasts: Vec<Blast>,
    /// The drops the blasts asked G5 for, the latest blast's (for its tests and the metrics).
    pub drops: Vec<DropRequest>,
}

/// A dead flower's explosion and blast, a step a tick.
#[derive(Debug, Clone, PartialEq)]
struct Blast {
    flower: EntityId,
    /// Its explosion's prefab.
    explosion: String,
    /// Its foot and facing.
    foot: [f32; 3],
    yaw: f32,
    /// Its target's player when it died, whose the drops are.
    by: Option<SessionId>,
    /// Its explosion once born.
    born: Option<(EntityId, Instant)>,
}

/// A blastflower's state, the entity store `flower_fuse`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlowerFuse {
    prefab: String,
    target: Option<SessionId>,
    picked: Option<Instant>,
    next_gate: Option<Instant>,
    /// The trigger, and the fuse's ticks dealt.
    lit: Option<(Instant, u32)>,
    /// Its last health out, and when.
    told: Option<(f64, Instant)>,
    /// Its energy, which clouds take (ncharge-fuel §8).
    pub(crate) energy: i32,
}

/// The fuse's numbers, from its effect's prefab: its tick interval, its share of the most health
/// and its life.
fn fuse_of(prefab: Option<&Prefab>) -> Option<(Duration, f64, Duration)> {
    let effect = prefab?.effect.as_ref()?;
    let EffectDetail::Damage(dot) = &effect.detail else {
        return None;
    };
    let interval = Duration::try_from_secs_f64(dot.interval).ok()?;
    let life = Duration::try_from_secs_f32(effect.base.duration.max(0.0)).ok()?;
    Some((interval, f64::from(dot.tick.hit.health_share), life))
}

/// The radius of the explode ability's finder about the flower (FACT the prefab's 0x11E).
fn gate_radius(prefab: Option<&Prefab>) -> Option<f32> {
    let prefab = prefab?;
    let gate = prefab.brain_shape.as_ref().map(|gate| gate.shape.extent());
    let finder = || prefab.finder.as_ref()?.shape.as_ref().map(|s| s.extent());
    let gated = || {
        prefab
            .gate_finder
            .as_ref()?
            .shape
            .as_ref()
            .map(|s| s.extent())
    };
    gate.or_else(finder).or_else(gated)
}

/// Whether the cell at `at` holds milk.
fn in_milk(instance: &Instance, at: [f32; 3]) -> bool {
    let pos = BlockPos::new(
        at[0].floor() as i32,
        at[1].floor() as i32,
        at[2].floor() as i32,
    );
    let cell = instance.cell_at(pos, false);
    cell.is_some_and(|cell| data().flower.milk_kinds.contains(&cell.kind))
}

/// A blastflower of `prefab` born at `at` facing `yaw` at `now` (module docs): its entity and its
/// birth's events; `None` for a prefab the content lacks or a world not a cave.
pub fn spawn(
    instance: &mut Instance,
    prefab: &str,
    at: [f32; 3],
    yaw: f32,
    now: Instant,
) -> (Option<EntityId>, Vec<Outgoing>) {
    let content = Arc::clone(instance.content());
    let Some(own) = content
        .prefabs
        .get(prefab)
        .filter(|_| instance.geode.is_some())
    else {
        return (None, Vec::new());
    };
    let flower = &data().flower;
    super::clouds::hold_births(instance);
    let kind = crate::delves::births::kind(&content, own);
    let mut seed = MobSeed::new(own.path.clone(), &content.data, flower.health).with_kind(&kind);
    seed.stance = Stance::Immobile;
    // Shown over its own prefab, as a delve's asset birth (G7a).
    seed.delve = Some(Box::new(super::spawners::own_prefab_birth()));
    let home = at.map(|v| v.floor() as i32);
    let view = instance.born(&seed, at, home, yaw, now);
    let milk = in_milk(instance, view.position);
    let attached: Vec<String> = milk.then(|| flower.milk_vfx.clone()).into_iter().collect();
    let entity = view.entity;
    let (sim, blocks) = instance.sim_and_blocks();
    let events = sim.birth_told(&blocks, &view, (&attached, entity), now);
    let fuse = FlowerFuse {
        prefab: own.path.clone(),
        ..FlowerFuse::default()
    };
    instance.sim.ents.flower_fuse.insert(entity, fuse);
    (Some(entity), events)
}

/// The mob `mob` died at `now`: a flower a player killed blasts (module docs).
pub fn died(
    instance: &mut Instance,
    mob: EntityId,
    killer: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(fuse) = instance.sim.ents.flower_fuse.get(&mob).cloned() else {
        return Vec::new();
    };
    blast_after(instance, mob, &fuse, fuse.target.or(killer), now);
    Vec::new()
}

/// The flowers' clock at `now`: their aggro, gates and fuses, then the blasts' steps.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    if instance.geode.is_none() {
        return Vec::new();
    }
    let mut events = steps(instance, now);
    let flowers: Vec<EntityId> = instance.sim.ents.flower_fuse.keys().copied().collect();
    for flower in flowers {
        events.extend(think(instance, flower, now));
    }
    events
}

/// Whether `flower` stands alive.
fn alive(instance: &Instance, flower: EntityId) -> bool {
    let vitals = instance.sim.ents.vitals.get(&flower);
    let mind = instance.sim.ents.brain.get(&flower);
    vitals.is_some_and(|vitals| vitals.alive()) && mind.is_some_and(|mind| !mind.ai.dead())
}

/// One flower's part of the tick at `now` (module docs).
fn think(instance: &mut Instance, flower: EntityId, now: Instant) -> Vec<Outgoing> {
    if !alive(instance, flower) {
        return Vec::new();
    }
    let data = &data().flower;
    let Some(at) = instance
        .sim
        .ents
        .brain
        .get(&flower)
        .map(|m| m.ai.position(now))
    else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let Some(fuse) = instance.sim.ents.flower_fuse.get(&flower).cloned() else {
        return events;
    };
    if let Some((lit, ticks)) = fuse.lit {
        events.extend(burn(instance, flower, (lit, ticks), now));
        return events;
    }
    let content = Arc::clone(instance.content());
    let own = content.prefabs.get(&fuse.prefab);
    let aggro = own.and_then(|own| own.search).unwrap_or(0.0);
    let nearest = nearest_player(instance, at, aggro);
    let held = fuse
        .target
        .filter(|&session| Some(session) == nearest.map(|(s, _)| s));
    let repick = Duration::from_millis(data.repick_ms);
    let due = fuse.picked.is_some_and(|picked| now >= picked + repick);
    let entity_of = |session: SessionId| instance.sim.players.get(&session).map(|p| p.entity);
    let set = |target: Option<SessionId>, events: &mut Vec<Outgoing>| {
        let target = target.and_then(entity_of);
        let event = WorldEvent::MinionTargeted {
            minion: flower,
            target,
        };
        events.extend(instance.to_all(&event));
    };
    let mut fuse = fuse;
    if held.is_none() || due {
        if fuse.target.is_some() {
            set(None, &mut events);
        }
        fuse.target = nearest.map(|(session, _)| session);
        if fuse.target.is_some() {
            set(fuse.target, &mut events);
            fuse.picked = Some(now);
            if held.is_none() {
                fuse.next_gate = Some(now + Duration::from_millis(data.gate_ms));
            }
        } else {
            (fuse.picked, fuse.next_gate) = (None, None);
        }
    }
    let gate = fuse.next_gate.filter(|&gate| gate <= now);
    if let (Some(gate), Some((_, feet))) = (gate, nearest.filter(|_| fuse.target.is_some())) {
        let step = Duration::from_millis(data.gate_ms);
        fuse.next_gate = Some(gate + step);
        let ability = content.prefabs.get(&data.ability);
        let radius = gate_radius(ability).unwrap_or(0.0);
        if meets(at, radius, feet, step.as_secs_f32()) {
            events.extend(light(instance, flower, (at, feet.0), now));
            fuse.lit = Some((now, 0));
        }
    }
    if let Some(held) = instance.sim.ents.flower_fuse.get_mut(&flower) {
        *held = FlowerFuse {
            told: held.told,
            energy: held.energy,
            ..fuse
        };
    }
    events
}

/// A player's feet and velocity.
type Moving = ([f32; 3], [f32; 3]);

/// The nearest living player not `noaggro` within `reach` of `at`: its session, its feet and its
/// velocity.
fn nearest_player(instance: &Instance, at: [f32; 3], reach: f32) -> Option<(SessionId, Moving)> {
    let players = instance
        .sim
        .players
        .iter()
        .filter(|(_, p)| p.death.is_none());
    let players = players.filter(|(_, p)| !instance.sim.holds_tag(p.entity, NO_AGGRO));
    let near = players
        .map(|(&s, p)| (s, (p.position.to_array(), p.velocity)))
        .filter(|(_, (feet, _))| distance(*feet, at) <= reach);
    near.min_by(|a, b| distance(a.1.0, at).total_cmp(&distance(b.1.0, at)))
}

/// Whether the sphere of `radius` about `at` meets the box of a player whose feet are at `feet`,
/// moving at its velocity for `ahead` seconds (module docs).
fn meets(at: [f32; 3], radius: f32, (feet, velocity): Moving, ahead: f32) -> bool {
    let half = data().flower.gate_box_half;
    let feet: [f32; 3] = std::array::from_fn(|k| feet[k] + velocity[k] * ahead);
    let low = [feet[0] - half, feet[1], feet[2] - half];
    let high = [feet[0] + half, feet[1] + PLAYER_BOUNDS[1], feet[2] + half];
    let nearest: [f32; 3] = std::array::from_fn(|k| at[k].clamp(low[k], high[k]));
    distance(nearest, at) <= radius
}

/// The trigger of `flower` standing at `at` toward the feet `toward` at `now`: its frame and the
/// fuse effect's add.
fn light(
    instance: &mut Instance,
    flower: EntityId,
    (at, toward): ([f32; 3], [f32; 3]),
    now: Instant,
) -> Vec<Outgoing> {
    let (dx, dz) = (toward[0] - at[0], toward[2] - at[2]);
    let yaw = (dx != 0.0 || dz != 0.0).then(|| dx.atan2(dz));
    if let (Some(yaw), Some(mind)) = (yaw, instance.sim.ents.brain.get_mut(&flower)) {
        mind.view.yaw = yaw;
    }
    let mut events = instance.to_all(&WorldEvent::Hazard(HazardEvent::Lit { flower, yaw }));
    let content = Arc::clone(instance.content());
    let fuse = &data().flower.fuse;
    let Some(effect) = content.prefabs.get(fuse).and_then(|p| p.effect.as_ref()) else {
        return events;
    };
    let interval = fuse_of(content.prefabs.get(fuse)).map(|(step, ..)| step);
    let added = WorldEvent::EffectAdded {
        holder: flower,
        effect: instance.sim.ids.next(),
        map: crate::effects::EffectMap::F1,
        prefab: fuse.clone(),
        component: effect.component,
        source: None,
        caster: EntityId(u64::MAX),
        team: -1,
        start: now,
        transient: true,
        next_tick: interval.map(|step| now + step),
        from: flower,
    };
    events.extend(instance.to_all(&added));
    events
}

/// The fuse of `flower`, lit at `lit` with `ticks` dealt, at `now` (module docs).
fn burn(
    instance: &mut Instance,
    flower: EntityId,
    (lit, ticks): (Instant, u32),
    now: Instant,
) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let Some((step, share, life)) = fuse_of(content.prefabs.get(&data().flower.fuse)) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let mut ticks = ticks;
    while lit + step * (ticks + 1) <= now && step * (ticks + 1) <= life && !step.is_zero() {
        ticks += 1;
        let most = instance.sim.ents.vitals.get(&flower).map_or(0.0, |v| v.max);
        let (hit, died) = hurt(instance, flower, (most * share).trunc(), now);
        events.extend(hit);
        if died {
            return events;
        }
    }
    if let Some(fuse) = instance.sim.ents.flower_fuse.get_mut(&flower) {
        fuse.lit = Some((lit, ticks));
    }
    events.extend(publish(instance, flower, now));
    events
}

/// `amount` taken off `flower` at `now` as an effect's hit cast by no one (`DamageReceived (0, 0,
/// self, 1)`): its frame, and whether it died of it (its death frame then, the blast to come).
pub(crate) fn hurt(
    instance: &mut Instance,
    flower: EntityId,
    amount: f64,
    now: Instant,
) -> (Vec<Outgoing>, bool) {
    let Some(vitals) = instance.sim.ents.vitals.get_mut(&flower) else {
        return (Vec::new(), false);
    };
    let left = (vitals.now() - amount).max(0.0);
    vitals.set_gas(left, vitals.max);
    let died = left <= 0.0;
    let yaw = instance
        .sim
        .ents
        .brain
        .get(&flower)
        .map_or(0.0, |m| m.view.yaw);
    let hit = WorldEvent::MobHit {
        creature: true,
        mob: flower,
        attacker: EntityId(0),
        kind: HitKind::Trap,
        health_after: left,
        died,
        provoked: false,
        amount,
        critical: false,
        text: 1,
        yaw,
        stopped: None,
        form: HitForm::Effect {
            names_holder: true,
            flags: 1,
        },
        owner: None,
    };
    let events = instance.to_all(&hit);
    if let Some(fuse) = instance.sim.ents.flower_fuse.get_mut(&flower) {
        fuse.told = Some((left, now));
    }
    if died {
        if let Some(mind) = instance.sim.ents.brain.get_mut(&flower) {
            mind.ai.die(now);
        }
        let fuse = instance.sim.ents.flower_fuse.get(&flower).cloned();
        if let Some(fuse) = fuse {
            blast_after(instance, flower, &fuse, fuse.target, now);
        }
    }
    (events, died)
}

/// The flower's health out when it changed since it was last told, at most every `publish_ms`.
fn publish(instance: &mut Instance, flower: EntityId, now: Instant) -> Vec<Outgoing> {
    let health = instance.sim.ents.vitals.get(&flower).map(|v| v.now());
    let Some((health, fuse)) = health.zip(instance.sim.ents.flower_fuse.get_mut(&flower)) else {
        return Vec::new();
    };
    let every = Duration::from_millis(data().flower.publish_ms);
    let due = fuse
        .told
        .is_some_and(|(told, at)| told != health && now >= at + every);
    if !due {
        return Vec::new();
    }
    fuse.told = Some((health, now));
    instance.to_all(&WorldEvent::Hazard(HazardEvent::Health {
        entity: flower,
        health,
    }))
}

/// The blast of the dead `flower` of `fuse` to come, its drops `by`'s (module docs).
fn blast_after(
    instance: &mut Instance,
    flower: EntityId,
    fuse: &FlowerFuse,
    by: Option<SessionId>,
    now: Instant,
) {
    let Some(mind) = instance.sim.ents.brain.get(&flower) else {
        return;
    };
    let (foot, yaw) = (mind.ai.position(now), mind.view.yaw);
    let explosion = data().flower.explosions.get(&fuse.prefab).cloned();
    let Some(cave) = instance.geode.as_mut() else {
        return;
    };
    if cave
        .flowers
        .blasts
        .iter()
        .any(|blast| blast.flower == flower)
    {
        return;
    }
    cave.flowers.blasts.push(Blast {
        flower,
        explosion: explosion.unwrap_or_default(),
        foot,
        yaw,
        by,
        born: None,
    });
}

/// The blasts' steps at `now`: a death's explosion the tick after it, its removal, the flower's
/// and the blast the tick after that.
fn steps(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let blasts = instance
        .geode
        .as_mut()
        .map(|cave| std::mem::take(&mut cave.flowers.blasts));
    let mut events = Vec::new();
    let mut kept = Vec::new();
    for mut blast in blasts.unwrap_or_default() {
        match blast.born {
            None => {
                let entity = instance.sim.ids.next();
                let team = instance.sim.ents.team(blast.flower);
                let view = AbilityEntityView {
                    entity,
                    prefab: blast.explosion.clone(),
                    position: blast.foot,
                    yaw: Some(blast.yaw),
                    turn: [0.0; 3],
                    whole: None,
                    caster: blast.flower,
                    team,
                    parent: Some(blast.flower),
                    flies: false,
                    velocity: None,
                    start: now,
                    scale: None,
                    mask: None,
                    life: None,
                    trap: false,
                    gravity: None,
                    stats: None,
                    health: None,
                    effects: Vec::new(),
                    fishing: None,
                };
                events.extend(instance.to_all(&WorldEvent::AbilityEntitySpawned(view)));
                blast.born = Some((entity, now));
                kept.push(blast);
            }
            Some((_, born)) if now < born + Duration::from_millis(data().flower.explosion_ms) => {
                kept.push(blast);
            }
            Some((entity, _)) => {
                let gone = WorldEvent::AbilityEntityGone {
                    entity,
                    position: blast.foot,
                };
                events.extend(instance.to_all(&gone));
                events.extend(remove_flower(instance, blast.flower, now));
                events.extend(burst(instance, &blast, now));
            }
        }
    }
    if let Some(cave) = instance.geode.as_mut() {
        cave.flowers.blasts.extend(kept);
    }
    events
}

/// The dead `flower` taken away at `now`, every player present told.
fn remove_flower(instance: &mut Instance, flower: EntityId, now: Instant) -> Vec<Outgoing> {
    instance.sim.ents.flower_fuse.remove(&flower);
    match instance.sim.remove_mob(flower, now) {
        Some(position) => instance.to_all(&WorldEvent::MobRemoved {
            mob: flower,
            position,
        }),
        None => Vec::new(),
    }
}

/// The blast of `blast` at `now` (module docs): its block burst, its drops, its hits on players.
fn burst(instance: &mut Instance, blast: &Blast, now: Instant) -> Vec<Outgoing> {
    let content = Arc::clone(instance.content());
    let Some(explosion) = content
        .prefabs
        .get(&blast.explosion)
        .and_then(|p| p.explosion.as_deref())
    else {
        return Vec::new();
    };
    let radius = explosion.shape.as_ref().map_or(0.0, |shape| shape.extent());
    let power = explosion
        .hit
        .hit
        .power
        .unwrap_or(0)
        .clamp(0, i64::from(u32::MAX)) as u32;
    let centre: [f32; 3] = std::array::from_fn(|k| blast.foot[k] + explosion.offset[k]);
    let fit = &data().flower.blast_fit;
    let mut damaged = Vec::new();
    let mut broken = Vec::new();
    let mut drops = Vec::new();
    let reach = radius.ceil() as i32 + 1;
    let base = centre.map(|v| v.floor() as i32);
    let mut cells = Vec::new();
    for y in -reach..=reach {
        for x in -reach..=reach {
            for z in -reach..=reach {
                cells.push(BlockPos::new(base[0] + x, base[1] + y, base[2] + z));
            }
        }
    }
    for pos in cells {
        let corner = pos.to_array().map(|v| v as f32);
        let nearest: [f32; 3] =
            std::array::from_fn(|k| centre[k].clamp(corner[k], corner[k] + 1.0));
        if distance(nearest, centre) > radius {
            continue;
        }
        let middle = corner.map(|v| v + 0.5);
        let d = f64::from(distance(blast.foot, middle));
        let amount = (fit.amount * (1.0 - d / fit.falloff)).floor();
        if amount < 1.0 {
            continue;
        }
        let tool = BlockTool {
            power,
            damage: amount as u32,
            damage_type: explosion.hit.hit.damage_type,
        };
        let Some(cell) = instance.cell_at(pos, false) else {
            continue;
        };
        let Some(max) = instance.blocks().tool_max_health(pos, blast.flower, tool) else {
            continue;
        };
        let Some((event, worn)) = instance.sim.wear.strike(pos, max, tool, blast.flower, now)
        else {
            continue;
        };
        damaged.push(event);
        if worn {
            instance.sim.wear.forget(pos);
            instance.transient.set(pos, AIR_CELL);
            let block = instance.block_at(pos);
            broken.push(BlockChange { pos, block });
            let ore_items = &content.data.loot().blocks.ore_items;
            let items = crate::drops::of_ore(cell, &content.items, ore_items);
            drops.extend(items.into_iter().map(|stack| DropRequest {
                at: middle,
                item: stack.prefab.clone(),
                count: stack.count,
                by: blast.by,
            }));
        }
    }
    let mut events: Vec<Outgoing> = damaged.iter().flat_map(|e| instance.to_all(e)).collect();
    events.extend(instance.tell_changes(broken, None));
    for drop in &drops {
        events.extend(super::gather::drop_request(instance, drop, now));
    }
    if let Some(cave) = instance.geode.as_mut() {
        cave.flowers.drops = drops;
    }
    events.extend(hit_players(instance, centre, radius, explosion, now));
    events
}

/// The blast's hit on each living explorer whose box its sphere meets, not dodging: its share of
/// the explorer's most G.A.S. (owner question 6).
fn hit_players(
    instance: &mut Instance,
    centre: [f32; 3],
    radius: f32,
    explosion: &libretrv_content::tables::Explosion,
    now: Instant,
) -> Vec<Outgoing> {
    let share = f64::from(explosion.hit.hit.health_share);
    let kind = data().cloud.hit_kind;
    let caught: Vec<(SessionId, f64)> = (instance.sim.players.iter())
        .filter(|(_, p)| p.death.is_none() && p.explorer.is_some())
        .filter(|(_, p)| !instance.sim.immune(p.entity, now))
        .filter(|(_, p)| {
            let feet = p.position.to_array();
            let half = PLAYER_BOUNDS[0] / 2.0;
            let low = [feet[0] - half, feet[1], feet[2] - half];
            let high = [feet[0] + half, feet[1] + PLAYER_BOUNDS[1], feet[2] + half];
            let nearest: [f32; 3] = std::array::from_fn(|k| centre[k].clamp(low[k], high[k]));
            distance(nearest, centre) <= radius
        })
        .filter_map(|(&s, p)| {
            let most = instance.sim.ents.vitals.get(&p.entity)?.max;
            Some((s, (most * share).trunc()))
        })
        .collect();
    let mut events = Vec::new();
    for (session, amount) in caught {
        events.extend(super::explorer::gas_damage(
            instance, session, amount, kind, now,
        ));
    }
    events
}

/// [`spawn`] in the cave `world`: trvd's door (G7a's spawners and the tests).
pub fn spawn_in(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    prefab: &str,
    (at, yaw): ([f32; 3], f32),
    now: Instant,
) -> (Option<EntityId>, Vec<Outgoing>) {
    match registry.instance_mut(world) {
        Some(instance) => spawn(instance, prefab, at, yaw, now),
        None => (None, Vec::new()),
    }
}

/// The drops the latest blast in the cave `world` asked G5 for.
#[must_use]
pub fn drops_in(registry: &crate::Registry, world: libretrv_store::WorldId) -> Vec<DropRequest> {
    let cave = registry
        .instance(world)
        .and_then(|instance| instance.geode.as_ref());
    cave.map_or_else(Vec::new, |cave| cave.flowers.drops.clone())
}
