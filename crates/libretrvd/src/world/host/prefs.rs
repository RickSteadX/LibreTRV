//! The flags a player's client sets and trvd keeps between logins ([`ClientFlags`]): its tutorial
//! steps (`SetTriggeredByIndex (int index, bool on)` on 0x1FE: bit `index` of f0, FACT
//! `FUN_1407b5f40`), its flagged achievements (`SetFlaggedAchievement (int n)`: bit `n` of the
//! entity's owner-only s1 f22, FACT `FUN_1408d0a70`) and whether its weapons show while it rides
//! (`SetWeaponsVisible (bool)` on 0xA2: f3, which hides a rider's weapon slot when false, FACT
//! `FUN_140771b00`). Each is kept under [`CLIENT_FLAGS_KEY`], told to the player's own entity as
//! the official server told the tutorial's (OBSERVED na: the own 0x1FE `{0: mask}` 105 ms after the
//! event), the weapons' to the others too, and shown in its entity from the next entry. A change
//! that changes nothing tells nobody. Steam achievements are never unlocked (owner decision 7,
//! ours: `UNLOCK_ACHIEVEMENT` would touch real Steam accounts); f22 is all trvd keeps of them.

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, Delta, UpdateBuilder, Val, wires};
use libretrv_store::{Store, StoreError};
use libretrv_world::SessionId;

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{ClientFlags, TUTORIAL_COMPONENT};
use crate::world::net_event::{self, Param};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's [`ClientFlags`].
pub(crate) const CLIENT_FLAGS_KEY: &str = "client_flags";

/// A flag a client set, as its event says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlagChange {
    /// A tutorial step's bit, on or off.
    TutorialStep(u32, bool),
    /// An achievement flagged.
    FlaggedAchievement(u32),
    /// The weapons shown, or not, while riding.
    WeaponsVisible(bool),
}

impl FlagChange {
    /// The change `name` with `params` asks; `None` for another event, another layout or a bit
    /// past an int64's 64.
    pub(crate) fn of(name: &str, params: &[Param]) -> Option<Self> {
        let bit = |param: &Param| {
            param
                .as_i64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n < 64)
        };
        match (name, params) {
            (net_event::SET_TRIGGERED_BY_INDEX, [index, on, ..]) => {
                Some(Self::TutorialStep(bit(index)?, on.as_i64()? != 0))
            }
            (net_event::SET_FLAGGED_ACHIEVEMENT, [n, ..]) => {
                Some(Self::FlaggedAchievement(bit(n)?))
            }
            (net_event::SET_WEAPONS_VISIBLE, [on, ..]) => {
                Some(Self::WeaponsVisible(on.as_i64()? != 0))
            }
            _ => None,
        }
    }

    /// `flags` with the change made.
    fn applied(self, mut flags: ClientFlags) -> ClientFlags {
        match self {
            Self::TutorialStep(index, on) if on => flags.tutorial |= 1 << index,
            Self::TutorialStep(index, _) => flags.tutorial &= !(1 << index),
            Self::FlaggedAchievement(n) => flags.flagged |= 1 << n,
            Self::WeaponsVisible(on) => flags.weapons_visible = on,
        }
        flags
    }

    /// The `WORLD_ENTITY_UPDATE` of `entity` that shows the changed field of `flags`.
    fn update(self, entity: u64, flags: &ClientFlags) -> RawMessage {
        const IN_SCHEMA: &str = "the client flags' fields are in the component schema";
        let mut run = UpdateBuilder::new();
        match self {
            Self::TutorialStep(..) => {
                let mut delta = Delta::new(TUTORIAL_COMPONENT).expect(IN_SCHEMA);
                delta.set(0, Val::I64(flags.tutorial)).expect(IN_SCHEMA);
                run.push_delta(&delta);
            }
            Self::FlaggedAchievement(_) => {
                let mut own = Body::new(wires::ENTITY).expect(IN_SCHEMA);
                own.set_in(1, 22, Val::I64(flags.flagged)).expect(IN_SCHEMA);
                run.push(&own);
            }
            Self::WeaponsVisible(on) => {
                let mut delta = Delta::new(wires::CONVEYANCE).expect(IN_SCHEMA);
                delta.set(3, Val::Bool(on)).expect(IN_SCHEMA);
                run.push_delta(&delta);
            }
        }
        protocol::entity_update(entity, &[run.bytes()])
    }
}

impl WorldHost {
    /// `session`'s player's client set a flag (module docs): kept, told, and stored.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses the write; the member keeps the flag anyway.
    pub(crate) fn client_flag(
        &mut self,
        store: &mut Store,
        session: SessionId,
        change: FlagChange,
    ) -> Result<(), StoreError> {
        let Some(member) = self.members.get_mut(&session) else {
            return Ok(());
        };
        let flags = change.applied(member.flags);
        if flags == member.flags {
            return Ok(());
        }
        member.flags = flags;
        let (entity, account) = (member.entity, member.account);
        let update = change.update(entity.0, &flags);
        if matches!(change, FlagChange::WeaponsVisible(_)) {
            self.deliver_to_mates(session, std::slice::from_ref(&update), Delivery::Reliable);
        }
        self.deliver_frame(session, vec![update], Delivery::Reliable);
        self.store_extra(store, account, CLIENT_FLAGS_KEY, &flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_take_and_drop_their_bits() {
        let step = |index, on| FlagChange::TutorialStep(index, on);
        let flags = step(1, true).applied(ClientFlags::default());
        assert_eq!(flags.tutorial, 2);
        assert_eq!(step(5, true).applied(flags).tutorial, 0b10_0010);
        assert_eq!(step(1, false).applied(flags).tutorial, 0);
        let flagged = FlagChange::FlaggedAchievement(63).applied(flags);
        assert_eq!(flagged.flagged, i64::MIN);
        let params = [Param::Int(1), Param::Uint(1)];
        assert_eq!(
            FlagChange::of(net_event::SET_TRIGGERED_BY_INDEX, &params),
            Some(step(1, true))
        );
        let past = [Param::Int(64), Param::Uint(1)];
        assert_eq!(
            FlagChange::of(net_event::SET_TRIGGERED_BY_INDEX, &past),
            None
        );
        let shown = [Param::Uint(1)];
        assert_eq!(
            FlagChange::of(net_event::SET_WEAPONS_VISIBLE, &shown),
            Some(FlagChange::WeaponsVisible(true))
        );
        // The official answer's bytes (OBSERVED na): 0x1FE {0: 2}.
        let update = step(1, true).update(9, &flags);
        let bytes = update
            .field(1)
            .and_then(|field| field.value.as_bytes())
            .unwrap();
        let tail = [0xfe, 0x03, 0x0a, 0x06, 2, 0, 0, 0, 0, 0, 0, 0, 0x1e];
        assert!(bytes.windows(tail.len()).any(|w| w == tail), "{bytes:02x?}");
    }
}
