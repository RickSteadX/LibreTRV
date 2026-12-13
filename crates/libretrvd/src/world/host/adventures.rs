//! The adventures in the worlds: each player's [`Adventurer`] (`libretrv_world::adventures`), kept
//! in its profile's `extra` ([`ADVENTURES_KEY`]) and cached on its member from the join, its own
//! 0x23A at the entry and in deltas (`protocol::objectives`), and the givers.
//!
//! A giver is any NPC whose prefab holds an `AdventureSourceComponent` (0x336), the install's
//! ([`libretrv_content::tables::Activities::sources`]): a hub entry's spawn (its own 0x336 s1.0
//! the adventure on offer, OBSERVED filled on the hub's 12 givers), a placed object of the world
//! (an outpost's) or a delve's NPC born in its lair (the cannot-advance one, OBSERVED run 3: a
//! `RequestAdventure` to it; its spawn held 0x336), whose spawn carries the offer drawn from its
//! prefab's pool ([`placed_offer`], [`WorldHost::delve_giver_offer`]): the client prompts only for
//! a giver whose s1.0 names one (FACT `FUN_1405f5da0`). Its
//! `BeginOrQueueInteraction` stays unanswered: the client
//! opens the dialog itself from the 0x336 and asks with `RequestAdventure (id, giver)` (OBSERVED,
//! c1: no answer to the begin, the request 1.1 s later; FACT `FUN_1403c19b0`).
//!
//! The requests and their answers, each one own update (OBSERVED forms, module docs of
//! `protocol::objectives`): an accept answers f6 op 1 (and f8 op 3 for one done before), a
//! `TrackObjective` f9, a `RemoveObjective` f6 op 3, a `SetHidden` f6 op 2 of the base's f1; a
//! refusal answers nothing, as the client refuses the same cases itself first (FACT
//! `FUN_140723630`). Play moves the held adventures
//! ([`WorldHost::adventure_event`]) where the player stands (its biome; a delve's world the zone
//! `delve`, data/adventures.yaml `zone_aliases`): a kill, a quest chest, items that reach the bag,
//! a catch; each step is told at once (f6 op 2). A delve boss's death credits its quest
//! (`delve_boss_<boss>`) to every player of its world, and what it meets completes in the death's
//! frame, after the kill's experience ([`WorldHost::delve_quests_done`]; OBSERVED run 4 T115:
//! `adv_daily_delve_bosses` there). At each tick ([`WorldHost::follow_adventures`]) a player's new
//! day is told (f11), an adventure whose time ended goes (f6 op 3), and each one met is completed:
//! `OnCompletedObjective`, the claim's goods, then one update of 0x23A and the claim's receipt
//! (OBSERVED order, the hub-world golden), the record its give's mark. Its Adventurine is raised
//! by the player's AdventurineGainBoost (data/adventures.yaml, INFERRED base) and its auto-use
//! item is rolled apart (`bonus`). Past the category's daily cap nothing is paid (INFERRED).
//!
//! An adventure crystal (an item holding 0x336 and 0x62 f23) is a giver in the player's bag; its bag
//! body shows the offer (`protocol::inventory`). Its use gets no answer: the source's begin takes
//! the authority's branch only for an item no player holds, and for one in the bag the client asks
//! the player itself, its YES a `RequestAdventure (id, the item's id)` and its NO nothing (FACT
//! `FUN_1405f6130`). That request accepts the adventure, the item its giver, then takes the item
//! (ours: OBSERVED aw, the accept 108 ms after the YES, n=1; the take then INFERRED).
//!
//! The record is written at each request, completion and end, and at the leave when play moved it
//! since (ours: a step alone waits in memory).
//!
//! The Geode caves' events (`libretrv_world::geode::CaveEvent`, each cave's outbox, and the hub
//! stations' upgrades) are read at each tick ([`WorldHost::follow_caves`]): they move the Geodian
//! Guild's and the Geodian thread's objectives (a critter its carer tended or opened for its
//! treasure dying a `cavecritter` kill, OBSERVED Gabbro's 15 = 11 tends + 4 treasure deaths; an
//! entry `requestWorld Discovery`; a tool's use `interacted`, matched by the tool's prefab while
//! the step is held; an upgrade `upgradepath`) and every Geode counter (data/metrics.yaml). The
//! Guild's and the thread's completions pay a fixed class experience per point of field 11
//! (data/adventures.yaml `experience.per_unit`).
//!
//! While a yearly event runs (data/events.yaml, data/adventures.yaml `events`), the hub stands its
//! daily givers as the server's objects, those its entry spawns already aside, and takes them away
//! after; every player's completions hold its gates, which the givers' visibility asks for, told at
//! once ([`WorldHost::follow_event_adventures`]). Off its event a giver offers nothing. With the
//! calendar on (`world.calendar`, whose weekly bonuses the crystals follow), a game day's first
//! entry holds that weekday's 24-hour adventure and pays its crystal's claim, both in the entry
//! (ours: OBSERVED as one update after it), and the day's start while the player plays does so in
//! one frame ([`WorldHost::login_crystal`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{Activities, Activity, AdventureSource, prefab_key};
use libretrv_entity::{UpdateBuilder, Val};
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::adventures::{Adventurer, AdventuresData, Event, Held, Refusal};
use libretrv_world::delves::events::{DelveEvent, Part};
use libretrv_world::delves::lair::LairPart;
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::geode::{CaveEvent, stations};
use libretrv_world::golden_thread::ThreadData;
use libretrv_world::{EntityId, Instance, MobView, ObjectSpec, Outgoing, SessionId, WorldEvent};
use tracing::{debug, info, warn};

use super::golden_thread::{done_count, fixed_done};
use super::{Delivery, WorldHost};
use crate::protocol::objectives::{self, SOURCE_COMPONENT};
use crate::protocol::{delta_update, entity_update};
use crate::world::content::{Claiming, spawn_components, spawn_prefab, splitmix64};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's adventures.
pub(crate) const ADVENTURES_KEY: &str = "adventures";

/// The milliseconds of a day.
const DAY_MS: i64 = 24 * 3_600_000;

/// The yearly events whose daily adventures the players and the hub here were last shown
/// ([`WorldHost::follow_event_adventures`]): those whose gates the players hold and those whose
/// givers the hub stands; `None` before the first.
#[derive(Debug, Default)]
pub(super) struct EventsShown {
    gates: Option<Vec<String>>,
    givers: Option<Vec<String>>,
}

