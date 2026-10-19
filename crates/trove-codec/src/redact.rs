//! Per-message redaction for captures and goldens.
//!
//! [`Redactor::apply`] rewrites a message so that no ticket, signature, session token, account id or email
//! survives, while the result still parses and decodes with the same schema:
//!
//! - secret ticket XML becomes a placeholder ticket minted for the pseudonymised identity
//!   ([`crate::ticket::mint_local_ticket`]); other secret text (signatures) becomes a same-length run of `A`;
//!   secret integers (session tokens) map to stable placeholders from 20000001;
//! - account ids map to stable pseudonyms 10000001, 10000002, ... per distinct value;
//! - personal text becomes `player<k>@example.invalid` (emails) or `player<k>`;
//! - envelope payloads and nested messages are redacted recursively with their own schema;
//! - as a second line of defence, every other wire-6 value is scanned for the original values seen so far
//!   in the capture (marked values, plus a ticket's signature, `<token>` and `<ipAddress>`) and for
//!   ticket-shaped text, which are overwritten in place with the same length, and integers equal to a known
//!   account id or token are replaced too (also in fields marked personal, which only rewrite text).
//!
//! [`Pseudonyms`] is shared across a capture, so values stay consistent across messages and connections.
//! [`Redactor::learn`] runs the first pass alone: a capture tool that learns from every message before
//! rewriting any also scrubs values that appear unmarked before their marked occurrence.
//! [`Redactor::apply_payload`] redacts a whole segment payload and drops what does not parse.
//! Known limits: values inside zlib-compressed blobs are not scanned, and a sensitive value whose field the
//! schema does not mark is only caught when the same value also appears in a marked field.
//!
//! The `_with_limits` variants enforce [`ParseLimits`] (see `crate::limits`). Each pass over a message
//! parses at most `max_fields` of its fields, down to `max_depth` levels. What lies beyond is dropped and
//! reported, at the top level and in nested sequences alike. It would parse, so it may hold integers (an
//! account id, a token) that only a parse replaces and a scan of its bytes misses. A value marked only in
//! the dropped part is not learned from the message, so an unmarked copy of it elsewhere is scrubbed only
//! if another message taught it. One message then costs at most three times `max_fields` field slots:
//! the fields each pass parses and their rewritten copies.

use std::fmt;

use bytes::Bytes;
use time::OffsetDateTime;
use trove_schema::{FieldDef, FieldKind, ForceWire, IntType, MessageDef, SchemaSet, Sensitivity};
use zeroize::Zeroize;

use crate::limits::{FieldBudget, ParseLimits, field_vec};
use crate::raw::{self, RawField, RawMessage, RawValue, encode_fields, split_messages_with};
use crate::secret::Secret;
use crate::ticket::{GlyphTicket, mint_local_ticket, scrub_candidates};

/// First account id pseudonym.
pub const ACCOUNT_PSEUDONYM_BASE: u64 = 10_000_001;

/// First session token placeholder.
pub const TOKEN_PSEUDONYM_BASE: u64 = 20_000_001;

/// Expiry written into placeholder tickets (fixed, so that redaction is deterministic).
const REDACTED_TICKET_EXPIRY: OffsetDateTime = time::macros::datetime!(2099-01-02 03:04:05 UTC);

/// Integers below this are too common to be treated as known identifiers when found in unmarked fields.
const MIN_SCANNED_INT: i128 = 100_000;

/// Shortest decimal account id and name searched for in unmarked text.
const MIN_SCANNED_DIGITS: usize = 6;
const MIN_SCANNED_NAME: usize = 4;
const MIN_SCANNED_SECRET: usize = 16;
/// Shortest ticket value (signature, `<token>`, `<ipAddress>`) searched for; `1.2.3.4` has 7 characters.
const MIN_SCANNED_TICKET_VALUE: usize = 7;

/// Nesting depth beyond which unknown nested sequences are only scanned, not parsed.
const MAX_DEPTH: usize = 8;

/// Stable replacements for the sensitive values of one capture.
///
/// Holds the original values (to keep replacements consistent and to scan for them); they are zeroed on
/// drop and never shown: [`fmt::Debug`] prints counts only.
#[derive(Default)]
pub struct Pseudonyms {
    accounts: Vec<(u64, u64)>,
    tokens: Vec<(i128, u64)>,
    emails: Vec<(Secret<String>, String)>,
    names: Vec<(Secret<String>, String)>,
    /// Original byte strings to overwrite wherever they appear, with the fill byte to use.
    known: Vec<(Secret<Vec<u8>>, u8)>,
}

