//! A player's lockbox open: each OPEN or Use Key of the LOOT BOX window is an
//! `Upgrade (int rule kind)` on the box, which libretrv-world answers
//! ([`libretrv_world::Registry::open_box`]) with the player's karma ([`KARMA_KEY`]), read at the join
//! and kept with each open that changes it. A ring box's use ([`WorldHost::use_box`]) has no
//! window. Neither has a boost's, whose time left is kept ([`BOOSTS_KEY`]), a bait's
//! (`libretrv_world::baits`), kept across a world change within one login ([`BAIT_KEY`]), nor a
//! gearcraft item's.

use std::collections::BTreeMap;
use std::time::{Instant, SystemTime};

use libretrv_store::Store;
use libretrv_world::baits::KeptBait;
use libretrv_world::boosts::runs_offline;
use libretrv_world::lootbox::Karma;
use libretrv_world::{InventoryError, WorldEvent};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use super::{SessionId, WorldHost};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's lockbox karma: an
/// object from the box's path to its count ([`Karma`]).
pub(crate) const KARMA_KEY: &str = "lootbox_karma";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's boosts: an object from
/// each effect's path to its milliseconds left ([`libretrv_world::Registry::boosts`]).
pub(crate) const BOOSTS_KEY: &str = "boosts";

/// The key of `profile_meta`'s `extra` under which trvd keeps the boosts whose time runs online or
/// offline (`libretrv_world::boosts::runs_offline`): an object from each effect's path to the
/// Unix milliseconds of its end.
pub(crate) const OFFLINE_BOOSTS_KEY: &str = "offline_boosts";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's bait from its leave to
/// its next join ([`KeptBaitRow`]): put back only at a join of the same login, so that a bait
/// lasts until disconnect (WIKI, the regular Lure; `libretrv_world::baits`).
pub(crate) const BAIT_KEY: &str = "fishing_bait";

/// What [`BAIT_KEY`] holds: the login it was kept in and the bait, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeptBaitRow {
    /// The login's start ([`login_ms`]).
    login: u64,
    bait: Option<KeptBait>,
}

