//! The Dark Hearts of the Sky Realm's lairs (OBSERVED, the Radiant Ruins capture: 18 Dark Hearts,
//! 185 prisms, 2 runs; FACT the prefabs, the texts and the 0x1EE schema). A lair whose spots stand
//! no mob ([`crate::dungeon_runs`]) stands a Dark Heart, `quest_spawn_trigger_radiant`
//! ([`Prop::DarkHeart`]), on its boss spot while it is awake, with the spawn quest it names
//! ([`WorldEvent::HeartShown`]). The Loot key or a hit starts it: a Radiant prism
//! ([`Prop::Prism`]) stands on every one of the lair's prism spots (tag 10) at once, in its turn,
//! which any hit breaks, its loot its prefab's tags' ([`crate::Registry`]'s broken chests). After
//! tuning.yaml's `dark_heart.last` it ends, whatever broke, in one frame: each living player within
//! its `reach` gains its `experience` (before `xp.slowdown`), its quest grants its rewards
//! ([`HeartChange::Ended`]), and the lair's quest end stands its completion portals and the quest
//! marker ([`crate::dungeon_runs::end_marks`]); the prisms left go `removal` later. Sources:
//! - The trigger stands at the boss spot's cell + (0.5, 0, 0.5); `QuestRewardsGranted` names the
//!   cell + (0.5, 0, −0.5) (OBSERVED, both ends; as the Cursed Skulls' rewards).
//! - The quest lists every prism spot and its turn (0x1EE s1 f3, f4; OBSERVED 60 to 112 a lair,
//!   as many as its layout's tag 10), and the start stands them all (OBSERVED 101 of 101, 84 of
//!   84).
//! - An ended Dark Heart does not start again while its world lives (INFERRED: neither of the 2
//!   did; ours, as the lair's end is kept in its cleared set). A lair whose Dark Heart runs does
//!   not sleep (ours, so that its end comes).

use std::time::Instant;

use tracing::debug;

use crate::dungeon_runs::{Prop, RunKey, RunProp, stand};
use crate::dungeons::PlacedDungeon;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// The hits a prism takes before it breaks (OBSERVED: born at health 1.0, each of the 110 broken
/// broke at its first hit).
pub(crate) const PRISM_HITS: u8 = 1;

/// Where a Dark Heart's quest grants its rewards, from its cell (OBSERVED, 2 of 2).
const REWARDS: [f32; 3] = [0.5, 0.0, -0.5];

/// How a Dark Heart's quest changed ([`WorldEvent::HeartChanged`]).
#[derive(Debug, Clone, PartialEq)]
pub enum HeartChange {
    /// It started at this instant: its prisms stand.
    Started(Instant),
    /// It ended.
    Ended {
        /// At the end itself, where its rewards are; `None` for a player who comes later.
        granted: Option<[f32; 3]>,
        /// Whether its quest lists completion portals ([`HeartQuest::portals`]).
        portals: bool,
    },
}

/// What a player is shown of a Dark Heart's quest ([`WorldEvent::HeartShown`]).
#[derive(Debug, Clone, PartialEq)]
pub struct HeartQuest {
    /// The quest's entity.
    pub quest: EntityId,
    /// Its trigger, the Dark Heart.
    pub trigger: EntityId,
    /// The trigger's cell.
    pub at: [i32; 3],
    /// The lair's box, its lowest and highest cells: the quest's region.
    pub region: ([i32; 3], [i32; 3]),
    /// Its prism spots, each with its quarter turns.
    pub prisms: Vec<([i32; 3], u8)>,
    /// The lair's completion spots, where its end stands its portals.
    pub portals: Vec<[i32; 3]>,
}

/// A Dark Heart standing in an awake lair.
#[derive(Debug, Clone)]
pub(crate) struct Heart {
    pub(crate) quest: HeartQuest,
    /// When it started, while its prisms stand.
    pub(crate) started: Option<Instant>,
    /// Its prisms standing.
    pub(crate) standing: Vec<EntityId>,
    /// Whether it ended.
    pub(crate) ended: bool,
}

impl Heart {
    /// What a sleeping lair's Dark Heart takes with it: its quest, told gone where it stood.
    pub(crate) fn gone(&self) -> WorldEvent {
        WorldEvent::PropRemoved {
            entity: self.quest.quest,
            position: stand(self.quest.at),
        }
    }

    /// Its quest's changes so far, for a player who comes later.
    fn changes(&self) -> Vec<HeartChange> {
        if self.ended {
            let portals = !self.quest.portals.is_empty();
            vec![HeartChange::Ended {
                granted: None,
                portals,
            }]
        } else {
            self.started.map(HeartChange::Started).into_iter().collect()
        }
    }
}

