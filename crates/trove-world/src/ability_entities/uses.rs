//! A creature's uses on the engine, run at the tick: a walker's (`walker`, whose module docs say
//! how a use plays) and a Titan's (`crate::mobs::BossMove::engine`). The runner reads the creature
//! through what a mob shares with a walker: its slots' abilities and its use under way ([`Uses`],
//! which `Sim::uses` lends), its prefab's `spawned` entry, and its place, facing and scale as
//! [`Sim::at`], [`Sim::yaw`] and [`Sim::scale_of`] give them (ours). A mob's use ends at its
//! `interruptible`, since its use is always released (FACT `FUN_14076f910`, `FUN_14076f890`); it
//! hits in a mob's form ([`crate::combat::HitKind::Mob`]) and wears blocks as their hitter by its
//! f31 alone (ours, as a player's through the block tool's gates). A 0x6C's shape at its f20 bone
//! too meets what it may hit at each moment, one hit set for both (FACT `FUN_14076e360`, Shadow
//! Titans step WP3). A mob's 0x10E puts its f2 on itself at its begin, cast by itself (FACT
//! `FUN_1407428b0`), told to no one (`Sim::apply_untold`; Shadow Titans step T6); its brain times
//! its end. A walker's does too, its use ending there (the Fae Trickster's step FT7). A mob's 0xBA
//! ends at its shooting animation's `interruptible`, its f11 mods on its sheet under its ability
//! from its begin to its end, or to the begin of a use that replaces it (FACT `FUN_14078ecd0`,
//! `FUN_14078dfb0`; Shadow Titans step WP6b). A mob's 0x184 ticks from its start and each f7 after
//! while it runs, each tick its shape at its bone posed then, turned by the bone, hitting the
//! players in it, up to f25, and wearing its blocks; it ends at its release, its f14 mods on its
//! sheet as a 0xBA's (FACT `FUN_1406d9120`, `FUN_1406d84c0`; [`trove_content::tables::ChannelUse`],
//! Shadow Titans step PG1). A tick due at or past its release does not run (ours). A player's held
//! 0x184 ticks through the same `Sim::shape_hits`, its shape at its class rig's bone (the
//! Dracolyte's step DR2). A mob's 0x6C's f19 slow is on its sheet from its begin to its end, as a
//! 0xBA's mods (Shadow Titans step PG3, as a walker's `swing_slow`). A mob's 0x78 slows it and
//! tells its aim at its begin; its states run the rest (`crate::mobs`'s `leap`, Shadow Titans step
//! DN5). A player's walker wears no block (`Sim::wear_from`).

use std::sync::Arc;
use std::time::Instant;

use trove_content::tables::{ChannelUse, DamageParameters, MeleeVolume, Modifier, SwingPath};

