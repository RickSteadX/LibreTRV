//! The battery, its tiers and its drain, and the server's own effects on an explorer (G2b, plan
//! §2).
//!
//! - **The battery.** At an explorer's first tick each module of its discovery bag whose slot type
//!   is a fixed one (`explorer.yaml fixed_types.from_discovery`) puts on its 0x12A list as a worn
//!   item's (FACT `FUN_1406cf620`): the battery's `battery_debuff_delay`, whose 0x5C puts on the
//!   two 0x37E managers 2.0 s later (FACT the prefab; OBSERVED L + 1.47-1.66 s), told in 0x102 f1.
//!   Their tier lists put the 0x25E drains on and off as the tier changes (`crate::effects`'s
//!   `tiers`), never told. The tier starts at the own entity's 0x37C f0 (`explorer.yaml
//!   parts.tier`). The respawn protection (`tuning.yaml combat.respawn_protection`) goes on with
//!   it, in 0x102 f0, its prefab's duration ending it (OBSERVED entry.md §7.5: in f0 at the entry,
//!   gone at L + 2.57 s; the class, equipment and gem strip of that list is not done here).
//! - **The drain.** What a drain takes of an explorer's health (`crate::effects`'s `drain`) is
//!   taken of its G.A.S. at the cave's tick, after the effects' part, as a hit of the drain's kind
//!   (`explorer.yaml death.drain_kind`): `SetHealthLocal` alone, its death at 0
//!   ([`super::explorer::gas_damage`]).
//! - **The tier check.** Every `tier_check_ms` from its battery's wear, an explorer's tier is the
//!   tier at its feet ([`super::tiers::tier_at`]). A change `walk_back` lets walks its managers
//!   (`Sim::set_tier`), and one frame tells the first takes of the effects
//!   that went on, lower first, then own 0x37C {f0 new, f1 old}, which joins a lethal take's own
//!   update (OBSERVED gap-1-1 §3, gap-1-3 §6.2). A rise tells the cave [`CaveEvent::TierReached`].
//! - **The server's own effects.** [`put_on`] applies prefabs to an explorer as the server's own
//!   (`Via::System`), told by their mods alone, a periodic's children too (the omni tool's
//!   `mining_boost_spawner`: its effect each 1.0 s while that effect's gate holds, the first a 0x0E
//!   mod, each after it a `ResetActivationTime` of index 136). The module upgrades' effects go on
//!   through it (G8a).
use std::time::{Duration, Instant};

use libretrv_store::WorldId;

use crate::effects::{NO_CASTER, Via};
use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Player};
use crate::inventory::ContainerKind;

use super::events::CaveEvent;
use super::explorer::{ExplorerEvent, OwnUpdate};
use super::tiers::CaveTiers;

/// data/geode/drain.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrainData {
    /// Where its values come from.
    pub src: String,
    /// How often an explorer's tier is checked.
    pub tier_check_ms: u64,
    /// Which tier changes the check makes.
    pub walk_back: WalkBack,
}

/// Which tier changes the tier check makes (drain.yaml `walk_back`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalkBack {
    /// The tier follows the slot both ways.
    #[default]
    FollowSlot,
    /// The tier only rises: a walk back keeps the highest reached.
    KeepHighest,
}

/// An explorer's battery, on its explorer state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    /// Its tier as its own entity's 0x37C f0 holds it; `None` until the battery went on.
    tier: Option<i64>,
    /// When its next tier check is due.
    check_at: Option<Instant>,
}

fn data() -> &'static DrainData {
    &super::GeodeData::builtin().drain
}

/// `player`'s tier as its managers read it: its own 0x37C f0, `None` before its battery went on or
/// for a player not exploring.
pub(crate) fn held_tier(player: &Player) -> Option<i64> {
    player.explorer.as_ref()?.battery.tier
}

/// `session`'s player moved to `to` at `now`: nothing, as the tier check reads where it stands at
/// its own clock ([`tick`]).
pub fn moved(
    instance: &mut Instance,
    session: SessionId,
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (instance, session, to, now);
    Vec::new()
}

/// The drain's clock at `now`: what the drains took since the last, then each explorer's battery
/// and tier check (module docs).
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let mut events = take_drained(instance, now);
    let sessions: Vec<SessionId> = instance.sessions().collect();
    for session in sessions {
        events.extend(check(instance, session, now));
    }
    events
}

/// The G.A.S. the drains took since the last call, taken and told (module docs).
fn take_drained(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let kind = super::GeodeData::builtin().explorer.death.drain_kind;
    let mut events = Vec::new();
    for (holder, amount) in instance.sim.effects.take_drained() {
        if let Some(&session) = instance.sim.ents.session.get(&holder) {
            events.extend(super::explorer::gas_damage(
                instance, session, amount, kind, now,
            ));
        }
    }
    events
}

