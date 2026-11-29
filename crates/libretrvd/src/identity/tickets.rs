//! The tickets trvd issues: the shape the client's login window parses (glyph-ticket-and-handoff.md
//! section 8.2), signed with the key `trvd auth init` wrote, and a row in the store under the
//! SHA-256 of a random token, which the AS login then checks ([`check_login`]).
//!
//! A ticket's `email` is the login name: the client saves it as the user name its login window
//! shows next time (OBSERVED, spike S0). Its `ipAddress` is the address it was asked from.

use std::net::IpAddr;

use libretrv_codec::{ACTIVE, LocalTicket, TicketFields, TicketIdentity, mint_signed_ticket};
use libretrv_store::auth::{Login, digest};
use libretrv_store::{AccountId, Store, StoreError};
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::token::fill_random;

/// `accountStatus` of a ticket that tells the player the account may not play now: the client
/// then shows "You are not authorized to play this game" under its login form, which stays
/// filled (OBSERVED, spike S0). Any value but `ACTIVE` does it; the client never shows it.
pub(crate) const NOT_AUTHORIZED: &str = "SUSPENDED";

/// `ipAddress` of a ticket bound to no address (an admin's `trvctl auth ticket`).
const NO_ADDRESS: &str = "0.0.0.0";

/// Random bytes in a ticket's token (written as hex).
const TOKEN_BYTES: usize = 32;

/// A fresh token.
fn new_token() -> Result<Zeroizing<String>, StoreError> {
    let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
    fill_random(bytes.as_mut())
        .map_err(|_| StoreError::Corrupt("the system random source failed".into()))?;
    Ok(Zeroizing::new(hex::encode(bytes.as_ref())))
}

/// Issues a ticket to `account` (client id `wire_id`, shown as `name`): a row in the store and the
/// ticket signed under `key`, living `lifetime` from `now` and bound to `address` when given. A
/// reset ticket carries the hash of the new password typed (`resets`), which its AS login sets
/// once the account's setup code is typed in the name box.
pub(crate) fn issue(
    store: &mut Store,
    key: &[u8],
    holder: Holder<'_>,
    address: Option<IpAddr>,
    when: (OffsetDateTime, time::Duration),
    resets: Option<&str>,
) -> Result<LocalTicket, StoreError> {
    let (now, lifetime) = when;
    let token = new_token()?;
    let expiry = now.saturating_add(lifetime);
    let shown = address.map(|ip| crate::net::canonical_ip(ip).to_string());
    store.auth().issue_ticket(
        holder.account,
        &digest(&token),
        shown.as_deref(),
        now,
        expiry,
        resets,
    )?;
    let fields = TicketFields {
        account_id: holder.wire_id,
        email: holder.name,
        token: &token,
        address: shown.as_deref().unwrap_or(NO_ADDRESS),
        issued: now,
        expiry,
        status: ACTIVE,
    };
    Ok(mint_signed_ticket(&fields, key))
}

/// A ticket the client refuses itself, showing "You are not authorized to play this game"
/// ([`NOT_AUTHORIZED`]): the right password of an account that may not play now. Nothing is
/// stored; its signature is under `key` but its status keeps it from the AS.
pub(crate) fn not_authorized(
    key: &[u8],
    holder: Holder<'_>,
    now: OffsetDateTime,
) -> Result<LocalTicket, StoreError> {
    let token = new_token()?;
    let fields = TicketFields {
        account_id: holder.wire_id,
        email: holder.name,
        token: &token,
        address: NO_ADDRESS,
        issued: now,
        expiry: now.saturating_add(time::Duration::MINUTE),
        status: NOT_AUTHORIZED,
    };
    Ok(mint_signed_ticket(&fields, key))
}

/// Who a ticket is for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Holder<'a> {
    pub(crate) account: AccountId,
    /// The client account id.
    pub(crate) wire_id: u64,
    /// The ticket's `email`: the login name.
    pub(crate) name: &'a str,
}

impl<'a> From<&'a Login> for Holder<'a> {
    fn from(login: &'a Login) -> Self {
        Self {
            account: login.account,
            wire_id: login.wire_id,
            name: &login.login_name,
        }
    }
}

/// Why the AS refuses a ticket trvd signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TicketRefusal {
    /// The ticket is not active (a refusal ticket) or lacks its token.
    Shape,
    /// trvd has no row for its token: issued under another store, or made up.
    Unknown,
    /// Past its expiration.
    Expired,
    /// An admin revoked it, or a password change did.
    Revoked,
    /// The AS login comes from another address than the ticket was asked from.
    Address,
    /// Its account id is not the one its row names.
    Account,
}

impl TicketRefusal {
    /// What the log says.
    pub(crate) fn describe(self) -> &'static str {
        match self {
            Self::Shape => "the ticket is not an active one trvd issued",
            Self::Unknown => "trvd has no record of the ticket",
            Self::Expired => "the ticket expired; the player logs in again",
            Self::Revoked => "the ticket was revoked",
            Self::Address => "the ticket was issued to another address (auth.bind_ticket_address)",
            Self::Account => "the ticket names another account than trvd issued it to",
        }
    }
}

/// A ticket the AS let in: its account, its token's digest (which the session keeps for its
/// world logins) and whether it is a reset ticket ([`issue`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Admitted {
    pub(crate) account: AccountId,
    pub(crate) digest: [u8; 32],
    pub(crate) resets: bool,
}

/// The AS's check of a ticket whose signature verified: its row live at `now`, issued to the
/// account it names and, when `bind`, asked from `peer`; the first use noted. A sign-up past its
/// window is dropped first, its tickets with it.
pub(crate) fn check_login(
    store: &mut Store,
    identity: &TicketIdentity,
    peer: IpAddr,
    bind: bool,
    now: OffsetDateTime,
) -> Result<Result<Admitted, TicketRefusal>, StoreError> {
    let (Some(token), Some(ACTIVE)) = (&identity.token, identity.account_status.as_deref()) else {
        return Ok(Err(TicketRefusal::Shape));
    };
    let token_hash = digest(token.expose());
    store.auth().purge_provisional(now)?;
    let Some(row) = store.auth().ticket(&token_hash)? else {
        return Ok(Err(TicketRefusal::Unknown));
    };
    if row.revoked_at.is_some() {
        return Ok(Err(TicketRefusal::Revoked));
    }
    if !row.is_live(now) {
        return Ok(Err(TicketRefusal::Expired));
    }
    let peer = crate::net::canonical_ip(peer).to_string();
    if bind && row.address.as_ref().is_some_and(|address| *address != peer) {
        return Ok(Err(TicketRefusal::Address));
    }
    let account = store.accounts().get(row.account)?;
    let named = identity.account_id.to_string();
    if account.is_none_or(|account| account.glyph_account_id() != named) {
        return Ok(Err(TicketRefusal::Account));
    }
    store.auth().mark_used(&token_hash, now)?;
    Ok(Ok(Admitted {
        account: row.account,
        digest: token_hash,
        resets: row.resets,
    }))
}

/// The digest a world login's ticket carries, once its signature verified under `key`; `None`
/// for a ticket trvd did not sign.
pub(crate) fn world_ticket(xml: &str, signature: &str, key: &[u8]) -> Option<[u8; 32]> {
    let identity = libretrv_codec::verify_signed_ticket(xml, signature, key).ok()?;
    identity.token.map(|token| digest(token.expose()))
}
