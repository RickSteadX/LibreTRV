//! World likes and the own world log, 0x114 (`crate::protocol`'s `world_log` module).
//!
//! A Homeworld Heart's use in a club's world likes that world, or unlikes it when the player likes
//! it already (FACT, the heart's interaction `FUN_14071f5e0`). A like is stored
//! (libretrv-store's `likes`) and answered, in the observed order, with `LikeStatusChanged` on the
//! heart, the world's definition with its new like count to everyone in it, and the liker's 0x114
//! with the world among its favourites (OBSERVED 2). `AddToFavorites ()` likes the world the
//! player stands in, as the heart's use does; `RemoveFromFavorites (world)`, the heart's unlike and
//! the Liked Worlds window's delete, unlikes it wherever the player is. The window's GO TO WORLD is
//! `SD_JOIN_WORLD {0: 4, 2: world}` (FACT, `FUN_1403684c0`), which `crate::travel` serves.
//!
//! A refusal is told as its official text: `$WorldLike_Error_DuplicateLike`,
//! `$WorldLike_Error_LikeNotFoundToRemove` and `$WorldLike_Error_Throttled` (FACT, the install's
//! texts), the last for an unlike within [`UNLIKE_WINDOW_MS`] of the one before (ours: the window
//! is the official server's own).
//!
//! At each world entry the history gains the world (FACT, `FUN_1407ff790`), kept in the profile's
//! extra, and the player is told its history and favourites, the favourites' f5 now (OBSERVED at
//! the login). Hubs, tutorials, runs, games and cornerstones are left out of the history (ours:
//! the authority skips the worlds a flag marks, UNKNOWN which).

use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, UpdateBuilder};
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::{EntityId, SessionId};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use super::{Delivery, WorldHost};
use crate::protocol::{self, LogEntry};

/// The Homeworld Heart's interactive object (OBSERVED, cl).
const HEART: &str = "placeable/homeworldheart_interactive";

/// The profile extra holding the world history (ours).
const HISTORY_KEY: &str = "world_history";

/// The profile extra holding when the account last unliked a world, Unix ms (ours).
const UNLIKED_KEY: &str = "world_unliked_at";

/// How long after an unlike another is refused `$WorldLike_Error_Throttled` (ours).
pub(crate) const UNLIKE_WINDOW_MS: i64 = 30_000;

/// Why a like or an unlike was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LikeRefusal {
    /// A like outside a club's world.
    NotClubWorld,
    /// A like of a world the account likes already.
    Duplicate,
    /// An unlike of a world the account does not like.
    NotFound,
    /// An unlike too soon after the one before.
    Throttled,
    /// The store did not answer.
    Store,
}

impl LikeRefusal {
    /// The text the player is shown, if any.
    fn key(self) -> Option<&'static str> {
        match self {
            Self::NotClubWorld => None,
            Self::Duplicate => Some("$WorldLike_Error_DuplicateLike"),
            Self::NotFound => Some("$WorldLike_Error_LikeNotFoundToRemove"),
            Self::Throttled => Some("$WorldLike_Error_Throttled"),
            Self::Store => Some("$WorldLike_Error_Generic"),
        }
    }
}

/// One world of the history, as the profile's extra keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Visit {
    /// Its key in 0x114's f0.
    key: u64,
    /// The world on the wire.
    world: i64,
    /// Its name.
    name: String,
    /// When it was entered, Unix ms.
    at: i64,
}

/// `history` with `world` (named `name`) entered at `at`: its old entry out, the new one after the
/// last key, the oldest dropped past [`protocol::HISTORY_LENGTH`] (FACT, `FUN_1407ff790`).
fn visited(mut history: Vec<Visit>, world: i64, name: String, at: i64) -> Vec<Visit> {
    history.retain(|visit| visit.world != world);
    let key = history.iter().map(|visit| visit.key + 1).max().unwrap_or(0);
    history.push(Visit {
        key,
        world,
        name,
        at,
    });
    let over = history.len().saturating_sub(protocol::HISTORY_LENGTH);
    history.drain(..over);
    history
}

