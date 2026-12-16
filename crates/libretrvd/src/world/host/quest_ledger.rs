//! One owner of a player's quest record, its [`QuestLedger`]: the live [`Adventurer`] of a session
//! (its adventures, its threads' steps, its completions), which nothing changes but through it.
//!
//! - **Events.** What the player does reaches the record through [`WorldHost::adventure_event`]
//!   alone. Outside a change it moves the held objectives at once, each step told (f6 op 2). While
//!   a change runs, an event is kept ([`Raised`]) and applied after the change's own work, so that
//!   nothing a change raises (a claim's items, a step's experience and its level-up, an unlock, a
//!   title, a club's credit, a completion) is lost to it or applied to a record it then replaces.
//! - **Changes.** An accept, a track, a give-up, a hide, a completion, a thread's step, an admin's
//!   change, a day's roll and an end each run as one change ([`WorldHost::quest_change`]): its own
//!   work on the record in place, then what it raised applied and every objective then met
//!   completed, to a fixpoint (a cascade of gates and next steps ends in the same call), then the
//!   record written. A completion is its own part of the change: its frame is
//!   `OnCompletedObjective`, the claim's goods, then one own update of 0x23A and the claim's
//!   receipt (OBSERVED order).
//! - **Telling.** What the client is told is the difference between the record as it was last told
//!   and as it is ([`told`]), written with `protocol::objectives`' forms: told and stored cannot
//!   differ.
//! - **Holding.** Every hold (an accept, a thread's next step, a join's thread, a cycle) starts its
//!   objective by one rule (`libretrv_world::adventures`): a metric from its counter now, a reached
//!   kind or a collection unlock from the player's standing now ([`super::golden_thread`]'s
//!   `Standing`).
//! - **Payment.** A completion's claim is paid with the record's mark in one commit; a claim the
//!   store or the catalog refuses waits in the Claims window as a full bag's does, and one even the
//!   window cannot take rides with the record (`owed`) until a write can put it there. A payment
//!   never holds a step (ours).
//! - **Writing.** A change writes the record at its end; play's steps wait at most [`CHECKPOINT`]
//!   (ours); a leave writes what is left, and a leave that cannot write hands the record over with
//!   the account's seat (`unsaved`).
//! - **Joining.** The stored record is read; one that does not read is kept aside under another
//!   key, logged, and the player starts from what still reads of it. Each thread trvd runs is then
//!   repaired: either its last step is completed or exactly one step the book defines is held.
//! - **Refusals.** Every `RequestAdventure` ends in an accept or a line the player sees: the
//!   client's own text where one fits, else a short one of ours (data/adventures.yaml
//!   `refusals`), counted for the telemetry.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_content::tables::Activities;
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, ClaimRow, Store};
use libretrv_world::SessionId;
use libretrv_world::adventures::{
    Adventurer, AdventuresData, Completion, Event, Held, Raised, Refusal, goal,
};
use libretrv_world::golden_thread::ThreadData;
use serde::Deserialize;
use tracing::{info, warn};

use super::adventures::{ADVENTURES_KEY, Refused, definition, definition_of, steps};
use super::claims::Gave;
use super::golden_thread::done_count;
use super::{Delivery, WorldHost};
use crate::protocol::objectives::{self, OBJECTIVES_COMPONENT};
use crate::protocol::{self, delta_update, entity_update};
use crate::world::content::{Claiming, splitmix64};

/// How long play's steps wait in memory before their record is written (ours): a crash loses at
/// most this much of a step's progress.
pub(super) const CHECKPOINT: Duration = Duration::from_secs(30);

/// The most completions one change runs (ours): a cascade longer than any thread is a loop, whose
/// rest waits for the tick.
const SETTLE_MOST: usize = 256;

