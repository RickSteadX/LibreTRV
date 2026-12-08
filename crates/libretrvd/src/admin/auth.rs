//! The admin methods of trvd's own accounts (`crate::identity`): tickets, the sign-up switch,
//! invite, setup and redeem codes, and approving sign-ups, which `account.pending` lists beside the
//! refused Glyph logins under the token `signup-<account id>`.

use libretrv_admin::operations::RedeemCreateParams;
use libretrv_admin::results::{
    AccountSummary, AuthStatus, CodeInfo, CodeIssued, IssuedTicket, PendingLogin, RevokedTickets,
    TicketInfo,
};
use libretrv_admin::types::mask_identifier;
use libretrv_admin::{
    AccountParams, AdminError, AuthSessionsParams, AuthSignupParams, InviteCreateParams,
    InviteRevokeParams, PendingToken, SetupCodeParams, SignupMode, to_result,
};
use libretrv_store::auth::{CodeKind, CodeRow, NewCode};
use libretrv_store::{AccountId, Actor};
use serde_json::Value;
use time::OffsetDateTime;
use tracing::info;
use zeroize::Zeroizing;

use super::{Backend, JobError, admin_account, summary, timestamp};
use crate::config::{AuthMode, KeyExchangeMode};
use crate::identity::codes;
use crate::identity::tickets::{self, Holder};
use crate::world::host::Gift;

/// The `$AdHocClaim_` text's end of a redeem code's item claim without its own (ours).
const REDEEM_TEXT: &str = "SpecialCampaignItem";

/// A code to make ([`Backend::make_code`]): what it is for and holds, and an admin's own redeem
/// code; made when that is absent.
struct Making {
    kind: CodeKind,
    account: Option<AccountId>,
    uses: u32,
    days: Option<u32>,
    note: Option<String>,
    inviter: Option<AccountId>,
    claim: Option<String>,
    chosen: Option<String>,
}

impl Making {
    fn new(kind: CodeKind, uses: u32, days: Option<u32>) -> Self {
        Self {
            kind,
            account: None,
            uses,
            days,
            note: None,
            inviter: None,
            claim: None,
            chosen: None,
        }
    }
}

/// The prefix of a waiting sign-up's token in `account.pending`.
const SIGN_UP_TOKEN: &str = "signup-";

/// The account of a waiting sign-up's token (`signup-<id>`).
pub(super) fn sign_up_token(token: &PendingToken) -> Option<AccountId> {
    let id = token.as_str().strip_prefix(SIGN_UP_TOKEN)?.parse().ok()?;
    Some(AccountId(id))
}

fn code_info(row: &CodeRow, now: OffsetDateTime) -> CodeInfo {
    CodeInfo {
        id: row.id,
        kind: row.kind.as_str().to_owned(),
        account: row.account.map(admin_account),
        inviter: row.inviter.map(admin_account),
        uses_left: row.uses_left,
        uses: row.uses,
        expires_at: row.expires_at.map(timestamp),
        created_at: timestamp(row.created_at),
        revoked_at: row.revoked_at.map(timestamp),
        live: row.is_live(now),
        note: row.note.clone(),
    }
}

/// When a code made `now` that lives `days` ends.
fn code_end(now: OffsetDateTime, days: Option<u32>) -> Option<OffsetDateTime> {
    days.map(|days| now.saturating_add(time::Duration::days(i64::from(days))))
}

/// The name a ticket of an account without a login carries: the client shows it in its login
/// window next time.
fn fallback_name(account: AccountId) -> String {
    format!("account{account}")
}

