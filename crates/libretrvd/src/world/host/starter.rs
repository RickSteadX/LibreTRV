//! The tutorial's starter class pick (account.md N3).

use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::adventures::Event;
use tracing::{info, warn};

use super::WorldHost;
use crate::world::content;

/// Why a starter class pick changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum StarterRefusal {
    /// The player is in no world of this host.
    #[error("the player is in no world")]
    NotInWorld,
    /// Its account owns a class already, or classes are not owned here.
    #[error("the account picked its starter class already")]
    Picked,
    /// `SetStarterClassSelected` before any class was picked.
    #[error("no starter class was picked")]
    NotPicked,
    /// The product names no class of the class table.
    #[error("the product names no class")]
    UnknownClass,
}

impl WorldHost {
    /// `session`'s player's `UnlockStarterClass (product)`: the class `product`
    /// names granted while it waits for its pick, the player's own entity told.
    pub(crate) fn unlock_starter_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        product: &str,
    ) -> Result<(), StarterRefusal> {
        let account = (self.members.get(&session))
            .map(|member| member.account)
            .ok_or(StarterRefusal::NotInWorld)?;
        let owned = store.profile().owned_classes(account).unwrap_or_default();
        if !self.registry.classes_owned() || !owned.is_empty() {
            return Err(StarterRefusal::Picked);
        }
        let key = content::class_of_grant(&product.to_ascii_uppercase())
            .ok_or(StarterRefusal::UnknownClass)?;
        let class = (self.registry.content().classes.by_key(key))
            .map(|entry| entry.id)
            .ok_or(StarterRefusal::UnknownClass)?;
        let before = self
            .player_profile(store, session)
            .ok_or(StarterRefusal::NotInWorld)?;
        let ids = self.own_ids(self.members[&session].entity);
        // The class's featured loadout, its starter weapon in its empty weapon slot (the
        // pick's zeroed class frame left `starterweapon_candybarbarian` at slot 33, class x 6 + 3,
        // the face slot empty; the class file names that one starter item).
        let weapon = self.starter_weapon(class);
        match self
            .registry
            .grant_class(store, session, class, weapon.as_slice())
        {
            Ok(granted) => {
                self.route(granted.map(|g| g.events).unwrap_or_default(), None);
            }
            Err(error) => {
                warn!(account = %account, %error, "a starter class picked was not stored");
                return Ok(());
            }
        }
        info!(account = %account, class = key, "a new player picked its starter class");
        // The pick's `SetClass` tells the class owned, f3 false, in its switch's update, as the
        // official class frame did (no update between the pick and it).
        if self.classes.wire(class) == Some(before.active_class) {
            self.show_unlocked(store, session, (&before, &ids), (&[], &[]), false);
        }
        Ok(())
    }

    /// `session`'s player's `SetStarterClassSelected ()`: its golden thread's `starterclass` step
    /// completes once it owns a class.
    pub(crate) fn starter_class_selected(&mut self, store: &mut Store, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let owned = store.profile().owned_classes(account).unwrap_or_default();
        if owned.is_empty() {
            self.count_refused(&StarterRefusal::NotPicked);
            info!(account = %account, "SetStarterClassSelected before any class was picked; ignored");
            return;
        }
        self.adventure_event(session, &Event::StarterClassChosen);
    }
}