/// A player's quest record and its owner's bookkeeping (module docs).
#[derive(Debug, Default)]
pub(crate) struct QuestLedger {
    /// The record.
    record: Adventurer,
    /// Since when it holds a change not written; `None` once written.
    dirty: Option<Instant>,
    /// The record as its client was last told it, while a change runs; `None` between changes.
    told: Option<Adventurer>,
    /// Whether the running change tells its client (not at a join, whose entry shows the record).
    telling: bool,
    /// The events raised while a change runs, with the zones its player stood in then.
    raised: Vec<(Raised, Vec<&'static str>)>,
}

impl QuestLedger {
    /// The ledger of `record`, written.
    fn new(record: Adventurer) -> Self {
        Self {
            record,
            ..Self::default()
        }
    }

    /// The record.
    pub(crate) fn record(&self) -> &Adventurer {
        &self.record
    }

    /// The record to set up a test's state, its change written with the next.
    #[cfg(test)]
    pub(crate) fn record_mut(&mut self) -> &mut Adventurer {
        self.dirty.get_or_insert_with(Instant::now);
        &mut self.record
    }

    /// Whether a change runs.
    fn running(&self) -> bool {
        self.told.is_some()
    }
}

/// What a record's change tells its client ([`told`]).
#[derive(Default)]
struct Told {
    /// A completion's own 0x23A delta, for its frame's own update.
    completion: Option<Vec<u8>>,
    /// The other own updates, in order.
    rest: Vec<RawMessage>,
}

/// `held` with its definition in `book`, as a state put in is told.
fn state<'a>(
    book: &'a Activities,
    held: &'a Held,
) -> Option<(&'a Held, objectives::Definition<'a>)> {
    Some((held, definition(book, held)?))
}

/// The ids of `record`'s held states by their folded id.
fn by_id(record: &Adventurer) -> BTreeMap<String, &Held> {
    let held = record.held.iter();
    held.map(|held| (held.id.to_ascii_lowercase(), held))
        .collect()
}

