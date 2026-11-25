//! Glyph ticket parsing: the research note's placeholder sample and our own minted tickets.

use libretrv_codec::ticket::PLACEHOLDER_SIGNATURE;
use libretrv_codec::{GlyphTicket, TicketError, mint_local_ticket};

/// docs/research/glyph-ticket-and-handoff.md section 2.5, verbatim (placeholders only).
const DOC_SAMPLE: &str = r#"Signature: U0lHTkFUVVJFX1BMQUNFSE9MREVSX0RPX05PVF9VU0VfQU5ZX1JFQUxfVkFMVUU=
<?xml version="1.0" encoding="utf-8"?>
<authTicket>
  <ticket expiration="2099-01-02T03:04:05Z">
    <channelId>131</channelId>
    <token>PLACEHOLDER_OPAQUE_TOKEN</token>
    <loginDate>2099-01-02T03:04:05Z</loginDate>
    <ticketModifiedDate>2099-01-02T03:04:05Z</ticketModifiedDate>
    <mobileKeyAvailable>false</mobileKeyAvailable>
    <authenticatedWithMobileKey>false</authenticatedWithMobileKey>
    <ipAddress>10.0.0.2</ipAddress>
    <ipSensitivity>0</ipSensitivity>
    <platformServerId>0</platformServerId>
  </ticket>
  <account>
    <accountId>100000000000001</accountId>
    <email>you@example.invalid</email>
    <accountStatus>ACTIVE</accountStatus>
    <accountCurrency>USD</accountCurrency>
    <accountModifiedDate>2099-01-02T03:04:05Z</accountModifiedDate>
    <channelHandle>131</channelHandle>
    <optInChannels><channel>TROVELIVE</channel></optInChannels>
    <accountEntitlements/>
  </account>
</authTicket>
"#;

/// Elements the real client requires (section 8.2), as `parent/child` paths.
const REQUIRED: &[&str] = &[
    "ticket/channelId",
    "ticket/token",
    "ticket/loginDate",
    "ticket/ticketModifiedDate",
    "ticket/mobileKeyAvailable",
    "ticket/authenticatedWithMobileKey",
    "ticket/ipAddress",
    "ticket/ipSensitivity",
    "ticket/platformServerId",
    "account/accountId",
    "account/email",
    "account/accountStatus",
    "account/accountCurrency",
    "account/accountModifiedDate",
    "account/channelHandle",
];

#[test]
fn doc_sample_parses() {
    let id = GlyphTicket::parse(DOC_SAMPLE).expect("sample parses");
    assert_eq!(id.account_id, 100_000_000_000_001);
    assert_eq!(id.email.expose(), "you@example.invalid");
    assert_eq!(id.account_status.as_deref(), Some("ACTIVE"));
    assert_eq!(id.expiration.as_deref(), Some("2099-01-02T03:04:05Z"));
    assert_eq!(id.channel_id, Some(131));
    assert!(id.trovelive_opt_in);

    let parts = GlyphTicket::split(DOC_SAMPLE);
    assert_eq!(
        parts.signature.map(str::len),
        Some(PLACEHOLDER_SIGNATURE.len())
    );
    assert!(parts.xml.starts_with("<?xml") && parts.xml.ends_with("</authTicket>"));
    // The XML alone (as AUTH_LOGIN field 0 carries it) parses the same way.
    assert_eq!(
        GlyphTicket::parse(parts.xml).expect("xml alone").account_id,
        id.account_id
    );
}

#[test]
fn identity_debug_is_masked() {
    let id = GlyphTicket::parse(DOC_SAMPLE).expect("sample parses");
    let debug = format!("{id:?}");
    assert!(!debug.contains("100000000000001"), "{debug}");
    assert!(!debug.contains("you@example.invalid"), "{debug}");
    assert!(debug.contains("ACTIVE"));
    assert!(!format!("{:?}", GlyphTicket::split(DOC_SAMPLE)).contains("PLACEHOLDER"));
}

#[test]
fn minted_ticket_satisfies_the_client_parser() {
    let expiry = time::macros::datetime!(2099-01-02 03:04:05 UTC);
    let ticket = mint_local_ticket(424_242, "tester@example.invalid", expiry);
    let xml = ticket.xml().expose();
    let doc = roxmltree::Document::parse(xml).expect("well-formed XML");
    let root = doc.root_element();
    assert!(root.has_tag_name("authTicket"));
    for path in REQUIRED {
        let (parent, child) = path.split_once('/').expect("path");
        let text = root
            .children()
            .find(|n| n.has_tag_name(parent))
            .and_then(|p| p.children().find(|n| n.has_tag_name(child)))
            .and_then(|n| n.text())
            .unwrap_or_default();
        assert!(!text.trim().is_empty(), "{path} missing or empty");
    }
    let ticket_node = root
        .children()
        .find(|n| n.has_tag_name("ticket"))
        .expect("ticket");
    assert_eq!(
        ticket_node.attribute("expiration"),
        Some("2099-01-02T03:04:05Z")
    );
    let login = ticket_node
        .children()
        .find(|n| n.has_tag_name("loginDate"))
        .and_then(|n| n.text());
    assert_eq!(
        login,
        Some("2098-12-31T03:04:05Z"),
        "48 hours before the expiry"
    );

    for text in [ticket.text().expose().clone(), xml.clone()] {
        let id = GlyphTicket::parse(&text).expect("minted ticket parses");
        assert_eq!(id.account_id, 424_242);
        assert_eq!(id.email.expose(), "tester@example.invalid");
        assert_eq!(id.account_status.as_deref(), Some("ACTIVE"));
        assert!(id.trovelive_opt_in);
    }
    assert_eq!(ticket.signature().len(), 64, "P1 insists on 64 characters");
    assert!(ticket.text().expose().starts_with("Signature: "));
    let debug = format!("{ticket:?}");
    assert!(
        !debug.contains("tester") && !debug.contains("424242"),
        "{debug}"
    );
}

#[test]
fn minimal_ticket_needs_only_identity() {
    let id = GlyphTicket::parse(
        "<authTicket><account><accountId> 7 </accountId><email>a@b.invalid</email></account></authTicket>",
    )
    .expect("identity is enough for our servers");
    assert_eq!(id.account_id, 7);
    assert_eq!(id.expiration, None);
    assert!(!id.trovelive_opt_in);
    assert_eq!(
        GlyphTicket::parse("<authTicket><account><accountId>7</accountId></account></authTicket>")
            .err(),
        Some(TicketError::Missing("authTicket/account/email"))
    );
    assert_eq!(
        GlyphTicket::parse("<authTicket><ticket/></authTicket>").err(),
        Some(TicketError::Missing("authTicket/account"))
    );
}
