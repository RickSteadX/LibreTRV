//! The admin methods of renames (`crate::renames`): `account.rename` and
//! `account.reclaim_names`, each audited by the store.

use libretrv_admin::results::{Reclaimed, Renamed};
use libretrv_admin::{AdminError, RECLAIM_DAYS_DEFAULT, ReclaimParams, RenameParams, to_result};
use libretrv_store::{Actor, NameRefusal};
use serde_json::Value;
use time::{Duration, OffsetDateTime};

use super::{Backend, JobError, label};

impl Backend {
    /// `account.rename`: the name set by the game's rules ([`libretrv_store::Accounts::rename`]),
    /// or with `next_login` freed ([`libretrv_store::Accounts::require_rename`]); then the club
    /// books and any session ([`crate::renames::renamed_by_admin`]).
    pub(super) async fn rename(
        &self,
        actor: Actor,
        params: RenameParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let account = self
            .store(move |store| {
                if let Some(name) = &params.name {
                    let renamed = store.accounts().rename(actor, id, name)?;
                    if let Err(refusal) = renamed {
                        return Err(JobError::Refused(refused(refusal)));
                    }
                } else {
                    store.accounts().require_rename(actor, id)?;
                }
                Ok(store.accounts().get(id)?)
            })
            .await?
            .ok_or_else(|| AdminError::not_found(format!("account #{}", id.0)))?;
        let name = account.display_name.as_deref();
        let ended = crate::renames::renamed_by_admin(&self.shared, id, name);
        to_result(&Renamed {
            account: label(&account),
            ended: u32::try_from(ended).unwrap_or(u32::MAX),
        })
    }

    /// `account.reclaim_names`: the accounts unused `days` ([`libretrv_store::Accounts::
    /// reclaim_names`]), their names freed with `apply`.
    pub(super) async fn reclaim_names(
        &self,
        actor: Actor,
        params: ReclaimParams,
    ) -> Result<Value, AdminError> {
        let days = params.days.unwrap_or(RECLAIM_DAYS_DEFAULT);
        let before = OffsetDateTime::now_utc() - Duration::days(i64::from(days));
        let apply = params.apply;
        let accounts = self
            .store(move |store| {
                // Their names before the reclaim frees them.
                let listed = store.accounts().reclaim_names(actor, before, false)?;
                let mut accounts = Vec::with_capacity(listed.len());
                for id in listed {
                    accounts.extend(store.accounts().get(id)?.as_ref().map(label));
                }
                if apply {
                    store.accounts().reclaim_names(actor, before, true)?;
                }
                Ok(accounts)
            })
            .await?;
        if apply {
            for account in &accounts {
                let id = super::local_account(account.id);
                crate::renames::renamed_by_admin(&self.shared, id, None);
            }
        }
        to_result(&Reclaimed {
            days,
            applied: apply,
            accounts,
        })
    }
}

/// What an admin reads of a name the rules refuse.
fn refused(refusal: NameRefusal) -> String {
    let why = match refusal {
        NameRefusal::TooShort => "is too short (3 characters at least)",
        NameRefusal::TooLong => "is too long (19 characters at most)",
        NameRefusal::InvalidCharacter => "holds a character other than letters, digits and '_'",
        NameRefusal::Taken => "is the account's own name already or another account's",
        NameRefusal::Inappropriate | NameRefusal::Named => "is refused",
    };
    format!("the name {why}")
}
