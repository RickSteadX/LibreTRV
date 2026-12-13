//! The column view of a delve's world: which mobs and devices each player is shown, when, and in
//! which form (D9; gap-2-9 §8, plan D9; delves only, plan §3 Q10). data/delves/view.yaml holds its
//! numbers ([`ViewData`]).
//!
//! - A column is the 16-block horizontal cell (floor(x/16), floor(z/16)); y does not count. A
//!   player sees the columns within d² ≤ `max_d2` (29) of its own, d counted in columns, and stops
//!   seeing them by the same test: no hysteresis (OBSERVED gap-2-9 §1).
//! - A pass runs every `pass_ticks` ticks (13, about 0.52 s) for every player, where the player
//!   and each mob and device stand then. Nothing is sent between passes: a mob that changes column
//!   waits for the next one (§2).
//! - Frame k, the pass's tick: the entities of the columns that came into view awake, in the awake
//!   form ([`SpawnForm::Awake`]; a mob as a newcomer is shown it), then the removals of those whose
//!   columns left the view (§2).
//! - Frame k + 1, the next tick: the entities of the columns that came into view asleep, column by
//!   column. A column's turns go first ([`DelveEvent::Turn`], for each entity whose yaw is not 0),
//!   then its spawns in the woken (create) form ([`SpawnForm::Full`]) (§2, §5.1, §5.2).
//! - A column sleeps once it has been out of every player's view for `sleep_passes` passes (10,
//!   about 5.2 s). A column nobody saw yet is asleep. The player's own arrival column at a join or
//!   a teleport is always awake (§4, §5.5).
//! - A join, and the end of a teleport, run the player's pass at once ([`Instance::view_arrived`]):
//!   its arrival column awake, the old area swept, the woken a tick later (§4). A join's awake
//!   entities go out with the host's `show_mobs` ([`Instance::shown_devices`]).
//! - What is made where players see it goes at once to those whose view holds its column: a mob's
//!   birth (`Sim::admit_near`), a device's asset form ([`Instance::show_created`]) (rule 9).
//! - A transfer tells the leaver everything its client holds gone in one frame, and the view sees
//!   nothing more for it ([`Instance::view_left`], rule 8): trvd's world connection asks for the
//!   frame before it sends the transfer, and sends both in one write.
//! - The first send of a device to a client runs the `first_sent` hook once; each send of a device
//!   whose column slept (the woken form, or the arrival column's awake form) runs `woken_sent`
//!   (rules 10, 11; the checkpoint's reset after a wake, §5.4). A device's parts are its owner's
//!   (`delves::hooks::view_parts`).
//!
//! - A cave companion's follower is seen as a device is, where it stands as it follows
//!   (`crate::geode::companion`): sent in its own form, told gone as an ally, and shown to its
//!   own player alone under `audience: owner`; its spawn's audience is
//!   [`Instance::admit_follower`]'s.
//!
//! Cost: a pass indexes the mobs and devices by column once, then each player looks up the 97
//! columns it sees and checks what it was shown: O(entities + players · (97 + shown)) every 13
//! ticks, and a stamp of each player's 97 columns.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::super::{Instance, Sim};
use crate::delves::devices::DeviceKind;
use crate::delves::events::{CommonPart, DelveEvent, Part};
use crate::delves::hooks;
use crate::delves::types::{SpawnForm, SpawnRecord};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::mobs::TICK;

/// data/delves/view.yaml: the column view's numbers (D9). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ViewData {
    pub src: String,
    pub max_d2: i64,
    pub pass_ticks: u32,
    pub sleep_passes: u32,
    pub device_kind: u8,
    pub drop_kind: u8,
    pub wake_restores_beam: bool,
}

/// A horizontal 16-block column: floor(x / 16), floor(z / 16).
pub(crate) type Column = (i64, i64);

/// The column holding `at`.
pub(crate) fn column_at(at: [f32; 3]) -> Column {
    // `as` saturates; positions in a world are far inside the range.
    let column = |v: f32| (v / 16.0).floor() as i64;
    (column(at[0]), column(at[2]))
}

