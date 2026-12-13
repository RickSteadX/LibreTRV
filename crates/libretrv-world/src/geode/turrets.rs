//! Wall turrets and their clock (G6, plan §2): the kind-155 cells of values 6 to 8 the cave's
//! ground lays (`CaveSites::turrets`), shooting by data/traps.yaml's rows (OBSERVED 15 s, 7.0).
//!
//! - **Arming.** A turret is armed when its column enters a player's view ([`column_view`], the
//!   column view's disc), its first look at its slot in the next period on the cave's clock (its
//!   age, ours for the world clock: `traps::next_slot`); once no player sees its column for
//!   `drop_after_ms` its look is dropped.
//! - **A look.** With no player, dead or alive, within the row's reach of its muzzle it looks again
//!   `idle_look` later (not aligned); else its next look is its slot in the next period, set
//!   before the muzzle's test. A muzzle cell (its face, data bits 27 and 28: 0 +z, 1 +x, 2 −z,
//!   3 −x) of milk does nothing; one of another block no harder than `muzzle_hit.power` takes
//!   `min(amount, left)` and goes to air in the same frame, actor 0, and the turret does not
//!   shoot; an open muzzle shoots at the nearest living player not `noaggro` within reach
//!   (`Instance::aim`: its box's middle, led at the row's speed), from the cell's centre + the
//!   muzzle along its face, the row's life, the cave's mask. No line of sight.
//! - Its projectile's impact is the engine's (one `SetVelocity`, the 0x146 cloud on a hit, none
//!   at the end of its life); the cloud is [`super::clouds`]'s.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ability_entities::{EntitySpawn, distance};
use crate::block_kinds;
use crate::columns::{AIR_CELL, PROTECTED_CELL_BIT};
use crate::data::Trap;
use crate::effects::NO_CASTER;
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// hazards.yaml `turret` (each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurretData {
    /// How long a look is kept with its column out of every view.
    pub drop_after_ms: u64,
    /// The projectile's collision mask, 0xAE f6.
    pub mask: i64,
    /// What a muzzle's block takes.
    pub muzzle_hit: MuzzleHit,
}

/// hazards.yaml `turret.muzzle_hit`.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MuzzleHit {
    /// The hit's power: a harder block takes nothing.
    pub power: u32,
    /// The most it takes.
    pub amount: u32,
    /// Where they come from.
    pub src: String,
}

/// A cave's wall turrets: the armed ones, and their clouds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turrets {
    armed: BTreeMap<[i32; 3], Armed>,
    /// The clouds their shots left ([`super::clouds`]).
    pub(crate) clouds: super::clouds::Clouds,
}

/// An armed turret.
#[derive(Debug, Clone, PartialEq)]
struct Armed {
    /// Its next look.
    due: Instant,
    /// The players whose view holds its column.
    viewers: BTreeSet<SessionId>,
    /// Since when none does.
    unseen: Option<Instant>,
}

impl Turrets {
    /// The next look of the turret at `cell`, while it is armed.
    #[must_use]
    pub fn due(&self, cell: [i32; 3]) -> Option<Instant> {
        self.armed.get(&cell).map(|armed| armed.due)
    }
}

/// The cave's clock at `now`, in milliseconds from its making (module docs).
fn clock(instance: &Instance, now: Instant) -> u128 {
    now.saturating_duration_since(made(instance, now))
        .as_millis()
}

/// The instant `after` past the cave's clock reading `clock`: on the cave's own grid, so the
/// fraction of a millisecond the reading dropped does not carry into the next look.
fn on_clock(instance: &Instance, now: Instant, clock: u128, after: Duration) -> Instant {
    made(instance, now) + Duration::from_millis(u64::try_from(clock).unwrap_or(u64::MAX)) + after
}

/// When the cave was made; `now` outside a cave.
fn made(instance: &Instance, now: Instant) -> Instant {
    instance.geode.as_ref().map_or(now, |cave| cave.created)
}