impl WorldHost {
    /// The own 0x114 of `session`'s player, entering `world`: its history, `world` added and
    /// stored, and its favourites (module docs); `None` while both are empty.
    pub(super) fn world_log_at_join(
        &mut self,
        store: &mut Store,
        session: SessionId,
        world: WorldId,
    ) -> Option<RawMessage> {
        let (account, entity) = self.account_entity(session)?;
        let now = self.registry.wall_ms(Instant::now());
        let mut history = self.read_extra::<Vec<Visit>>(store, account, HISTORY_KEY);
        if let (Some(old), Some((wire, name))) = (history.take(), self.history_name(world)) {
            let new = visited(old, wire, name, now);
            let value = serde_json::json!(new);
            if let Err(error) = store
                .profile()
                .set_extras(account, &[(HISTORY_KEY, &value)])
            {
                warn!(%error, "a player's world history was not stored");
            }
            history = Some(new);
        }
        let history: Vec<(u64, LogEntry)> = (history.unwrap_or_default().into_iter())
            .map(|visit| {
                let entry = LogEntry {
                    world: visit.world,
                    name: visit.name,
                    at: visit.at,
                    club_name: String::new(),
                    club: 0,
                    seen: 0,
                };
                (visit.key, entry)
            })
            .collect();
        let favourites = self.favourites(store, account, now).unwrap_or_default();
        if history.is_empty() && favourites.is_empty() {
            // The entry sent 0x114 at its defaults, which this would only repeat.
            return None;
        }
        let delta = protocol::world_log_at_join(&history, &favourites);
        let delta = delta
            .inspect_err(|error| warn!(%error, "a player's world log was not built"))
            .ok()?;
        Some(own_update(entity, &delta))
    }

    /// `world`'s id on the wire and the name its history entry shows, `None` for a world the
    /// history leaves out (module docs).
    fn history_name(&self, world: WorldId) -> Option<(i64, String)> {
        let instance = self.registry.instance(world)?;
        let row = instance.world();
        let name = match row.kind {
            WorldKind::Hub
            | WorldKind::GeodeHub
            | WorldKind::Tutorial
            | WorldKind::Run
            | WorldKind::Minigame
            | WorldKind::Cornerstone => return None,
            _ => self
                .club_names(world)
                .map_or_else(|| row.name.clone(), |(_, name, _)| name),
        };
        Some((protocol::wire_world_id(world.0), name))
    }

    /// The live club whose world is `world`: its id, its world's name and its name.
    fn club_names(&self, world: WorldId) -> Option<(i64, String, String)> {
        let book = self.clubs.as_ref()?.read();
        let book = book.unwrap_or_else(std::sync::PoisonError::into_inner);
        let club = book.club(book.club_of_world(world)?)?;
        Some((club.id.0, club.world_name().to_owned(), club.name.clone()))
    }

    /// The favourites of `account` as 0x114 shows them, seen `now`: each liked world of a live
    /// club, `None` when the store does not read.
    fn favourites(&self, store: &mut Store, account: AccountId, now: i64) -> Option<Vec<LogEntry>> {
        let liked = store.likes().liked(account);
        let liked = liked
            .inspect_err(|error| warn!(%error, "a player's liked worlds did not read"))
            .ok()?;
        let entries = liked.into_iter().filter_map(|(world, at)| {
            let (club, name, club_name) = self.club_names(world)?;
            Some(LogEntry {
                world: protocol::wire_world_id(world.0),
                name,
                at,
                club_name,
                club,
                seen: now,
            })
        });
        Some(entries.collect())
    }

    /// Whether `subject` is a Homeworld Heart in the club's world of `session`'s player: its use
    /// likes the world or unlikes it (module docs); a refused one is told and cancelled.
    pub(super) fn heart_interaction(
        &mut self,
        store: &mut Store,
        session: SessionId,
        subject: i64,
        counter: i64,
    ) -> bool {
        let Some((world, heart)) = self.heart_at(session, subject) else {
            return false;
        };
        let Some((account, entity)) = self.account_entity(session) else {
            return true;
        };
        let liked = store.likes().liked(account);
        let liked = liked.map(|liked| liked.iter().any(|(at, _)| *at == world));
        let answer = match liked {
            Ok(false) => self.like(store, session, Some(heart)),
            Ok(true) => self.unlike(store, session, world, Some(heart)),
            Err(error) => {
                warn!(%error, "a player's liked worlds did not read");
                self.refuse_like(session, LikeRefusal::Store);
                Err(LikeRefusal::Store)
            }
        };
        if answer.is_err() {
            self.cancel_interaction(session, entity, counter);
        }
        true
    }