/// What the own entity `own`'s client is told of its record going from `before` to `after`
/// (module docs), `done` the completion this part of a change made, told in its own delta
/// (`objectives::completed_delta`, with the next step held with it, the tracked one and its
/// category's count). The rest, in order: f11 whole when a count moved otherwise, the states and
/// completions taken out and put in (`objectives::changed`: an accept, a give-up, an end, a
/// thread's change, a gate), any other completion, each step's progress (`steps`), each hidden
/// flag. Every map's count is the count after its update.
fn told(
    book: &Activities,
    own: u64,
    (before, after): (&Adventurer, &Adventurer),
    done: Option<&Completion>,
) -> Told {
    let threads = ThreadData::builtin();
    let was = by_id(before);
    let old = |held: &Held| was.get(&held.id.to_ascii_lowercase()).copied();
    // A state put in: one not held before, or held anew (a new start, or active again).
    let fresh = |held: &Held| {
        old(held).is_none_or(|old| old.started != held.started || (old.done && !held.done))
    };
    let now = by_id(after);
    let held_out: Vec<&str> = (before.held.iter())
        .filter(|held| !now.contains_key(&held.id.to_ascii_lowercase()))
        .map(|held| held.id.as_str())
        .collect();
    let mut held_in: Vec<&Held> = after.held.iter().filter(|held| fresh(held)).collect();
    let mut completed: Vec<&Held> = (after.held.iter())
        .filter(|held| held.done && !fresh(held) && old(held).is_some_and(|old| !old.done))
        .collect();
    let moved: Vec<(String, i64)> = (after.held.iter())
        .filter(|held| !held.done && !fresh(held))
        .filter(|held| {
            old(held).is_some_and(|old| old.progress != held.progress || old.parts != held.parts)
        })
        .map(|held| (held.id.clone(), held.progress))
        .collect();
    let hidden: Vec<&Held> = (after.held.iter())
        .filter(|held| !fresh(held) && old(held).is_some_and(|old| old.hidden != held.hidden))
        .collect();
    let done_out: Vec<&str> = (before.completed.keys())
        .filter(|id| !after.completed.contains_key(*id))
        .map(String::as_str)
        .collect();
    let mut done_in: Vec<(&str, i64)> = (after.completed.iter())
        .filter(|(id, ms)| before.completed.get(*id) != Some(*ms))
        .map(|(id, ms)| (id.as_str(), *ms))
        .collect();
    let mut tracked = (after.tracked != before.tracked).then_some(after.tracked.as_str());
    let mut counts: Vec<usize> = (0..after.today.len())
        .filter(|&at| before.today.get(at) != after.today.get(at))
        .collect();
    let rolled = before.day_ends != after.day_ends;

    let mut told = Told::default();
    if let Some(done) = done {
        let thread = book.thread_of(&done.id).map(|(thread, _)| thread);
        let of_thread = |held: &&Held| {
            let its = book.thread_of(&held.id).map(|(thread, _)| thread);
            thread.is_some() && its == thread
        };
        let next = held_in
            .iter()
            .position(of_thread)
            .map(|at| held_in.remove(at));
        completed.retain(|held| !held.id.eq_ignore_ascii_case(&done.id));
        done_in.retain(|(id, _)| !id.eq_ignore_ascii_case(&done.id));
        if done.counted {
            let at = usize::try_from(done.category).ok();
            counts.retain(|index| Some(*index) != at);
        }
        // `complete` read it from the book.
        if let Some(activity) = book.get(&done.id) {
            let delta = objectives::completed_delta(&objectives::Completed {
                id: &done.id,
                definition: definition_of(book, activity),
                goal: goal(&activity.objective),
                ms: after.completed.get(&done.id).copied().unwrap_or_default(),
                held_count: after.held.len(),
                done_count: done_count(after),
                counted: done.counted.then_some((&after.today[..], done.category)),
                next: next.and_then(|held| state(book, held)),
                tracked: tracked.take(),
            });
            told.completion = Some(delta);
        }
    }
    if rolled || !counts.is_empty() {
        told.rest.push(objectives::day_counts(own, &after.today));
    }
    // A completion's own delta puts its f8 entry in, so the change does not put it in again.
    done_in.retain(|(id, _)| {
        !completed
            .iter()
            .any(|held| held.id.eq_ignore_ascii_case(id))
    });
    let change = objectives::Changed {
        held_count: after.held.len(),
        held_out,
        held_in: (held_in.into_iter())
            .filter_map(|held| state(book, held))
            .collect(),
        done_count: done_count(after),
        done_out,
        done_in,
        tracked,
    };
    let unchanged = change.held_out.is_empty()
        && change.held_in.is_empty()
        && change.done_out.is_empty()
        && change.done_in.is_empty()
        && change.tracked.is_none();
    if !unchanged {
        told.rest.push(objectives::changed(own, &change));
    }
    // A state the book lacks is in no body the client read, so nothing is told of it.
    for (held, activity) in completed
        .into_iter()
        .filter_map(|held| Some((held, book.get(&held.id)?)))
    {
        let delta = objectives::completed_delta(&objectives::Completed {
            id: &held.id,
            definition: definition_of(book, activity),
            goal: goal(&activity.objective),
            ms: after.completed.get(&held.id).copied().unwrap_or_default(),
            held_count: after.held.len(),
            done_count: done_count(after),
            counted: None,
            next: None,
            tracked: None,
        });
        told.rest
            .push(entity_update(own, &[objectives::framed(&delta)]));
    }
    told.rest.extend(steps(book, own, after, &moved));
    for held in hidden {
        let Some(definition) = definition(book, held) else {
            continue;
        };
        let flag = after.hidden(book, threads, &held.id);
        let update = objectives::hidden(own, &held.id, definition, flag, after.held.len());
        told.rest.push(update);
    }
    told
}

impl WorldHost {
    /// `session`'s player's quest record; `None` without one.
    pub(crate) fn quest_record(&self, session: SessionId) -> Option<&Adventurer> {
        Some(self.members.get(&session)?.quests.as_ref()?.record())
    }

    /// `session`'s player's ledger.
    fn ledger(&mut self, session: SessionId) -> Option<&mut QuestLedger> {
        self.members.get_mut(&session)?.quests.as_mut()
    }