/// The column `offset` away from `centre`.
fn shifted(centre: Column, offset: Column) -> Column {
    (centre.0 + offset.0, centre.1 + offset.1)
}

/// The column view's state (module docs).
#[derive(Clone, Debug)]
pub(crate) struct Columns {
    max_d2: i64,
    pass_ticks: u64,
    /// How long a column out of every view stays awake.
    sleep: Duration,
    /// The offsets of the columns in view from (0, 0), nearest first, then by x and z: the order
    /// a pass takes the columns in.
    offsets: Vec<Column>,
    /// The ticks since the view began.
    ticks: u64,
    /// Each player's column at its last pass.
    centre: BTreeMap<SessionId, Column>,
    /// When each awake column was last in some player's view; a column not here is asleep.
    seen: HashMap<Column, Instant>,
    /// Frame k + 1: each player's columns that came into view asleep, with their entities in id
    /// order, in the order they go.
    woken: Vec<(SessionId, Column, Vec<EntityId>)>,
    /// The devices a join showed, whose `first_sent` (and `woken_sent` when their column slept)
    /// runs at the next tick, once the host sent them.
    first: Vec<(EntityId, SessionId, bool)>,
    /// The players whose clients were told everything gone at their `WORLD_TRANSFER`
    /// ([`Instance::view_left`]): no pass sees for them until they leave.
    left: BTreeSet<SessionId>,
}

impl Columns {
    /// The view of `data`'s numbers, nobody in it yet.
    pub(super) fn new(data: &ViewData) -> Self {
        let max_d2 = data.max_d2.max(0);
        let mut reach = 0;
        while (reach + 1) * (reach + 1) <= max_d2 {
            reach += 1;
        }
        let mut offsets: Vec<Column> = (-reach..=reach)
            .flat_map(|dx| (-reach..=reach).map(move |dz| (dx, dz)))
            .filter(|&(dx, dz)| dx * dx + dz * dz <= max_d2)
            .collect();
        offsets.sort_by_key(|&(dx, dz)| (dx * dx + dz * dz, dx, dz));
        let pass_ticks = data.pass_ticks.max(1);
        Self {
            max_d2,
            pass_ticks: u64::from(pass_ticks),
            sleep: TICK
                .saturating_mul(pass_ticks)
                .saturating_mul(data.sleep_passes),
            offsets,
            ticks: 0,
            centre: BTreeMap::new(),
            seen: HashMap::new(),
            woken: Vec::new(),
            first: Vec::new(),
            left: BTreeSet::new(),
        }
    }

    /// Whether `column` is in view of a player whose column is `centre`.
    fn in_view(&self, centre: Column, column: Column) -> bool {
        let (dx, dz) = (column.0 - centre.0, column.1 - centre.1);
        dx * dx + dz * dz <= self.max_d2
    }

    /// The players whose view holds `column` at their last pass, in session order.
    pub(super) fn viewers(&self, column: Column) -> Vec<SessionId> {
        let centres = self.centre.iter();
        let seeing = centres.filter(|&(_, &centre)| self.in_view(centre, column));
        seeing.map(|(&session, _)| session).collect()
    }

    /// Whether `column` sleeps at `now`: out of every view longer than the sleep, or never seen.
    fn asleep(&self, column: Column, now: Instant) -> bool {
        let seen = self.seen.get(&column);
        seen.is_none_or(|&at| now.saturating_duration_since(at) > self.sleep)
    }

    /// The columns a player in `centre` sees were in view at `now`.
    fn stamp(&mut self, centre: Column, now: Instant) {
        for &offset in &self.offsets {
            self.seen.insert(shifted(centre, offset), now);
        }
    }

    /// Forgets the columns asleep at `now`, which their absence says as well.
    fn prune(&mut self, now: Instant) {
        let sleep = self.sleep;
        (self.seen).retain(|_, &mut at| now.saturating_duration_since(at) <= sleep);
    }

    /// The player of `session` joined or left: its column, what it still waited for and its
    /// transfer's mark go.
    pub(super) fn forget(&mut self, session: SessionId) {
        self.clear(session);
        self.left.remove(&session);
    }