/// How far each live Geode cave's outbox was read ([`WorldHost::follow_caves`]), by its world:
/// the outbox is read, not emptied, so that its other readers still see what it told (ours).
#[derive(Debug, Default)]
pub(super) struct CavesRead(BTreeMap<WorldId, usize>);

/// The adventure the placed giver `entity` of `source` offers ([`AdventureSource::drawn`]),
/// drawn from its entity id: one offer for the giver's life, the same to every player and in its
/// spawn ([`protocol::objectives::offer_component`]) as at its `RequestAdventure`. Ours: the
/// official offer turns every s1.2 seconds (54,000 on the outposts, FACT), longer than a world
/// lives.
pub(super) fn placed_offer(source: &AdventureSource, entity: EntityId) -> Option<&str> {
    source.drawn(splitmix64(entity.0))
}

/// The prefab of the delve NPC `entity` of `instance` (the discovery and cannot-advance NPCs a
/// lair's boss death bears, `libretrv_world::delves::lair`): a delve birth's kind is its prefab
/// ([`libretrv_world::delves::births`]); `None` for any other mob or entity.
pub(super) fn delve_npc(instance: &Instance, entity: EntityId) -> Option<&str> {
    let mob = instance.mob(entity).filter(|mob| mob.delve.is_some())?;
    Some(mob.kind.as_str())
}

/// The world zones `instance` stands its player at `biome` in, as adventures' `zonetag`s name
/// them (data/adventures.yaml `zone_aliases`): the biome's name, and a delve's world its kind's,
/// `delve`, which `Delve Objective` names.
fn zones(instance: Option<&Instance>, biome: Option<&'static str>) -> Vec<&'static str> {
    let delve = instance.is_some_and(|instance| instance.world().kind == WorldKind::Delve);
    let kind = delve.then_some(WorldKind::Delve.as_str());
    biome.into_iter().chain(kind).collect()
}

/// The step updates of the adventures `moved` (ids with their progress) of the own entity `own`,
/// of `count` states: a one-shot met (an interaction, a window, a world) is told by its completion
/// alone, at the next tick (OBSERVED: no step before a golden-thread step's completion); a type
/// without a progress field is counted by the client itself, or not at all.
fn steps(book: &Activities, own: u64, moved: &[(String, i64)], count: usize) -> Vec<RawMessage> {
    let kind = |id: &str| book.get(id).map_or("", |a| a.objective.kind.as_str());
    let one_shot = |id: &str| book.get(id).is_some_and(|a| a.objective.count <= 1);
    moved
        .iter()
        .filter(|(id, progress)| !(one_shot(id) && *progress >= 1))
        .filter_map(|(id, progress)| {
            let at = objectives::progress_field(kind(id))?;
            Some(objectives::stepped(own, id, at, *progress, count))
        })
        .collect()
}

/// The quests the delve bosses' deaths among `events` credit: each player its controller's
/// `QuestRewardsGranted` goes to (every player of the world, `libretrv_world::delves::lair`), with
/// the controller, once.
pub(super) fn delve_quests(events: &[Outgoing]) -> Vec<(SessionId, EntityId)> {
    let mut quests = Vec::new();
    for out in events.iter().filter(|out| is_lair_rewards(out)) {
        if let WorldEvent::Delve(DelveEvent::Net { entity, .. }) = &out.event
            && !quests.contains(&(out.to, *entity))
        {
            quests.push((out.to, *entity));
        }
    }
    quests
}

/// A world quest that ended for a player: the player, the quest's name and the role of the chest
/// it left.
pub(super) type QuestEnded = (SessionId, Option<String>, Option<ChestRole>);

/// The world quests that ended among `events`, each for the player it was told to (libretrv_world's
/// `QuestCompleted`, which goes to that player alone).
pub(super) fn quests_ended(events: &[Outgoing]) -> Vec<QuestEnded> {
    let ended = events.iter().filter_map(|out| match &out.event {
        WorldEvent::QuestCompleted { name, chest, .. } => Some((out.to, name.clone(), *chest)),
        _ => None,
    });
    ended.collect()
}

/// Whether `out` is a lair's QuestRewardsGranted (D3b's `LairPart::Rewards`).
pub(super) fn is_lair_rewards(out: &Outgoing) -> bool {
    matches!(
        out.event,
        WorldEvent::Delve(DelveEvent::Net {
            part: Part::Lair(LairPart::Rewards(_)),
            ..
        })
    )
}

/// Why a request of the host's own changed nothing; the model's [`Refusal`]s are counted apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The player holds no record (it did not read).
    NoRecord,
    /// It holds no such active adventure.
    NotHeld,
    /// The record was not stored; nothing changed.
    Store,
    /// A give-up of a thread's step, which would stall its thread: a step is held only after the
    /// one before it completes (ours; the client asks it of any state with a definition, FACT
    /// `FUN_1407252f0`).
    ThreadStep,
}

/// Why an admin's adventure request was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AdventureAdminRefusal {
    /// The account's player is in no world.
    #[error("the account's player is in no world")]
    NotInWorld,
    /// No such adventure.
    #[error("no adventure of that id")]
    Unknown,
    /// It holds no such active adventure.
    #[error("the player holds no such active adventure")]
    NotHeld,
    /// The model refused the grant.
    #[error("refused: {0}")]
    Refused(String),
    /// The record was not stored.
    #[error("the record was not stored")]
    Store,
}

/// The definition of `activity` of `book`: its objective's type and own fields, and whether it is
/// a hidden thread's step (data/golden_thread.yaml `hidden`).
fn definition_of<'a>(book: &Activities, activity: &'a Activity) -> objectives::Definition<'a> {
    objectives::Definition {
        kind: activity.objective.kind.as_str(),
        own: &activity.objective.own[..],
        hidden: ThreadData::builtin().hides(book, &activity.id),
    }
}

/// The definition of `held` ([`definition_of`]); `None` when the book lacks it.
pub(super) fn definition<'a>(
    book: &'a Activities,
    held: &Held,
) -> Option<objectives::Definition<'a>> {
    Some(definition_of(book, book.get(&held.id)?))
}