    /// What `session`'s player did, `event`, moves its held objectives where it stands: each step
    /// told at once; while a change of its record runs, kept for the change to apply (module
    /// docs). The one way play reaches a record.
    pub(super) fn adventure_event(&mut self, session: SessionId, event: &Event<'_>) {
        let zones = self.zones_at(session);
        let book = Arc::clone(&self.registry.content().activities);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let own = member.entity.0;
        let Some(ledger) = member.quests.as_mut() else {
            return;
        };
        if ledger.running() {
            ledger.raised.push((Raised::from(event), zones));
            return;
        }
        let moved = ledger.record.progress(&book, event, &zones);
        if moved.is_empty() {
            return;
        }
        ledger.dirty.get_or_insert_with(Instant::now);
        let frame = steps(&book, own, &ledger.record, &moved);
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// Runs `change` on `session`'s record as one change (module docs): its own work, then what it
    /// raised applied and what that met completed, to a fixpoint (none when not `telling`: a
    /// join's, whose completions wait for the tick; what was met before the change waits for the
    /// tick too), the difference told when `telling`, the record written. A change asked for while
    /// another runs is part of it. `None` without a record.
    pub(super) fn quest_change<R>(
        &mut self,
        store: &mut Store,
        session: SessionId,
        telling: bool,
        change: impl FnOnce(&mut Self, &mut Store) -> R,
    ) -> Option<R> {
        let ledger = self.ledger(session)?;
        if ledger.running() {
            return Some(change(self, store));
        }
        ledger.told = Some(ledger.record.clone());
        ledger.telling = telling;
        let met = if telling {
            self.due_now(session)
        } else {
            Vec::new()
        };
        let out = change(self, store);
        self.settle(store, session, telling, &met);
        self.tell_quests(session);
        if let Some(ledger) = self.ledger(session) {
            ledger.told = None;
            ledger.telling = false;
        }
        self.write_ledger(store, session);
        Some(out)
    }

    /// Runs `edit` on `session`'s record where no store is at hand (an effect's change, routed
    /// with the world's events): told at once, written at the next checkpoint, what it meets
    /// completed at the next tick (module docs). In a running change, part of it. `None` without
    /// a record.
    pub(super) fn quest_edit<R>(
        &mut self,
        session: SessionId,
        edit: impl FnOnce(&mut Adventurer) -> R,
    ) -> Option<R> {
        let ledger = self.ledger(session)?;
        if ledger.running() {
            return Some(edit(&mut ledger.record));
        }
        ledger.told = Some(ledger.record.clone());
        ledger.telling = true;
        let out = edit(&mut ledger.record);
        self.drain(session);
        self.tell_quests(session);
        if let Some(ledger) = self.ledger(session) {
            ledger.told = None;
            ledger.telling = false;
        }
        Some(out)
    }

    /// `f` on `session`'s record, in a change (no clone: the record itself).
    pub(super) fn with_record<R>(
        &mut self,
        session: SessionId,
        f: impl FnOnce(&mut Adventurer) -> R,
    ) -> Option<R> {
        Some(f(&mut self.ledger(session)?.record))
    }

    /// Applies the events kept while `session`'s change runs, in their order.
    fn drain(&mut self, session: SessionId) {
        let book = Arc::clone(&self.registry.content().activities);
        let Some(ledger) = self.ledger(session) else {
            return;
        };
        for (event, zones) in std::mem::take(&mut ledger.raised) {
            ledger.record.progress(&book, &event.event(), &zones);
        }
    }

    /// The held objectives of `session`'s player met now, by their counters and goals, and those
    /// that complete as soon as held (data/golden_thread.yaml `auto_complete`).
    pub(super) fn due_now(&self, session: SessionId) -> Vec<String> {
        let book = &self.registry.content().activities;
        let Some(record) = self.quest_record(session) else {
            return Vec::new();
        };
        let mut due = record.due(book, |at| self.metric_value(session, at));
        for id in record.due_at_once(ThreadData::builtin(), |of| self.switches.contains(&of)) {
            if !due.iter().any(|of| of.eq_ignore_ascii_case(&id)) {
                due.push(id);
            }
        }
        due
    }

    /// The end of `session`'s change: its kept events applied, then, when `completing`, each
    /// objective met but those `met` before it completed, the events each completion raises
    /// applied in turn, until none is (module docs).
    fn settle(&mut self, store: &mut Store, session: SessionId, completing: bool, met: &[String]) {
        for _ in 0..SETTLE_MOST {
            self.drain(session);
            if !completing {
                return;
            }
            let before = |id: &String| met.iter().any(|of| of.eq_ignore_ascii_case(id));
            let due = self.due_now(session).into_iter().find(|id| !before(id));
            let Some(id) = due else {
                return;
            };
            if !self.complete_one(store, session, &id) {
                return;
            }
        }
        warn!(%session, "a record's completions did not settle; the rest wait for the tick");
    }

    /// The difference of `session`'s record since its client was last told it in the running
    /// change ([`told`]), now told; the record unwritten when it changed.
    fn told_now(&mut self, session: SessionId, done: Option<&Completion>) -> (Told, bool) {
        let book = Arc::clone(&self.registry.content().activities);
        let Some(member) = self.members.get_mut(&session) else {
            return (Told::default(), false);
        };
        let own = member.entity.0;
        let Some(ledger) = member.quests.as_mut() else {
            return (Told::default(), false);
        };
        let telling = ledger.telling;
        let Some(before) = ledger.told.as_mut() else {
            return (Told::default(), telling);
        };
        if *before == ledger.record {
            return (Told::default(), telling);
        }
        let told = told(&book, own, (before, &ledger.record), done);
        before.clone_from(&ledger.record);
        ledger.dirty.get_or_insert_with(Instant::now);
        (told, telling)
    }

    /// Tells `session`'s client what its record changed since it was last told in the running
    /// change ([`told`]): what must reach it before what the change does next.
    pub(super) fn tell_quests(&mut self, session: SessionId) {
        let frame = self.quests_told(session);
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The own updates that tell `session`'s client what its record changed since it was last
    /// told in the running change ([`told`]), for a frame of the caller's; none when the change
    /// tells nothing.
    pub(super) fn quests_told(&mut self, session: SessionId) -> Vec<RawMessage> {
        let (told, telling) = self.told_now(session, None);
        if telling { told.rest } else { Vec::new() }
    }

    /// Completes `session`'s player's held objective `id` now, in the running change (module
    /// docs): done, its thread's next step held at the player's standing now, its claim paid (or
    /// waiting), its club's credit, its class experience and its titles given, what they raised
    /// applied, then told in its frame; its completion raised for what waits on it. Whether it
    /// completed.
    pub(super) fn complete_one(&mut self, store: &mut Store, session: SessionId, id: &str) -> bool {
        // What changed before it is told before it, so that its frame tells it alone.
        self.tell_quests(session);
        let content = Arc::clone(self.registry.content());
        let book = &content.activities;
        let now = self.registry.wall_ms(Instant::now());
        let Some((account, own)) = (self.members.get(&session)).map(|m| (m.account, m.entity.0))
        else {
            return false;
        };
        let Some(done) = self.with_record(session, |record| record.complete(book, id, now)) else {
            return false;
        };
        let Some(done) = done else {
            return false;
        };
        let standing = self.standing(session);
        let threads = ThreadData::builtin();
        self.with_record(session, |record| {
            record.advance(book, threads, &done.id, now, &|o| standing.of(o))
        });
        // What moved in the bags before is play, told now (`bag`); what the claim puts in the bag
        // is told after it, to move the record held here.
        self.bag_moved(super::BagCause::Play);
        let gave = self.pay(store, session, &done, now);
        info!(account = %account, adventure = done.id, paid = done.paid, "an adventure completed");
        self.club_adventure_done(session, &done);
        self.step_experience(store, session, &done.id);
        self.objective_titles(store, account, &done.id);
        // What the pay raised moves the record before it is told: the claim's items count toward
        // what is held after it, the next step among them, whose state then carries them
        // (OBSERVED: expertise_fluxion_03's dragon coins in expertise_fluxion_04's state).
        self.drain(session);
        let (told, telling) = self.told_now(session, Some(&done));
        let mut frame = vec![objectives::completed_event(own, &done.id)];
        let mut run = UpdateBuilder::new();
        if let Some(delta) = told.completion {
            run.push_raw(OBJECTIVES_COMPONENT, delta);
        }
        let mut doubled = Vec::new();
        if let Some(gave) = gave {
            frame.extend(gave.update);
            if let Some(added) = &gave.added {
                run.push_delta(added);
            }
            doubled.extend(gave.doubled);
        }
        frame.push(entity_update(own, &[run.bytes()]));
        frame.extend(told.rest);
        if telling {
            self.deliver_doubled(session, frame, doubled);
        }
        self.count_adventure(session, done.category);
        let event = Event::Completed {
            id: &done.id,
            category: done.category,
        };
        self.adventure_event(session, &event);
        true
    }

    /// Pays `done`'s claim to `session`'s player at `now`, with its record's mark in the same
    /// commit (module docs): its Adventurine raised by AdventurineGainBoost, its auto-use items
    /// rolled apart, a pick's piñata born; a claim the store or the catalog refuses waits in the
    /// Claims window ([`WorldHost::claim_waits`]). What it gave, for the completion's frame.
    fn pay(
        &mut self,
        store: &mut Store,
        session: SessionId,
        done: &Completion,
        now: i64,
    ) -> Option<Gave> {
        let content = Arc::clone(self.registry.content());
        let claim = content.claims.get(&done.claim).filter(|_| done.paid)?;
        let account = self.members.get(&session)?.account;
        let boost = self.registry.stats(session).map_or(0.0, |sheet| {
            let at = libretrv_world::stats::NAMES
                .iter()
                .position(|name| *name == "AdventurineGainBoost");
            at.map_or(0.0, |at| sheet.value(at))
        });
        let data = AdventuresData::builtin();
        let roll = splitmix64(account.0.unsigned_abs() ^ now.unsigned_abs());
        // A pick gives nothing in the world types its effects never run in (the club piñata's).
        let world = self.registry.world_type_of(session).unwrap_or_default();
        let (mut extra, mut pinatas) = (Vec::new(), Vec::new());
        for (item, _) in &claim.items {
            let Some(Some(pick)) = data.bonus_of(item, roll) else {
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
        let adjust = |item: &str, count: u32| {
            if item.eq_ignore_ascii_case(&data.adventurine) {
                return data.boosted(count, boost);
            }
            match data.bonus_of(item, roll) {
                Some(_) => 0,
                None => count,
            }
        };
        let keys = [done.claim.clone()];
        let reward = super::claims::Reward {
            keys: &keys,
            claiming: Claiming::Items,
            text: None,
            adjust: Some(&adjust),
            extra: &extra,
            adhoc: &[],
        };
        let record = serde_json::to_value(self.quest_record(session)?).unwrap_or_default();
        let marks = [(ADVENTURES_KEY, &record)];
        match self.give_claim_with(store, account, reward, &marks) {
            Ok(gave) => {
                if let Some(ledger) = self.ledger(session) {
                    ledger.dirty = None;
                }
                // A pick's piñata, born at the player once the claim is given (the club's).
                for pinata in pinatas {
                    let born = self.registry.give_pinata(session, &pinata, Instant::now());
                    self.route(born, None);
                }
                Some(gave)
            }
            Err(error) => {
                warn!(
                    ?error,
                    adventure = done.id,
                    "an adventure's claim was not paid; it waits"
                );
                self.count_refused(&Refused::Unpaid);
                self.claim_waits(store, session, &done.claim, now)
            }
        }
    }

    /// The claim `key` of a completion of `session`'s player that was not paid waits in its Claims
    /// window, with the record's mark, as a full bag's does; when the store refuses that too, the
    /// record carries it (`owed`) until a write puts it there (module docs).
    fn claim_waits(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
        now: i64,
    ) -> Option<Gave> {
        let account = self.members.get(&session)?.account;
        let mut rows: Vec<ClaimRow> = self.waiting(key, now).into_iter().collect();
        for row in &mut rows {
            row.shown = self.listed(row).is_some();
        }
        let record = serde_json::to_value(self.quest_record(session)?).unwrap_or_default();
        let marks = [(ADVENTURES_KEY, &record)];
        match store
            .claims()
            .add_marked(account, &rows, &marks, (&[], &[]))
        {
            Ok(seqs) => {
                if let Some(ledger) = self.ledger(session) {
                    ledger.dirty = None;
                }
                for (row, seq) in rows.iter_mut().zip(seqs) {
                    row.seq = seq;
                }
                let added = self.list_new(store, account, rows);
                Some(Gave {
                    update: None,
                    added,
                    doubled: None,
                })
            }
            Err(error) => {
                warn!(%error, claim = key, "an unpaid claim not stored; the record carries it");
                self.with_record(session, |record| record.owed.push(key.to_owned()));
                None
            }
        }
    }

    /// Writes `account`'s `record`, its `owed` claims into the Claims window in the same commit
    /// (module docs): the rows stored, `None` when the store refused.
    fn write_quests(
        &self,
        store: &mut Store,
        account: AccountId,
        record: &Adventurer,
    ) -> Option<Vec<ClaimRow>> {
        if record.owed.is_empty() {
            let stored = self.store_extra(store, account, ADVENTURES_KEY, record);
            let stored =
                stored.inspect_err(|error| warn!(%error, %account, "adventures not stored"));
            return stored.ok().map(|()| Vec::new());
        }
        let now = self.registry.wall_ms(Instant::now());
        let mut rows: Vec<ClaimRow> = (record.owed.iter())
            .filter_map(|key| self.waiting(key, now))
            .collect();
        for row in &mut rows {
            row.shown = self.listed(row).is_some();
        }
        let mut value = serde_json::to_value(record).ok()?;
        if let Some(fields) = value.as_object_mut() {
            fields.remove("owed");
        }
        let marks = [(ADVENTURES_KEY, &value)];
        let seqs = store
            .claims()
            .add_marked(account, &rows, &marks, (&[], &[]));
        let seqs = seqs.inspect_err(|error| warn!(%error, %account, "adventures not stored"));
        for (row, seq) in rows.iter_mut().zip(seqs.ok()?) {
            row.seq = seq;
        }
        Some(rows)
    }

    /// Writes `session`'s record when it holds a change not written; one the store refuses stays
    /// unwritten for the next write. Its owed claims put in the window are told to it.
    fn write_ledger(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(ledger) = member
            .quests
            .as_ref()
            .filter(|ledger| ledger.dirty.is_some())
        else {
            return;
        };
        let Some(rows) = self.write_quests(store, account, &ledger.record) else {
            return;
        };
        if let Some(ledger) = self.ledger(session) {
            ledger.dirty = None;
            if !rows.is_empty() {
                ledger.record.owed.clear();
            }
        }
        if let Some(added) = self.list_new(store, account, rows) {
            let frame = vec![delta_update(own, &added)];
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The store thread's timer (module docs): each record whose play moved it at least
    /// [`CHECKPOINT`] before `now` is written (every unwritten one for `None`, a flush), and each
    /// record a leave could not write is tried again.
    pub(crate) fn checkpoint_quests(&mut self, store: &mut Store, now: Option<Instant>) {
        let waited = |since: Instant| now.is_none_or(|now| now.duration_since(since) >= CHECKPOINT);
        let due: Vec<SessionId> = (self.members.iter())
            .filter(|(_, member)| {
                (member.quests.as_ref())
                    .is_some_and(|ledger| !ledger.running() && ledger.dirty.is_some_and(&waited))
            })
            .map(|(session, _)| *session)
            .collect();
        for session in due {
            self.write_ledger(store, session);
        }
        let left: Vec<AccountId> = self.quests_due.keys().copied().collect();
        for account in left {
            let Some(record) = self.quests_due.remove(&account) else {
                continue;
            };
            if self.write_quests(store, account, &record).is_none() {
                self.quests_due.insert(account, record);
            }
        }
    }

    /// Writes a leaving player's ledger `quests` of `account` when it holds a change not written;
    /// a record the store refuses waits in this host for the next flush, and goes with the
    /// account's seat when its player left for good (`unsaved`).
    pub(super) fn quests_at_leave(
        &mut self,
        store: &mut Store,
        account: AccountId,
        quests: Option<QuestLedger>,
    ) {
        let Some(ledger) = quests.filter(|ledger| ledger.dirty.is_some()) else {
            return;
        };
        if self.write_quests(store, account, &ledger.record).is_none() {
            warn!(%account, "a leaving player's adventures not stored; they wait for the next flush");
            self.quests_due.insert(account, ledger.record);
        }
    }

    /// `account`'s stored record (module docs): the default for none; one that does not read kept
    /// aside under `adventures_unread_<ms>`, logged, and what still reads of it taken, marked
    /// repaired. `None` when the store cannot be read.
    fn read_quests(&mut self, store: &mut Store, account: AccountId) -> Option<(Adventurer, bool)> {
        let profile = store.profile().load(account);
        let profile = profile.inspect_err(|error| warn!(%error, %account, "adventures not read"));
        let extra = profile.ok()?.meta.and_then(|row| row.value.extra);
        let Some(value) = extra.as_ref().and_then(|extra| extra.get(ADVENTURES_KEY)) else {
            return Some((Adventurer::default(), false));
        };
        match Adventurer::deserialize(value) {
            Ok(record) => Some((record, false)),
            Err(error) => {
                let now = self.registry.wall_ms(Instant::now());
                let aside = format!("{ADVENTURES_KEY}_unread_{now}");
                warn!(%error, %account, aside, "a player's adventures did not read; kept aside, repaired");
                if let Err(error) = self.store_extra(store, account, &aside, value) {
                    warn!(%error, %account, "an unread record not kept aside");
                }
                self.count_refused(&Refused::Unreadable);
                Some((Adventurer::salvage(value), true))
            }
        }
    }

    /// `session`'s player's record at its join (module docs): the one a leave here could not
    /// write, else the store's; its day rolled, the ended ones and those done before gone, the
    /// threads it lacks given and each thread repaired at its standing now, the cyclic ones held,
    /// the tracker off a hidden step, the event gates put; written when that changed it. No record
    /// when the store cannot be read.
    pub(super) fn quests_at_join(&mut self, store: &mut Store, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let (mut record, mut changed) = match self.quests_due.remove(&account) {
            Some(record) => (record, true),
            None => match self.read_quests(store, account) {
                Some(read) => read,
                None => return,
            },
        };
        let read = record.clone();
        let now = self.registry.wall_ms(Instant::now());
        let book = Arc::clone(&self.registry.content().activities);
        let standing = self.standing(session);
        let standing = |objective: &libretrv_content::tables::Objective| standing.of(objective);
        record.roll_day(now);
        record.expire(now);
        record.forget_done();
        self.threads_at_join(store, account, &mut record, &standing);
        let data = ThreadData::builtin();
        if record.repair_threads(&book, data, now, &standing) {
            info!(%account, "a player's threads repaired at its join");
        }
        self.cycles_at_join(&mut record, now, &standing);
        record.untrack_hidden(&book, data);
        record.set_gates(&self.event_gates(), now);
        changed |= record != read;
        let mut ledger = QuestLedger::new(record);
        if changed {
            ledger.dirty = Some(Instant::now());
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.quests = Some(ledger);
        }
        self.write_ledger(store, session);
    }

    /// Answers `session`'s player's refused `RequestAdventure` where it sees it (module docs): the
    /// line data/adventures.yaml `refusals` gives `refusal`, a `$` key the client's own text.
    pub(super) fn refuse_request(&mut self, session: SessionId, refusal: &Refusal) {
        let name = format!("{refusal:?}");
        let line = AdventuresData::builtin().refusal_line(&name);
        let message = match line.starts_with('$') {
            true => protocol::keyed_world_line(line, &[]),
            false => protocol::world_line(line),
        };
        self.deliver_frame(session, vec![message], Delivery::Reliable);
    }
}
