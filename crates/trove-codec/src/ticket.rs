//! Glyph auth tickets: parsing the identity out of one, and minting placeholder tickets for our own test
//! client and for redacted captures.
//!
//! A ticket is an optional `Signature: <base64>` line followed by an `authTicket` XML document
//! (docs/research/glyph-ticket-and-handoff.md section 2). The parser is re-derived from that note and the
//! game binary's element names; no prior-art parser code is used. Ticket text is a session secret: nothing
//! here logs it, and errors never quote it.

use std::fmt;

use time::{Duration, OffsetDateTime, PrimitiveDateTime, UtcOffset};

use crate::secret::Secret;

/// The placeholder signature from the research note's sample: base64 of
/// `SIGNATURE_PLACEHOLDER_DO_NOT_USE_ANY_REAL_VALUE`, 64 characters like a real one.
pub const PLACEHOLDER_SIGNATURE: &str =
    "U0lHTkFUVVJFX1BMQUNFSE9MREVSX0RPX05PVF9VU0VfQU5ZX1JFQUxfVkFMVUU=";

/// The `<token>` placed in minted tickets.
pub const PLACEHOLDER_TOKEN: &str = "PLACEHOLDER_OPAQUE_TOKEN";

/// The channel id Glyph uses for Trove (P1 and P2 send `channel=131`).
pub const GLYPH_CHANNEL_ID: u64 = 131;

/// Glyph tickets live 48 hours; minted tickets date their login this long before their expiry.
pub const TICKET_LIFETIME: Duration = Duration::hours(48);

/// Why a ticket does not parse. Never contains ticket text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TicketError {
    /// The XML is malformed.
    #[error("ticket XML is malformed (line {line}, column {column})")]
    Xml {
        /// Line of the problem.
        line: u32,
        /// Column of the problem.
        column: u32,
    },
    /// The root element is not `authTicket`.
    #[error("ticket root element is not authTicket")]
    NotATicket,
    /// A required element is absent or empty.
    #[error("ticket lacks {0}")]
    Missing(&'static str),
    /// An element that must hold a number does not.
    #[error("ticket element {0} is not a number")]
    InvalidNumber(&'static str),
}

/// The pieces of a ticket text.
#[derive(Clone, Copy)]
pub struct TicketParts<'a> {
    /// The base64 value of a leading `Signature:` line, if there was one.
    pub signature: Option<&'a str>,
    /// The `authTicket` XML (from `<?xml` or `<authTicket` through `</authTicket>` when those are found).
    pub xml: &'a str,
}

impl fmt::Debug for TicketParts<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TicketParts")
            .field(
                "signature",
                &self
                    .signature
                    .map(|s| format!("<secret {} bytes>", s.len())),
            )
            .field("xml", &format_args!("<secret {} bytes>", self.xml.len()))
            .finish()
    }
}

/// What our servers need from a ticket. The account id and email identify the player; neither appears in
/// [`fmt::Debug`] output.
#[derive(Clone)]
pub struct TicketIdentity {
    /// `authTicket/account/accountId`.
    pub account_id: u64,
    /// `authTicket/account/email`.
    pub email: Secret<String>,
    /// `authTicket/account/accountStatus` (the real client requires `ACTIVE`).
    pub account_status: Option<String>,
    /// The `expiration` attribute of `authTicket/ticket`, as written (ISO-8601).
    pub expiration: Option<String>,
    /// `authTicket/ticket/channelId`.
    pub channel_id: Option<u64>,
    /// Whether `account/optInChannels` lists `TROVELIVE`.
    pub trovelive_opt_in: bool,
}

impl fmt::Debug for TicketIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TicketIdentity")
            .field("account_id", &format_args!("<account_id>"))
            .field(
                "email",
                &format_args!("<personal {} bytes>", self.email.len()),
            )
            .field("account_status", &self.account_status)
            .field("expiration", &self.expiration)
            .field("channel_id", &self.channel_id)
            .field("trovelive_opt_in", &self.trovelive_opt_in)
            .finish()
    }
}

/// Glyph ticket parsing.
#[derive(Debug, Clone, Copy)]
pub struct GlyphTicket;

