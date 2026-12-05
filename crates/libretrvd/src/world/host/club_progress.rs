//! The world host's part of club progress (`libretrv_world::clubs` modules `log` and `xp`): what
//! its players do that a club logs or that raises a club, posted to the club service
//! (`crate::clubs::serve_posts`), which writes it and tells the members; and a member's power
//! rank, noted at its world entry.
//!
//! - A club adventure taken in a club's world is that club's ([`Held::club`]); its completion
//!   posts its experience, the player's ClubExperienceBoost with it, and the service's answer
//!   counts metric 50 ClubXPGained ([`WorldHost::count_club_experience`]).
//! - A move into or out of a club chest logs 14 or 15, an officer chest's 16 or 17, the item's
//!   name key in the text and the count moved (FACT the types, `FUN_14059af90`; OBSERVED the
//!   fields, research3 §3).

use libretrv_store::Store;
use libretrv_world::adventures::{Completion, Held};
use libretrv_world::chests::{ChestKind, ChestMove};
use libretrv_world::clubs::{ClubId, LogEntry, LogKind};
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, warn};

use super::WorldHost;
use crate::clubs::ClubPost;

/// A club chest move to log once it went through.
pub(super) struct ChestLog {
    club: ClubId,
    entry: LogEntry,
}

impl WorldHost {
    /// Sends the club log entries and experience to `posts` (`crate::clubs::serve_posts`).
    pub(crate) fn set_club_posts(&mut self, posts: tokio::sync::mpsc::UnboundedSender<ClubPost>) {
        self.club_posts = Some(posts);
    }

    /// Posts `post` to the club service; whether it went.
    fn post_club(&self, post: ClubPost) -> bool {
        let sent = (self.club_posts.as_ref()).is_some_and(|posts| posts.send(post).is_ok());
        if !sent {
            debug!("a club post found no club service");
        }
        sent
    }

    /// Logs `entries` in `club`'s log (the log API for a world host's acts).
    pub(crate) fn club_log(&self, club: ClubId, entries: Vec<LogEntry>) -> bool {
        self.post_club(ClubPost::Log { club, entries })
    }

    /// Tells `club`'s online members its state again, after a change of the book's made here.
    pub(crate) fn club_state_told(&self, club: ClubId) -> bool {
        self.post_club(ClubPost::State { club })
    }

    /// The club whose world `session`'s player is in; `None` outside one.
    fn club_here(&self, session: SessionId) -> Option<ClubId> {
        let world = self.registry.world_of(session)?;
        self.registry.instance(world)?.club()
    }

    /// Marks the club adventure `held` that `session`'s player just took with the club whose
    /// world it was taken in (module docs).
    pub(super) fn club_of_adventure(&self, session: SessionId, held: &mut Held) {
        use libretrv_content::tables::activity_category::{CLUB, CLUB_GUEST};
        if matches!(held.category, CLUB | CLUB_GUEST) {
            held.club = self.club_here(session).map_or(0, |club| club.0);
        }
    }

    /// Posts the experience of `done`, a club adventure `session`'s player completed, to its
    /// club, raised by the player's ClubExperienceBoost (module docs).
    pub(super) fn club_adventure_done(&self, session: SessionId, done: &Completion) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        if done.club == 0 || done.experience <= 0 || !done.paid {
            return;
        }
        let boost = self.registry.stats(session).map_or(0.0, |sheet| {
            let at = libretrv_world::stats::NAMES
                .iter()
                .position(|name| *name == "ClubExperienceBoost");
            at.map_or(0.0, |at| sheet.value(at))
        });
        let data = self.registry.content().data.clubs().experience;
        let amount = data.boosted(done.experience, boost);
        let club = ClubId(done.club);
        self.post_club(ClubPost::Experience {
            club,
            by: account,
            amount,
        });
    }

    /// What a club chest move of `session`'s player into or out of `chest` logs once it goes
    /// through (module docs); `None` for a community chest or an item not found.
    pub(super) fn chest_log(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
        request: &ChestMove,
    ) -> Option<ChestLog> {
        let kind = self.registry.chest_kind(session, chest)?;
        let club = self.club_here(session)?;
        let account = self.members.get(&session)?.account;
        let (prefab, count, deposit) = match *request {
            ChestMove::Deposit {
                from, at, count, ..
            } => {
                let inventory = self.registry.inventory(session)?;
                let slot = inventory.container(from)?.get(at)?;
                (slot.item.prefab.clone(), count, true)
            }
            ChestMove::Withdraw { at, count, .. } => {
                let world = self.registry.world_of(session)?;
                let held = match self.registry.club_chest_held(store, world, kind) {
                    Ok(held) => held?,
                    Err(error) => {
                        warn!(%error, "a club chest could not be read for its log");
                        return None;
                    }
                };
                (held.get(at)?.item.prefab.clone(), count, false)
            }
        };
        let line = match (kind, deposit) {
            (ChestKind::Club, true) => LogKind::ChestItemAdded,
            (ChestKind::Club, false) => LogKind::ChestItemRemoved,
            (ChestKind::Officer, true) => LogKind::OfficerChestItemAdded,
            (ChestKind::Officer, false) => LogKind::OfficerChestItemRemoved,
            (ChestKind::Community, _) => return None,
        };
        let items = &self.registry.content().items;
        let name = items.get(&prefab).map(|item| item.name_key.clone())?;
        let now = self.registry.wall_ms(std::time::Instant::now());
        let entry = line.at(now).by(account).count(count.into()).text(name);
        Some(ChestLog { club, entry })
    }

    /// Logs a club chest move that went through ([`WorldHost::chest_log`]).
    pub(super) fn chest_logged(&self, logged: Option<ChestLog>) {
        if let Some(ChestLog { club, entry }) = logged {
            self.club_log(club, vec![entry]);
        }
    }

    /// Notes `session`'s player's power rank in its clubs at its world entry: the book's
    /// members and the store's (`libretrv_store::Clubs::seen`), not audited.
    pub(crate) fn club_member_seen(&self, store: &mut Store, session: SessionId) {
        let (Some(clubs), Some(member)) = (&self.clubs, self.members.get(&session)) else {
            return;
        };
        let Some(power_rank) = self.registry.power_rank(session) else {
            return;
        };
        let account = member.account;
        let mut book = clubs
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !book.seen(account, Some(power_rank), None) {
            return;
        }
        drop(book);
        if let Err(error) = store.clubs().seen(account, Some(power_rank), None) {
            warn!(%error, "a member's power rank could not be stored");
        }
    }
}
