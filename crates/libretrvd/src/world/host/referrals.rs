//! Refer-A-Friend (docs/flows.md "Referrals"). An invite an admin made with an inviter
//! (`trvctl invite create --inviter`) records each account it signs up as that account's referral
//! (libretrv-store's `auth`). A referral counts once its player first reaches data/rewards.yaml's
//! `codes.referral_mastery` in TRV mastery (WIKI Mastery Rank 20; FACT mastery level 20's rewards
//! name the claim `TROVE_REFERRAL_TRIGGER`), checked wherever a TRV level's rewards pay
//! ([`WorldHost::pay_mastery`]), the join's too. The inviter's own 0xA6 f11 holds its count (FACT,
//! the badge window's "{0}/{1} referrals", `FUN_14060e670`), at its entry and at each count; its
//! `referral_badge` tiers (`referafriend` 1, 3, 5, 10, 30, FACT) pay their Elder Dragon rewards as
//! every badge's do (`super::badges`).

use libretrv_store::{AccountId, Store};
use tracing::{debug, warn};

use super::{Delivery, WorldHost};
use crate::broadcasts::Shout;
use crate::protocol;
use crate::world::content::RewardsData;

impl WorldHost {
    /// `account` at TRV mastery `level`: its referral counts from now on when `level` reaches the
    /// data's, once, and its inviter is told, here or through the shouts in its own host.
    pub(super) fn count_referral(&mut self, store: &mut Store, account: AccountId, level: u32) {
        if level < RewardsData::builtin().codes.referral_mastery {
            return;
        }
        let now = time::OffsetDateTime::now_utc();
        let inviter = match store.auth().count_referral(account, now) {
            Ok(Some(inviter)) => inviter,
            Ok(None) => return,
            Err(error) => {
                warn!(%error, "a referral did not count; it counts at the next level or join");
                return;
            }
        };
        match (&self.shouts, self.session_of_account(inviter)) {
            (Some(shouts), None) => shouts.shout(Shout::Referred { inviter }),
            _ => self.referral_counted(store, inviter),
        }
    }

    /// `inviter`'s referrals counted anew: its player, when in a world here, gets the count in its
    /// own 0xA6 f11 and its badges are due.
    pub(crate) fn referral_counted(&mut self, store: &mut Store, inviter: AccountId) {
        let Some(session) = self.session_of_account(inviter) else {
            return;
        };
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let counted = store.auth().referrals_counted(inviter);
        match counted.map(|count| protocol::referrals_update(own, count)) {
            Ok(Ok(update)) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Ok(Err(error)) => warn!(%error, "a referral count could not be told"),
            Err(error) => debug!(%error, "a referral count did not read"),
        }
        self.badges_due(session);
    }

    /// `account`'s referrals counted, for its entry's 0xA6 f11; 0 when they do not read.
    pub(super) fn referrals_shown(&self, store: &mut Store, account: AccountId) -> u32 {
        store
            .auth()
            .referrals_counted(account)
            .unwrap_or_else(|error| {
                warn!(%error, "a player's referrals did not read; its entry shows none");
                0
            })
    }
}