impl GlyphTicket {
    /// Splits a ticket text into its signature line and its XML.
    pub fn split(text: &str) -> TicketParts<'_> {
        let text = text.trim_start_matches('\u{feff}').trim_start();
        let (signature, rest) = match text.strip_prefix("Signature:") {
            Some(after) => match after.split_once('\n') {
                Some((line, rest)) => (Some(line.trim()), rest),
                None => (Some(after.trim()), ""),
            },
            None => (None, text),
        };
        let start = [rest.find("<?xml"), rest.find("<authTicket")]
            .into_iter()
            .flatten()
            .min();
        let xml = match start {
            Some(start) => {
                let from_start = rest.get(start..).unwrap_or_default();
                const CLOSE: &str = "</authTicket>";
                match from_start.rfind(CLOSE) {
                    Some(end) => from_start.get(..end + CLOSE.len()).unwrap_or(from_start),
                    None => from_start,
                }
            }
            None => rest.trim(),
        };
        TicketParts { signature, xml }
    }

    /// Parses the identity out of a ticket text (signature line optional, never verified: the official AS
    /// checks signatures, our servers accept tickets on identity alone).
    pub fn parse(text: &str) -> Result<TicketIdentity, TicketError> {
        let parts = Self::split(text);
        let doc = roxmltree::Document::parse(parts.xml).map_err(|err| {
            let pos = err.pos();
            TicketError::Xml {
                line: pos.row,
                column: pos.col,
            }
        })?;
        let root = doc.root_element();
        if !root.has_tag_name("authTicket") {
            return Err(TicketError::NotATicket);
        }
        let account = child(root, "account").ok_or(TicketError::Missing("authTicket/account"))?;
        let account_id = child_text(account, "accountId")
            .ok_or(TicketError::Missing("authTicket/account/accountId"))?
            .parse::<u64>()
            .map_err(|_| TicketError::InvalidNumber("authTicket/account/accountId"))?;
        let email =
            child_text(account, "email").ok_or(TicketError::Missing("authTicket/account/email"))?;
        let ticket = child(root, "ticket");
        let channel_id = match ticket.and_then(|t| child_text(t, "channelId")) {
            Some(text) => Some(
                text.parse::<u64>()
                    .map_err(|_| TicketError::InvalidNumber("authTicket/ticket/channelId"))?,
            ),
            None => None,
        };
        let trovelive_opt_in = account
            .children()
            .filter(|n| n.has_tag_name("optInChannels"))
            .flat_map(|n| n.descendants())
            .filter_map(|n| n.text())
            .any(|t| t.trim() == "TROVELIVE");
        Ok(TicketIdentity {
            account_id,
            email: Secret::new(email.to_owned()),
            account_status: child_text(account, "accountStatus").map(str::to_owned),
            expiration: ticket
                .and_then(|t| t.attribute("expiration"))
                .map(str::to_owned),
            channel_id,
            trovelive_opt_in,
        })
    }
}

/// Values of a ticket text that identify the session or the player and may reappear elsewhere in a
/// capture, so that the redactor can scrub them there too: the signature, the ticket's `<token>` and the
/// client's public `<ipAddress>`. The account id and email come from [`GlyphTicket::parse`]. Empty when the
/// XML does not parse.
pub(crate) fn scrub_candidates(text: &str) -> Vec<Secret<String>> {
    let parts = GlyphTicket::split(text);
    let mut found: Vec<Secret<String>> = parts
        .signature
        .filter(|s| !s.is_empty())
        .map(|s| Secret::new(s.to_owned()))
        .into_iter()
        .collect();
    if let Ok(doc) = roxmltree::Document::parse(parts.xml)
        && let Some(ticket) = child(doc.root_element(), "ticket")
    {
        for name in ["token", "ipAddress"] {
            if let Some(value) = child_text(ticket, name) {
                found.push(Secret::new(value.to_owned()));
            }
        }
    }
    found
}

/// The parts of a ticket text that are the credential itself, to be scrubbed wherever else they
/// appear: the signature and the ticket's `<token>` ([`scrub_candidates`] without the address).
/// Empty when the XML does not parse.
pub(crate) fn ticket_secrets(text: &str) -> Vec<Secret<String>> {
    let parts = GlyphTicket::split(text);
    let mut found: Vec<Secret<String>> = parts
        .signature
        .filter(|s| !s.is_empty())
        .map(|s| Secret::new(s.to_owned()))
        .into_iter()
        .collect();
    if let Ok(doc) = roxmltree::Document::parse(parts.xml)
        && let Some(ticket) = child(doc.root_element(), "ticket")
        && let Some(value) = child_text(ticket, "token")
    {
        found.push(Secret::new(value.to_owned()));
    }
    found
}

fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children()
        .find(|n| n.is_element() && n.has_tag_name(name))
}

fn child_text<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// A minted placeholder ticket: our own signature placeholder and an `authTicket` XML that satisfies the
/// real client's parser (every element it requires is present and non-empty).
#[derive(Clone)]
pub struct LocalTicket {
    signature: Secret<String>,
    xml: Secret<String>,
}

impl LocalTicket {
    /// The signature value (the base64 text, without `Signature: `).
    pub fn signature(&self) -> &Secret<String> {
        &self.signature
    }

    /// The `authTicket` XML, as AUTH_LOGIN field 0 and WORLD_LOGIN field 7 carry it.
    pub fn xml(&self) -> &Secret<String> {
        &self.xml
    }

    /// The full ticket text: `Signature: <base64>`, a newline, then the XML.
    pub fn text(&self) -> Secret<String> {
        Secret::new(format!(
            "Signature: {}\n{}",
            self.signature.expose(),
            self.xml.expose()
        ))
    }
}

impl fmt::Debug for LocalTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalTicket")
            .field(
                "signature",
                &format_args!("<secret {} bytes>", self.signature.len()),
            )
            .field("xml", &format_args!("<secret {} bytes>", self.xml.len()))
            .finish()
    }
}