    /// The client of `session`'s player was told everything gone at its transfer: its column and
    /// what it still waited for go, and no pass sees for it until it leaves ([`Columns::forget`]).
    pub(super) fn depart(&mut self, session: SessionId) {
        self.clear(session);
        self.left.insert(session);
    }

    /// Whether the client of `session`'s player was told everything gone at its transfer.
    fn departed(&self, session: SessionId) -> bool {
        self.left.contains(&session)
    }

    /// `session`'s column and what it still waited for go.
    fn clear(&mut self, session: SessionId) {
        self.centre.remove(&session);
        self.woken.retain(|&(to, ..)| to != session);
        self.first.retain(|&(_, to, _)| to != session);
    }
}

/// The mobs and devices of a pass by column, and each one's column.
struct Index {
    /// Each column's entities but those of the world health bar, in id order.
    by_column: HashMap<Column, Vec<EntityId>>,
    /// Each entity's column.
    column_of: HashMap<EntityId, Column>,
    /// The mobs of the world health bar, shown to every player wherever they stand.
    everywhere: HashSet<EntityId>,
}

/// What a player's pass found: the entities to send now, each with whether its column slept (the
/// arrival column's), and those to tell gone.
struct Found {
    awake: Vec<(EntityId, bool)>,
    leaving: Vec<EntityId>,
}

impl Sim {
    /// The column view's index at `now`: each live mob where its AI stands it, each device where
    /// it stands.
    fn column_index(&self, now: Instant) -> Index {
        let mut index = Index {
            by_column: HashMap::new(),
            column_of: HashMap::new(),
            everywhere: HashSet::new(),
        };
        let mobs = (self.ents.brain.iter()).map(|(&id, mind)| (id, mind.ai.position(now)));
        let places = &self.ents.place;
        let devices = (self.ents.device.keys()).filter_map(|id| Some((*id, places.get(id)?.at)));
        let followers =
            (self.ents.companion_follower.keys()).filter_map(|&id| Some((id, self.at(id, now)?)));
        for (id, at) in mobs.chain(devices).chain(followers) {
            let column = column_at(at);
            index.column_of.insert(id, column);
            if (self.ents.brain.get(&id)).is_some_and(|mind| mind.world_health) {
                index.everywhere.insert(id);
            } else {
                index.by_column.entry(column).or_default().push(id);
            }
        }
        for ids in index.by_column.values_mut() {
            ids.sort_unstable();
        }
        index
    }

    /// The pass of the player of `session` over `index` at `now` (module docs): its column noted,
    /// the asleep columns' entities queued for the next tick, and what it now sees in awake
    /// columns (its own too after an `arrival`) and no longer sees. `None` for one not here.
    fn find(
        &mut self,
        session: SessionId,
        index: &Index,
        arrival: bool,
        now: Instant,
    ) -> Option<Found> {
        let centre = column_at(self.players.get(&session)?.position.to_array());
        let ents = &self.ents;
        let columns = self.sights.columns.as_deref_mut()?;
        if columns.departed(session) {
            return None;
        }
        columns.centre.insert(session, centre);
        let shown = self.sights.shown.get(&session);
        let queued: HashSet<EntityId> = (columns.woken.iter())
            .filter(|&&(to, ..)| to == session)
            .flat_map(|(_, _, ids)| ids.iter().copied())
            .collect();
        // Another player's Personalized Chest is not this one's (D6a).
        let hidden = |id: &EntityId| {
            let device = ents.device.get(id);
            device.is_some_and(|device| crate::delves::chests::hidden_from(device, session))
                || crate::geode::companion::hidden_from(ents, *id, session)
        };
        let new = |id: &EntityId| {
            !shown.is_some_and(|shown| shown.contains(id))
                && !queued.contains(id)
                && !ents.dead(*id)
                && !hidden(id)
        };
        let mut awake = Vec::new();
        let mut woken = Vec::new();
        for &offset in &columns.offsets {
            let column = shifted(centre, offset);
            let Some(ids) = index.by_column.get(&column) else {
                continue;
            };
            let fresh: Vec<EntityId> = ids.iter().copied().filter(new).collect();
            if fresh.is_empty() {
                continue;
            }
            let asleep = columns.asleep(column, now);
            if !asleep || (arrival && column == centre) {
                awake.extend(fresh.into_iter().map(|id| (id, asleep)));
            } else {
                woken.push((session, column, fresh));
            }
        }
        let mut everywhere: Vec<EntityId> = index.everywhere.iter().copied().filter(new).collect();
        everywhere.sort_unstable();
        awake.extend(everywhere.into_iter().map(|id| (id, false)));
        let out = |id: &EntityId| {
            let column = index.column_of.get(id);
            !index.everywhere.contains(id) && column.is_some_and(|&c| !columns.in_view(centre, c))
        };
        let mut leaving: Vec<EntityId> = shown.into_iter().flatten().copied().filter(out).collect();
        leaving.sort_unstable();
        columns.woken.extend(woken);
        Some(Found { awake, leaving })
    }
}