/// The slot of the turret at `cell` after the clock reads `clock`; `None` for a cell that is no
/// shooting turret.
fn next_look(instance: &Instance, cell: [i32; 3], clock: u128) -> Option<Duration> {
    let pos = BlockPos::new(cell[0], cell[1], cell[2]);
    let held = instance.cell_at(pos, false)?;
    let trap = instance.content().data.trap(held.kind)?;
    let shot = crate::traps::shot_of(trap, held.data)?;
    Some(crate::traps::next_slot(shot, clock))
}

/// The column `origin` entered (`entered`) or left `session`'s view at `now`: its turrets' arming.
pub fn column_view(
    instance: &mut Instance,
    origin: [i32; 2],
    session: SessionId,
    entered: bool,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_ref() else {
        return Vec::new();
    };
    let inside = |cell: &[i32; 3]| {
        (origin[0]..origin[0] + 16).contains(&cell[0])
            && (origin[1]..origin[1] + 16).contains(&cell[2])
    };
    let cells: Vec<[i32; 3]> = cave
        .sites
        .turrets
        .iter()
        .map(|site| site.cell)
        .filter(inside)
        .collect();
    let clock = clock(instance, now);
    let base =
        made(instance, now) + Duration::from_millis(u64::try_from(clock).unwrap_or(u64::MAX));
    for cell in cells {
        let first = next_look(instance, cell, clock);
        let Some(cave) = instance.geode.as_mut() else {
            break;
        };
        let armed = &mut cave.turrets.armed;
        match (entered, armed.get_mut(&cell), first) {
            (true, Some(held), _) => {
                held.viewers.insert(session);
                held.unseen = None;
            }
            (true, None, Some(first)) => {
                let viewers = BTreeSet::from([session]);
                let due = base + first;
                armed.insert(
                    cell,
                    Armed {
                        due,
                        viewers,
                        unseen: None,
                    },
                );
            }
            (false, Some(held), _) => {
                held.viewers.remove(&session);
                if held.viewers.is_empty() {
                    held.unseen.get_or_insert(now);
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

/// The turrets' clock at `now`: the looks dropped and due, then the clouds' ticks.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let present: BTreeSet<SessionId> = instance.sim.players.keys().copied().collect();
    let drop = Duration::from_millis(super::flowers::data().turret.drop_after_ms);
    let armed = &mut cave.turrets.armed;
    for held in armed.values_mut() {
        held.viewers.retain(|session| present.contains(session));
        if held.viewers.is_empty() {
            held.unseen.get_or_insert(now);
        }
    }
    armed.retain(|_, held| held.unseen.is_none_or(|unseen| now < unseen + drop));
    let due: Vec<[i32; 3]> = (armed.iter())
        .filter(|(_, held)| held.due <= now)
        .map(|(&cell, _)| cell)
        .collect();
    let mut events = Vec::new();
    for cell in due {
        let next = look(instance, cell, now, &mut events);
        let Some(cave) = instance.geode.as_mut() else {
            break;
        };
        match next {
            Some(next) => {
                if let Some(held) = cave.turrets.armed.get_mut(&cell) {
                    held.due = next;
                }
            }
            None => {
                cave.turrets.armed.remove(&cell);
            }
        }
    }
    events.extend(super::clouds::tick(instance, now));
    events
}

/// The look at `now` of the turret at `cell` (module docs), its events into `events`: when it
/// looks next, `None` for a cell that is no shooting turret.
fn look(
    instance: &mut Instance,
    cell: [i32; 3],
    now: Instant,
    events: &mut Vec<Outgoing>,
) -> Option<Instant> {
    let content = Arc::clone(instance.content());
    let pos = BlockPos::new(cell[0], cell[1], cell[2]);
    let held = instance.cell_at(pos, false)?;
    let trap @ Trap::Aimed(aimed) = content.data.trap(held.kind)? else {
        return None;
    };
    let aimed_shot = aimed.shot(block_kinds::variant(held.data))?;
    let slot = crate::traps::shot_of(trap, held.data)?;
    let shared = content.data.trap_shared();
    let centre = pos.to_array().map(|at| at as f32 + 0.5);
    let turns = (held.data >> 27 & 3) as u8;
    let face = crate::dungeons::turn([0, 0, 1], turns);
    let from: [f32; 3] = std::array::from_fn(|k| centre[k] + face[k] as f32 * shared.muzzle);
    let mut players = instance.sim.players.values();
    if !players.any(|p| distance(p.position.to_array(), from) <= shared.reach) {
        return Some(now + shared.idle_look);
    }
    let reading = clock(instance, now);
    let next = on_clock(
        instance,
        now,
        reading,
        crate::traps::next_slot(slot, reading),
    );
    let muzzle = BlockPos::new(pos.x + face[0], pos.y + face[1], pos.z + face[2]);
    let front = instance.cell_at(muzzle, false).unwrap_or(AIR_CELL);
    let milk = &super::flowers::data().flower.milk_kinds;
    if milk.contains(&front.kind) {
        return Some(next);
    }
    if front.is_solid() {
        events.extend(clear_muzzle(instance, muzzle));
        return Some(next);
    }
    let Some(velocity) = instance.aim(aimed, aimed_shot, from, centre) else {
        return Some(next);
    };
    let spawn = EntitySpawn {
        yaw: Some(f32::from(turns) * FRAC_PI_2),
        team: content.prefabs.get(slot.0).and_then(|prefab| prefab.team),
        velocity,
        gravity: Some(aimed_shot.gravity),
        life: Some(aimed.life),
        mask: Some(super::flowers::data().turret.mask),
        trap: true,
        ..EntitySpawn::new(slot.0, from, NO_CASTER)
    };
    let (sim, blocks) = instance.sim_and_blocks();
    events.extend(sim.spawn_at(&blocks, spawn, now, 0));
    Some(next)
}

/// The muzzle's block at `pos` hit (module docs): its damage, actor 0, and its change to air in
/// the same frame; nothing for one harder than the hit or protected.
fn clear_muzzle(instance: &mut Instance, pos: BlockPos) -> Vec<Outgoing> {
    let hit = &super::flowers::data().turret.muzzle_hit;
    let Some(cell) = instance.cell_at(pos, false) else {
        return Vec::new();
    };
    let variant = block_kinds::variant(cell.data);
    if block_kinds::hardness(cell.kind, variant) > hit.power || cell.data & PROTECTED_CELL_BIT != 0
    {
        return Vec::new();
    }
    let max = block_kinds::max_health(cell.kind, variant);
    let left = max.saturating_sub(instance.sim.wear.damage(pos)).max(1);
    let damaged = WorldEvent::BlockDamaged {
        pos,
        amount: hit.amount.min(left),
        power: hit.power,
        hitter: EntityId(0),
    };
    let mut events = instance.to_all(&damaged);
    instance.sim.wear.forget(pos);
    instance.transient.set(pos, AIR_CELL);
    let block = instance.block_at(pos);
    events.extend(instance.tell_changes(vec![BlockChange { pos, block }], None));
    events
}

/// Adds the turret `site` to the cave `world`'s sites, a turret laid after its ground was built
/// (the tests'); whether the world is a cave.
pub fn add_site(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    site: super::ground::sites::TurretSite,
) -> bool {
    let Some(cave) = registry.instance_mut(world).and_then(Instance::geode_mut) else {
        return false;
    };
    cave.sites.turrets.push(site);
    true
}

/// The next look of the turret at `cell` in the cave `world`, while it is armed.
#[must_use]
pub fn due_in(
    registry: &crate::Registry,
    world: libretrv_store::WorldId,
    cell: [i32; 3],
) -> Option<Instant> {
    let cave = registry.instance(world)?.geode.as_ref()?;
    cave.turrets.due(cell)
}
