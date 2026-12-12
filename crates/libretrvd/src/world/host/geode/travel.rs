//! The way into a cave (G1; hub-flow §2-5, gap-2-6 §3, §11): a cave portal's begin in the geode
//! hub, the throttle's settle, which cave world a player goes to, and the despawns after a
//! transfer.
//!
//! - A begin on one of the geode hub's cave portals (type 22, `DISCOVERY_PORTAL`; its cave the
//!   world.yaml row of its entity) asks for the trip ([`portal_begin`]) with `world.geode_caves`
//!   on and the caves' kits read; without the switch it is cancelled as before, and with the
//!   switch but no archive (owner question 13's default) it is cancelled too and counted
//!   `NoArchive`.
//! - `crate::travel` settles the account's world-creation throttle (the delves' bucket) 75-128 ms
//!   after the begin, the own 0x2F0 f1 {f2 the stamp 26-73 ms after the begin, f3 the level when
//!   it changed} sent at once ([`WorldHost::cave_settle`]); picks the newest cave world of the
//!   letter younger than `join_window_s` with room, never the one the account left last
//!   ([`CaveBook::open`]); else makes one when the throttle allows ([`WorldHost::cave_may_make`]),
//!   charging it +1 and its made-worlds list the new world ([`WorldHost::cave_charge`]).
//! - The transfer's next frame takes away what the player held: the geode hub's entry spawns
//!   leaving it, Pell leaving a cave ([`drop_burst`]), beside the column view's own.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::geode::Refusal;
use tracing::{debug, warn};

use super::super::{Delivery, WorldHost, spawn_portal};
use super::Route;
use super::entry;
use crate::protocol;

/// The cave portals' type, their placed object data's f0 (OBSERVED 22 on the geode hub's three;
/// FACT the exe's discovery portal).
pub(crate) const DISCOVERY_PORTAL: i64 = 22;

/// The caves' doors, as the host was set up (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Doors {
    /// `world.geode_caves`.
    pub(crate) on: bool,
    /// The caves' kits were read (`world.dungeon_archive`).
    pub(crate) archive: bool,
}

/// A trip into a cave: its letter and when the player asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CaveTrip {
    /// `a`, `b` or `c`.
    pub(crate) letter: char,
    /// The begin's instant (an admin's `/cave`'s).
    pub(crate) asked: Instant,
}

/// What trvd keeps of its cave worlds beside their instances (module docs): when each was made
/// and for whom, and the cave each account left last.
#[derive(Debug, Default)]
pub(crate) struct CaveBook {
    inner: Mutex<Book>,
}

#[derive(Debug, Default)]
struct Book {
    worlds: BTreeMap<WorldId, Made>,
    left: HashMap<AccountId, WorldId>,
}

#[derive(Debug, Clone)]
struct Made {
    letter: char,
    created: Instant,
    creator: AccountId,
    /// The own 0x2F0 of the creator's entry, until it is sent: the made worlds and the level.
    touch: Option<(Vec<i64>, f32)>,
}

impl CaveBook {
    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `world`, cave `letter`'s, was made at `now` for `creator`, whose entry's 0x2F0 is `touch`.
    pub(crate) fn made(
        &self,
        world: WorldId,
        letter: char,
        creator: AccountId,
        now: Instant,
        touch: (Vec<i64>, f32),
    ) {
        let made = Made {
            letter,
            created: now,
            creator,
            touch: Some(touch),
        };
        self.book().worlds.insert(world, made);
    }

    /// `account` left the cave world `world`.
    pub(crate) fn left(&self, account: AccountId, world: WorldId) {
        let mut book = self.book();
        if book.worlds.contains_key(&world) {
            book.left.insert(account, world);
        }
    }

    /// Cave `letter`'s worlds `account` may join at `now`, newest first: made less than
    /// `join_window_s` ago, and with `skip_last_left` not the one it left last.
    pub(crate) fn open(&self, letter: char, account: AccountId, now: Instant) -> Vec<WorldId> {
        let placement = entry::data().placement;
        let window = Duration::from_secs(placement.join_window_s);
        let book = self.book();
        let last = book.left.get(&account).copied();
        let mut open: Vec<(Instant, WorldId)> = (book.worlds.iter())
            .filter(|(world, made)| {
                made.letter == letter
                    && now.saturating_duration_since(made.created) < window
                    && !(placement.skip_last_left && last == Some(**world))
            })
            .map(|(&world, made)| (made.created, world))
            .collect();
        open.sort_by(|a, b| b.cmp(a));
        open.into_iter().map(|(_, world)| world).collect()
    }

    /// The own 0x2F0 of `account`'s entry into `world`: the made worlds and the level, once, for
    /// the account it was made for.
    pub(crate) fn take_touch(&self, world: WorldId, account: AccountId) -> Option<(Vec<i64>, f32)> {
        let mut book = self.book();
        let made = book.worlds.get_mut(&world)?;
        (made.creator == account).then(|| made.touch.take())?
    }

    /// `worlds` ended.
    pub(crate) fn ended(&self, worlds: &[WorldId]) {
        let mut book = self.book();
        for world in worlds {
            book.worlds.remove(world);
        }
        book.left.retain(|_, world| !worlds.contains(world));
    }
}

/// A value of `span` ms, drawn evenly.
pub(crate) fn drawn(span: [u64; 2]) -> Duration {
    let mut bytes = [0u8; 8];
    let roll = match crate::token::fill_random(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes),
        Err(_) => u64::from(std::process::id()),
    };
    Duration::from_millis(libretrv_world::geode::visits::within(span, roll))
}