impl Instance {
    /// The column view's part of the tick at `now` (module docs): the last pass's woken columns,
    /// then, every `pass_ticks` ticks, a pass for every player.
    pub(super) fn sweep_columns(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = self.flush_woken(now);
        let Some(columns) = self.sim.sights.columns.as_deref_mut() else {
            return events;
        };
        columns.ticks += 1;
        if columns.ticks.is_multiple_of(columns.pass_ticks) {
            let sessions: Vec<SessionId> = self.sim.players.keys().copied().collect();
            events.extend(self.column_pass(&sessions, false, now));
        }
        events
    }

    /// The player of `session` arrived where it stands, at a teleport's end (or as a tier's start
    /// moved it): its pass at once, its own column awake, the old area told gone, the woken at
    /// the next tick (gap-2-9 §4). Nothing outside a delve's world.
    pub fn view_arrived(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        if self.sim.sights.columns.is_none() {
            return Vec::new();
        }
        self.column_pass(&[session], true, now)
    }

    /// The pass of the players of `sessions` at `now`, each in turn, their own columns awake
    /// after an `arrival`; then the columns they see stamped awake.
    fn column_pass(
        &mut self,
        sessions: &[SessionId],
        arrival: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let index = self.sim.column_index(now);
        let mut events = Vec::new();
        for &session in sessions {
            let before = (self.sim.sights.columns.as_deref())
                .and_then(|columns| columns.centre.get(&session).copied());
            let Some(found) = self.sim.find(session, &index, arrival, now) else {
                continue;
            };
            events.extend(self.view_moved(session, before, now));
            for (id, woke) in found.awake {
                events.extend(self.view_send(session, id, true, woke, now));
                events.extend(self.first_send(id, session));
                events.extend(crate::geode::hooks::first_send(self, id, session));
                events.extend(self.woke_send(id, session, woke, now));
            }
            for id in found.leaving {
                events.extend(self.view_drop(session, id, now));
            }
        }
        self.stamp(sessions, now);
        events
    }

    /// The columns that came into `session`'s view, and those that left it, as its centre moved
    /// from `before` at `now`: a cave's `on_column_view` of each (`crate::geode::hooks`); nothing
    /// in another world.
    fn view_moved(
        &mut self,
        session: SessionId,
        before: Option<Column>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(columns) = self.sim.sights.columns.as_deref() else {
            return Vec::new();
        };
        let after = columns.centre.get(&session).copied();
        if self.geode.is_none() || after.is_none() || before == after {
            return Vec::new();
        }
        let seen = |centre: Option<Column>| -> BTreeSet<Column> {
            let offsets =
                centre.map(|centre| columns.offsets.iter().map(move |&o| shifted(centre, o)));
            offsets.into_iter().flatten().collect()
        };
        let (old, new) = (seen(before), seen(after));
        // A column's origin, its minimum block corner; columns in a world are far inside i32.
        let origin = |&(x, z): &Column| [(x * 16) as i32, (z * 16) as i32];
        let entered: Vec<[i32; 2]> = new.difference(&old).map(origin).collect();
        let left: Vec<[i32; 2]> = old.difference(&new).map(origin).collect();
        let mut events = crate::geode::hooks::columns_viewed(self, session, &entered, true, now);
        events.extend(crate::geode::hooks::columns_viewed(
            self, session, &left, false, now,
        ));
        events
    }