impl WorldHost {
    /// `account`'s adventures at its join at `now`: its day rolled, the ended ones and those done
    /// before gone from those held, and the threads it lacks given (`golden_thread`), the record
    /// written then; `None` when the stored record does not read.
    pub(super) fn adventurer_at_join(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> Option<Adventurer> {
        let Some(mut adventurer) = self.read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
        else {
            warn!("a player's adventures did not read; it takes none");
            return None;
        };
        let now = self.registry.wall_ms(Instant::now());
        adventurer.roll_day(now);
        adventurer.expire(now);
        adventurer.forget_done();
        let given = self.threads_at_join(store, account, &mut adventurer);
        let cycled = self.cycles_at_join(&mut adventurer, now);
        let book = Arc::clone(&self.registry.content().activities);
        let untracked = adventurer.untrack_hidden(&book, ThreadData::builtin());
        let (put, gone) = adventurer.set_gates(&self.event_gates(), now);
        if given || cycled || untracked || !put.is_empty() || !gone.is_empty() {
            self.keep_adventures(store, account, &adventurer);
        }
        Some(adventurer)
    }

    /// The whole 0x23A of `session`'s player for its entry; `None` without a record.
    pub(super) fn objectives_shown(&self, session: SessionId) -> Option<Vec<u8>> {
        let adventurer = self.members.get(&session)?.adventurer.as_ref()?;
        let book = Arc::clone(&self.registry.content().activities);
        let held: Vec<_> = (adventurer.held.iter())
            .filter_map(|held| Some((held, definition(&book, held)?)))
            .collect();
        Some(objectives::body(adventurer, &held, &fixed_done(adventurer)))
    }

    /// The giver `subject` names in `session`'s player's world, by its entity id: a spawn of a
    /// giver's prefab in its world's entry ([`WorldHost::entry_spawn`]; its own s1.0 the offer),
    /// else a placed object or a delve's NPC of one (module docs); `None` for anything else.
    pub(super) fn giver_at(&self, session: SessionId, subject: i64) -> Option<AdventureSource> {
        let book = &self.registry.content().activities;
        let id = u64::try_from(subject).ok()?;
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        if let Some(spawn) = self.entry_spawn(session, id) {
            let components = spawn_components(spawn);
            let find = |wire| components.iter().find(|view| view.wire() == wire);
            let prefab = spawn_prefab(spawn);
            let offered = find(SOURCE_COMPONENT).and_then(|own| match own.get(1, 0) {
                Some(Val::Str(offered)) if !offered.is_empty() => Some(offered),
                _ => None,
            });
            let source = prefab
                .as_deref()
                .and_then(|prefab| book.source(prefab))
                .cloned();
            return match (source, offered) {
                (Some(source), None) => Some(source),
                (source, Some(offered)) => Some(AdventureSource {
                    offered,
                    ..source.unwrap_or_default()
                }),
                (None, None) => None,
            };
        }
        let entity = EntityId(id);
        let object = instance
            .objects()
            .find(|object| object.entity == Some(entity));
        let path = match object {
            Some(object) => object.path.as_str(),
            None => AdventuresData::builtin().giver_of(delve_npc(instance, entity)?),
        };
        let source = book.source(path)?;
        let offered = placed_offer(source, entity)?.to_owned();
        Some(AdventureSource {
            offered,
            ..source.clone()
        })
    }

    /// Writes `account`'s record `adventurer`.
    fn keep_adventures(
        &self,
        store: &mut Store,
        account: AccountId,
        adventurer: &Adventurer,
    ) -> bool {
        let stored = self.store_extra(store, account, ADVENTURES_KEY, adventurer);
        stored
            .inspect_err(|error| warn!(%error, "a player's adventures were not stored"))
            .is_ok()
    }

    /// `session`'s player's `RequestAdventure (id, giver)` (module docs).
    pub(crate) fn request_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        giver: i64,
    ) {
        let crystal = self.registry.adventure_item(session, giver);
        if crystal.as_deref() == Some(id) {
            return self.accept_crystal(store, session, id, giver);
        }
        let source = self.giver_at(session, giver);
        let offered = source.as_ref().is_some_and(|source| source.offers(id));
        let offered = offered && self.giver_on(session, giver);
        if let Err(refusal) = self.accept_adventure(store, session, id, (giver, offered)) {
            debug!(?refusal, "an adventure request answered by nothing");
        }
    }

