//! A creature's uses on the engine, run at the tick: a walker's (`walker`, whose module docs say
//! how a use plays) and a Titan's (`crate::mobs::BossMove::engine`). The runner reads the creature
//! through what a mob shares with a walker: its slots' abilities and its use under way ([`Uses`],
//! which `Sim::uses` lends), its prefab's `spawned` entry, and its place, facing and scale as
//! [`Sim::at`], [`Sim::yaw`] and [`Sim::scale_of`] give them (ours). A mob's use ends at its
//! `interruptible`, since its use is always released (FACT `FUN_14076f910`, `FUN_14076f890`); it
//! hits in a mob's form ([`crate::combat::HitKind::Mob`]) and wears blocks as their hitter by its
//! f31 alone (ours, as a player's through the block tool's gates). A mob's 0x10E puts its f2 on
//! itself at its begin, cast by itself (FACT `FUN_1407428b0`); its brain times its end.

use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::{DamageParameters, Prefab, SwingPath};

use super::{Target, root_of};
use crate::attack::{self, AttackReach};
use crate::combat::{Anchor, MOB_HEIGHT, MeleeReach, Sweep, TARGET_RADIUS};
use crate::effects::Via;
use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;
use crate::motion::{Blocks, Terrain};
use crate::{BlockPos, Position};

/// A creature's use under way (module docs).
#[derive(Clone, Debug, PartialEq)]
struct Swing {
    /// The slot of its ability.
    slot: usize,
    began: Instant,
    /// How far into it its last tick was, in seconds.
    reached: f32,
    /// What it hit, since its last window opened.
    struck: Vec<EntityId>,
    /// The blocks it wore, as long.
    worn: Vec<BlockPos>,
    /// How many of its shot events fired.
    fired: usize,
}

/// A creature's uses (module docs): its slots' abilities and its use under way.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Uses {
    /// Its slots' abilities: each one's id and prefab.
    pub(super) items: Vec<(EntityId, String)>,
    /// Its use under way.
    swing: Option<Swing>,
    /// Whether a use ends at its `interruptible`: a mob's (module docs).
    released: bool,
}

impl Uses {
    /// Uses of the slots' `items`, none under way.
    pub(super) fn of(items: &[(EntityId, String)]) -> Self {
        Self {
            items: items.to_vec(),
            ..Self::default()
        }
    }

    /// A mob's uses of the slots' `items` (module docs).
    pub(crate) fn released(items: &[(EntityId, String)]) -> Self {
        Self {
            released: true,
            ..Self::of(items)
        }
    }

    /// The ability of `slot`.
    pub(crate) fn ability(&self, slot: usize) -> Option<&str> {
        self.item(slot).map(|(_, path)| path)
    }

    /// The ability of `slot`, with its item's id.
    pub(crate) fn item(&self, slot: usize) -> Option<(EntityId, &str)> {
        self.items.get(slot).map(|(id, path)| (*id, path.as_str()))
    }

    /// Whether a use is under way.
    pub(crate) fn busy(&self) -> bool {
        self.swing.is_some()
    }

    /// The use of `slot` begins at `now`.
    pub(crate) fn begin(&mut self, slot: usize, now: Instant) {
        self.swing = Some(Swing {
            slot,
            began: now,
            reached: 0.0,
            struck: Vec::new(),
            worn: Vec::new(),
            fired: 0,
        });
    }
}

/// The first moment of `path` in (`from`, `to`] seconds where it may hit: in a hit window, or at a
/// single hit.
fn hit_time(path: &SwingPath, from: f32, to: f32) -> Option<f32> {
    let window = path
        .hit_windows()
        .into_iter()
        .find(|&(begin, end)| begin <= to && from <= end);
    window
        .map(|(begin, end)| to.clamp(begin, end))
        .or_else(|| path.hits().find(|&hit| from < hit && hit <= to))
}

impl Sim {
    /// The uses of the creature `id` (module docs): a mob's or a walker's.
    fn uses(&self, id: EntityId) -> Option<&Uses> {
        if let Some(mind) = self.ents.brain.get(&id) {
            return Some(&mind.uses);
        }
        let walker = self.ents.minion.get(&id)?.walker.as_deref()?;
        Some(&walker.uses)
    }

    /// [`Sim::uses`], to write.
    fn uses_mut(&mut self, id: EntityId) -> Option<&mut Uses> {
        if let Some(mind) = self.ents.brain.get_mut(&id) {
            return Some(&mut mind.uses);
        }
        let walker = self.ents.minion.get_mut(&id)?.walker.as_deref_mut()?;
        Some(&mut walker.uses)
    }