impl Instance {
    /// The Dark Heart of the mob-less lair `dungeon` woken at `origin`, which tells nobody: on its
    /// boss spot, with a prism spot or more; ended when the lair's quest ended before. `None` for
    /// a lair that has no such spots.
    pub(crate) fn raise_heart(
        &mut self,
        origin: [i32; 3],
        dungeon: &PlacedDungeon,
    ) -> Option<Heart> {
        let at = crate::dungeon_runs::boss_of(dungeon)?;
        let prisms = dungeon.prism_spots();
        if prisms.is_empty() {
            return None;
        }
        let (trigger, quest) = (self.sim.ids.next(), self.sim.ids.next());
        let entry = RunProp {
            prop: Prop::DarkHeart,
            run: RunKey::Dungeon(origin),
            partner: None,
        };
        self.spawn_prop(trigger, entry, stand(at));
        let spots = dungeon.spots().into_iter();
        let portals = spots.filter(|(spot, _)| *spot == crate::dungeons::Spot::Completion);
        let quest = HeartQuest {
            quest,
            trigger,
            at,
            region: dungeon.bounds(),
            prisms,
            portals: portals.map(|(_, at)| at).collect(),
        };
        Some(Heart {
            quest,
            started: None,
            standing: Vec::new(),
            ended: self.runs.cleared.contains(&origin),
        })
    }

    /// The Dark Heart `trigger` and its lair's origin, if one stands.
    fn heart_of(&self, trigger: EntityId) -> Option<([i32; 3], &Heart)> {
        let origin = self.sim.ents.prop.get(&trigger)?.run.dungeon()?;
        let heart = self.runs.runs.get(&origin)?.heart.as_ref()?;
        (heart.quest.trigger == trigger).then_some((origin, heart))
    }

    /// The quest of the Dark Heart `trigger`, which its trigger names.
    pub(crate) fn heart_quest(&self, trigger: EntityId) -> Option<EntityId> {
        self.heart_of(trigger).map(|(_, heart)| heart.quest.quest)
    }

    /// What a player is told of the quest of the Dark Heart `trigger`: the quest, then how it
    /// changed so far.
    pub(crate) fn heart_shown(&self, trigger: EntityId) -> Vec<WorldEvent> {
        let Some((_, heart)) = self.heart_of(trigger) else {
            return Vec::new();
        };
        let quest = (heart.quest.quest, heart.quest.trigger);
        let shown = WorldEvent::HeartShown(heart.quest.clone());
        let changes = heart
            .changes()
            .into_iter()
            .map(|change| WorldEvent::HeartChanged {
                quest: quest.0,
                trigger: quest.1,
                change,
            });
        std::iter::once(shown).chain(changes).collect()
    }