    /// The join of `session`'s player at `now` (`Instance::sight_at_join`): its pass, its arrival
    /// column awake, those it is shown now admitted alone for the host's `show_mobs` to send
    /// ([`Instance::shown_devices`]), their devices' `first_sent` and `woken_sent` at the next tick;
    /// in a cave the columns of its first view entered (`view_moved`).
    pub(super) fn join_columns(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let index = self.sim.column_index(now);
        let before = (self.sim.sights.columns.as_deref())
            .and_then(|columns| columns.centre.get(&session).copied());
        let Some(found) = self.sim.find(session, &index, true, now) else {
            return Vec::new();
        };
        let events = self.view_moved(session, before, now);
        for (id, woke) in found.awake {
            self.sim.sights.admit(session, id);
            if self.sim.ents.brain.contains_key(&id) {
                self.sim.tell_casts(session, id);
            } else if let Some(columns) = self.sim.sights.columns.as_deref_mut() {
                columns.first.push((id, session, woke));
            }
        }
        self.stamp(&[session], now);
        events
    }

    /// The columns the players of `sessions` see stamped awake at `now`; those asleep forgotten.
    fn stamp(&mut self, sessions: &[SessionId], now: Instant) {
        let Some(columns) = self.sim.sights.columns.as_deref_mut() else {
            return;
        };
        for session in sessions {
            if let Some(&centre) = columns.centre.get(session) {
                columns.stamp(centre, now);
            }
        }
        columns.prune(now);
    }

    /// Frame k + 1 of the last pass at `now`: each queued column of each player, column by column,
    /// its turns then its woken sends, of what is still there, in the player's view and not shown
    /// to it; then the devices' hooks. Then the hooks of the devices a join showed.
    fn flush_woken(&mut self, now: Instant) -> Vec<Outgoing> {
        let Some(columns) = self.sim.sights.columns.as_deref_mut() else {
            return Vec::new();
        };
        if columns.woken.is_empty() && columns.first.is_empty() {
            return Vec::new();
        }
        let groups = std::mem::take(&mut columns.woken);
        let first = std::mem::take(&mut columns.first);
        let mut events = Vec::new();
        for (session, _, ids) in groups {
            let ids: Vec<EntityId> = ids
                .into_iter()
                .filter(|&id| self.still_woken(session, id, now))
                .collect();
            for &id in &ids {
                if let Some(yaw) = self.turn_of(id) {
                    let turn = DelveEvent::Turn { entity: id, yaw };
                    events.push(Outgoing::new(session, WorldEvent::Delve(turn)));
                }
            }
            for &id in &ids {
                events.extend(self.view_send(session, id, false, true, now));
            }
            for id in ids {
                events.extend(self.first_send(id, session));
                events.extend(self.woke_send(id, session, true, now));
            }
        }
        for (id, session, woke) in first {
            events.extend(self.first_send(id, session));
            events.extend(self.woke_send(id, session, woke, now));
        }
        events
    }

    /// Whether the queued `id` still goes to `session` at `now`: a live mob or a standing device
    /// not shown to it, in its view where it stands now.
    fn still_woken(&self, session: SessionId, id: EntityId, now: Instant) -> bool {
        let sim = &self.sim;
        let Some(columns) = sim.sights.columns.as_deref() else {
            return false;
        };
        let at = match sim.ents.brain.get(&id) {
            Some(mind) => Some(mind.ai.position(now)),
            None if sim.ents.device.contains_key(&id) => sim.ents.place.get(&id).map(|p| p.at),
            None if sim.ents.companion_follower.contains_key(&id) => sim.at(id, now),
            None => None,
        };
        let centre = columns.centre.get(&session);
        let seen = (at.zip(centre)).is_some_and(|(at, &c)| columns.in_view(c, column_at(at)));
        seen && !sim.ents.dead(id) && !sim.sights.sees(session, id)
    }