/// Formats a timestamp the way Glyph tickets do: `2099-01-02T03:04:05Z` (UTC, whole seconds).
pub fn ticket_timestamp(at: OffsetDateTime) -> String {
    // `to_offset` panics when UTC falls outside the supported years; that only happens within a day of
    // either end, so clamp to the end the instant passed.
    let at = at.checked_to_offset(UtcOffset::UTC).unwrap_or_else(|| {
        if at.offset().is_negative() {
            PrimitiveDateTime::MAX.assume_utc()
        } else {
            PrimitiveDateTime::MIN.assume_utc()
        }
    });
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Mints a placeholder ticket for our own test client (or a redacted capture), in the shape of the
/// research note's section 2.5 sample: every element the real client requires, `ACTIVE` status, the
/// `TROVELIVE` opt-in, placeholder token and signature. The login and modification dates are
/// [`TICKET_LIFETIME`] before `expiry`. Only our own servers accept it: the signature is a placeholder and
/// nothing minted here is ever sent to official servers.
pub fn mint_local_ticket(account_id: u64, email: &str, expiry: OffsetDateTime) -> LocalTicket {
    let expiration = ticket_timestamp(expiry);
    let issued = ticket_timestamp(expiry.checked_sub(TICKET_LIFETIME).unwrap_or(expiry));
    let email = xml_escape(email);
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<authTicket>\n\
  <ticket expiration=\"{expiration}\">\n\
    <channelId>{GLYPH_CHANNEL_ID}</channelId>\n\
    <token>{PLACEHOLDER_TOKEN}</token>\n\
    <loginDate>{issued}</loginDate>\n\
    <ticketModifiedDate>{issued}</ticketModifiedDate>\n\
    <mobileKeyAvailable>false</mobileKeyAvailable>\n\
    <authenticatedWithMobileKey>false</authenticatedWithMobileKey>\n\
    <ipAddress>127.0.0.1</ipAddress>\n\
    <ipSensitivity>0</ipSensitivity>\n\
    <platformServerId>0</platformServerId>\n\
  </ticket>\n\
  <account>\n\
    <accountId>{account_id}</accountId>\n\
    <email>{email}</email>\n\
    <accountStatus>ACTIVE</accountStatus>\n\
    <accountCurrency>USD</accountCurrency>\n\
    <accountModifiedDate>{issued}</accountModifiedDate>\n\
    <channelHandle>{GLYPH_CHANNEL_ID}</channelHandle>\n\
    <optInChannels><channel>TROVELIVE</channel></optInChannels>\n\
    <accountEntitlements/>\n\
  </account>\n\
</authTicket>"
    );
    LocalTicket {
        signature: Secret::new(PLACEHOLDER_SIGNATURE.to_owned()),
        xml: Secret::new(xml),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_variants() {
        let parts = GlyphTicket::split(
            "Signature: abc=\n<?xml version=\"1.0\"?><authTicket></authTicket>\n",
        );
        assert_eq!(parts.signature, Some("abc="));
        assert_eq!(
            parts.xml,
            "<?xml version=\"1.0\"?><authTicket></authTicket>"
        );
        let parts = GlyphTicket::split("junk <authTicket><account/></authTicket> trailing");
        assert_eq!(parts.signature, None);
        assert_eq!(parts.xml, "<authTicket><account/></authTicket>");
    }

    #[test]
    fn errors_do_not_quote_content() {
        let err = GlyphTicket::parse(
            "<authTicket><account><accountId>12x</accountId></account></authTicket>",
        )
        .expect_err("bad id");
        assert_eq!(
            err,
            TicketError::InvalidNumber("authTicket/account/accountId")
        );
        let err = GlyphTicket::parse("<authTicket><account><email>someone@example.invalid")
            .expect_err("eof");
        assert!(matches!(err, TicketError::Xml { .. }));
        assert!(!err.to_string().contains("someone"));
        let err = GlyphTicket::parse("<other/>").expect_err("root");
        assert_eq!(err, TicketError::NotATicket);
    }

    #[test]
    fn extreme_expiries_do_not_panic() {
        let late = time::macros::datetime!(9999-12-31 23:30 -05:00);
        assert_eq!(ticket_timestamp(late), "9999-12-31T23:59:59Z");
        let ticket = mint_local_ticket(1, "a@b.invalid", late);
        assert!(
            ticket
                .xml()
                .expose()
                .contains("expiration=\"9999-12-31T23:59:59Z\"")
        );
        let early = time::macros::datetime!(-9999-01-01 00:30 +05:00);
        assert!(ticket_timestamp(early).ends_with("01-01T00:00:00Z"));
    }

    #[test]
    fn escaping_round_trips() {
        let expiry = time::macros::datetime!(2099-01-02 03:04:05 UTC);
        let ticket = mint_local_ticket(7, "a&b<c>@example.invalid", expiry);
        let id = GlyphTicket::parse(ticket.xml().expose()).expect("parses");
        assert_eq!(id.email.expose(), "a&b<c>@example.invalid");
        assert_eq!(id.account_id, 7);
    }
}