    /// The Loot key of the player of `session` at `now` at the nearest Dark Heart that may start
    /// within the dungeons' `interact_reach`, or the one `named`: its quest starts; `None` when none
    /// may (or the player is dead).
    pub(crate) fn use_heart(
        &mut self,
        session: SessionId,
        named: Option<EntityId>,
        now: Instant,
    ) -> Option<Vec<Outgoing>> {
        let reach = self.content().data.tuning().dungeons.interact_reach;
        let player = self.sim.players.get(&session)?;
        if player.death.is_some() {
            return None;
        }
        let at = player.position.to_array();
        let hearts = self.runs.runs.iter();
        let hearts = hearts.filter_map(|(&origin, run)| Some((origin, run.heart.as_ref()?)));
        let hearts = hearts.filter(|(_, heart)| heart.started.is_none() && !heart.ended);
        let hearts = hearts.filter(|(_, heart)| named.is_none_or(|n| heart.quest.trigger == n));
        let away = hearts.map(|(origin, heart)| {
            let away = crate::mobs::distance(at, stand(heart.quest.at));
            (away, origin)
        });
        let (_, origin) =
            (away.filter(|(away, _)| *away <= reach)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(self.start_heart(origin, now))
    }

    /// The Dark Hearts players' hits struck since the last call start (module docs); the other
    /// struck triggers are left to the Cursed Skulls ([`crate::skulls`]).
    pub(crate) fn hearts_struck(&mut self, now: Instant) -> Vec<Outgoing> {
        let struck = std::mem::take(&mut self.sim.struck_totems);
        let (hearts, rest): (Vec<_>, Vec<_>) = struck.into_iter().partition(|&trigger| {
            let prop = self.sim.ents.prop.get(&trigger);
            prop.is_some_and(|prop| prop.prop == Prop::DarkHeart)
        });
        self.sim.struck_totems = rest;
        let origins = hearts.into_iter().filter_map(|trigger| {
            let (origin, heart) = self.heart_of(trigger)?;
            (heart.started.is_none() && !heart.ended).then_some(origin)
        });
        let origins: Vec<[i32; 3]> = origins.collect();
        let starts = origins
            .into_iter()
            .flat_map(|origin| self.start_heart(origin, now));
        starts.collect::<Vec<_>>()
    }

    /// The Dark Heart of the lair woken at `origin` starts at `now` (module docs): a prism on each
    /// of its spots in its turn, and its quest's start, to every player present.
    fn start_heart(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let Some(heart) = self
            .runs
            .runs
            .get(&origin)
            .and_then(|run| run.heart.clone())
        else {
            return Vec::new();
        };
        let mut shown = Vec::new();
        let mut standing = Vec::new();
        for &(cell, turns) in &heart.quest.prisms {
            let id = self.sim.ids.next();
            let entry = RunProp {
                prop: Prop::Prism,
                run: RunKey::Dungeon(origin),
                partner: None,
            };
            self.spawn_prop(id, entry, stand(cell));
            if let Some(place) = self.sim.ents.place.get_mut(&id) {
                place.yaw = Some(f32::from(turns) * std::f32::consts::FRAC_PI_2);
            }
            shown.extend(self.prop_shown(id));
            standing.push(id);
        }
        let quest = &heart.quest;
        debug!(world = %self.id(), at = ?quest.at, prisms = standing.len(), "a Dark Heart started");
        shown.push(WorldEvent::HeartChanged {
            quest: quest.quest,
            trigger: quest.trigger,
            change: HeartChange::Started(now),
        });
        if let Some(heart) = self
            .runs
            .runs
            .get_mut(&origin)
            .and_then(|run| run.heart.as_mut())
        {
            heart.started = Some(now);
            heart.standing = standing;
        }
        shown.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// The Dark Hearts whose time ran out by `now` end (module docs).
    pub(crate) fn tick_hearts(&mut self, now: Instant) -> Vec<Outgoing> {
        let last = self.content().data.tuning().dark_heart.last;
        let due: Vec<[i32; 3]> = (self.runs.runs.iter())
            .filter(|(_, run)| {
                let heart = run.heart.as_ref();
                let started = heart
                    .filter(|heart| !heart.ended)
                    .and_then(|heart| heart.started);
                started.is_some_and(|started| now.saturating_duration_since(started) >= last)
            })
            .map(|(&origin, _)| origin)
            .collect();
        due.into_iter()
            .flat_map(|origin| self.end_heart(origin, now))
            .collect()
    }

    /// The Dark Heart of the lair woken at `origin` ends at `now` (module docs).
    fn end_heart(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let tuning = self.content().data.tuning().dark_heart;
        let Some(heart) = self
            .runs
            .runs
            .get_mut(&origin)
            .and_then(|run| run.heart.as_mut())
        else {
            return Vec::new();
        };
        heart.ended = true;
        let standing = std::mem::take(&mut heart.standing);
        let (quest, trigger, at) = (heart.quest.quest, heart.quest.trigger, heart.quest.at);
        let portals = !heart.quest.portals.is_empty();
        let here = stand(at);
        let credited: Vec<SessionId> = (self.sim.players.iter())
            .filter(|(_, player)| player.death.is_none())
            .filter(|(_, player)| {
                crate::mobs::distance(player.position.to_array(), here) <= tuning.reach
            })
            .map(|(&session, _)| session)
            .collect();
        let mut events = Vec::new();
        for session in credited {
            if let Some(player) = self.sim.players.get(&session).map(|player| player.entity) {
                // No name: no capture names a Dark Heart's quest in clear, and no objective does.
                let done = WorldEvent::QuestCompleted {
                    player,
                    name: None,
                    chest: None,
                };
                events.push(Outgoing::new(session, done));
            }
            events.extend(self.sim.quest_experience(session, tuning.experience));
        }
        let [x, y, z] = at.map(|v| v as f32);
        let granted = Some([x + REWARDS[0], y + REWARDS[1], z + REWARDS[2]]);
        let ended = WorldEvent::HeartChanged {
            quest,
            trigger,
            change: HeartChange::Ended { granted, portals },
        };
        events.extend(self.to_all(&ended));
        events.extend(self.end_lair_quest(origin));
        events.extend(self.to_all(&WorldEvent::DungeonsCleared));
        // The prisms left go a moment later, as a broken chest does.
        let ents = &self.sim.ents;
        let left = standing.into_iter().filter(|&id| !ents.dead(id));
        let left: Vec<(EntityId, [f32; 3])> = left
            .filter_map(|id| Some((id, ents.place.get(&id)?.at)))
            .collect();
        debug!(world = %self.id(), ?at, left = left.len(), "a Dark Heart ended");
        let removal = now + tuning.removal;
        let removals = left.into_iter().map(|(id, at)| (removal, id, at));
        self.runs.broken.extend(removals);
        events
    }
}