    /// The yaw in radians a woken send of `id` turns it by first: a mob's birth yaw, a device's
    /// own; `None` at 0 (the identity, which the official never sends, gap-2-9 §5.2).
    fn turn_of(&self, id: EntityId) -> Option<f32> {
        let ents = &self.sim.ents;
        let yaw = match ents.brain.get(&id) {
            Some(mind) => Some(mind.view.yaw),
            None => ents.device.get(&id)?.yaw.map(f32::to_radians),
        };
        yaw.filter(|&yaw| yaw != 0.0)
    }

    /// `id` sent to `session`, now shown it: a mob as a newcomer is shown it with its standing
    /// casts, a device in the `awake` or woken full form, `woke` when its column slept
    /// ([`Instance::device_record`]).
    fn view_send(
        &mut self,
        session: SessionId,
        id: EntityId,
        awake: bool,
        woke: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.sim.sights.admit(session, id);
        let to = |event| Outgoing::new(session, event);
        if self.sim.ents.brain.contains_key(&id) {
            self.sim.tell_casts(session, id);
            let mut shown = self.shown_mob(id, now);
            shown.extend(self.shown_casts(session, id));
            return shown.into_iter().map(to).collect();
        }
        if self.sim.ents.companion_follower.contains_key(&id) {
            return crate::geode::companion::shown(self, id, session, now);
        }
        let record = self.device_record(id, awake, woke);
        let spawn = record.map(|record| DelveEvent::Spawn {
            entity: id,
            record,
            shooter: None,
        });
        spawn
            .map(|spawn| to(WorldEvent::Delve(spawn)))
            .into_iter()
            .collect()
    }

    /// `id`, no longer in the view of `session`, told gone to it where it stands at `now`: a mob
    /// with its standing casts, a device.
    fn view_drop(&mut self, session: SessionId, id: EntityId, now: Instant) -> Vec<Outgoing> {
        self.sim.sights.drop_mob(session, id);
        if let Some(mind) = self.sim.ents.brain.get(&id) {
            let position = mind.ai.position(now);
            let mut events = self.sim.drop_casts(session, id);
            let gone = WorldEvent::MobRemoved { mob: id, position };
            events.push(Outgoing::new(session, gone));
            return events;
        }
        if self.sim.ents.companion_follower.contains_key(&id) {
            let gone =
                (self.sim.at(id, now)).map(|position| WorldEvent::AllyGone { ally: id, position });
            return gone
                .into_iter()
                .map(|gone| Outgoing::new(session, gone))
                .collect();
        }
        let Some(position) = self.sim.ents.place.get(&id).map(|place| place.at) else {
            return Vec::new();
        };
        let gone = WorldEvent::PropRemoved {
            entity: id,
            position,
        };
        vec![Outgoing::new(session, gone)]
    }

    /// The `woken_sent` hook of the device `id` sent to `session` at `now` from a column that slept
    /// (`woke`).
    fn woke_send(
        &mut self,
        id: EntityId,
        session: SessionId,
        woke: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        if !woke || !self.sim.ents.device.contains_key(&id) {
            return Vec::new();
        }
        hooks::woken_sent(self, id, session, now)
    }

    /// The `first_sent` hook of the device `id` to `session`, the first time it is sent there.
    fn first_send(&mut self, id: EntityId, session: SessionId) -> Vec<Outgoing> {
        if !self.sim.ents.device.contains_key(&id) {
            return Vec::new();
        }
        let Some(delve) = self.delve.as_mut() else {
            return Vec::new();
        };
        if !delve.sent.insert((id, session)) {
            return Vec::new();
        }
        hooks::first_sent(self, id, session)
    }