    /// The creature `id`'s use under way at `now` over `blocks` (module docs): what its hits and
    /// its shots tell, then at its end its slow's.
    pub(crate) fn swing_on(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some(uses) = self.uses(id) else {
            return Vec::new();
        };
        let Some(swing) = uses.swing.clone() else {
            return Vec::new();
        };
        let released = uses.released;
        let Some((item, ability)) = uses.items.get(swing.slot) else {
            return Vec::new();
        };
        let (item, ability) = (*item, content.prefabs.get(ability));
        let elapsed = now.saturating_duration_since(swing.began).as_secs_f32();
        let spawned = self.ents.spawned.get(&id);
        let creature = spawned.map_or(String::new(), |spawned| spawned.prefab.clone());
        let path = ability.and_then(|ability| content.swings.get(&creature, &ability.path));
        let shots = ability.and_then(|ability| content.shots.get(&creature, &ability.path));
        let (mut struck, mut worn, mut fired) = (swing.struck, swing.worn, swing.fired);
        let mut events = Vec::new();
        let cast = ability.and_then(|ability| ability.self_cast.as_ref());
        if let Some(cast) = cast.filter(|_| fired == 0 && self.ents.brain.contains_key(&id)) {
            fired = 1;
            for effect in &cast.effects {
                let applied = self.apply((id, id, None), effect, Via::Applier, now);
                events.extend(applied.events);
                events.extend(self.run_spawns(blocks, applied.spawns, now));
            }
        }
        if let (Some(ability), Some(path), Some(moment)) = (
            ability,
            path,
            path.and_then(|path| hit_time(path, swing.reached, elapsed)),
        ) && let Some((_, _, hit)) = ability.hits.first()
        {
            let opened = |&(begin, _): &(f32, f32)| swing.reached < begin && begin <= elapsed;
            if path.hit_windows().iter().any(opened) {
                struck.clear();
                worn.clear();
            }
            let reach = self.swing_reach(id, ability, path, moment);
            let targets = reach
                .as_ref()
                .map_or_else(Vec::new, |reach| self.swung_at(id, reach, &struck, now));
            struck.extend(targets.iter().map(|target| target.entity));
            events.extend(self.hit_targets(blocks, (id, id, None), (&targets, hit), now, 0));
            if let Some(reach) = &reach {
                events.extend(self.swung_blocks(blocks, id, reach, hit, &mut worn, now));
            }
        } else if let Some((times, shooter)) = shots.zip(ability.and_then(|a| a.shooter.as_ref())) {
            let due = times.shots.iter().skip(fired);
            for shot in due.take_while(|shot| shot.time <= elapsed) {
                events.extend(self.volley(blocks, id, (shooter, shot.origin, fired), 1, now));
                fired += 1;
            }
        }
        let lasts = path
            .map(|path| match path.interruptible() {
                Some(end) if released => end,
                _ => path.duration,
            })
            .or(shots.map(|shots| shots.duration));
        let ends = !lasts.is_some_and(|duration| elapsed < duration);
        let Some(uses) = self.uses_mut(id) else {
            return events;
        };
        uses.swing = (!ends).then_some(Swing {
            reached: elapsed,
            struck,
            worn,
            fired,
            ..swing
        });
        let slows = ability.and_then(|ability| ability.swing.as_ref()?.slow);
        if ends && slows.is_some() {
            events.extend(self.swing_slow(id, item, None));
        }
        events
    }

    /// What `moment` seconds into `path` of `ability` the creature `id` reaches (module docs).
    fn swing_reach(
        &self,
        id: EntityId,
        ability: &Prefab,
        path: &SwingPath,
        moment: f32,
    ) -> Option<MeleeReach> {
        let (volume, pose) = (ability.melee.as_ref()?, path.at(moment)?);
        let scale = self.scale_of(id);
        let anchor = Anchor {
            at: pose.position.map(|axis| axis * scale),
            turn: pose.orientation,
        };
        Some(MeleeReach::of(volume).with_sweep(Sweep::new([anchor]).map(Arc::new)))
    }

    /// The blocks of `reach` not yet `worn` that the creature `id`'s `hit` wears (module docs).
    fn swung_blocks(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        reach: &MeleeReach,
        hit: &DamageParameters,
        worn: &mut Vec<BlockPos>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let attack = hit.hit.block_attack().filter(|attack| attack.damage > 0);
        let (Some(attack), Some([x, y, z])) = (attack, self.at(id, now)) else {
            return Vec::new();
        };
        let melee = AttackReach::Melee {
            yaw: self.yaw(id),
            reach: reach.clone(),
        };
        let solid = |pos: BlockPos| blocks.solid([pos.x, pos.y, pos.z]);
        let cells = attack::cells(&melee, Position::new(x, y, z), solid, |_| false);
        let root = root_of(&self.ents, id);
        // A mob's own use wears as their hitter, by its f31 alone (module docs).
        let mob = self.ents.brain.contains_key(&root);
        let mut events = Vec::new();
        for pos in cells {
            if !worn.contains(&pos) {
                worn.push(pos);
                events.extend(if mob {
                    self.wear_by(blocks, (root, None), pos, (attack, attack.damage), now)
                } else {
                    self.wear_cell(blocks, root, pos, attack, now)
                });
            }
        }
        events
    }

    /// The hostile targets in `reach` of the creature `id`, but those `struck` (module docs); a
    /// mob's, players alone, as its bullet's.
    fn swung_at(
        &self,
        id: EntityId,
        reach: &MeleeReach,
        struck: &[EntityId],
        now: Instant,
    ) -> Vec<Target> {
        let (Some(at), yaw) = (self.at(id, now), self.yaw(id)) else {
            return Vec::new();
        };
        let mob = self.ents.brain.contains_key(&id);
        self.targets(id, now)
            .into_iter()
            .filter(|target| {
                target.hostile
                    && (!mob || self.ents.session.contains_key(&target.entity))
                    && !struck.contains(&target.entity)
                    && reach.reaches(at, yaw, target.feet, TARGET_RADIUS, MOB_HEIGHT)
            })
            .collect()
    }
}