impl Pseudonyms {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    fn remember_text(&mut self, text: &[u8], fill: u8, min_len: usize) {
        if text.len() >= min_len && !self.known.iter().any(|(k, _)| k.expose() == text) {
            self.known.push((Secret::new(text.to_vec()), fill));
            // Longest first, so that a value containing another is overwritten whole.
            self.known
                .sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
        }
    }

    /// The pseudonym of an account id (assigned on first sight: 10000001, 10000002, ...).
    pub fn account_id(&mut self, original: u64) -> u64 {
        if let Some((_, p)) = self.accounts.iter().find(|(o, _)| *o == original) {
            return *p;
        }
        let pseudonym = ACCOUNT_PSEUDONYM_BASE + self.accounts.len() as u64;
        self.accounts.push((original, pseudonym));
        let digits = original.to_string();
        self.remember_text(digits.as_bytes(), b'0', MIN_SCANNED_DIGITS);
        pseudonym
    }

    /// The placeholder of a session token (assigned on first sight: 20000001, 20000002, ...).
    pub fn token(&mut self, original: i128) -> u64 {
        if let Some((_, p)) = self.tokens.iter().find(|(o, _)| *o == original) {
            return *p;
        }
        let placeholder = TOKEN_PSEUDONYM_BASE + self.tokens.len() as u64;
        self.tokens.push((original, placeholder));
        placeholder
    }

    /// The pseudonym of an email: `player<k>@example.invalid`.
    pub fn email(&mut self, original: &str) -> String {
        if let Some((_, p)) = self.emails.iter().find(|(o, _)| o.expose() == original) {
            return p.clone();
        }
        let pseudonym = format!("player{}@example.invalid", self.emails.len() + 1);
        self.emails
            .push((Secret::new(original.to_owned()), pseudonym.clone()));
        self.remember_text(original.as_bytes(), b'x', 1);
        pseudonym
    }

    /// The pseudonym of a player name or other personal text: `player<k>`.
    pub fn name(&mut self, original: &str) -> String {
        if let Some((_, p)) = self.names.iter().find(|(o, _)| o.expose() == original) {
            return p.clone();
        }
        let pseudonym = format!("player{}", self.names.len() + 1);
        self.names
            .push((Secret::new(original.to_owned()), pseudonym.clone()));
        self.remember_text(original.as_bytes(), b'x', MIN_SCANNED_NAME);
        pseudonym
    }

    /// Registers a secret string (a signature, for instance) to be overwritten wherever it reappears.
    pub fn learn_secret_text(&mut self, original: &[u8]) {
        self.remember_text(original, b'x', MIN_SCANNED_SECRET);
    }

    /// Replacement for an integer found in an unmarked field, if it equals a known account id or token.
    fn known_int(&mut self, value: i128) -> Option<u64> {
        // Session nonces are negative as often as not; small magnitudes are too common to match.
        if value.unsigned_abs() < MIN_SCANNED_INT.unsigned_abs() {
            return None;
        }
        if let Some((_, p)) = self.accounts.iter().find(|(o, _)| i128::from(*o) == value) {
            return Some(*p);
        }
        self.tokens
            .iter()
            .find(|(o, _)| *o == value)
            .map(|(_, p)| *p)
    }

    /// Number of distinct account ids, tokens, emails and names seen.
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.accounts.len(),
            self.tokens.len(),
            self.emails.len(),
            self.names.len(),
        )
    }
}

impl Drop for Pseudonyms {
    fn drop(&mut self) {
        for (original, _) in &mut self.accounts {
            original.zeroize();
        }
        for (original, _) in &mut self.tokens {
            // A plain store before the free could be optimised away; zeroize's is volatile.
            original.zeroize();
        }
    }
}

impl fmt::Debug for Pseudonyms {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (accounts, tokens, emails, names) = self.counts();
        f.debug_struct("Pseudonyms")
            .field("accounts", &accounts)
            .field("tokens", &tokens)
            .field("emails", &emails)
            .field("names", &names)
            .field("known_texts", &self.known.len())
            .finish()
    }
}