    /// The device `id` as the column view sends it: the full form, `awake` or woken, of its kind's
    /// wire kind (its prefab's, a drop's 46 for the vault key, 39 without a prefab; view.yaml),
    /// its 0x00 of its prefab first, then its owner's parts (`hooks::view_parts`, `woke` when its
    /// column slept). `None` for no device.
    pub(crate) fn device_record(
        &self,
        id: EntityId,
        awake: bool,
        woke: bool,
    ) -> Option<SpawnRecord> {
        let device = self.sim.ents.device.get(&id)?;
        let at = self.sim.ents.place.get(&id)?.at;
        let view = &crate::delves::DelveData::builtin().view;
        let prefab = self.content().prefabs.get(&device.prefab);
        let kind = match device.kind {
            DeviceKind::KeyLoot => view.drop_kind,
            _ => prefab.map_or(view.device_kind, |prefab| prefab.kind >> 1),
        };
        let entity = Part::Common(CommonPart::Entity {
            path: device.prefab.clone(),
        });
        let mut parts = vec![entity];
        parts.extend(hooks::view_parts(self, id, awake, woke));
        parts.extend(crate::geode::hooks::parts(self, id, awake, woke));
        Some(SpawnRecord {
            kind: Some(device.kind),
            prefab: device.prefab.clone(),
            tier: device.tier,
            at,
            yaw: device.yaw,
            form: if awake {
                SpawnForm::Awake { kind }
            } else {
                SpawnForm::Full { kind }
            },
            parts,
        })
    }

    /// The devices shown to the player of `session`, in id order, each in the awake form: what a
    /// join shows of them after its mobs (`Instance::show_mobs`). None outside a delve's world.
    pub(crate) fn shown_devices(&self, session: SessionId) -> Vec<Outgoing> {
        let Some(columns) = self.sim.sights.columns.as_deref() else {
            return Vec::new();
        };
        let woke =
            |id| (columns.first.iter()).any(|&(at, to, woke)| (at, to) == (id, session) && woke);
        let devices = self.devices().map(|(id, _)| id);
        let shown = devices.filter(|&id| self.sim.sights.sees(session, id));
        let spawn = |id| {
            let record = self.device_record(id, true, woke(id))?;
            let spawn = DelveEvent::Spawn {
                entity: id,
                record,
                shooter: None,
            };
            Some(Outgoing::new(session, WorldEvent::Delve(spawn)))
        };
        shown.filter_map(spawn).collect()
    }

    /// The device `id`, made now where players may see it (a chest, the station, trigger #2):
    /// its asset-form `record` to every player whose view holds its column, now shown it, then
    /// its `first_sent` to each (gap-2-9 rule 9). Outside the column view, to every player.
    pub fn show_created(&mut self, id: EntityId, record: SpawnRecord) -> Vec<Outgoing> {
        let viewers = match self.sim.sights.columns.as_deref() {
            Some(columns) => columns.viewers(column_at(record.at)),
            None => self.sim.players.keys().copied().collect(),
        };
        let device = self.sim.ents.device.get(&id);
        let hidden = |session: &SessionId| {
            device.is_some_and(|device| crate::delves::chests::hidden_from(device, *session))
        };
        let viewers: Vec<SessionId> = viewers.into_iter().filter(|s| !hidden(s)).collect();
        let spawn = WorldEvent::Delve(DelveEvent::Spawn {
            entity: id,
            record,
            shooter: None,
        });
        let mut events = Vec::new();
        for &session in &viewers {
            self.sim.sights.admit(session, id);
            events.push(Outgoing::new(session, spawn.clone()));
        }
        for session in viewers {
            events.extend(self.first_send(id, session));
        }
        events
    }

    /// The cave follower `id` of `owner`'s player, come where it stands at `now`: shown to its
    /// owner, and with `others` to each player whose view holds its column (outside the column
    /// view, every player present); those now shown it, its owner first.
    pub(crate) fn admit_follower(
        &mut self,
        id: EntityId,
        owner: SessionId,
        others: bool,
        now: Instant,
    ) -> Vec<SessionId> {
        let mut viewers = vec![owner];
        if others {
            let seeing = match (self.sim.sights.columns.as_deref(), self.sim.at(id, now)) {
                (Some(columns), Some(at)) => columns.viewers(column_at(at)),
                (Some(_), None) => Vec::new(),
                (None, _) => self.sim.players.keys().copied().collect(),
            };
            viewers.extend(seeing.into_iter().filter(|&session| session != owner));
        }
        for &session in &viewers {
            self.sim.sights.admit(session, id);
        }
        viewers
    }