/// A login's start `started` in milliseconds since the epoch: how [`BAIT_KEY`] names a login.
pub(crate) fn login_ms(started: SystemTime) -> u64 {
    let since = started.duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Why a lockbox open was not done ([`WorldHost::open_box`]).
#[derive(Debug, thiserror::Error)]
pub(crate) enum OpenRefusal {
    /// The box or its player was not found: nothing is answered.
    #[error(transparent)]
    Inventory(#[from] InventoryError),
    /// The box did not open (its key or price lacking, the bag full, no rule served, a trashed
    /// box): `OnUpgradeFinished (0)` answered it.
    #[error("the lockbox did not open")]
    NotOpened,
}

impl WorldHost {
    /// `session`'s player's open of its lockbox `item` in the container of registry index
    /// `container` with the box's rule of `kind`; a karma that did not read is not stored.
    ///
    /// # Errors
    ///
    /// [`OpenRefusal::Inventory`] when nothing is answered, [`OpenRefusal::NotOpened`] when the
    /// refusal was.
    pub(crate) fn open_box(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        container: u32,
        kind: i64,
    ) -> Result<(), OpenRefusal> {
        let prefab = self.usable_prefab(session, item);
        let member = self.members.get_mut(&session);
        let member = member.ok_or(InventoryError::NotInWorld)?;
        let (account, patron) = (member.account, member.patron.is_some());
        let mut unread = Karma::new();
        let karma = member.karma.as_mut().unwrap_or(&mut unread);
        let before = karma.clone();
        let seed = crate::admin::roll_seed();
        let events =
            self.registry
                .open_box(session, item, container, kind, (karma, patron), seed)?;
        let changed = *karma != before;
        let kept = self.members.get(&session);
        let kept = kept.and_then(|member| member.karma.as_ref());
        if changed
            && let Some(karma) = kept
            && let Err(error) = self.store_extra(store, account, KARMA_KEY, karma)
        {
            warn!(%error, "a lockbox's karma was not stored");
        }
        let refused = events
            .iter()
            .any(|outgoing| matches!(outgoing.event, WorldEvent::LockboxRefused { .. }));
        self.announce_loot(session, prefab.as_deref(), &events);
        self.route(events, None);
        if refused {
            return Err(OpenRefusal::NotOpened);
        }
        // An open moves the `interacted` objectives of the box (`golden_thread`); what it took
        // and gave is the bag's report's (`bag`).
        if let Some(prefab) = prefab {
            self.item_used(session, &prefab);
        }
        Ok(())
    }

    /// `session`'s player's use of its gearcraft item, boost, bait, item used by its effects, title
    /// item (`super::titles`) or ring box `item` with its interaction `counter` ([`libretrv_world::Registry::use_gearcraft_item`],
    /// [`libretrv_world::Registry::use_boost`], [`libretrv_world::Registry::use_bait`],
    /// [`libretrv_world::Registry::use_effect_item`], [`libretrv_world::Registry::use_ring_box`]);
    /// a refused use cancels the interaction, but a 0x31C item's whose effects CanApply refuses
    /// and a gearcraft item's that gives nothing, which libretrv-world answers `OnBlocked`. An
    /// adventure crystal's use gets no answer (`request_adventure`), nor one whose client asks
    /// first ([`libretrv_world::Registry::use_asks`]), which waits for [`WorldHost::answer_use`].
    pub(crate) fn use_box(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        counter: i64,
    ) {
        if let Some(opened) = self.welcome_crate(store, session, item) {
            // One whose pool the player owns whole stays, its use cancelled (`welcome_back`).
            if !opened && let Some(member) = self.members.get(&session) {
                self.cancel_interaction(session, member.entity, counter);
            }
            return;
        }
        if self.registry.experience_coin_of(session, item).is_some() {
            return self.use_experience_coin(store, session, item, counter);
        }
        if let Some(given) = self.title_item_of(session, item) {
            return self.use_title_item(store, session, (item, counter), &given);
        }
        if self.registry.adventure_item(session, item).is_some() {
            // The client asks the player and sends its YES as a request (`request_adventure`).
            return;
        }
        if self.registry.use_asks(session, item) {
            if let Some(member) = self.members.get_mut(&session) {
                member.asking = Some((item, counter));
            }
            return;
        }
        self.use_now(store, session, item, counter);
    }

    /// `session`'s player's answer to the question its client asked about its use of `item`
    /// (`libretrv_world::baits`): `SpawnEffects` on a Yes uses it ([`WorldHost::use_box`]
    /// without the question), `Cancel` on a No cancels the interaction (ours, as a refused use
    /// does). An answer for no waiting use, or for another item, is dropped.
    pub(crate) fn answer_use(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        yes: bool,
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let entity = member.entity;
        let Some((_, counter)) = member.asking.take_if(|(asked, _)| *asked == item) else {
            debug!(session = %session, yes, "an answer for no waiting use; dropped");
            return;
        };
        if yes {
            self.use_now(store, session, item, counter);
        } else {
            self.cancel_interaction(session, entity, counter);
        }
    }

    /// [`WorldHost::use_box`]'s use, the question asked or not needed.
    fn use_now(&mut self, store: &mut Store, session: SessionId, item: i64, counter: i64) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let (seed, now) = (crate::admin::roll_seed(), Instant::now());
        let prefab = self.usable_prefab(session, item);
        let used = if self.registry.gearcraft_of(session, item).is_some() {
            self.registry.use_gearcraft_item(session, item, seed, now)
        } else if let Some(effect) = self.registry.boost_of(session, item) {
            let used = self.registry.use_boost(session, item, now);
            let blocked = |events: &Vec<libretrv_world::Outgoing>| {
                (events.iter()).any(|out| matches!(out.event, WorldEvent::ConsumableBlocked { .. }))
            };
            used.inspect(|events| {
                if blocked(events) {
                    return;
                }
                self.keep_boosts(store, session, now);
                if let Some(member) = self.members.get(&session) {
                    self.doubler_put_on(store, member.account, &effect);
                }
            })
        } else if self.registry.potion_of(session, item) {
            self.registry.use_potion(session, item, now)
        } else if self.registry.bait_of(session, item).is_some() {
            self.registry.use_bait(session, item, now)
        } else if self.registry.effect_use_of(session, item) {
            self.registry.use_effect_item(session, item, now)
        } else {
            self.registry.use_ring_box(session, item, seed, now)
        };
        match used {
            Ok(events) => {
                self.route(events, None);
                if let Some(prefab) = prefab {
                    self.item_used(session, &prefab);
                }
            }
            Err(error) => {
                debug!(session = %session, %error, "a consumable's use refused");
                self.count_refused(&error);
                self.cancel_interaction(session, entity, counter);
            }
        }
    }

    /// Keeps the time left at `now` of each boost `session`'s player runs ([`BOOSTS_KEY`]), when
    /// it kept any since its join.
    /// Those whose time runs offline are kept by their ends on the wall clock
    /// ([`OFFLINE_BOOSTS_KEY`]).
    pub(crate) fn keep_boosts(&self, store: &mut Store, session: SessionId, now: Instant) {
        let account = self.members.get(&session).map(|member| member.account);
        let Some((account, left)) = account.zip(self.registry.boosts(session, now)) else {
            return;
        };
        let (offline, left): (BTreeMap<_, _>, BTreeMap<_, _>) =
            left.into_iter().partition(|(path, _)| runs_offline(path));
        let wall = self.registry.wall_ms(now);
        let ends: BTreeMap<String, i64> = (offline.into_iter())
            .map(|(path, ms)| {
                (
                    path,
                    wall.saturating_add(i64::try_from(ms).unwrap_or(i64::MAX)),
                )
            })
            .collect();
        let kept = self
            .store_extra(store, account, BOOSTS_KEY, &left)
            .and_then(|()| self.store_extra(store, account, OFFLINE_BOOSTS_KEY, &ends));
        if let Err(error) = kept {
            warn!(%error, "a player's boosts were not stored");
        }
    }

    /// Keeps the bait `session`'s player holds at `now` for its next join in this login
    /// ([`BAIT_KEY`]): written when it holds one or the row kept one of this login; nothing for a
    /// puppet or a store that did not read.
    pub(crate) fn keep_bait(&self, store: &mut Store, session: SessionId, now: Instant) {
        let Some((account, login)) =
            (self.members.get(&session)).and_then(|member| Some((member.account, member.login?)))
        else {
            return;
        };
        let bait = self.registry.kept_bait(session, now);
        let row = KeptBaitRow { login, bait };
        let kept: Option<KeptBaitRow> = self.read_extra(store, account, BAIT_KEY);
        let stale = kept.is_some_and(|kept| kept.login == login && kept.bait.is_some());
        if (row.bait.is_some() || stale)
            && let Err(error) = self.store_extra(store, account, BAIT_KEY, &row)
        {
            warn!(%error, "a player's bait was not stored");
        }
    }

    /// Puts back on `session`'s player at its join at `now` the bait it held at its last leave of
    /// this login ([`BAIT_KEY`]); nothing otherwise.
    pub(crate) fn resume_bait(
        &mut self,
        store: &mut Store,
        session: SessionId,
        now: Instant,
    ) -> Vec<libretrv_world::Outgoing> {
        let Some((account, login)) =
            (self.members.get(&session)).and_then(|member| Some((member.account, member.login?)))
        else {
            return Vec::new();
        };
        let kept: KeptBaitRow = self.stored_extra(store, account, BAIT_KEY);
        match kept.bait {
            Some(bait) if kept.login == login => self.registry.resume_bait(session, &bait, now),
            _ => Vec::new(),
        }
    }
}