/// What one redaction did, without any value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RedactionReport {
    /// Values of marked fields replaced.
    pub replaced: usize,
    /// Tickets replaced with placeholder tickets.
    pub tickets: usize,
    /// Known values overwritten in unmarked fields.
    pub scrubbed: usize,
    /// Unparseable bytes dropped: tails of nested sequences that may hold sensitive fields, and (from
    /// [`Redactor::apply_payload`]) payload bytes that do not form a well-formed message. With limits
    /// ([`Redactor::apply_with_limits`]), also what lies beyond them.
    pub dropped_bytes: usize,
    /// Field paths and what was done there.
    pub notes: Vec<String>,
}

/// Redacts messages with a schema set.
#[derive(Debug, Clone, Copy)]
pub struct Redactor;

impl Redactor {
    /// Returns a copy of `raw` without sensitive values (see the module documentation).
    pub fn apply(schema: &SchemaSet, raw: &RawMessage, pseudonyms: &mut Pseudonyms) -> RawMessage {
        Self::apply_with_report(schema, raw, pseudonyms).0
    }

    /// [`Redactor::apply`], also reporting what was replaced.
    pub fn apply_with_report(
        schema: &SchemaSet,
        raw: &RawMessage,
        pseudonyms: &mut Pseudonyms,
    ) -> (RawMessage, RedactionReport) {
        Self::apply_with_limits(schema, raw, pseudonyms, ParseLimits::UNLIMITED)
    }

    /// [`Redactor::apply_with_report`] within `limits`. Each pass (learning, then rewriting) parses at
    /// most [`ParseLimits::max_fields`] fields of the message, its top level included, down to
    /// [`ParseLimits::max_depth`] nested levels. What the rewriting pass cannot parse within the limits
    /// is dropped: top-level fields beyond the limit, and the part of a nested sequence beyond them.
    /// The report counts and names each case.
    pub fn apply_with_limits(
        schema: &SchemaSet,
        raw: &RawMessage,
        pseudonyms: &mut Pseudonyms,
        limits: ParseLimits,
    ) -> (RawMessage, RedactionReport) {
        let mut ctx = Ctx {
            schema,
            pseudonyms,
            report: RedactionReport::default(),
            budget: FieldBudget::new(limits),
        };
        let def = schema.message_by_id(raw.type_id);
        let path = def.map_or_else(|| format!("0x{:08X}", raw.type_id), |d| d.name.clone());
        // Learn first, so that values marked late in a message are also scrubbed from earlier fields.
        let fields = ctx.top_level(&raw.fields);
        ctx.learn_fields(def, fields, 0);
        ctx.budget = FieldBudget::new(limits);
        let fields = ctx.top_level(&raw.fields);
        let dropped = raw.fields.get(fields.len()..).unwrap_or_default();
        if !dropped.is_empty() {
            let bytes: usize = dropped.iter().map(RawField::encoded_len).sum();
            ctx.report.dropped_bytes += bytes;
            ctx.report.notes.push(format!(
                "{path}: {} field(s) beyond the parse limit of {} dropped ({bytes} byte(s))",
                dropped.len(),
                limits.max_fields
            ));
        }
        let fields = ctx.rewrite_fields(def, fields, &path, 0);
        let message = RawMessage {
            type_id: raw.type_id,
            fields,
        };
        let report = ctx.report;
        tracing::debug!(
            message_type = %path,
            replaced = report.replaced,
            tickets = report.tickets,
            scrubbed = report.scrubbed,
            dropped_bytes = report.dropped_bytes,
            "message redacted"
        );
        (message, report)
    }

    /// Learns the sensitive values of `raw` and assigns their pseudonyms, without rewriting anything.
    ///
    /// [`Redactor::apply`] only knows the values of the messages it has seen so far, so a value that shows up
    /// unmarked before its first marked occurrence would survive. A tool redacting a stored capture calls
    /// this on every message first and [`Redactor::apply`] on each afterwards.
    pub fn learn(schema: &SchemaSet, raw: &RawMessage, pseudonyms: &mut Pseudonyms) {
        Self::learn_with_limits(schema, raw, pseudonyms, ParseLimits::UNLIMITED);
    }