    /// Takes the device `id` away: its removal to those shown it (in the column view; to every
    /// player outside it), and its `first_sent` marks forgotten. Nothing for no device.
    pub fn remove_device(&mut self, id: EntityId) -> Vec<Outgoing> {
        if !self.sim.ents.device.contains_key(&id) {
            return Vec::new();
        }
        let position = (self.sim.ents.place.get(&id)).map_or([0.0; 3], |place| place.at);
        self.sim.ents.despawn(id);
        self.sim.sights.removed(id);
        if let Some(delve) = self.delve.as_mut() {
            delve.sent.retain(|&(sent, _)| sent != id);
        }
        crate::geode::hooks::forget(self, id);
        let gone = WorldEvent::PropRemoved {
            entity: id,
            position,
        };
        self.sim.to_all(&gone)
    }

    /// The client of `session`'s player is told at `now` that it leaves, its `WORLD_TRANSFER`
    /// going out next: everything it holds told gone to it, in one frame, and no pass sees for it
    /// after, until it leaves (gap-2-9 rule 8; OBSERVED, all four runs: the frame after the
    /// transfer, within 2 ms, despawns every entity the client held but its players, the mobs,
    /// the devices, the pet, the loot cubes; in no order we can name, neither id nor spawn order).
    /// Ours the order: every mob (with its standing casts) and device it was shown, then
    /// [`Instance::held_gone`]'s, each part in id order. Its leave tells it nothing more; one with
    /// no transfer (its connection ended) is told the same at its leave, which goes nowhere.
    /// Nothing outside the column view.
    pub(crate) fn view_left(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let columns = self.sim.sights.columns.as_deref();
        if columns.is_none_or(|columns| columns.departed(session)) {
            return Vec::new();
        }
        let shown = self.sim.sights.shown.get(&session);
        let mut ids: Vec<EntityId> = shown.into_iter().flatten().copied().collect();
        ids.sort_unstable();
        let mut events = Vec::new();
        for id in ids {
            events.extend(self.view_drop(session, id, now));
        }
        events.extend(self.held_gone(session, now));
        self.sim.sights.depart(session);
        events
    }

    /// What else the client of `session` holds at `now`, told gone to it ([`Instance::view_left`]),
    /// each part in id order: the followers present it was told of (every player's ally and
    /// familiar, its own companion), the ability entities it was told of, then the loot cubes
    /// (those in flight or waiting, which every player was told of, the drops' it was told of and
    /// its coins').
    fn held_gone(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let sim = &mut self.sim;
        // A cave's followers it was shown went with the mobs.
        let followers = (sim.ents.ally.keys().copied())
            .filter(|id| !sim.ents.companion_follower.contains_key(id))
            .filter(|&id| sim.sights.owner_of(id).is_none_or(|owner| owner == session));
        let mut gone: Vec<WorldEvent> = followers
            .filter_map(|ally| {
                let position = sim.at(ally, now)?;
                Some(WorldEvent::AllyGone { ally, position })
            })
            .collect();
        let ents = &mut sim.ents;
        for (&entity, told) in &mut ents.told {
            let before = told.len();
            told.retain(|&other| other != session);
            if told.len() == before {
                continue;
            }
            let place = ents.place.get(&entity).map(|place| place.at);
            let position = ents.stopped.get(&entity).copied().or(place);
            let position = position.unwrap_or_default();
            gone.push(WorldEvent::AbilityEntityGone { entity, position });
        }
        let mut cubes: Vec<_> = self.loot.cubes().collect();
        cubes.extend(self.sim.pickups_told(session));
        cubes.extend(crate::delves::coins::cubes_of(self, session));
        cubes.sort_unstable_by_key(|&(cube, _)| cube);
        gone.extend((cubes.into_iter()).map(|(cube, at)| WorldEvent::LootGone { cube, at }));
        let to = |event| Outgoing::new(session, event);
        gone.into_iter().map(to).collect()
    }
}

#[cfg(test)]
mod tests;
