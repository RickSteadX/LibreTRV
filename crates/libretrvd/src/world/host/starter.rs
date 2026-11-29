//! The tutorial's starter class pick (account.md N3, tutorial.md T5).
//!
//! A new account that begins in the tutorial (`world.tutorial`) enters its tutorial world owning
//! no class: it shows the configured starter class at level 0 with 0x14 f3 true, and the client
//! opens its class picker on the `PLAYERCLASS` book when the golden thread tracks the `starterclass`
//! step (FACT `FUN_1403c28e0`; OBSERVED, the new-account capture's entry). The pick comes as one
//! batch on the own 0x14 (field 4 = 10, OBSERVED 00:27.449):
//!
//! | Client event | Answer |
//! |---|---|
//! | `UnlockStarterClass (string product)`, `PLAYERCLASS_<class>` | the class granted, as a class row (so its `PLAYERCLASS_*` entitlement in 0xA6 f8), with its featured loadout, the class file's starter weapon at class x 6 + 3; for the class shown already, the own entity's change (the class owned, f3 false) |
//! | `SetClass (int class, uint)` | the class switch as any (`crate::world::game`), whose update tells the class owned and f3 false |
//! | `SetStarterClassSelected ()` | the golden thread's `starterclass` step completes ([`Event::StarterClassChosen`]) |
//!
//! Any class of the class table is taken (ours: trvd's `PLAYERCLASS` book lists every class; the
//! official book is masked in the capture, and the free class coin offered five). An account
//! that owns a class already is refused: the pick is made once.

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
    /// `session`'s player's `UnlockStarterClass (product)` (module docs): the class `product`
    /// names granted while it waits for its pick, the own entity told.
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
        // The class's featured loadout, its starter weapon in its empty weapon slot (OBSERVED: the
        // pick's zeroed class frame left `starterweapon_candybarbarian` at slot 33, class x 6 + 3,
        // the face slot empty; FACT the class file names that one starter item).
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
        // official class frame did (OBSERVED: no update between the pick and it). A pick of the
        // class shown already switches nothing, so it is told here. Telling a pick of another
        // class here would show the shown class owned first, and the client's HUD then kept its
        // name (OBSERVED on the rig).
        if self.classes.wire(class) == Some(before.active_class) {
            self.show_unlocked(store, session, (&before, &ids), (&[], &[]), false);
        }
        Ok(())
    }

    /// `session`'s player's `SetStarterClassSelected ()`: its golden thread's `starterclass` step
    /// completes once it owns a class (module docs).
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
