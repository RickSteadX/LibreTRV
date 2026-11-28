//! The test client's identity: a test account id, a placeholder email and a locally minted
//! ticket.
//!
//! A ticket here is minted with [`libretrv_codec::mint_local_ticket`]
//! (docs/research/glyph-ticket-and-handoff.md section 8.1: trvd in glyph mode reads the account id
//! and the email and ignores the signature), or handed over in process as trvd issued and signed
//! it for its libre mode ([`TestIdentity::issued`]). There is deliberately no way to load a ticket
//! from a file, an argument or the environment, so a real Glyph ticket can never travel through
//! this crate.
//! Emails must be placeholders under a reserved domain (RFC 2606/6761: `.invalid`, `example.com`,
//! `example.net`, `example.org`).
//!
//! The ticket and the email are held in [`Secret`]s, zeroed on drop; `Debug` prints neither them
//! nor the account id.

use std::fmt;

use libretrv_codec::ticket::{LocalTicket, TICKET_LIFETIME, mint_local_ticket};
use libretrv_codec::{GlyphTicket, Secret};
use time::OffsetDateTime;

/// Longest email accepted.
const MAX_EMAIL_LEN: usize = 254;

/// Domains an email may use: reserved names that can never belong to a real person.
const PLACEHOLDER_DOMAINS: &[&str] = &["example.com", "example.net", "example.org"];

/// Why an identity was refused. Never contains the email.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IdentityError {
    /// Account id 0 is not a valid Glyph account id.
    #[error("the account id must not be 0")]
    ZeroAccountId,
    /// The email is not a placeholder under a reserved domain.
    #[error(
        "the email must be a placeholder under .invalid, example.com, example.net or example.org"
    )]
    NotPlaceholderEmail,
    /// The text is not a signed ticket (a `Signature:` line and the ticket XML).
    #[error("not a ticket trvd issued")]
    NotATicket,
}

/// The placeholder email used for `account_id` when none is given.
#[must_use]
pub fn placeholder_email(account_id: u64) -> String {
    format!("trv-hc-{account_id}@example.invalid")
}

/// Whether `email` is a plausible placeholder address under a reserved domain.
#[must_use]
pub fn is_placeholder_email(email: &str) -> bool {
    if email.is_empty() || email.len() > MAX_EMAIL_LEN || !email.is_ascii() {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || domain.contains('@')
        || email
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'<' || b == b'>')
    {
        return false;
    }
    let domain = domain.to_ascii_lowercase();
    domain.ends_with(".invalid")
        || PLACEHOLDER_DOMAINS
            .iter()
            .any(|d| domain == *d || domain.ends_with(&format!(".{d}")))
}

/// A test account: id, placeholder email and a locally minted ticket.
#[derive(Clone)]
pub struct TestIdentity {
    account_id: u64,
    email: Secret<String>,
    ticket: LocalTicket,
}

impl TestIdentity {
    /// An identity for `account_id` with the placeholder email from [`placeholder_email`].
    ///
    /// Use obviously fake ids in tests (such as 12345678); against trvd the id must be one its
    /// allow-list knows.
    ///
    /// # Errors
    ///
    /// [`IdentityError::ZeroAccountId`].
    pub fn new(account_id: u64) -> Result<Self, IdentityError> {
        Self::with_email(account_id, &placeholder_email(account_id))
    }

    /// An identity with a chosen placeholder email.
    ///
    /// # Errors
    ///
    /// [`IdentityError`] for account id 0 or an email outside the reserved domains.
    pub fn with_email(account_id: u64, email: &str) -> Result<Self, IdentityError> {
        if account_id == 0 {
            return Err(IdentityError::ZeroAccountId);
        }
        if !is_placeholder_email(email) {
            return Err(IdentityError::NotPlaceholderEmail);
        }
        let expiry = OffsetDateTime::now_utc()
            .checked_add(TICKET_LIFETIME)
            .unwrap_or_else(OffsetDateTime::now_utc);
        Ok(Self {
            account_id,
            email: Secret::new(email.to_owned()),
            ticket: mint_local_ticket(account_id, email, expiry),
        })
    }

    /// The identity of a ticket trvd issued (`trvctl auth ticket`, or trvd's own code in a test),
    /// its text as trvd handed it over: its account id and its `email`, which is a login name.
    ///
    /// # Errors
    ///
    /// [`IdentityError::NotATicket`] for text that is not a signed ticket.
    pub fn issued(text: &str) -> Result<Self, IdentityError> {
        let ticket = LocalTicket::from_text(text).ok_or(IdentityError::NotATicket)?;
        let parsed =
            GlyphTicket::parse(ticket.xml().expose()).map_err(|_| IdentityError::NotATicket)?;
        if parsed.account_id == 0 {
            return Err(IdentityError::ZeroAccountId);
        }
        Ok(Self {
            account_id: parsed.account_id,
            email: parsed.email,
            ticket,
        })
    }

    /// The account id (a Glyph-style account id; treat it as an identifier, not a secret, but do
    /// not log it).
    #[must_use]
    pub fn account_id(&self) -> u64 {
        self.account_id
    }

    /// The placeholder email.
    #[must_use]
    pub fn email(&self) -> &Secret<String> {
        &self.email
    }

    /// The minted ticket (signature placeholder and `authTicket` XML).
    #[must_use]
    pub fn ticket(&self) -> &LocalTicket {
        &self.ticket
    }
}

impl fmt::Debug for TestIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestIdentity")
            .field("account_id", &format_args!("<account_id>"))
            .field(
                "email",
                &format_args!("<personal {} bytes>", self.email.len()),
            )
            .field("ticket", &self.ticket)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minted_ticket_carries_the_identity() {
        let id = TestIdentity::new(12_345_678).expect("identity");
        assert_eq!(id.account_id(), 12_345_678);
        assert_eq!(id.email().expose(), "trv-hc-12345678@example.invalid");
        let parsed = GlyphTicket::parse(id.ticket().xml().expose()).expect("parses");
        assert_eq!(parsed.account_id, 12_345_678);
        assert_eq!(parsed.email.expose(), id.email().expose());
        assert_eq!(parsed.account_status.as_deref(), Some("ACTIVE"));
        assert_eq!(id.ticket().signature().len(), 64);
    }

    #[test]
    fn debug_hides_everything_personal() {
        let id = TestIdentity::with_email(987_654_321, "player.one@example.org").expect("identity");
        let shown = format!("{id:?}");
        for needle in [
            "987654321",
            "player.one",
            "example.org",
            "authTicket",
            "U0lH",
        ] {
            assert!(!shown.contains(needle), "{needle} leaked: {shown}");
        }
    }

    #[test]
    fn only_placeholder_emails() {
        for good in [
            "a@example.invalid",
            "x@test.invalid",
            "someone@example.com",
            "someone@EXAMPLE.NET",
            "a@sub.example.org",
        ] {
            assert!(is_placeholder_email(good), "{good}");
        }
        for bad in [
            "",
            "someone",
            "someone@gmail.com",
            "a@example.com.evil.net",
            "a@notexample.com",
            "@example.invalid",
            "a@b@example.invalid",
            "a b@example.invalid",
            "a<b@example.invalid",
            "ä@example.invalid",
        ] {
            assert!(!is_placeholder_email(bad), "{bad}");
        }
        assert_eq!(
            TestIdentity::with_email(1, "real.person@gmail.com").err(),
            Some(IdentityError::NotPlaceholderEmail)
        );
        assert_eq!(
            TestIdentity::new(0).err(),
            Some(IdentityError::ZeroAccountId)
        );
    }
}