    /// Takes `id` for `session`'s player from the giver `source` that `offered` it or not; the
    /// accept told.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] (`Unknown` for the host's own); nothing changed or told then.
    pub(crate) fn accept_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        (source, offered): (i64, bool),
    ) -> Result<(), Refusal> {
        let book = Arc::clone(&self.registry.content().activities);
        let now = self.registry.wall_ms(Instant::now());
        let metric = (book.get(id))
            .and_then(|activity| activity.objective.metric)
            .map_or(0, |metric| self.metric_value(session, metric));
        let Some(member) = self.members.get(&session) else {
            return Err(Refusal::Unknown);
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut adventurer) = member.adventurer.clone() else {
            self.count_refused(&Refused::NoRecord);
            return Err(Refusal::Unknown);
        };
        let Some(activity) = book.get(id) else {
            debug!("an adventure request names no adventure");
            self.count_refused(&Refusal::Unknown);
            return Err(Refusal::Unknown);
        };
        let accepted = adventurer.accept(&book, activity, (source, offered), now, metric);
        let (mut held, was_done) = match accepted {
            Ok(accepted) => accepted,
            Err(refusal) => {
                debug!(?refusal, "an adventure request refused");
                self.count_refused(&refusal);
                return Err(refusal);
            }
        };
        // A club adventure is the club's whose world it was taken in (module club_progress).
        self.club_of_adventure(session, &mut held);
        if let Some(kept) = adventurer.held.last_mut() {
            kept.club = held.club;
        }
        if !self.keep_adventures(store, account, &adventurer) {
            self.count_refused(&Refused::Store);
            return Err(Refusal::Unknown);
        }
        info!(account = %account, adventure = held.id, "an adventure taken");
        let done = was_done.then(|| done_count(&adventurer));
        let definition = definition_of(&book, activity);
        let update = objectives::accepted(own, (&held, definition), adventurer.held.len(), done);
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(adventurer);
        }
        self.deliver_frame(session, vec![update], Delivery::Reliable);
        self.count_act(session, "adventure_taken", 1);
        Ok(())
    }

    /// `session`'s player's YES to its adventure crystal `item`'s offer `id` (module docs): the
    /// adventure accepted, the crystal its giver, then the crystal taken; a refused accept keeps
    /// it.
    fn accept_crystal(&mut self, store: &mut Store, session: SessionId, id: &str, item: i64) {
        let prefab = self.usable_prefab(session, item);
        if let Err(refusal) = self.accept_adventure(store, session, id, (item, true)) {
            return debug!(?refusal, "a crystal's adventure refused");
        }
        match self.registry.use_adventure_item(session, item) {
            Ok(events) => {
                self.route(events, None);
                if let Some(prefab) = prefab {
                    self.consumed_objectives(session, &prefab);
                }
            }
            Err(error) => warn!(session = %session, %error, "an accepted crystal was not taken"),
        }
    }

    /// `session`'s player's `TrackObjective (id)` (FACT, the server branch of `FUN_140726ba0`):
    /// f9 the id held uncompleted and not hidden, else "" (OBSERVED, the reject), told at once; a
    /// track that changes nothing is acknowledged by nothing (OBSERVED: the client tracks its f9
    /// again at each geode hub entry, and nothing answers).
    pub(crate) fn track_objective(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let book = Arc::clone(&self.registry.content().activities);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(adventurer) = member.adventurer.as_mut() else {
            return;
        };
        let hidden = adventurer.hidden(&book, ThreadData::builtin(), id);
        let before = adventurer.tracked.clone();
        adventurer.track(id, hidden);
        if !before.is_empty() && adventurer.tracked == before {
            return;
        }
        let (tracked, record) = (adventurer.tracked.clone(), adventurer.clone());
        self.keep_adventures(store, account, &record);
        self.deliver_frame(
            session,
            vec![objectives::tracked(own, &tracked)],
            Delivery::Reliable,
        );
    }

    /// `session`'s player's `RemoveObjective (id, _)`: it gives up the adventure, f6 op 3.
    pub(crate) fn remove_objective(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut adventurer) = member.adventurer.clone() else {
            return;
        };
        let was_tracked = adventurer.tracked.eq_ignore_ascii_case(id);
        if self.registry.content().activities.thread_of(id).is_some() {
            self.count_refused(&Refused::ThreadStep);
            return;
        }
        let Some(held) = adventurer.abandon(id) else {
            self.count_refused(&Refused::NotHeld);
            return;
        };
        if !self.keep_adventures(store, account, &adventurer) {
            self.count_refused(&Refused::Store);
            return;
        }
        let update = objectives::removed(own, &held.id, adventurer.held.len(), was_tracked);
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(adventurer);
        }
        self.deliver_frame(session, vec![update], Delivery::Reliable);
    }

    /// `session`'s player's `SetHidden (id, hidden)`: its held state's base f1 is `hidden` (FACT, the
    /// authority's branch of `FUN_1407268a0`), told at once as an f6 op 2 of the base's f1
    /// (INFERRED: the official replicates the change in its next own update) and kept with the
    /// record, so its entries and its tracker hold it too.
    pub(crate) fn set_objective_hidden(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
        hidden: bool,
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut adventurer) = member.adventurer.clone() else {
            self.count_refused(&Refused::NoRecord);
            return;
        };
        if !adventurer.set_hidden(id, hidden) {
            self.count_refused(&Refused::NotHeld);
            return;
        }
        if !self.keep_adventures(store, account, &adventurer) {
            self.count_refused(&Refused::Store);
            return;
        }
        let book = Arc::clone(&self.registry.content().activities);
        let held = adventurer.get(id);
        let key = held.map_or(id, |held| held.id.as_str());
        let kind = held.and_then(|held| definition(&book, held));
        let kind = kind.map_or("", |definition| definition.kind);
        let update = objectives::hidden(own, key, kind, hidden, adventurer.held.len());
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(adventurer);
        }
        self.deliver_frame(session, vec![update], Delivery::Reliable);
    }

    /// `session`'s player's client showed a tutorial popup in a step's place, the story's
    /// (`SendTutorialStoryPopupShown`) or Bomber Royale's how-to
    /// (`SendTutorialBomberRoyaleShown`): its `tutorialstory` or `bomberroyale` steps move (FACT,
    /// the authority's shared slots 30 and 29 raise those objectives' events).
    pub(crate) fn tutorial_popup_shown(&mut self, session: SessionId, story: bool) {
        let event = if story {
            Event::TutorialStoryShown
        } else {
            Event::BomberRoyaleShown
        };
        self.adventure_event(session, &event);
    }

    /// Items a claim, a purchase or a craft put in `session`'s player's bag (`wallet`,
    /// `merchants`, `golden_thread`): they move its `itemacquired` objectives as loot does
    /// (OBSERVED: the 3 dragon coins of expertise_fluxion_03's claim counted toward the next step,
    /// expertise_fluxion_04, in the completion's own frame), or wait for the completion whose
    /// claim gave them ([`WorldHost::complete_adventure`]).
    pub(super) fn items_acquired(&mut self, session: SessionId, items: &[(String, u32)]) {
        if let Some(waiting) = self.acquiring.as_mut() {
            waiting.extend(items.iter().cloned());
            return;
        }
        for (item, count) in items {
            self.adventure_gained(session, item, *count, false);
        }
    }

    /// The zones `session`'s player stands in ([`zones`]).
    fn zones_at(&self, session: SessionId) -> Vec<&'static str> {
        let biome = self.registry.biome_of(session).map(|biome| biome.name());
        let world = self.registry.world_of(session);
        zones(world.and_then(|world| self.registry.instance(world)), biome)
    }

    /// The counter `metric` of `session`'s player now; 0 without its counters.
    fn metric_value(&self, session: SessionId, metric: i64) -> i64 {
        let member = self.members.get(&session);
        let tally = member.and_then(|member| member.tally.as_ref());
        let at = usize::try_from(metric).ok();
        tally
            .zip(at)
            .and_then(|(tally, at)| tally.values().get(at).copied())
            .unwrap_or(0)
    }

    /// What `session`'s player did, `event`, moves its held adventures where it stands: each step
    /// told at once (module docs).
    pub(super) fn adventure_event(&mut self, session: SessionId, event: &Event<'_>) {
        self.adventure_moved(session, event);
    }

    /// [`WorldHost::adventure_event`], the ids it moved.
    fn adventure_moved(&mut self, session: SessionId, event: &Event<'_>) -> Vec<String> {
        let zones = self.zones_at(session);
        let book = Arc::clone(&self.registry.content().activities);
        let Some(member) = self.members.get_mut(&session) else {
            return Vec::new();
        };
        let own = member.entity.0;
        let Some(adventurer) = member.adventurer.as_mut() else {
            return Vec::new();
        };
        let moved = adventurer.progress(&book, event, &zones);
        if moved.is_empty() {
            return Vec::new();
        }
        member.adventures_moved = true;
        let frame = steps(&book, own, &moved, adventurer.held.len());
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
        moved.into_iter().map(|(id, _)| id).collect()
    }

    /// The quests `quests` credit (each a player and its delve's controller, [`delve_quests`]):
    /// the controller's tier's quest moves the player's objectives at its zone level, and each it
    /// meets completes at once, in the boss death's frame after its kill's experience (module docs).
    pub(super) fn delve_quests_done(
        &mut self,
        store: &mut Store,
        quests: &[(SessionId, EntityId)],
    ) {
        for &(session, controller) in quests {
            let world = self.registry.world_of(session);
            let Some((name, zone)) = world.and_then(|world| self.delve_quest(world, controller))
            else {
                continue;
            };
            self.quest_done(store, session, Some(&name), zone);
        }
    }

    /// The world quests that ended for players (each its player, name and chest's role,
    /// [`quests_ended`]): each counted by its chest, then as a delve's: its name moves its player's
    /// objectives at its world's zone level and each it meets completes at once (OBSERVED: in the
    /// end's QuestRewardsGranted frame, `quest` steps g1023 c53 and na c6 x44, the 24-hour dungeons
    /// adventure's completions chl1031 c4 fr1752 and c1101b c4 fr1587).
    pub(super) fn world_quests_done(&mut self, store: &mut Store, ended: &[QuestEnded]) {
        for (session, name, chest) in ended {
            self.count_quest(*session, *chest);
            let world = self.registry.world_of(*session);
            let world = world.and_then(|world| self.registry.instance(world));
            let zone = world.and_then(|world| world.world().tier);
            self.quest_done(store, *session, name.as_deref(), zone.map_or(0, i64::from));
        }
    }

    /// The quest `name` at the zone level `zone` ended for `session`'s player: its objectives
    /// moved, and each it meets completed at once.
    fn quest_done(&mut self, store: &mut Store, session: SessionId, name: Option<&str>, zone: i64) {
        let quest = Event::Quest { name, zone };
        let moved = self.adventure_moved(session, &quest);
        if moved.is_empty() {
            return;
        }
        let book = Arc::clone(&self.registry.content().activities);
        let metrics: Vec<i64> = (self.members.get(&session))
            .and_then(|member| Some(member.tally.as_ref()?.values().to_vec()))
            .unwrap_or_default();
        let metric = |at: i64| {
            let at = usize::try_from(at).ok();
            at.and_then(|at| metrics.get(at).copied()).unwrap_or(0)
        };
        let member = self.members.get(&session);
        let due = (member.and_then(|member| member.adventurer.as_ref()))
            .map(|adventurer| adventurer.due(&book, metric))
            .unwrap_or_default();
        for id in due.iter().filter(|id| moved.contains(id)) {
            self.complete_adventure(store, session, id);
        }
    }

    /// The quest the delve controller `controller` of `world` runs, with its tier's zone level: its
    /// tier's lair entry, `delve_boss_<boss>` (its 0xC0 f21; FACT the names welcome_back_delve
    /// takes).
    fn delve_quest(&mut self, world: WorldId, controller: EntityId) -> Option<(String, i64)> {
        let instance = self.registry.instance(world)?;
        let n = instance.delve_device(controller)?.0.tier;
        let plan = self.registry.delve_mut(world)?.plans_mut().made(n)?;
        Some((plan.lair_entry(), i64::from(plan.level)))
    }

    /// The 0x336 of the delve mob `view`'s spawn when its prefab gives adventures (the
    /// cannot-advance NPC): its offer drawn as a placed giver's ([`placed_offer`]), framed as an
    /// update's component for its overrides (module docs); `None` for any other.
    pub(super) fn delve_giver_offer(&self, view: &MobView) -> Option<Vec<u8>> {
        let book = &self.registry.content().activities;
        let giver = AdventuresData::builtin().giver_of(&view.kind);
        let source = book.source(giver).filter(|_| view.delve.is_some())?;
        let offer = placed_offer(source, view.entity)?;
        Some(objectives::offer_component(offer))
    }

    /// The items `session`'s player gained, as adventures see them: `prefab` with its tags, loot
    /// when `looted`.
    pub(super) fn adventure_gained(
        &mut self,
        session: SessionId,
        prefab: &str,
        count: u32,
        looted: bool,
    ) {
        let content = Arc::clone(self.registry.content());
        let tags = content
            .items
            .get(prefab)
            .map(|item| item.tags.clone())
            .unwrap_or_default();
        let event = Event::Gained {
            prefab,
            count: i64::from(count),
            tags: &tags,
            looted,
        };
        self.adventure_event(session, &event);
    }

    /// What the Geode caves and the hub's stations told since the last call, each event moving
    /// its player's objectives and counters ([`WorldHost::cave_event`]); a cave that ended is
    /// forgotten.
    fn follow_caves(&mut self) {
        let mut told = Vec::new();
        let mut read = BTreeMap::new();
        for instance in self.registry.instances() {
            let Some(cave) = instance.geode() else {
                continue;
            };
            let events = cave.events();
            let from = self.caves_read.0.get(&instance.id()).copied();
            let from = from.filter(|&at| at <= events.len()).unwrap_or(0);
            told.extend_from_slice(&events[from..]);
            read.insert(instance.id(), events.len());
        }
        self.caves_read.0 = read;
        told.extend(self.upgrades.take_events());
        for (session, event) in told {
            self.cave_event(session, &event);
        }
    }

    /// `session`'s player's Geode event `event` (module docs): its counters
    /// ([`WorldHost::count_cave`]); a cave's entry a `requestWorld` of its place, a critter it
    /// cared for dying a kill of the critter's prefab and tags (a tend's and a treasure's; a
    /// subdue tells none), a tool's use an interaction with the tool, an upgrade the nodes its item
    /// holds (data/adventures.yaml `caves`).
    fn cave_event(&mut self, session: SessionId, event: &CaveEvent) {
        self.count_cave(session, event);
        let names = &AdventuresData::builtin().caves;
        match event {
            CaveEvent::Entered { letter, .. } => {
                let place = names.places.get(letter).map(String::as_str);
                let kind = names.world.as_str();
                self.adventure_event(
                    session,
                    &Event::Entered {
                        kind,
                        zone: 0,
                        place,
                    },
                );
            }
            CaveEvent::CritterDied { species, by, .. } => {
                let content = Arc::clone(self.registry.content());
                let prefab = names.critter(species);
                let tags = (content.prefabs.get(&prefab)).map_or(&[][..], |of| &of.tags[..]);
                self.adventure_event(
                    *by,
                    &Event::Killed {
                        prefab: &prefab,
                        tags,
                    },
                );
            }
            CaveEvent::ToolUsed { prefab } => {
                let prefab = prefab_key(prefab);
                self.adventure_event(session, &Event::Interacted { prefab: &prefab });
            }
            CaveEvent::ModuleUpgraded { module: item, .. }
            | CaveEvent::CompanionTrained { key: item, .. } => {
                let nodes = self.held_nodes(session, item);
                self.adventure_event(session, &Event::UpgradePath { nodes: &nodes });
            }
            _ => {}
        }
    }

    /// The upgrade nodes `session`'s player's items of `prefab` hold in the Geode stations' bags.
    fn held_nodes(&self, session: SessionId, prefab: &str) -> Vec<String> {
        let Some(inventory) = self.registry.inventory(session) else {
            return Vec::new();
        };
        let items = inventory.items().filter(|(kind, _, slot)| {
            stations::CONTAINERS.contains(kind) && slot.item.prefab.eq_ignore_ascii_case(prefab)
        });
        let nodes = items.flat_map(|(_, _, slot)| slot.item.data.upgrades().iter().cloned());
        nodes.collect()
    }

    /// The store thread's timer: each member's new day (f11 told), its adventures whose time
    /// ended (gone, told), and each one met, completed (module docs).
    pub(super) fn follow_adventures(&mut self, store: &mut Store) {
        self.follow_caves();
        self.follow_event_adventures(store);
        let now = self.registry.wall_ms(Instant::now());
        let book = Arc::clone(&self.registry.content().activities);
        let sessions: Vec<SessionId> = (self.members.iter())
            // Only a record with an adventure held or a day ended has anything to do.
            .filter(|(_, member)| {
                (member.adventurer.as_ref())
                    .is_some_and(|a| a.day_ends <= now || a.held.iter().any(|held| !held.done))
            })
            .map(|(session, _)| *session)
            .collect();
        for session in sessions {
            let metrics: Vec<i64> = (self.members.get(&session))
                .and_then(|member| Some(member.tally.as_ref()?.values().to_vec()))
                .unwrap_or_default();
            let Some(member) = self.members.get_mut(&session) else {
                continue;
            };
            let (account, own) = (member.account, member.entity.0);
            let Some(adventurer) = member.adventurer.as_mut() else {
                continue;
            };
            let mut frame = Vec::new();
            if adventurer.roll_day(now) {
                frame.push(objectives::day_counts(own, &adventurer.today));
            }
            let tracked = adventurer.tracked.clone();
            let ended = adventurer.expire(now);
            for held in &ended {
                let was = tracked.eq_ignore_ascii_case(&held.id);
                frame.push(objectives::removed(
                    own,
                    &held.id,
                    adventurer.held.len(),
                    was,
                ));
            }
            let metric = |at: i64| {
                let at = usize::try_from(at).ok();
                at.and_then(|at| metrics.get(at).copied()).unwrap_or(0)
            };
            let mut due = adventurer.due(&book, metric);
            for id in adventurer.due_at_once(ThreadData::builtin()) {
                if !due.contains(&id) {
                    due.push(id);
                }
            }
            let record = (!ended.is_empty()).then(|| adventurer.clone());
            if !frame.is_empty() {
                self.deliver_frame(session, frame, Delivery::Reliable);
            }
            if let Some(record) = record {
                self.keep_adventures(store, account, &record);
            }
            for id in due {
                self.complete_adventure(store, session, &id);
            }
        }
        let due: Vec<SessionId> = (self.members.iter())
            .filter(|(_, member)| {
                (member.adventurer.as_ref()).is_some_and(|a| a.crystal_day != a.day_ends)
            })
            .map(|(session, _)| *session)
            .collect();
        for session in due {
            self.login_crystal(store, session, now, true);
        }
    }

    /// Holds `session`'s player's 24-hour adventure of the day at `now` and pays its crystal's
    /// claim (module docs), when `told` in one frame: 0x23A f6 op 1 (f8 op 3 for one done
    /// before), then the claim's goods and receipt; else its entry, still to come, shows them. A
    /// day whose adventure or claim the install lacks holds none, as none does with the calendar
    /// off.
    pub(super) fn login_crystal(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: i64,
        told: bool,
    ) {
        let book = Arc::clone(&self.registry.content().activities);
        let member = self.members.get(&session);
        let Some(day_ends) = (member.and_then(|member| member.adventurer.as_ref()))
            .map(|adventurer| adventurer.day_ends)
        else {
            return;
        };
        let content = Arc::clone(self.registry.content());
        let row = AdventuresData::builtin().login_crystal_of(day_ends - DAY_MS);
        let row = row.filter(|row| content.claims.get(&row.claim).is_some());
        let row = row.filter(|_| self.calendar.is_on());
        let activity = row.and_then(|row| book.get(&row.adventure));
        let metric = (activity.and_then(|activity| activity.objective.metric))
            .map_or(0, |metric| self.metric_value(session, metric));
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(adventurer) = member.adventurer.as_mut() else {
            return;
        };
        let (Some(row), Some(activity)) = (row, activity) else {
            adventurer.crystal_day = adventurer.day_ends;
            return;
        };
        let mut record = adventurer.clone();
        let Some((held, was_done)) = record.login_crystal(activity, now, metric) else {
            return;
        };
        adventurer.crystal_day = record.crystal_day;
        if !self.keep_adventures(store, account, &record) {
            return;
        }
        let done = was_done.then(|| done_count(&record));
        let definition = definition_of(&book, activity);
        let held_count = record.held.len();
        let mut frame = vec![objectives::accepted(
            own,
            (&held, definition),
            held_count,
            done,
        )];
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(record);
        }
        let keys = std::slice::from_ref(&row.claim);
        match self.give_claim(store, account, keys, Claiming::Items, &[]) {
            Ok(gave) => {
                frame.extend(gave.update);
                frame.extend(gave.added.map(|delta| delta_update(own, &delta)));
            }
            Err(error) => warn!(?error, "the day's crystal was not given"),
        }
        info!(account = %account, adventure = held.id, "the day's 24-hour adventure held");
        if told {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The gates of the yearly events the calendar has on (module docs).
    fn event_gates(&self) -> BTreeSet<String> {
        AdventuresData::builtin().gates_of(&self.today.events)
    }

    /// Whether the giver `subject` names in `session`'s player's world may offer: any giver but a
    /// yearly event's daily one off its event (module docs).
    fn giver_on(&self, session: SessionId, subject: i64) -> bool {
        let prefab = self.subject_prefab(session, subject);
        let event = prefab.and_then(|of| {
            AdventuresData::builtin()
                .event_of_giver(&of)
                .map(str::to_owned)
        });
        event.is_none_or(|event| self.today.events.contains(&event))
    }

    /// The yearly events' daily adventures as the calendar has them on (module docs): when those
    /// events change, every player's gates, each change told at once, and the hub's givers, once
    /// the hub here stands. Nothing before the calendar's day is worked out.
    pub(super) fn follow_event_adventures(&mut self, store: &mut Store) {
        let now = self.registry.wall_ms(Instant::now());
        if self.today.until <= now {
            return;
        }
        let data = AdventuresData::builtin();
        let on: Vec<String> = (self.today.events.iter())
            .filter(|key| data.events.contains_key(key.as_str()))
            .cloned()
            .collect();
        if self.events_shown.gates.as_ref() != Some(&on) {
            let gates = data.gates_of(&on);
            let sessions: Vec<SessionId> = self.members.keys().copied().collect();
            for session in sessions {
                self.show_gates(store, session, &gates, now);
            }
            self.events_shown.gates = Some(on.clone());
        }
        if self.events_shown.givers.as_ref() == Some(&on) {
            return;
        }
        let hub = self.registry.hub();
        let Some(hub) = hub.filter(|&hub| self.registry.instance(hub).is_some()) else {
            return;
        };
        let is_giver = |path: &str| data.event_of_giver(path).is_some();
        let mut events = self.registry.take_objects(store, hub, is_giver);
        let givers = (on.iter())
            .filter_map(|key| data.events.get(key))
            .flat_map(|row| &row.givers);
        for giver in givers {
            let spawned = |spawn| {
                spawn_prefab(spawn).is_some_and(|of| {
                    of.trim_start_matches("prefabs/")
                        .eq_ignore_ascii_case(&giver.prefab)
                })
            };
            if self.entry.spawn_burst().any(spawned) {
                continue;
            }
            let spec = ObjectSpec {
                path: giver.prefab.clone(),
                cell: self.on_ground(hub, giver.at),
                rotation: 0,
            };
            events.extend(self.registry.stand_object(store, hub, &spec));
        }
        self.route(events, None);
        info!(events = ?on, "the hub stands the yearly events' daily givers");
        self.events_shown.givers = Some(on);
    }

    /// `session`'s player's completions hold the event gates `gates` from `now`, a change told
    /// and written at once.
    fn show_gates(
        &mut self,
        store: &mut Store,
        session: SessionId,
        gates: &BTreeSet<String>,
        now: i64,
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(adventurer) = member.adventurer.as_mut() else {
            return;
        };
        let (put, gone) = adventurer.set_gates(gates, now);
        if put.is_empty() && gone.is_empty() {
            return;
        }
        let record = adventurer.clone();
        let change = objectives::Changed {
            held_count: record.held.len(),
            held_out: Vec::new(),
            held_in: Vec::new(),
            done_count: done_count(&record),
            done_out: gone.iter().map(String::as_str).collect(),
            done_in: put.iter().map(|gate| (gate.as_str(), now)).collect(),
            tracked: None,
        };
        let update = objectives::changed(own, &change);
        self.keep_adventures(store, account, &record);
        self.deliver_frame(session, vec![update], Delivery::Reliable);
    }

    /// Completes `session`'s player's held adventure `id` now (module docs): the record its pay's
    /// mark, or written alone past the cap; told in one frame. Whether it completed.
    pub(crate) fn complete_adventure(
        &mut self,
        store: &mut Store,
        session: SessionId,
        id: &str,
    ) -> bool {
        let content = Arc::clone(self.registry.content());
        let book = &content.activities;
        let now = self.registry.wall_ms(Instant::now());
        let boost = self.registry.stats(session).map_or(0.0, |sheet| {
            let at = libretrv_world::stats::NAMES
                .iter()
                .position(|name| *name == "AdventurineGainBoost");
            at.map_or(0.0, |at| sheet.value(at))
        });
        let standing = self.standing(session);
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut adventurer) = member.adventurer.clone() else {
            return false;
        };
        let tracked_before = adventurer.tracked.clone();
        let Some(done) = adventurer.complete(book, id, now) else {
            return false;
        };
        let threads = ThreadData::builtin();
        let next = adventurer.advance(book, threads, &done.id, now, &|o| standing.of(o));
        let kind = book.get(&done.id).map_or("", |a| a.objective.kind.as_str());
        let record = serde_json::to_value(&adventurer).unwrap_or_default();
        let marks = [(ADVENTURES_KEY, &record)];
        let data = AdventuresData::builtin();
        let roll = splitmix64(account.0.unsigned_abs() ^ now.unsigned_abs());
        // A pick gives nothing in the world types its effects never run in (the club piñata's).
        let world = self.registry.world_type_of(session).unwrap_or_default();
        let mut extra = Vec::new();
        let mut pinatas = Vec::new();
        let mut acquired = Vec::new();
        let adjust = |item: &str, count: u32| {
            if item.eq_ignore_ascii_case(&data.adventurine) {
                return data.boosted(count, boost);
            }
            match data.bonus_of(item, roll) {
                Some(_) => 0,
                None => count,
            }
        };
        let gave = if done.paid && content.claims.get(&done.claim).is_some() {
            let items = content
                .claims
                .get(&done.claim)
                .map(|claim| claim.items.clone());
            for (item, _) in items.unwrap_or_default() {
                let Some(Some(pick)) = data.bonus_of(&item, roll) else {
                    continue;
                };
                if !pick.gives_in(world) {
                    continue;
                }
                // A pick of an item the content lacks gives nothing, so the claim still pays.
                let known = |gives: &&String| content.items.get(gives).is_some();
                if let Some(gives) = pick.gives.as_ref().filter(known) {
                    extra.push((gives.clone(), pick.count()));
                }
                pinatas.extend(pick.spawns.clone());
            }
            let keys = [done.claim.clone()];
            let reward = super::claims::Reward {
                keys: &keys,
                claiming: Claiming::Items,
                text: None,
                adjust: Some(&adjust),
                extra: &extra,
                adhoc: &[],
            };
            // What the claim puts in the bag waits, to move the record held here.
            self.acquiring = Some(Vec::new());
            let given = self.give_claim_with(store, account, reward, &marks);
            acquired = self.acquiring.take().unwrap_or_default();
            match given {
                Ok(gave) => Some(gave),
                Err(error) => {
                    warn!(
                        ?error,
                        adventure = done.id,
                        "an adventure's claim was not given; it stays met"
                    );
                    return false;
                }
            }
        } else {
            if !self.keep_adventures(store, account, &adventurer) {
                return false;
            }
            None
        };
        info!(account = %account, adventure = done.id, paid = done.paid, "an adventure completed");
        // A pick's piñata, born at the player once the claim is given (the club adventures').
        if gave.is_some() {
            for pinata in pinatas {
                let born = self.registry.give_pinata(session, &pinata, Instant::now());
                self.route(born, None);
            }
        }
        self.club_adventure_done(session, &done);
        self.step_experience(store, session, &done.id);
        self.objective_titles(store, account, &done.id);
        // The claim's items count toward what is held after it, the next step among them, whose
        // state then carries them (OBSERVED, module docs of `items_acquired`).
        let zones = self.zones_at(session);
        let mut moved = Vec::new();
        for (item, count) in &acquired {
            let tags = content.items.get(item).map_or(&[][..], |def| &def.tags[..]);
            let gained = Event::Gained {
                prefab: item,
                count: i64::from(*count),
                tags,
                looted: false,
            };
            for (id, progress) in adventurer.progress(book, &gained, &zones) {
                match moved
                    .iter_mut()
                    .find(|(of, _): &&mut (String, i64)| *of == id)
                {
                    Some(step) => step.1 = progress,
                    None => moved.push((id, progress)),
                }
            }
        }
        let next = next.and_then(|held| adventurer.get(&held.id).cloned());
        moved.retain(|(id, _)| {
            next.as_ref()
                .is_none_or(|held| !held.id.eq_ignore_ascii_case(id))
        });
        // The tracked one after it, when it changed: the next step tracked with it, or none for
        // a tracked one that nothing replaces, in the same delta (OBSERVED, module docs).
        let tracked = (adventurer.tracked != tracked_before).then_some(adventurer.tracked.as_str());
        let next = next
            .as_ref()
            .and_then(|held| Some((held, definition(book, held)?)));
        let goal = book.get(&done.id).map_or(1, |a| a.objective.count.max(1));
        let delta = objectives::completed_delta(&objectives::Completed {
            id: &done.id,
            kind,
            goal,
            ms: now,
            held_count: adventurer.held.len(),
            done_count: done_count(&adventurer),
            counted: done
                .counted
                .then_some((&adventurer.today[..], done.category)),
            next,
            tracked,
        });
        let mut frame = vec![objectives::completed_event(own, &done.id)];
        let mut run = UpdateBuilder::new();
        run.push_raw(objectives::OBJECTIVES_COMPONENT, delta);
        let mut doubled = Vec::new();
        if let Some(gave) = gave {
            frame.extend(gave.update);
            if let Some(added) = &gave.added {
                run.push_delta(added);
            }
            doubled.extend(gave.doubled);
        }
        frame.push(entity_update(own, &[run.bytes()]));
        frame.extend(steps(book, own, &moved, adventurer.held.len()));
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(adventurer);
            member.adventures_moved = !acquired.is_empty();
        }
        self.deliver_doubled(session, frame, doubled);
        self.count_adventure(session, done.category);
        let event = Event::Completed {
            id: &done.id,
            category: done.category,
        };
        self.adventure_event(session, &event);
        true
    }

    /// Writes a leaving player's record `adventurer` of `account` when play `moved` it since it
    /// was last written.
    pub(super) fn keep_adventures_at_leave(
        &self,
        store: &mut Store,
        account: AccountId,
        adventurer: Option<&Adventurer>,
        moved: bool,
    ) {
        if let Some(adventurer) = adventurer.filter(|_| moved) {
            self.keep_adventures(store, account, adventurer);
        }
    }

    /// An admin's look at `account`'s adventures, labelled `label`: its player's live record when
    /// it is in a world, else the store's.
    pub(crate) fn adventures_report(
        &self,
        store: &mut Store,
        account: AccountId,
        label: libretrv_admin::results::AccountLabel,
    ) -> libretrv_admin::results::AdventuresReport {
        let book = Arc::clone(&self.registry.content().activities);
        let live = self.session_of_account(account);
        let live = live.and_then(|session| self.members.get(&session)?.adventurer.clone());
        let adventurer = match &live {
            Some(adventurer) => adventurer.clone(),
            None => self
                .read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
                .unwrap_or_default(),
        };
        let held = adventurer.held.iter().map(|held| {
            let objective = book.get(&held.id).map(|activity| &activity.objective);
            libretrv_admin::results::AdventureHeld {
                id: held.id.clone(),
                category: held.category,
                kind: objective.map_or_else(String::new, |o| o.kind.clone()),
                progress: held.progress,
                count: objective.map_or(0, |o| o.count),
                ends: held.ends,
                done: held.done,
            }
        });
        libretrv_admin::results::AdventuresReport {
            account: label,
            live: live.is_some(),
            held: held.collect(),
            completed: adventurer.completed.clone().into_iter().collect(),
            tracked: adventurer.tracked.clone(),
            today: adventurer.today.clone(),
        }
    }

    /// The session of `account`'s player in a world.
    fn in_world(&self, account: AccountId) -> Result<SessionId, AdventureAdminRefusal> {
        (self.session_of_account(account))
            .filter(|session| self.registry.world_of(*session).is_some())
            .ok_or(AdventureAdminRefusal::NotInWorld)
    }

    /// An admin's `adventures.grant` of `id` to `account`'s player in a world, as its giver would,
    /// the giver's offer aside (audited).
    ///
    /// # Errors
    ///
    /// [`AdventureAdminRefusal`]; nothing changed then.
    pub(crate) fn grant_adventure(
        &mut self,
        store: &mut Store,
        actor: libretrv_store::Actor,
        account: AccountId,
        id: &str,
    ) -> Result<(), AdventureAdminRefusal> {
        let session = self.in_world(account)?;
        if self.registry.content().activities.get(id).is_none() {
            return Err(AdventureAdminRefusal::Unknown);
        }
        self.accept_adventure(store, session, id, (0, true))
            .map_err(|refusal| AdventureAdminRefusal::Refused(format!("{refusal:?}")))?;
        super::progress::audit_progress(store, actor, "adventures.grant", account, id);
        Ok(())
    }

    /// An admin's `adventures.complete` of `account`'s player's held `id`, paid as play would
    /// (audited).
    ///
    /// # Errors
    ///
    /// [`AdventureAdminRefusal`]; nothing changed then.
    pub(crate) fn finish_adventure(
        &mut self,
        store: &mut Store,
        actor: libretrv_store::Actor,
        account: AccountId,
        id: &str,
    ) -> Result<(), AdventureAdminRefusal> {
        let session = self.in_world(account)?;
        let member = self.members.get(&session);
        let held = member.and_then(|member| member.adventurer.as_ref()?.get(id).cloned());
        if held.is_none_or(|held| held.done) {
            return Err(AdventureAdminRefusal::NotHeld);
        }
        if !self.complete_adventure(store, session, id) {
            return Err(AdventureAdminRefusal::Store);
        }
        super::progress::audit_progress(store, actor, "adventures.complete", account, id);
        Ok(())
    }
}