    /// [`Redactor::learn`] within `limits`, as the learning pass of [`Redactor::apply_with_limits`]:
    /// what does not fit is not learned.
    pub fn learn_with_limits(
        schema: &SchemaSet,
        raw: &RawMessage,
        pseudonyms: &mut Pseudonyms,
        limits: ParseLimits,
    ) {
        let mut ctx = Ctx {
            schema,
            pseudonyms,
            report: RedactionReport::default(),
            budget: FieldBudget::new(limits),
        };
        let fields = ctx.top_level(&raw.fields);
        ctx.learn_fields(schema.message_by_id(raw.type_id), fields, 0);
    }

    /// Redacts a whole segment payload (messages back to back, see [`crate::split_messages`]).
    ///
    /// Every message that parses is learned from first, then rewritten as by [`Redactor::apply`] and
    /// re-encoded in order. Bytes that do not form a well-formed message are dropped and reported: without
    /// a parse nothing tells which of them are sensitive (a login message with a field this codec cannot
    /// parse still holds a ticket), so they never reach the output.
    pub fn apply_payload(
        schema: &SchemaSet,
        payload: impl Into<Bytes>,
        pseudonyms: &mut Pseudonyms,
    ) -> (Vec<u8>, RedactionReport) {
        Self::apply_payload_with_limits(schema, payload, pseudonyms, ParseLimits::UNLIMITED)
    }

    /// [`Redactor::apply_payload`] within `limits`. The payload is split with [`split_messages_with`],
    /// so a message with too many fields, and everything after [`ParseLimits::max_messages`] items,
    /// is dropped and reported like any bytes that do not parse. Each message is redacted as by
    /// [`Redactor::apply_with_limits`].
    pub fn apply_payload_with_limits(
        schema: &SchemaSet,
        payload: impl Into<Bytes>,
        pseudonyms: &mut Pseudonyms,
        limits: ParseLimits,
    ) -> (Vec<u8>, RedactionReport) {
        let payload = payload.into();
        let items: Vec<_> = split_messages_with(payload.clone(), limits).collect();
        for message in items.iter().filter_map(|item| item.message.as_ref().ok()) {
            Self::learn_with_limits(schema, message, pseudonyms, limits);
        }
        let mut out = Vec::with_capacity(payload.len());
        let mut report = RedactionReport::default();
        for item in items {
            let anomaly = match &item.message {
                Ok(message) => {
                    let (clean, one) = Self::apply_with_limits(schema, message, pseudonyms, limits);
                    report.absorb(one);
                    match clean.encode_into(&mut out) {
                        Ok(()) => continue,
                        Err(err) => err.to_string(),
                    }
                }
                Err(anomaly) => anomaly.to_string(),
            };
            report.dropped_bytes += item.bytes.len();
            report.notes.push(format!(
                "payload offset {}: {anomaly}; {} byte(s) dropped",
                item.offset,
                item.bytes.len()
            ));
        }
        (out, report)
    }
}

impl RedactionReport {
    fn absorb(&mut self, other: RedactionReport) {
        self.replaced += other.replaced;
        self.tickets += other.tickets;
        self.scrubbed += other.scrubbed;
        self.dropped_bytes += other.dropped_bytes;
        self.notes.extend(other.notes);
    }
}

struct Ctx<'a, 'p> {
    schema: &'a SchemaSet,
    pseudonyms: &'p mut Pseudonyms,
    report: RedactionReport,
    /// The field budget of the current pass over the current message.
    budget: FieldBudget,
}

/// The schema field a raw field belongs to. A repeat of a non-repeated field still carries that field's
/// meaning (and sensitivity), so it maps to the same definition.
fn field_def<'d>(def: Option<&'d MessageDef>, raw: &RawField) -> Option<&'d FieldDef> {
    def.and_then(|d| d.field(raw.num))
}

fn inner_type_id(def: &MessageDef, fields: &[RawField]) -> u32 {
    def.envelope
        .as_ref()
        .and_then(|env| fields.iter().find(|f| f.num == env.type_field))
        .and_then(|f| f.value.as_int())
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0)
}

/// The definition of a nested field sequence: the struct of a `message` field, or the inner type an
/// envelope's type field names.
fn nested_def<'s>(
    schema: &'s SchemaSet,
    def: &MessageDef,
    fd: &FieldDef,
    siblings: &[RawField],
) -> Option<&'s MessageDef> {
    match &fd.kind {
        FieldKind::Message { name } => schema.message(name),
        FieldKind::EnvelopePayload => def
            .envelope
            .as_ref()
            .and_then(|env| schema.inner_message(env, inner_type_id(def, siblings))),
        _ => None,
    }
}