/// `session`'s explorer's battery at `now`: worn at its first tick, then its tier checked when due.
fn check(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let Some(explorer) = player.explorer.as_ref().filter(|_| player.death.is_none()) else {
        return Vec::new();
    };
    let Some(held) = explorer.battery.tier else {
        return wear(instance, session, now);
    };
    if explorer.battery.check_at.is_some_and(|at| now < at) {
        return Vec::new();
    }
    let (entity, at) = (player.entity, player.position);
    let found = super::tiers::tier_at(instance, [at.x, at.y, at.z]).map(i64::from);
    let changes =
        |new: i64| new != held && (data().walk_back == WalkBack::FollowSlot || new > held);
    let new = found.filter(|&new| changes(new));
    if let Some(battery) = battery_mut(instance, session) {
        battery.check_at = Some(now + Duration::from_millis(data().tier_check_ms));
        battery.tier = new.or(battery.tier);
    }
    let Some(new) = new else {
        return Vec::new();
    };
    let mut events = instance.sim.set_tier(entity, (held, new), now);
    events.extend(take_drained(instance, now));
    // The 0x37C goes in a lethal take's own update, else in its own after the takes.
    let tier = Some([new, held]);
    let lethal = events
        .iter_mut()
        .rev()
        .find_map(|told| match &mut told.event {
            WorldEvent::Explorer(ExplorerEvent::Own { player, update })
                if *player == entity && update.death_save_off.is_some() =>
            {
                Some(update)
            }
            _ => None,
        });
    match lethal {
        Some(update) => update.tier = tier,
        None => {
            let update = OwnUpdate {
                tier,
                ..OwnUpdate::default()
            };
            let own = ExplorerEvent::Own {
                player: entity,
                update,
            };
            events.push(Outgoing::new(session, WorldEvent::Explorer(own)));
        }
    }
    if new > held
        && let (Some(cave), Ok(tier)) = (instance.geode_mut(), u8::try_from(new))
    {
        cave.tell(session, CaveEvent::TierReached { tier });
    }
    events
}

/// `session`'s explorer's battery put on at `now` (module docs): its discovery modules' 0x12A
/// lists, the respawn protection, its tier and its first check.
fn wear(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let explorer = &super::GeodeData::builtin().explorer;
    let content = std::sync::Arc::clone(instance.content());
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    let holder = player.entity;
    let held = (player.inventory.container(ContainerKind::Discovery))
        .into_iter()
        .flat_map(|container| container.slots())
        .flatten();
    let fixed = held.filter(|slot| {
        let def = content.items.get(&slot.item.prefab);
        let equip = def.and_then(|def| def.equip.as_ref());
        equip.is_some_and(|equip| {
            explorer
                .fixed_types
                .from_discovery
                .contains(&equip.slot_type)
        })
    });
    let worn: Vec<(u64, bool, Vec<String>)> = fixed
        .filter_map(|slot| {
            let list = content
                .prefabs
                .get(&slot.item.prefab)?
                .item_effects
                .as_deref()?;
            Some((slot.item.id.0, list.casts, list.effects.clone()))
        })
        .collect();
    let mut events = Vec::new();
    for (item, casts, paths) in worn {
        for path in &paths {
            let applied = instance.sim.apply_worn(holder, item, casts, path, now);
            events.extend(applied.events);
            instance.sim.effects.spawns.extend(applied.spawns);
        }
    }
    let protection = &content.data.tuning().combat.respawn_protection;
    if !protection.is_empty() {
        let who = (holder, NO_CASTER, None);
        let applied = instance.sim.apply(who, protection, Via::Hit, now);
        events.extend(applied.events);
        instance.sim.effects.spawns.extend(applied.spawns);
    }
    if let Some(battery) = battery_mut(instance, session) {
        battery.tier = Some(explorer.parts.tier[0]);
        battery.check_at = Some(now + Duration::from_millis(data().tier_check_ms));
    }
    events
}

fn battery_mut(instance: &mut Instance, session: SessionId) -> Option<&mut Battery> {
    let player = instance.sim.players.get_mut(&session)?;
    Some(&mut player.explorer.as_mut()?.battery)
}

/// Puts `paths` on `session`'s explorer at `now` as the server's own (module docs): what they tell.
/// Nothing for a player not exploring.
pub fn put_on(
    instance: &mut Instance,
    session: SessionId,
    paths: &[String],
    now: Instant,
) -> Vec<Outgoing> {
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    if player.explorer.is_none() {
        return Vec::new();
    }
    let landed = instance.sim.apply_system(player.entity, paths, now);
    instance.sim.effects.spawns.extend(landed.spawns);
    landed.events
}

/// [`put_on`] for `session`'s player in its world: trvd's door; nothing for a player in no world.
pub fn put_on_player(
    registry: &mut crate::Registry,
    session: SessionId,
    paths: &[String],
    now: Instant,
) -> Vec<Outgoing> {
    match registry.located_mut(session) {
        Ok(instance) => put_on(instance, session, paths, now),
        Err(_) => Vec::new(),
    }
}

/// For a test: the cave of `world` on `tiers` (`CaveTiers::fixed`); false for a world that is no
/// cave.
pub fn set_cave_tiers(registry: &mut crate::Registry, world: WorldId, tiers: CaveTiers) -> bool {
    let Some(cave) = registry.instance_mut(world).and_then(Instance::geode_mut) else {
        return false;
    };
    cave.tiers = tiers;
    true
}