/// `session`'s begin on `subject` (module docs): `Handled(true)` when its trip went, `Handled(false)`
/// when it is cancelled (the switch off, no archive, no trip to take), `NotHandled` for anything
/// but a cave portal of the geode hub.
pub(crate) fn portal_begin(host: &mut WorldHost, session: SessionId, subject: i64) -> Route<bool> {
    let Some(letter) = cave_portal(host, session, subject) else {
        return Route::NotHandled;
    };
    if !host.caves.on {
        debug!(%session, "a cave portal with world.geode_caves off");
        return Route::Handled(false);
    }
    if !host.caves.archive {
        debug!(%session, "a cave portal without world.dungeon_archive");
        host.count_refused(&Refusal::NoArchive);
        return Route::Handled(false);
    }
    let trip = CaveTrip {
        letter,
        asked: Instant::now(),
    };
    Route::Handled(host.take_trip(session, crate::travel::Destination::Cave(trip)))
}

/// The cave the geode hub's portal `subject` leads to, for `session`'s player in the geode hub:
/// a type-22 spawn of its entry, its cave the world.yaml row of its entity.
fn cave_portal(host: &WorldHost, session: SessionId, subject: i64) -> Option<char> {
    let world = host.registry.world_of(session)?;
    if host.registry.instance(world)?.kind() != WorldKind::GeodeHub {
        return None;
    }
    let id = u64::try_from(subject).ok()?;
    let spawn = host.entry_spawn(session, id)?;
    let portal = spawn_portal(spawn, &host.registry.content().portals)?;
    if portal.kind != DISCOVERY_PORTAL {
        return None;
    }
    entry::data().cave_of_portal(id)
}

/// What the frame after `session`'s transfer out of its world takes away beside the column view's
/// (module docs): the geode hub's entry spawns, a cave's Pell; nothing elsewhere.
pub(crate) fn drop_burst(host: &WorldHost, session: SessionId) -> Vec<RawMessage> {
    let Some(kind) = (host.registry.world_of(session))
        .and_then(|world| host.registry.instance(world))
        .map(libretrv_world::Instance::kind)
    else {
        return Vec::new();
    };
    match kind {
        WorldKind::GeodeHub => {
            let Some(geode) = &host.geode else {
                return Vec::new();
            };
            (geode.entry.spawn_burst())
                .filter_map(|spawn| {
                    let id = spawn.entity_id?;
                    let cell = [spawn.cell_x?, spawn.cell_y?, spawn.cell_z?].map(|v| v as f32);
                    Some(protocol::object_despawn(id, cell))
                })
                .collect()
        }
        WorldKind::GeodeCave => {
            let pell = &entry::data().pell;
            let cell = pell.cell.map(|v| v as f32);
            vec![protocol::object_despawn(pell.id, cell)]
        }
        _ => Vec::new(),
    }
}

impl WorldHost {
    /// Settles `account`'s world-creation throttle at `stamp_ms` (Unix ms) and sends its player's
    /// own 0x2F0 f1 {f2 the stamp, f3 the level when it changed} (module docs).
    pub(crate) fn cave_settle(&mut self, store: &mut Store, account: AccountId, stamp_ms: i64) {
        let bucket = crate::delves::private::GatewayData::builtin()
            .throttle
            .bucket();
        let mut record = DelveRecord::load(store, account).unwrap_or_default();
        let before = record.throttle.level;
        record.throttle.settle(stamp_ms, bucket);
        if let Err(error) = record.save(store, account) {
            warn!(%account, %error, "the cave throttle could not be saved");
        }
        let level = record.throttle.level;
        let changed = (level != before).then_some(level);
        let own = (self.members.iter())
            .find(|(_, member)| member.account == account)
            .map(|(&session, member)| (session, member.entity.0));
        if let Some((session, own)) = own {
            let at = protocol::filetime(stamp_ms);
            let settled = entry::settled(own, at, changed);
            self.deliver_frame(session, vec![settled], Delivery::Reliable);
        }
    }

    /// Whether `account`'s throttle lets it make a cave world at `now_ms` (Unix ms).
    pub(crate) fn cave_may_make(&self, store: &mut Store, account: AccountId, now_ms: i64) -> bool {
        let bucket = crate::delves::private::GatewayData::builtin()
            .throttle
            .bucket();
        let record = DelveRecord::load(store, account).unwrap_or_default();
        record.throttle.allows(now_ms, bucket)
    }

    /// `account` made the cave world `world` (on the wire) at `now_ms`: its throttle +1 and the
    /// world last on its made-worlds list, which keeps `list_len`; the list and the level.
    pub(crate) fn cave_charge(
        &self,
        store: &mut Store,
        account: AccountId,
        world: i64,
        now_ms: i64,
    ) -> (Vec<i64>, f32) {
        let bucket = crate::delves::private::GatewayData::builtin()
            .throttle
            .bucket();
        let mut record = DelveRecord::load(store, account).unwrap_or_default();
        record.throttle.touch(now_ms, bucket);
        record.worlds.push(world);
        let len = entry::data().placement.list_len;
        let over = record.worlds.len().saturating_sub(len);
        record.worlds.drain(..over);
        if let Err(error) = record.save(store, account) {
            warn!(%account, %error, "the cave throttle could not be saved");
        }
        (record.worlds, record.throttle.level)
    }
}