    /// The world and the heart `subject` names, a Homeworld Heart of the club's world of
    /// `session`'s player.
    fn heart_at(&self, session: SessionId, subject: i64) -> Option<(WorldId, EntityId)> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        instance.club()?;
        let named = EntityId(u64::try_from(subject).ok()?);
        let heart = instance.objects().find(|object| {
            object.entity == Some(named) && object.path.eq_ignore_ascii_case(HEART)
        })?;
        Some((world, heart.entity?))
    }

    /// `AddToFavorites ()` of `session`'s player: a like of the club's world it stands in.
    pub(crate) fn add_to_favorites(&mut self, store: &mut Store, session: SessionId) {
        let _ = self.like(store, session, None);
    }

    /// `RemoveFromFavorites (world)` of `session`'s player: an unlike of `wire`, a world on the
    /// wire, wherever the player stands.
    pub(crate) fn remove_from_favorites(
        &mut self,
        store: &mut Store,
        session: SessionId,
        wire: i64,
    ) {
        let local = wire
            .checked_neg()
            .and_then(|id| id.checked_sub(protocol::WIRE_WORLD_ID_OFFSET))
            .filter(|id| *id >= 0);
        match local {
            Some(world) => {
                let _ = self.unlike(store, session, WorldId(world), None);
            }
            None => self.refuse_like(session, LikeRefusal::NotFound),
        }
    }

    /// `session`'s player likes the club's world it stands in, at its heart `heart` if a heart's
    /// use (module docs).
    fn like(
        &mut self,
        store: &mut Store,
        session: SessionId,
        heart: Option<EntityId>,
    ) -> Result<(), LikeRefusal> {
        let answer = self.liked(store, session, heart);
        if let Err(refusal) = answer {
            self.refuse_like(session, refusal);
        }
        answer
    }

    fn liked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        heart: Option<EntityId>,
    ) -> Result<(), LikeRefusal> {
        let (account, _) = self.account_entity(session).ok_or(LikeRefusal::Store)?;
        let world = self.registry.world_of(session).ok_or(LikeRefusal::Store)?;
        let (club, name, club_name) = self.club_names(world).ok_or(LikeRefusal::NotClubWorld)?;
        let now = self.registry.wall_ms(Instant::now());
        match store.likes().like(account, world, now) {
            Ok(true) => {}
            Ok(false) => return Err(LikeRefusal::Duplicate),
            Err(error) => {
                warn!(%error, "a like was not stored");
                return Err(LikeRefusal::Store);
            }
        }
        debug!(session = %session, world = %world, "a club world liked");
        let wire = protocol::wire_world_id(world.0);
        let entry = LogEntry {
            world: wire,
            name,
            at: now,
            club_name,
            club,
            seen: now,
        };
        let count = self.favourite_count(store, account);
        let update = protocol::favourite_added(&entry, count);
        self.like_changed(store, session, (world, heart), true, update);
        Ok(())
    }

    /// `session`'s player unlikes `world`, at its heart `heart` if a heart's use (module docs).
    fn unlike(
        &mut self,
        store: &mut Store,
        session: SessionId,
        world: WorldId,
        heart: Option<EntityId>,
    ) -> Result<(), LikeRefusal> {
        let answer = self.unliked(store, session, world, heart);
        if let Err(refusal) = answer {
            self.refuse_like(session, refusal);
        }
        answer
    }

    fn unliked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        world: WorldId,
        heart: Option<EntityId>,
    ) -> Result<(), LikeRefusal> {
        let (account, _) = self.account_entity(session).ok_or(LikeRefusal::Store)?;
        let now = self.registry.wall_ms(Instant::now());
        let last: i64 = self
            .read_extra(store, account, UNLIKED_KEY)
            .ok_or(LikeRefusal::Store)?;
        if last != 0 && (0..UNLIKE_WINDOW_MS).contains(&(now - last)) {
            return Err(LikeRefusal::Throttled);
        }
        match store.likes().unlike(account, world) {
            Ok(true) => {}
            Ok(false) => return Err(LikeRefusal::NotFound),
            Err(error) => {
                warn!(%error, "an unlike was not stored");
                return Err(LikeRefusal::Store);
            }
        }
        let value = serde_json::json!(now);
        if let Err(error) = store
            .profile()
            .set_extras(account, &[(UNLIKED_KEY, &value)])
        {
            warn!(%error, "an unlike's time was not stored");
        }
        debug!(session = %session, world = %world, "a club world unliked");
        let count = self.favourite_count(store, account);
        let update = protocol::favourite_removed(protocol::wire_world_id(world.0), count);
        self.like_changed(store, session, (world, heart), false, update);
        Ok(())
    }

    /// How many worlds `account` likes now.
    fn favourite_count(&self, store: &mut Store, account: AccountId) -> usize {
        let liked = store.likes().liked(account);
        liked.map(|liked| liked.len()).unwrap_or_default()
    }

    /// Tells a like (`liked`) or an unlike of `world` by `session`'s player, at `heart` if a heart's
    /// use, in the observed order: `LikeStatusChanged` on the heart, the world's definition to
    /// everyone in it when it is here, and the player's 0x114 `update`.
    fn like_changed(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (world, heart): (WorldId, Option<EntityId>),
        liked: bool,
        update: Result<Delta, libretrv_entity::BuildError>,
    ) {
        let Some((_, entity)) = self.account_entity(session) else {
            return;
        };
        let mut frame = Vec::new();
        if let Some(heart) = heart {
            frame.push(protocol::like_status_changed(heart.0, entity.0, liked));
        }
        let likes = store.likes().count(world);
        let likes = likes.inspect_err(|error| warn!(%error, "a world's likes did not read"));
        let zones = super::terraform::terraformed_of(&self.registry, world);
        let now = Instant::now();
        let definition =
            (likes.ok()).and_then(|likes| self.terraformed_definition(world, &zones, likes, now));
        if let Some(definition) = &definition {
            for other in self.sessions_in(world) {
                if other != session {
                    self.deliver_frame(other, vec![definition.clone()], Delivery::Reliable);
                }
            }
        }
        if self.registry.world_of(session) == Some(world) {
            frame.extend(definition);
        }
        match update {
            Ok(delta) => frame.push(own_update(entity, &delta)),
            Err(error) => warn!(%error, "a player's favourites were not told"),
        }
        self.deliver_frame(session, frame, Delivery::Reliable);
    }

    /// Tells `session`'s player the refusal `refusal`, and counts it.
    fn refuse_like(&mut self, session: SessionId, refusal: LikeRefusal) {
        debug!(session = %session, ?refusal, "a like or unlike refused");
        self.count_refused(&refusal);
        if let Some(key) = refusal.key() {
            let args = match refusal {
                LikeRefusal::Store => vec!["0".to_owned()],
                _ => Vec::new(),
            };
            let notice = protocol::clubs::club_notice(key, &args);
            self.deliver_frame(session, vec![notice], Delivery::Reliable);
        }
    }

    /// The account and own entity of `session`'s player.
    fn account_entity(&self, session: SessionId) -> Option<(AccountId, EntityId)> {
        let member = self.members.get(&session)?;
        Some((member.account, member.entity))
    }
}

/// `WORLD_ENTITY_UPDATE` of the own entity `entity` with `delta`.
fn own_update(entity: EntityId, delta: &Delta) -> RawMessage {
    let mut update = UpdateBuilder::new();
    update.push_delta(delta);
    protocol::entity_update(entity.0, &[update.bytes()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_keeps_ten_worlds_each_once_the_last_entered_last() {
        let mut history = Vec::new();
        for world in 0..12 {
            history = visited(history, -world, format!("w{world}"), world);
        }
        history = visited(history, -5, "w5".into(), 99);
        let worlds: Vec<i64> = history.iter().map(|visit| visit.world).collect();
        assert_eq!(worlds, [-2, -3, -4, -6, -7, -8, -9, -10, -11, -5]);
        assert_eq!(history.last().map(|visit| visit.key), Some(12));
    }
}