impl Backend {
    /// `auth.ticket`: a ticket for `params.account`, signed as the login endpoint signs, bound to
    /// no address.
    pub(super) async fn auth_ticket(&self, params: AccountParams) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let key = self.libre_key()?;
        let lifetime = self.shared.auth.ticket_lifetime;
        let (ticket, expires_at) = self
            .store(move |store| {
                let account = store
                    .accounts()
                    .get(id)?
                    .ok_or(libretrv_store::StoreError::AccountNotFound(id))?;
                let wire_id = account.glyph_account_id().parse::<u64>().map_err(|_| {
                    JobError::Refused("the account's client id is not a number".into())
                })?;
                let login = store.auth().login_of(id)?;
                let fallback = fallback_name(id);
                let name = login
                    .as_ref()
                    .map_or(fallback.as_str(), |login| &login.login_name);
                let holder = Holder {
                    account: id,
                    wire_id,
                    name,
                };
                let now = time::OffsetDateTime::now_utc();
                let ticket = tickets::issue(store, &key, holder, None, (now, lifetime), None)?;
                Ok((ticket, now.saturating_add(lifetime)))
            })
            .await?;
        info!(account = %id, "an admin issued a ticket");
        to_result(&IssuedTicket {
            account: admin_account(id),
            ticket: ticket.text().expose().clone(),
            expires_at: timestamp(expires_at),
        })
    }

    /// `auth.revoke`: every live ticket of `params.account` revoked, its session ended.
    pub(super) async fn auth_revoke(
        &self,
        actor: Actor,
        params: AccountParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let tickets = self
            .store(move |store| Ok(store.auth().revoke_tickets(actor, id)?))
            .await?;
        let sessions = self
            .shared
            .registry
            .end_account(id, "its tickets were revoked");
        to_result(&RevokedTickets {
            account: admin_account(id),
            tickets: u32::try_from(tickets).unwrap_or(u32::MAX),
            sessions: u32::try_from(sessions).unwrap_or(u32::MAX),
        })
    }

    /// `auth.status`.
    pub(super) async fn auth_status(&self) -> Result<Value, AdminError> {
        to_result(&self.status_of_auth().await?)
    }

    async fn status_of_auth(&self) -> Result<AuthStatus, AdminError> {
        let now = OffsetDateTime::now_utc();
        let (settings, logins, awaiting, live) = self
            .store(move |store| {
                let auth = &mut store.auth();
                Ok((
                    auth.settings()?,
                    auth.logins()?.len(),
                    auth.awaiting()?.len(),
                    auth.live_tickets(None, now)?.len(),
                ))
            })
            .await?;
        let rules = self.shared.sign_up_rules();
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(AuthStatus {
            mode: match self.shared.auth.mode {
                AuthMode::Glyph => "glyph",
                AuthMode::Libre => "libre",
            }
            .to_owned(),
            signup: rules.mode_word().to_owned(),
            approval: rules.approval,
            switched: settings.into_iter().map(|setting| setting.name).collect(),
            key_exchange: match self.shared.auth.key_exchange {
                KeyExchangeMode::Off => "off",
                KeyExchangeMode::Allow => "allow",
                KeyExchangeMode::Require => "require",
            }
            .to_owned(),
            logins: count(logins),
            awaiting: count(awaiting),
            live_tickets: count(live),
        })
    }

    /// `auth.signup`: the switch kept in the store and put in force at once.
    pub(super) async fn auth_signup(
        &self,
        actor: Actor,
        params: AuthSignupParams,
    ) -> Result<Value, AdminError> {
        let mode = params.mode.map(|mode| match mode {
            SignupMode::Off => crate::config::SignupMode::Off,
            SignupMode::Invite => crate::config::SignupMode::Invite,
            SignupMode::Open => crate::config::SignupMode::Open,
        });
        let changes = (mode, params.approval);
        self.store(move |store| {
            if let Some(mode) = changes.0 {
                let word = crate::identity::SignUpRules {
                    mode,
                    approval: false,
                }
                .mode_word();
                store.auth().set_setting(actor, "signup", word)?;
            }
            if let Some(approval) = changes.1 {
                store
                    .auth()
                    .set_setting(actor, "approval", &approval.to_string())?;
            }
            Ok(())
        })
        .await?;
        let rules = self.shared.switch_sign_up(|rules| {
            if let Some(mode) = changes.0 {
                rules.mode = mode;
            }
            if let Some(approval) = changes.1 {
                rules.approval = approval;
            }
        });
        info!(
            mode = rules.mode_word(),
            approval = rules.approval,
            "an admin switched sign-up"
        );
        to_result(&self.status_of_auth().await?)
    }

    /// `auth.sessions`.
    pub(super) async fn auth_sessions(
        &self,
        params: AuthSessionsParams,
    ) -> Result<Value, AdminError> {
        let account = match params.account {
            Some(account) => Some(self.account_id(account).await?),
            None => None,
        };
        let now = OffsetDateTime::now_utc();
        let live = self
            .store(move |store| Ok(store.auth().live_tickets(account, now)?))
            .await?;
        let listed = live.iter().map(|row| TicketInfo {
            id: row.short_id(),
            account: admin_account(row.account),
            address: row.address.clone(),
            issued_at: timestamp(row.issued_at),
            expires_at: timestamp(row.expires_at),
            first_used_at: row.first_used_at.map(timestamp),
        });
        to_result(&listed.collect::<Vec<_>>())
    }

    /// `invite.create`: an invite, its inviter's referrals counted from each account it signs up.
    pub(super) async fn invite_create(
        &self,
        actor: Actor,
        params: InviteCreateParams,
    ) -> Result<Value, AdminError> {
        let inviter = match params.inviter {
            Some(inviter) => Some(self.account_id(inviter).await?),
            None => None,
        };
        let making = Making {
            note: params.note,
            inviter,
            ..Making::new(CodeKind::Invite, params.uses, params.days)
        };
        self.make_code(actor, making).await
    }

    /// `account.setup_code`.
    pub(super) async fn setup_code(
        &self,
        actor: Actor,
        params: SetupCodeParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let making = Making {
            account: Some(id),
            ..Making::new(CodeKind::Setup, 1, params.days)
        };
        self.make_code(actor, making).await
    }

    /// `redeem.create`: a redeem code for a claim the world host gives and lists, checked first
    /// as an admin's gift is (`WorldHost::gift_claim`).
    pub(super) async fn redeem_create(
        &self,
        actor: Actor,
        params: RedeemCreateParams,
    ) -> Result<Value, AdminError> {
        let gift = match params.template {
            Some(key) => Gift::Template(key),
            None => {
                let items = (params.items.iter())
                    .map(|stack| (stack.item.as_str().to_owned(), stack.count))
                    .collect();
                Gift::AdHoc(super::adhoc_gift(
                    items,
                    params.text.as_deref(),
                    REDEEM_TEXT,
                )?)
            }
        };
        let checked = gift.clone();
        self.world(move |_, host| {
            let checked = host.gift_claim(&checked, 0);
            checked.map(drop).map_err(JobError::from)
        })
        .await?;
        let claim = serde_json::to_string(&gift)
            .map_err(|_| AdminError::internal("a redeem code's claim does not write"))?;
        let chosen = params
            .code
            .as_deref()
            .map(libretrv_admin::operations::redeem_code_text);
        let making = Making {
            note: params.note,
            claim: Some(claim),
            chosen: chosen.flatten(),
            ..Making::new(CodeKind::Redeem, params.uses, params.days)
        };
        self.make_code(actor, making).await
    }

    async fn make_code(&self, actor: Actor, making: Making) -> Result<Value, AdminError> {
        let code = match making.chosen {
            Some(chosen) => chosen,
            None => codes::new_code()
                .map_err(|_| AdminError::internal("the system random source failed"))?,
        };
        let digest = match making.kind {
            CodeKind::Redeem => codes::redeem_digest(&code),
            CodeKind::Invite | CodeKind::Setup => codes::digest(&code),
        };
        let digest =
            digest.ok_or_else(|| AdminError::internal("a made code does not read back"))?;
        let expires_at = code_end(OffsetDateTime::now_utc(), making.days);
        let row = self
            .store(move |store| {
                let made = NewCode {
                    kind: making.kind,
                    code: digest,
                    account: making.account,
                    uses: making.uses,
                    expires_at,
                    note: making.note.as_deref(),
                    inviter: making.inviter,
                    claim: making.claim.as_deref(),
                };
                Ok(store.auth().create_code(actor, &made)?)
            })
            .await?;
        info!(code = row.id, kind = %row.kind, "an admin made a code");
        to_result(&CodeIssued {
            id: row.id,
            code,
            kind: row.kind.as_str().to_owned(),
            account: row.account.map(admin_account),
            uses: row.uses_left,
            expires_at: row.expires_at.map(timestamp),
        })
    }

    /// `invite.list`.
    pub(super) async fn invite_list(&self) -> Result<Value, AdminError> {
        let rows = self.store(|store| Ok(store.auth().codes()?)).await?;
        let now = OffsetDateTime::now_utc();
        to_result(
            &rows
                .iter()
                .map(|row| code_info(row, now))
                .collect::<Vec<_>>(),
        )
    }

    /// `invite.revoke`.
    pub(super) async fn invite_revoke(
        &self,
        actor: Actor,
        params: InviteRevokeParams,
    ) -> Result<Value, AdminError> {
        let row = self
            .store(move |store| Ok(store.auth().revoke_code(actor, params.id)?))
            .await?;
        to_result(&code_info(&row, OffsetDateTime::now_utc()))
    }

    /// `account.pending`: the refused Glyph logins, then the sign-ups waiting for approval.
    pub(super) async fn pending(&self) -> Result<Value, AdminError> {
        let mut listed = self.shared.pending.list();
        let awaiting = self
            .store(|store| {
                let awaiting = store.auth().awaiting()?;
                let mut rows = Vec::with_capacity(awaiting.len());
                for waiting in awaiting {
                    let account = store.accounts().get(waiting.account)?;
                    let wire = account.map(|account| account.glyph_account_id().to_owned());
                    rows.push((waiting, wire.unwrap_or_default()));
                }
                Ok(rows)
            })
            .await?;
        listed.extend(awaiting.into_iter().map(|(waiting, wire)| {
            let at = timestamp(waiting.created_at);
            PendingLogin {
                token: format!("{SIGN_UP_TOKEN}{}", waiting.account),
                masked_glyph_id: mask_identifier(&wire),
                display_name: Some(waiting.login_name),
                first_seen: at,
                last_seen: at,
                attempts: 0,
                account: Some(admin_account(waiting.account)),
            }
        }));
        to_result(&listed)
    }

    /// `account.allow_pending` of a waiting sign-up: approved.
    pub(super) async fn approve(
        &self,
        actor: Actor,
        token: &PendingToken,
    ) -> Result<Value, AdminError> {
        let id =
            sign_up_token(token).ok_or_else(|| AdminError::not_found("not a sign-up's token"))?;
        let (account, login) = self
            .store(move |store| {
                store.auth().approve(actor, id)?;
                let account = store
                    .accounts()
                    .get(id)?
                    .ok_or(libretrv_store::StoreError::AccountNotFound(id))?;
                Ok((account, store.auth().login_of(id)?))
            })
            .await?;
        info!(account = %id, "an admin approved a sign-up");
        to_result(&AccountSummary {
            login: login.map(|login| login.login_name),
            ..summary(&account)
        })
    }

    /// The ticket signing key, or the refusal of a method that needs libre mode.
    fn libre_key(&self) -> Result<Zeroizing<Vec<u8>>, AdminError> {
        self.shared
            .auth
            .libre_key()
            .map(|key| Zeroizing::new(key.to_vec()))
            .ok_or_else(|| AdminError::invalid_state("auth.mode is glyph: trvd issues no tickets"))
    }
}