use super::Target;
use crate::attack::{self, AttackReach};
use crate::combat::{Anchor, MeleeReach, Sweep};
use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;
use crate::mobs::sheet::MobModifier;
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
    /// The slots of a mob's uses another's begin replaced before their end was seen, whose cast
    /// mods come off at its next tick (`Sim::swing_on`).
    replaced: Vec<usize>,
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

    /// The use of `slot` begins at `now`, in place of any under way.
    pub(crate) fn begin(&mut self, slot: usize, now: Instant) {
        let old = self.swing.as_ref().map(|swing| swing.slot);
        self.replaced
            .extend(old.filter(|&old| self.released && old != slot));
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

    /// The creature `id`'s use under way at `now` over `blocks` (module docs): what the removal of
    /// the cast mods of the uses it replaced tells, what its hits and its shots tell, then at its
    /// end its slow's.
    pub(crate) fn swing_on(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let mut events = Vec::new();
        let replaced = self
            .uses_mut(id)
            .map(|uses| std::mem::take(&mut uses.replaced));
        for slot in replaced.unwrap_or_default() {
            let item = self.uses(id).and_then(|uses| uses.item(slot));
            if let Some((item, _)) = item {
                events.extend(self.casting(id, item, None));
            }
        }
        let Some(uses) = self.uses(id) else {
            return events;
        };
        let Some(swing) = uses.swing.clone() else {
            return events;
        };
        let released = uses.released;
        let Some((item, ability)) = uses.items.get(swing.slot) else {
            return events;
        };
        let (item, ability) = (*item, content.prefabs.get(ability));
        let elapsed = now.saturating_duration_since(swing.began).as_secs_f32();
        let spawned = self.ents.spawned.get(&id);
        let creature = spawned.map_or(String::new(), |spawned| spawned.prefab.clone());
        let path = ability.and_then(|ability| content.swings.get(&creature, &ability.path));
        let second = ability.and_then(|ability| content.swings.second(&creature, &ability.path));
        let shots = ability.and_then(|ability| content.shots.get(&creature, &ability.path));
        let (mut struck, mut worn, mut fired) = (swing.struck, swing.worn, swing.fired);
        let channel = ability.and_then(|ability| ability.channel.as_ref());
        let cast = ability.and_then(|ability| ability.self_cast.as_ref());
        if let Some(cast) = cast.filter(|_| fired == 0) {
            fired = 1;
            for effect in &cast.effects {
                let applied = self.apply_untold(id, effect, now);
                events.extend(applied.events);
                events.extend(self.run_spawns(blocks, applied.spawns, now));
            }
        }
        let leaps = ability.filter(|ability| ability.leap.is_some());
        if let Some(ability) = leaps.filter(|_| fired == 0 && self.ents.brain.contains_key(&id)) {
            fired = 1;
            events.extend(self.leap_begins(id, (item, ability)));
        }
        if let (Some(ability), Some(channel), Some(path)) = (ability, channel, path)
            && let Some((_, _, hit)) = ability.hits.first()
        {
            let ticks = (channel, path, hit);
            events.extend(self.channel_ticks(blocks, id, ticks, (&mut fired, elapsed), now));
        } else if let (Some(ability), Some(path), Some(moment)) = (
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
            let volume = ability.melee.as_ref();
            let reach =
                volume.map(|volume| self.swing_reach(id, volume, [Some(path), second], moment));
            let targets = reach.as_ref().map_or_else(Vec::new, |reach| {
                self.swung_at(id, reach, (&struck, None), now)
            });
            struck.extend(targets.iter().map(|target| target.entity));
            if let Some(power) = self.roster_power(id, swing.slot) {
                let sessions: Vec<_> = self.players.keys().copied().collect();
                for target in &targets {
                    events.extend(self.mob_hits(&sessions, id, target.entity, power, now));
                }
            } else {
                events.extend(self.hit_targets(blocks, (id, id, None), (&targets, hit), now, 0));
            }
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
            .map(|path| match (channel, path.interruptible()) {
                (Some(channel), _) => channel.release(path),
                (None, Some(end)) if released => end,
                _ => path.duration,
            })
            .or(shots
                .map(|shots| (shots.interruptible.filter(|_| released)).unwrap_or(shots.duration)));
        let ends = !lasts.is_some_and(|duration| elapsed < duration);
        let shooter = ability.and_then(|ability| ability.shooter.as_ref());
        let swung = ability.and_then(|ability| ability.swing.as_ref());
        let mods = [
            shooter.map(|shooter| &shooter.cast_modifiers[..]),
            channel.map(|channel| &channel.mods[..]),
            swung.map(|swing| &swing.mods[..]),
        ];
        let mods = mods.into_iter().flatten().find(|mods| !mods.is_empty());
        if let Some(mods) = mods
            && released
        {
            events.extend(self.casting(id, item, (!ends).then_some(mods)));
        }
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

    /// The mob `id`'s shooter's, channel's or swing's mods `on` its sheet under its ability `item`,
    /// `None` off (module docs), told once.
    pub(crate) fn casting(
        &mut self,
        id: EntityId,
        item: EntityId,
        on: Option<&[Modifier]>,
    ) -> Vec<Outgoing> {
        let mind = self.ents.brain.get(&id);
        if mind.is_none_or(|mind| mind.sheet.effect_keys(item).is_empty() == on.is_none()) {
            return Vec::new();
        }
        // The ability's id's eight bytes as they are, as a timed use's.
        let source = item.0 as i64;
        let mods = on.unwrap_or_default().iter();
        let mods = mods.map(|modifier| MobModifier {
            modifier: modifier.clone(),
            source,
        });
        match self.set_mob_mods(id, item, mods.collect()) {
            Some(change) if !change.is_empty() => {
                self.to_all(&crate::events::WorldEvent::MobSheetChanged { mob: id, change })
            }
            _ => Vec::new(),
        }
    }

    /// The ticks of the creature `id`'s channel, its `path` and its `hit`, due `elapsed` seconds
    /// into its use, `ticked` of them run before (module docs): what their hits and wear tell.
    fn channel_ticks(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        (channel, path, hit): (&ChannelUse, &SwingPath, &DamageParameters),
        (ticked, elapsed): (&mut usize, f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = Vec::new();
        let Some(start) = channel.start(path) else {
            return events;
        };
        let release = channel.release(path);
        #[allow(clippy::cast_precision_loss)]
        let due = |n: usize| start + channel.period * n as f32;
        while channel.period > 0.0 && due(*ticked) <= elapsed && due(*ticked) < release {
            let moment = due(*ticked);
            *ticked += 1;
            events.extend(self.shape_hits(blocks, id, (channel, path, hit), moment, now));
        }
        events
    }

    /// One tick of the channel of `id`, a creature or a player, its `path` and its `hit`, at
    /// `moment` seconds into its path (module docs; the Dracolyte's step DR2): its shape posed
    /// then, up to f25 of the hostiles in it and, where its f22 heals, of `id`'s own minions in
    /// list order, the hostiles hit and the minions healed (FACT `FUN_1406d84c0`; the Tomb
    /// Raiser's step TR9), then each block in it worn by f31.
    pub(crate) fn shape_hits(
        &mut self,
        blocks: &Blocks,
        id: EntityId,
        (channel, path, hit): (&ChannelUse, &SwingPath, &DamageParameters),
        moment: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(volume) = channel.volume.as_ref() else {
            return Vec::new();
        };
        let reach = self.swing_reach(id, volume, [Some(path), None], moment);
        let own = channel.heal.heals().then_some(id);
        let mut found = self.swung_at(id, &reach, (&[], own), now);
        found.truncate(channel.most);
        let (targets, own): (Vec<Target>, Vec<Target>) =
            found.into_iter().partition(|target| target.hostile);
        let mut events = self.hit_targets(blocks, (id, id, None), (&targets, hit), now, 0);
        for minion in own {
            events.extend(self.heal(minion.entity, id, &channel.heal, now));
        }
        events.extend(self.swung_blocks(blocks, id, &reach, hit, &mut Vec::new(), now));
        events
    }

    /// What `moment` seconds into the `paths` of `volume`, its bone's and its second bone's, the
    /// creature or player `id` reaches (module docs), at the scale it is drawn at (`Sim::placed`).
    pub(crate) fn swing_reach(
        &self,
        id: EntityId,
        volume: &MeleeVolume,
        paths: [Option<&SwingPath>; 2],
        moment: f32,
    ) -> MeleeReach {
        let scale = self.scale_of(id);
        let anchors = paths.into_iter().flatten().filter_map(|path| {
            let pose = path.at(moment)?;
            Some(Anchor {
                at: pose.position.map(|axis| axis * scale),
                turn: pose.orientation,
            })
        });
        MeleeReach::of(volume).with_sweep(Sweep::new(anchors).map(Arc::new))
    }

    /// The blocks of `reach` not yet `worn` that the creature or player `id`'s `hit` wears (module
    /// docs).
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
        let mut events = Vec::new();
        for pos in cells {
            if !worn.contains(&pos) {
                worn.push(pos);
                events.extend(self.wear_from(blocks, id, pos, attack, now));
            }
        }
        events
    }

    /// The power the mob `id`'s use of `slot` lands with when `id` is a roster birth: it lands as
    /// its plain swing does (`Sim::mob_hits`), with its move's power
    /// ([`crate::mobs::BossMove::power`]; ours, the glitches step ML1); `None` for any other mob,
    /// which lands its 0x6C's own hit.
    fn roster_power(&self, id: EntityId, slot: usize) -> Option<f32> {
        let plan = self.ents.brain.get(&id)?.ai.plan()?;
        let moves = plan.sequences.iter().flat_map(|sequence| &sequence.moves);
        let mut used = moves.filter(|mv| usize::from(mv.slot) == slot);
        plan.roster.then(|| used.next().map_or(1.0, |mv| mv.power))
    }

    /// The hostile targets in `reach` of the creature or player `id`, but those `struck` (module
    /// docs), a mob's players alone, as its bullet's, a roster birth's the minions the mobs fight
    /// too, as its plain swing's ([`Sim::fought`]; the glitches step ML1), and those of `owner`'s
    /// own that are not.
    fn swung_at(
        &self,
        id: EntityId,
        reach: &MeleeReach,
        (struck, owner): (&[EntityId], Option<EntityId>),
        now: Instant,
    ) -> Vec<Target> {
        let (Some(at), yaw) = (self.at(id, now), self.yaw(id)) else {
            return Vec::new();
        };
        let brain = self.ents.brain.get(&id);
        let mob = brain.is_some();
        let roster = brain
            .and_then(|mind| mind.ai.plan())
            .is_some_and(|plan| plan.roster);
        self.targets(id, now)
            .into_iter()
            .filter(|target| {
                let fought =
                    |id| self.ents.session.contains_key(&id) || (roster && self.fought(id));
                let foe = target.hostile && (!mob || fought(target.entity));
                let own = !target.hostile
                    && owner
                        .is_some_and(|owner| self.ents.owner.get(&target.entity) == Some(&owner));
                (foe || own) && !struck.contains(&target.entity) && target.reached(reach, at, yaw)
            })
            .collect()
    }
}
