//! The adventures in the worlds: each player's [`Adventurer`] (`libretrv_world::adventures`), kept
//! in its profile's `extra` ([`ADVENTURES_KEY`]) and cached on its member from the join, its own
//! 0x23A at the entry and in deltas (`protocol::objectives`), and the givers.
//!
//! A giver is any NPC whose prefab holds an `AdventureSourceComponent` (0x336), the install's
//! ([`libretrv_content::tables::Activities::sources`]): a hub entry's spawn (its own 0x336 s1.0
//! the adventure on offer, OBSERVED filled on the hub's 12 givers) or a placed object of the world
//! (an outpost's), whose spawn carries the offer drawn from its prefab's pool ([`placed_offer`]):
//! the client prompts only for a giver whose s1.0 names one (FACT `FUN_1405f5da0`). Its
//! `BeginOrQueueInteraction` stays unanswered: the client
//! opens the dialog itself from the 0x336 and asks with `RequestAdventure (id, giver)` (OBSERVED,
//! c1: no answer to the begin, the request 1.1 s later; FACT `FUN_1403c19b0`).
//!
//! The requests and their answers, each one own update (OBSERVED forms, module docs of
//! `protocol::objectives`): an accept answers f6 op 1 (and f8 op 3 for one done before), a
//! `TrackObjective` f9, a `RemoveObjective` f6 op 3; a refusal answers nothing, as the client
//! refuses the same cases itself first (FACT `FUN_140723630`). Play moves the held adventures
//! ([`WorldHost::adventure_event`]): a kill, a quest chest, items that reach the bag, a catch; each
//! step is told at once (f6 op 2). At each tick ([`WorldHost::follow_adventures`]) a player's new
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

use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{Activities, Activity, AdventureSource};
use libretrv_entity::{UpdateBuilder, Val};
use libretrv_store::{AccountId, Store};
use libretrv_world::adventures::{Adventurer, AdventuresData, Event, Held, Refusal};
use libretrv_world::golden_thread::ThreadData;
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, info, warn};

use super::golden_thread::{done_count, fixed_done};
use super::{Delivery, WorldHost};
use crate::protocol::entity_update;
use crate::protocol::objectives::{self, SOURCE_COMPONENT};
use crate::world::content::{Claiming, spawn_components, spawn_prefab, splitmix64};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's adventures.
pub(crate) const ADVENTURES_KEY: &str = "adventures";

/// The adventure the placed giver `entity` of `source` offers ([`AdventureSource::drawn`]),
/// drawn from its entity id: one offer for the giver's life, the same to every player and in its
/// spawn ([`protocol::objectives::offer_component`]) as at its `RequestAdventure`. Ours: the
/// official offer turns every s1.2 seconds (54,000 on the outposts, FACT), longer than a world
/// lives.
pub(super) fn placed_offer(source: &AdventureSource, entity: EntityId) -> Option<&str> {
    source.drawn(splitmix64(entity.0))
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
        let book = Arc::clone(&self.registry.content().activities);
        let untracked = adventurer.untrack_hidden(&book, ThreadData::builtin());
        if given || untracked {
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
    /// else a placed object of one (module docs); `None` for anything else.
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
            .find(|object| object.entity == Some(entity))?;
        let source = book.source(&object.path)?;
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
    /// f9 the id held active, else "", told at once.
    pub(crate) fn track_objective(&mut self, store: &mut Store, session: SessionId, id: &str) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(adventurer) = member.adventurer.as_mut() else {
            return;
        };
        adventurer.track(id);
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
        let biome = self.registry.biome_of(session).map(|biome| biome.name());
        let book = Arc::clone(&self.registry.content().activities);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let own = member.entity.0;
        let Some(adventurer) = member.adventurer.as_mut() else {
            return;
        };
        let zones: Vec<&str> = biome.into_iter().collect();
        let moved = adventurer.progress(&book, event, &zones);
        if moved.is_empty() {
            return;
        }
        member.adventures_moved = true;
        let count = adventurer.held.len();
        let kind = |id: &str| book.get(id).map_or("", |a| a.objective.kind.as_str());
        // A one-shot met (an interaction, a window, a world) is told by its completion alone, at
        // the next tick (OBSERVED: no step before a golden-thread step's completion); a type
        // without a progress field is counted by the client itself, or not at all.
        let one_shot = |id: &str| book.get(id).is_some_and(|a| a.objective.count <= 1);
        let frame: Vec<RawMessage> = moved
            .iter()
            .filter(|(id, progress)| !(one_shot(id) && *progress >= 1))
            .filter_map(|(id, progress)| {
                let at = objectives::progress_field(kind(id))?;
                Some(objectives::stepped(own, id, at, *progress, count))
            })
            .collect();
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The items `session`'s player gained, as adventures see them: `prefab` with its tags.
    pub(super) fn adventure_gained(&mut self, session: SessionId, prefab: &str, count: u32) {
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
        };
        self.adventure_event(session, &event);
    }

    /// The store thread's timer: each member's new day (f11 told), its adventures whose time
    /// ended (gone, told), and each one met, completed (module docs).
    pub(super) fn follow_adventures(&mut self, store: &mut Store) {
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
        let mut extra = Vec::new();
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
                if let Some(Some(gives)) = data.bonus_of(&item, roll) {
                    extra.push((gives.to_owned(), 1));
                }
            }
            let keys = [done.claim.clone()];
            let reward = super::claims::Reward {
                keys: &keys,
                claiming: Claiming::Items,
                text: None,
                adjust: Some(&adjust),
                extra: &extra,
            };
            match self.give_claim_with(store, account, reward, &marks) {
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
        self.club_adventure_done(session, &done);
        self.step_experience(store, session, &done.id);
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
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(adventurer);
            member.adventures_moved = false;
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
