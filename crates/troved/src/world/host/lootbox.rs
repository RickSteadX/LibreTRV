//! A player's lockbox open (lootbox design section 2): each OPEN or Use Key of the LOOT BOX
//! window, `Upgrade (int rule kind)` on the box, which trove-world answers
//! ([`trove_world::Registry::open_box`]; the encode table's `LockboxRefused` and `LockboxOpened`
//! rows), with the player's karma ([`KARMA_KEY`]), read at the join and kept with each open that
//! changes it. A ring box's use (design section 8; [`WorldHost::use_box`]) has no window.

use std::time::Instant;

use tracing::{debug, warn};
use trove_store::Store;
use trove_world::InventoryError;
use trove_world::lootbox::Karma;

use super::{Delivery, SessionId, WorldHost};
use crate::protocol;

/// The key of `profile_meta`'s `extra` under which troved keeps a player's lockbox karma: an
/// object from the box's path to its count ([`Karma`]; lootbox design section 6).
pub(crate) const KARMA_KEY: &str = "lootbox_karma";

impl WorldHost {
    /// `session`'s player's open of its lockbox `item` in the container of registry index
    /// `container` with the box's rule of `kind`. A karma that did not read at the join counts
    /// from nothing and is not stored, so the stored counts stay.
    ///
    /// # Errors
    ///
    /// The [`InventoryError`] why nothing is answered.
    pub(crate) fn open_box(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        container: u32,
        kind: i64,
    ) -> Result<(), InventoryError> {
        let member = self.members.get_mut(&session);
        let member = member.ok_or(InventoryError::NotInWorld)?;
        let account = member.account;
        let mut unread = Karma::new();
        let karma = member.karma.as_mut().unwrap_or(&mut unread);
        let before = karma.clone();
        let seed = crate::admin::roll_seed();
        let events = self
            .registry
            .open_box(session, item, container, kind, karma, seed)?;
        let changed = *karma != before;
        let kept = self.members.get(&session);
        let kept = kept.and_then(|member| member.karma.as_ref());
        if changed
            && let Some(karma) = kept
            && let Err(error) = self.store_extra(store, account, KARMA_KEY, karma)
        {
            warn!(%error, "a lockbox's karma was not stored");
        }
        self.route(events, None);
        Ok(())
    }

    /// `session`'s player's use of its ring box `item` with its interaction `counter`
    /// ([`trove_world::Registry::use_ring_box`]); a use refused cancels the interaction, to the
    /// player and the others, as an interaction troved does not serve.
    pub(crate) fn use_box(&mut self, session: SessionId, item: i64, counter: i64) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let seed = crate::admin::roll_seed();
        match self
            .registry
            .use_ring_box(session, item, seed, Instant::now())
        {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => {
                debug!(session = %session, %error, "a ring box's use refused");
                let cancel = protocol::cancel_interaction(entity.0, counter);
                self.deliver_frame(session, vec![cancel.clone()], Delivery::Lossy);
                for other in self.world_mates(session) {
                    self.deliver_frame(other, vec![cancel.clone()], Delivery::Lossy);
                }
            }
        }
    }
}