/// Integer value of wires 0 to 3 (the raw value is the pseudonym key, so no signedness is applied).
fn int_value(value: &RawValue) -> Option<i128> {
    value.as_int()
}

fn int_raw(value: u64, force: Option<ForceWire>) -> RawValue {
    let wide = i128::from(value);
    force
        .and_then(|f| RawValue::forced(wide, f))
        .or_else(|| RawValue::from_int(wide))
        .unwrap_or(RawValue::Varint(value))
}

impl Ctx<'_, '_> {
    /// The top-level fields that fit the pass's budget, charged.
    fn top_level<'f>(&mut self, fields: &'f [RawField]) -> &'f [RawField] {
        let keep = fields.len().min(self.budget.remaining());
        // `keep` fits by construction.
        let _ = self.budget.charge(keep);
        fields.get(..keep).unwrap_or_default()
    }

    /// Scans a nested sequence one level below the current one, within the budget.
    fn scan_nested(&mut self, bytes: &Bytes) -> raw::FieldScan {
        self.budget.scan_nested(bytes)
    }

    // ---------------------------------------------------------------- pass 1: learn the originals

    fn learn_fields(&mut self, def: Option<&MessageDef>, fields: &[RawField], depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for raw in fields {
            let fd = field_def(def, raw);
            let class = match (fd, def) {
                (Some(fd), _) => fd.sensitive,
                (None, Some(def)) => def.unknown_fields_sensitive,
                (None, None) => Sensitivity::None,
            };
            self.learn_value(class, &raw.value);
            if let (Some(fd), Some(def)) = (fd, def)
                && matches!(
                    fd.kind,
                    FieldKind::Message { .. } | FieldKind::EnvelopePayload
                )
                && let Some(bytes) = raw.value.as_bytes()
            {
                let nested = nested_def(self.schema, def, fd, fields);
                let scan = self.scan_nested(bytes);
                self.budget.enter();
                self.learn_fields(nested, &scan.fields, depth + 1);
                self.budget.leave();
            }
        }
    }

    fn learn_value(&mut self, class: Sensitivity, value: &RawValue) {
        match class {
            Sensitivity::None => {}
            Sensitivity::AccountId => match value {
                RawValue::Bytes(b) => {
                    if let Some(id) = std::str::from_utf8(b)
                        .ok()
                        .and_then(|t| t.trim().parse::<u64>().ok())
                    {
                        self.pseudonyms.account_id(id);
                    }
                }
                other => {
                    if let Some(v) = int_value(other) {
                        self.pseudonyms.account_id(v as u64);
                    }
                }
            },
            Sensitivity::Secret => match value {
                RawValue::Bytes(b) => {
                    let parsed = std::str::from_utf8(b)
                        .ok()
                        .map(|text| (text, GlyphTicket::parse(text)));
                    match parsed {
                        Some((text, Ok(identity))) => {
                            self.pseudonyms.account_id(identity.account_id);
                            self.pseudonyms.email(identity.email.expose());
                            for value in scrub_candidates(text) {
                                self.pseudonyms.remember_text(
                                    value.expose().as_bytes(),
                                    b'x',
                                    MIN_SCANNED_TICKET_VALUE,
                                );
                            }
                        }
                        _ => self.pseudonyms.learn_secret_text(b),
                    }
                }
                other => {
                    if let Some(v) = int_value(other) {
                        self.pseudonyms.token(v);
                    }
                }
            },
            Sensitivity::Personal => {
                if let Some(text) = value.as_bytes().and_then(|b| std::str::from_utf8(b).ok()) {
                    if text.contains('@') {
                        self.pseudonyms.email(text);
                    } else {
                        self.pseudonyms.name(text);
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- pass 2: rewrite

    fn rewrite_fields(
        &mut self,
        def: Option<&MessageDef>,
        fields: &[RawField],
        path: &str,
        depth: usize,
    ) -> Vec<RawField> {
        // The rewritten copy takes exactly as many slots as the fields it replaces.
        let mut out = field_vec(fields.len());
        for raw in fields {
            let fd = field_def(def, raw);
            let fpath = format!(
                "{path}.{}",
                fd.map_or_else(|| format!("#{}", raw.num), |f| f.name.clone())
            );
            let rewritten = match (fd, def) {
                (Some(fd), _) if fd.sensitive != Sensitivity::None => {
                    let ty = match &fd.kind {
                        FieldKind::Int { ty, .. } => Some(*ty),
                        _ => None,
                    };
                    self.rewrite_sensitive(fd.sensitive, fd.force_wire, ty, raw, &fpath)
                }
                (Some(fd), Some(def)) => self.rewrite_known(def, fd, raw, fields, &fpath, depth),
                (None, Some(def)) if def.unknown_fields_sensitive != Sensitivity::None => {
                    self.rewrite_sensitive(def.unknown_fields_sensitive, None, None, raw, &fpath)
                }
                _ => self.rewrite_unmarked(raw, &fpath, depth),
            };
            out.push(rewritten);
        }
        out
    }

    fn rewrite_sensitive(
        &mut self,
        class: Sensitivity,
        force: Option<ForceWire>,
        ty: Option<IntType>,
        raw: &RawField,
        path: &str,
    ) -> RawField {
        // Personal marks cover text (emails, names). An integer there is no personal text, but it may still
        // be a known account id or token, exactly as in an unmarked field.
        if class == Sensitivity::Personal && raw.value.as_bytes().is_none() {
            return self.rewrite_unmarked_value(raw, path, 0, false);
        }
        // A placeholder must fit the field's integer type, or the result would not decode.
        let fit = |value: u64| match ty {
            Some(ty) if !ty.contains(i128::from(value)) => u64::try_from(ty.max()).unwrap_or(0),
            _ => value,
        };
        self.report.replaced += 1;
        let value = match (&raw.value, class) {
            (RawValue::Bytes(b), Sensitivity::Secret) => {
                RawValue::Bytes(self.replace_secret_text(b, path))
            }
            (RawValue::Bytes(b), Sensitivity::AccountId) => {
                match std::str::from_utf8(b)
                    .ok()
                    .and_then(|t| t.trim().parse::<u64>().ok())
                {
                    Some(id) => {
                        RawValue::Bytes(Bytes::from(self.pseudonyms.account_id(id).to_string()))
                    }
                    None => RawValue::Bytes(Bytes::from(vec![b'x'; b.len()])),
                }
            }
            (RawValue::Bytes(b), _) => match std::str::from_utf8(b) {
                Ok(text) if text.contains('@') => {
                    RawValue::Bytes(Bytes::from(self.pseudonyms.email(text)))
                }
                Ok(text) => RawValue::Bytes(Bytes::from(self.pseudonyms.name(text))),
                Err(_) => RawValue::Bytes(Bytes::from(vec![b'x'; b.len()])),
            },
            (RawValue::Extended { wire, payload }, _) => RawValue::Extended {
                wire: *wire,
                payload: match class {
                    Sensitivity::AccountId => self.pseudonyms.account_id(*payload),
                    _ => self.pseudonyms.token(i128::from(*payload)),
                },
            },
            (other, Sensitivity::AccountId) => match int_value(other) {
                Some(v) => int_raw(fit(self.pseudonyms.account_id(v as u64)), force),
                None => other.clone(),
            },
            (other, Sensitivity::Secret) => match int_value(other) {
                Some(v) => int_raw(fit(self.pseudonyms.token(v)), force),
                None => other.clone(),
            },
            // Personal integers returned above, and `Sensitivity::None` is never passed in.
            (other, _) => other.clone(),
        };
        RawField::new(raw.num, value)
    }

    fn replace_secret_text(&mut self, original: &Bytes, path: &str) -> Bytes {
        if let Ok(text) = std::str::from_utf8(original)
            && let Ok(identity) = GlyphTicket::parse(text)
        {
            let account = self.pseudonyms.account_id(identity.account_id);
            let email = self.pseudonyms.email(identity.email.expose());
            let minted = mint_local_ticket(account, &email, REDACTED_TICKET_EXPIRY);
            let replacement = if GlyphTicket::split(text).signature.is_some() {
                minted.text()
            } else {
                minted.xml().clone()
            };
            self.report.tickets += 1;
            self.report
                .notes
                .push(format!("{path}: ticket replaced with a placeholder"));
            return Bytes::copy_from_slice(replacement.expose().as_bytes());
        }
        Bytes::from(vec![b'A'; original.len()])
    }

    fn rewrite_known(
        &mut self,
        def: &MessageDef,
        fd: &FieldDef,
        raw: &RawField,
        siblings: &[RawField],
        path: &str,
        depth: usize,
    ) -> RawField {
        match (&fd.kind, raw.value.as_bytes()) {
            (FieldKind::Message { .. } | FieldKind::EnvelopePayload, Some(bytes)) => {
                let nested = nested_def(self.schema, def, fd, siblings);
                let rewritten = self.rewrite_nested(nested, bytes, path, depth + 1);
                RawField::new(raw.num, RawValue::Bytes(rewritten))
            }
            _ => self.rewrite_unmarked_value(raw, path, depth, false),
        }
    }

    fn rewrite_unmarked(&mut self, raw: &RawField, path: &str, depth: usize) -> RawField {
        self.rewrite_unmarked_value(raw, path, depth, true)
    }

    /// Fields without a sensitivity mark: replace known integers, scan text, and (for unknown fields)
    /// look inside values that parse as nested field sequences.
    fn rewrite_unmarked_value(
        &mut self,
        raw: &RawField,
        path: &str,
        depth: usize,
        guess_nested: bool,
    ) -> RawField {
        match &raw.value {
            RawValue::Bytes(bytes) => {
                if guess_nested
                    && depth < MAX_DEPTH
                    && bytes.len() >= 2
                    && raw::is_sequence_where(bytes, |_, _| true)
                {
                    let rewritten = self.rewrite_nested(None, bytes, path, depth + 1);
                    return RawField::new(raw.num, RawValue::Bytes(rewritten));
                }
                match self.scrub(bytes, path) {
                    Some(scrubbed) => RawField::new(raw.num, RawValue::Bytes(scrubbed)),
                    None => raw.clone(),
                }
            }
            RawValue::Extended { wire, payload } => {
                match self.pseudonyms.known_int(i128::from(*payload)) {
                    Some(p) => {
                        self.report.scrubbed += 1;
                        RawField::new(
                            raw.num,
                            RawValue::Extended {
                                wire: *wire,
                                payload: p,
                            },
                        )
                    }
                    None => raw.clone(),
                }
            }
            other => match int_value(other).and_then(|v| self.pseudonyms.known_int(v)) {
                Some(p) => {
                    self.report.scrubbed += 1;
                    self.report
                        .notes
                        .push(format!("{path}: known identifier replaced"));
                    RawField::new(raw.num, int_raw(p, None))
                }
                None => raw.clone(),
            },
        }
    }

    /// Redacts a nested field sequence. When it does not parse, the parsed prefix is redacted and the rest
    /// is dropped if the schema says the sequence holds sensitive fields, else kept after a scan. What the
    /// parse limits stopped is always dropped. It parses, so it may hold integers a scan cannot see, such
    /// as a known account id that a parse would have replaced.
    fn rewrite_nested(
        &mut self,
        def: Option<&MessageDef>,
        bytes: &Bytes,
        path: &str,
        depth: usize,
    ) -> Bytes {
        if depth > MAX_DEPTH {
            return self.scrub(bytes, path).unwrap_or_else(|| bytes.clone());
        }
        let scan = self.scan_nested(bytes);
        self.budget.enter();
        let fields = self.rewrite_fields(def, &scan.fields, path, depth);
        self.budget.leave();
        match scan.outcome {
            Ok(()) if fields == scan.fields => bytes.clone(),
            Ok(()) => Bytes::from(encode_fields(&fields)),
            Err(err) => {
                let tail = bytes.slice(scan.consumed.min(bytes.len())..);
                let beyond_limits = err.is_limit();
                let drop_tail =
                    beyond_limits || def.is_some_and(|d| self.schema.holds_sensitive(d));
                if drop_tail {
                    let what = if beyond_limits {
                        "byte(s) beyond the parse limits"
                    } else {
                        "unparseable byte(s)"
                    };
                    self.report.dropped_bytes += tail.len();
                    self.report
                        .notes
                        .push(format!("{path}: {} {what} dropped ({err})", tail.len()));
                    return Bytes::from(encode_fields(&fields));
                }
                let tail = self.scrub(&tail, path).unwrap_or(tail);
                let mut out = encode_fields(&fields);
                out.pop(); // the end marker; the original tail follows as it was
                out.extend_from_slice(&tail);
                Bytes::from(out)
            }
        }
    }

    /// Overwrites, with the same length, every known original value and every ticket-shaped region in
    /// `bytes`. `None` when nothing matched.
    fn scrub(&mut self, bytes: &Bytes, path: &str) -> Option<Bytes> {
        let mut out: Option<Vec<u8>> = None;
        let mut hits = 0;
        for (start, end) in ticket_regions(bytes) {
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            if let Some(region) = buf.get_mut(start..end) {
                region.fill(b'x');
                hits += 1;
            }
        }
        for (needle, fill) in &self.pseudonyms.known {
            let needle = needle.expose();
            if needle.is_empty() {
                continue;
            }
            let current: &[u8] = out.as_deref().unwrap_or(bytes);
            let positions: Vec<usize> = current
                .windows(needle.len())
                .enumerate()
                .filter(|(_, w)| *w == needle.as_slice())
                .map(|(i, _)| i)
                .collect();
            if positions.is_empty() {
                continue;
            }
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            for position in positions {
                if let Some(region) = buf.get_mut(position..position + needle.len()) {
                    region.fill(*fill);
                    hits += 1;
                }
            }
        }
        if hits > 0 {
            self.report.scrubbed += hits;
            self.report.notes.push(format!(
                "{path}: {hits} known value(s) overwritten in place"
            ));
        }
        out.map(Bytes::from)
    }
}

/// Byte ranges of ticket-shaped text: from `<?xml` or `<authTicket` through `</authTicket>` (or the end),
/// and `Signature:` lines.
fn ticket_regions(bytes: &[u8]) -> Vec<(usize, usize)> {
    fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
        haystack
            .get(from..)?
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|p| p + from)
    }
    let mut regions = Vec::new();
    let mut from = 0;
    while let Some(open) = find(bytes, b"<authTicket", from) {
        // Include an XML declaration directly before the root (only whitespace after its `?>`).
        let start = bytes
            .get(..open)
            .and_then(|before| {
                let decl = before.windows(5).rposition(|w| w == b"<?xml")?;
                let close = find(before, b"?>", decl)?;
                before
                    .get(close + 2..)?
                    .iter()
                    .all(u8::is_ascii_whitespace)
                    .then_some(decl)
            })
            .unwrap_or(open);
        let end = find(bytes, b"</authTicket>", open)
            .map(|close| close + b"</authTicket>".len())
            .unwrap_or(bytes.len());
        regions.push((start, end));
        from = end;
    }
    let mut from = 0;
    while let Some(sig) = find(bytes, b"Signature:", from) {
        let end = find(bytes, b"\n", sig).unwrap_or(bytes.len());
        regions.push((sig, end));
        from = end;
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudonyms_are_stable() {
        let mut p = Pseudonyms::new();
        assert_eq!(p.account_id(555_555_555), 10_000_001);
        assert_eq!(p.account_id(666_666_666), 10_000_002);
        assert_eq!(p.account_id(555_555_555), 10_000_001);
        assert_eq!(p.email("a@b.c"), "player1@example.invalid");
        assert_eq!(p.email("d@e.f"), "player2@example.invalid");
        assert_eq!(p.email("a@b.c"), "player1@example.invalid");
        assert_eq!(p.token(-5), TOKEN_PSEUDONYM_BASE);
        let debug = format!("{p:?}");
        assert!(!debug.contains("555"), "{debug}");
        assert!(!debug.contains("a@b.c"), "{debug}");
    }

    #[test]
    fn ticket_region_detection() {
        let text =
            b"pre <?xml version=\"1.0\"?>\n<authTicket><a/></authTicket> post Signature: abc\nend";
        let regions = ticket_regions(text);
        assert_eq!(regions.len(), 2);
        let (start, end) = regions[0];
        assert_eq!(&text[start..start + 5], b"<?xml");
        assert_eq!(&text[end - 13..end], b"</authTicket>");
        let (sig_start, sig_end) = regions[1];
        assert_eq!(&text[sig_start..sig_end], b"Signature: abc");
    }
}
