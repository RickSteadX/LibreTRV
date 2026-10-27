//! Per-message redaction for captures and goldens.
//!
//! [`Redactor::apply`] rewrites a message so that no ticket, signature, session token, account id or email
//! survives, while the result still parses and decodes with the same schema:
//!
//! - secret ticket XML becomes a placeholder ticket minted for the pseudonymised identity
//!   ([`crate::ticket::mint_local_ticket`]); other secret text (signatures) becomes a same-length run of `A`;
//!   secret integers (session tokens) map to stable placeholders from 20000001;
//! - account ids map to stable pseudonyms 10000001, 10000002, ... per distinct value;
//! - personal text becomes `player<k>@example.invalid` when the whole text is one email address
//!   ([`is_email_address`]), otherwise `player<k>` (a chat line that holds an address, too);
//! - envelope payloads and nested messages are redacted recursively with their own schema, parsed under
//!   the set's hints for the type id the schema lays them out as ([`nested_type_id`]: an envelope's
//!   inner type by its type field, a `message` field's type when it has an id), so that their Floats
//!   and Results parse;
//! - embedded structs (wire 23) are redacted with the schema of the type their field names, or else of the
//!   type their id names ([`trove_schema::SchemaSet::embedded_message`]); list items (wire 31) with the
//!   list's item kind. A mark on a struct or list field applies to every value inside it. Under `personal`
//!   only text and bytes are rewritten (integers only where they equal a known account id or token, and
//!   booleans, single bytes, floats and doubles stay); under `secret` or `account_id` a double, a float or
//!   a single byte (wire 4) becomes 0 and a boolean stays, and in a field of kind `byte`, `f32` or `f64`
//!   a 0 or 1 that travelled as wire 0 or 1 becomes wire 0. None of these is learned. A result's text
//!   (wire 6, parsed under [`crate::Hint::Result`]) is learned and rewritten as any text is, and its code
//!   stays. A struct whose type id is not the type its field names is laid out by its id, under the
//!   strongest mark the named type carries ([`trove_schema::SchemaSet::strongest_sensitivity`]);
//! - a blob whose layout marks parts of itself ([`crate::blob`], an entity's name inside a zlib blob, say)
//!   has those parts learned and overwritten in place with the same length, and its transform redone; one
//!   whose marked parts cannot be found is dropped;
//! - as a second line of defence, every other wire-6 value (a result's text too) is scanned for the
//!   original values seen so far in the capture (marked values, plus a ticket's signature, `<token>` and
//!   `<ipAddress>`; not text of fewer than three distinct byte values, nor free text such as a short chat
//!   line that is not specific enough, [`is_specific_free_text`]) and for ticket-shaped text, which are
//!   overwritten in place with the same length, and integers equal to a known account id or token are
//!   replaced too (also in fields marked personal, which only rewrite text).
//!
//! Unknown wire-6 values that parse as field sequences are read as such by both passes alike, without
//! hints (a guess has no type id), so a marked value inside them (in an embedded struct whose id the
//! schema set knows) is learned before anything is rewritten. A nested sequence that has to be
//! re-encoded is checked against its own bytes: one that is not its canonical encoding would change bytes
//! that nothing targeted, and [`RedactionReport::non_canonical`] counts it, so that a caller that must
//! keep every other byte can drop the message.
//!
//! [`Pseudonyms`] is shared across a capture, so values stay consistent across messages and connections.
//! [`Redactor::learn`] runs the first pass alone: a capture tool that learns from every message before
//! rewriting any also scrubs values that appear unmarked before their marked occurrence.
//! [`Redactor::apply_payload`] redacts a whole segment payload, split under the schema set's own hints
//! (its Floats and Results), and drops what does not parse.
//! Known limits: values inside zlib-compressed blobs are not scanned (only their marked parts are found),
//! and a sensitive value whose field the schema does not mark is only caught when the same value also
//! appears in a marked field.
//!
//! The `_with_limits` variants enforce [`ParseLimits`] (see `crate::limits`). Each pass over a message
//! parses at most `max_fields` of its fields, down to `max_depth` levels. What lies beyond is dropped and
//! reported, at the top level and in nested sequences alike. It would parse, so it may hold integers (an
//! account id, a token) that only a parse replaces and a scan of its bytes misses. A value marked only in
//! the dropped part is not learned from the message, so an unmarked copy of it elsewhere is scrubbed only
//! if another message taught it. One message then costs at most three times `max_fields` field slots:
//! the fields each pass parses and their rewritten copies.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::BuildHasher;

use bytes::Bytes;
use time::OffsetDateTime;
use trove_schema::{FieldDef, FieldKind, ForceWire, IntType, MessageDef, SchemaSet, Sensitivity};
use zeroize::Zeroize;

use crate::limits::{FieldBudget, ParseLimits, field_vec, value_vec};
use crate::raw::{
    self, F32Bits, F64Bits, Hint, RawField, RawMessage, RawValue, ResultValue, WireHints,
    encode_fields, split_messages_hinted_with,
};
use crate::secret::Secret;
use crate::ticket::{GlyphTicket, mint_local_ticket, scrub_candidates, ticket_secrets};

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
/// Fewest distinct byte values a name, email or secret needs to be searched for in unmarked text. One
/// of fewer (four zero bytes in a binary field marked personal, say) matches runs in unrelated data, and
/// leakscan's post-scan skips such values too. Account id digits are searched regardless.
const MIN_SCANNED_DISTINCT: usize = 3;
/// Shortest free text (a chat line) of one word searched for in unmarked text: a short line is often a
/// common word that also occurs in asset paths and other protocol data.
pub const MIN_SCANNED_FREE_TEXT: usize = 8;

/// Nesting depth beyond which nested sequences are only scanned, not parsed, and structs and lists are
/// dropped. Every kind of nesting counts: nested sequences, envelope payloads, structs and lists.
const MAX_DEPTH: usize = 8;

/// Stable replacements for the sensitive values of one capture.
///
/// Holds the original values (to keep replacements consistent and to scan for them); they are zeroed on
/// drop and never shown: [`fmt::Debug`] prints counts only. Lookups go through indexes keyed by a keyed hash
/// of the original, never the original itself, so learning many values stays linear.
#[derive(Default)]
pub struct Pseudonyms {
    /// What the redaction removes ([`Scope`]); every redaction sharing this set has it.
    scope: Scope,
    accounts: Vec<(u64, u64)>,
    tokens: Vec<(i128, u64)>,
    emails: Vec<(Secret<String>, String)>,
    names: Vec<(Secret<String>, String)>,
    /// Original byte strings to overwrite wherever they appear, each with its replacement of the
    /// same length.
    known: Vec<(Secret<Vec<u8>>, Vec<u8>)>,
    /// Positions in the lists above by hashed original.
    index: Index,
    /// `known` by the first two bytes of each entry; rebuilt after `known` changes.
    prefixes: Option<PrefixIndex>,
}

/// The entries of [`Pseudonyms`]' `known` list by their first two bytes: a counting-sort table of
/// 65,536 buckets. It reveals those bytes, so it is zeroed on drop like the originals.
struct PrefixIndex {
    /// Where each bucket starts in `ids`; one more entry than there are buckets.
    starts: Vec<u32>,
    /// Positions in `known`, by bucket.
    ids: Vec<u32>,
}

impl PrefixIndex {
    fn new(known: &[(Secret<Vec<u8>>, Vec<u8>)]) -> Self {
        let key = |needle: &[u8]| match needle {
            [a, b, ..] => Some(usize::from(u16::from_be_bytes([*a, *b]))),
            _ => None,
        };
        let mut starts = vec![0u32; 65_537];
        for (needle, _) in known {
            if let Some(k) = key(needle.expose()) {
                starts[k + 1] += 1;
            }
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut fill = starts.clone();
        let mut ids = vec![0u32; starts[65_536] as usize];
        for (at, (needle, _)) in known.iter().enumerate() {
            if let Some(k) = key(needle.expose()) {
                ids[fill[k] as usize] = at as u32;
                fill[k] += 1;
            }
        }
        fill.zeroize();
        Self { starts, ids }
    }

    /// Positions of the entries that start with `a`, `b`.
    fn get(&self, a: u8, b: u8) -> &[u32] {
        let k = usize::from(u16::from_be_bytes([a, b]));
        let (start, end) = (self.starts[k] as usize, self.starts[k + 1] as usize);
        self.ids.get(start..end).unwrap_or_default()
    }
}

impl Drop for PrefixIndex {
    fn drop(&mut self) {
        self.starts.zeroize();
        self.ids.zeroize();
    }
}

/// Hashed originals and their positions in the lists of [`Pseudonyms`].
#[derive(Default)]
struct Index {
    hasher: RandomState,
    accounts: HashMap<u64, Vec<usize>>,
    tokens: HashMap<u64, Vec<usize>>,
    emails: HashMap<u64, Vec<usize>>,
    names: HashMap<u64, Vec<usize>>,
    known: HashMap<u64, Vec<usize>>,
}

impl Index {
    fn key<T: std::hash::Hash + ?Sized>(&self, value: &T) -> u64 {
        self.hasher.hash_one(value)
    }
}

/// The position in `list` of the entry equal to `original`, among those `index` holds under `key`.
fn find<T>(
    index: &HashMap<u64, Vec<usize>>,
    key: u64,
    list: &[T],
    is: impl Fn(&T) -> bool,
) -> Option<usize> {
    index
        .get(&key)?
        .iter()
        .copied()
        .find(|&at| list.get(at).is_some_and(&is))
}

impl Pseudonyms {
    /// An empty set, for a redaction of [`Scope::Full`].
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty set, for a redaction of `scope`.
    pub fn with_scope(scope: Scope) -> Self {
        let mut set = Self::default();
        set.scope = scope;
        set
    }

    /// The scope of the redactions sharing this set.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// Remembers `text` to be overwritten with `replacement`, which has its length.
    fn remember_text(&mut self, text: &[u8], replacement: Vec<u8>, min_len: usize) {
        debug_assert_eq!(text.len(), replacement.len());
        if text.len() < min_len || text.len() != replacement.len() {
            return;
        }
        let key = self.index.key(text);
        if find(&self.index.known, key, &self.known, |(k, _)| {
            k.expose() == text
        })
        .is_some()
        {
            return;
        }
        self.index
            .known
            .entry(key)
            .or_default()
            .push(self.known.len());
        self.known.push((Secret::new(text.to_vec()), replacement));
        self.prefixes = None;
    }

    /// [`Self::remember_text`] for a name, email or secret, overwritten with `x`: skipped when the text
    /// has fewer than [`MIN_SCANNED_DISTINCT`] distinct byte values.
    fn remember_varied_text(&mut self, text: &[u8], min_len: usize) {
        if distinct_bytes(text) >= MIN_SCANNED_DISTINCT {
            self.remember_text(text, vec![b'x'; text.len()], min_len);
        }
    }

    /// The pseudonym of an account id (assigned on first sight: 10000001, 10000002, ...).
    pub fn account_id(&mut self, original: u64) -> u64 {
        let key = self.index.key(&original);
        if let Some(at) = find(&self.index.accounts, key, &self.accounts, |(o, _)| {
            *o == original
        }) {
            return self.accounts[at].1;
        }
        let pseudonym = ACCOUNT_PSEUDONYM_BASE + self.accounts.len() as u64;
        self.index
            .accounts
            .entry(key)
            .or_default()
            .push(self.accounts.len());
        self.accounts.push((original, pseudonym));
        let digits = original.to_string();
        let replacement = padded_digits(pseudonym, digits.len());
        self.remember_text(digits.as_bytes(), replacement, MIN_SCANNED_DIGITS);
        pseudonym
    }

    /// The placeholder of a session token (assigned on first sight: 20000001, 20000002, ...).
    pub fn token(&mut self, original: i128) -> u64 {
        let key = self.index.key(&original);
        if let Some(at) = find(&self.index.tokens, key, &self.tokens, |(o, _)| {
            *o == original
        }) {
            return self.tokens[at].1;
        }
        let placeholder = TOKEN_PSEUDONYM_BASE + self.tokens.len() as u64;
        self.index
            .tokens
            .entry(key)
            .or_default()
            .push(self.tokens.len());
        self.tokens.push((original, placeholder));
        placeholder
    }

    /// The pseudonym of an email: `player<k>@example.invalid`.
    pub fn email(&mut self, original: &str) -> String {
        let key = self.index.key(original);
        if let Some(at) = find(&self.index.emails, key, &self.emails, |(o, _)| {
            o.expose() == original
        }) {
            return self.emails[at].1.clone();
        }
        let pseudonym = format!("player{}@example.invalid", self.emails.len() + 1);
        self.index
            .emails
            .entry(key)
            .or_default()
            .push(self.emails.len());
        self.emails
            .push((Secret::new(original.to_owned()), pseudonym.clone()));
        self.remember_varied_text(original.as_bytes(), 1);
        pseudonym
    }

    /// The `player<k>` pseudonym of a name or free text, assigned on first sight.
    fn name_pseudonym(&mut self, original: &str) -> String {
        let key = self.index.key(original);
        if let Some(at) = find(&self.index.names, key, &self.names, |(o, _)| {
            o.expose() == original
        }) {
            return self.names[at].1.clone();
        }
        let pseudonym = format!("player{}", self.names.len() + 1);
        self.index
            .names
            .entry(key)
            .or_default()
            .push(self.names.len());
        self.names
            .push((Secret::new(original.to_owned()), pseudonym.clone()));
        pseudonym
    }

    /// The pseudonym of a player name or other personal text: `player<k>`.
    pub fn name(&mut self, original: &str) -> String {
        let pseudonym = self.name_pseudonym(original);
        // Also when the text came as free text first, which may not have been searched for.
        self.remember_varied_text(original.as_bytes(), MIN_SCANNED_NAME);
        pseudonym
    }

    /// The pseudonym of free personal text such as a chat line: `player<k>`, from the same series as
    /// names. It is searched for elsewhere only when it is specific enough ([`is_specific_free_text`]).
    pub fn free_text(&mut self, original: &str) -> String {
        let pseudonym = self.name_pseudonym(original);
        if is_specific_free_text(original) {
            self.remember_varied_text(original.as_bytes(), MIN_SCANNED_NAME);
        }
        pseudonym
    }

    /// Registers a secret string (a signature, for instance) to be overwritten wherever it reappears.
    pub fn learn_secret_text(&mut self, original: &[u8]) {
        self.remember_varied_text(original, MIN_SCANNED_SECRET);
    }

    /// Replacement for an integer found in an unmarked field, if it equals a known account id or token.
    fn known_int(&mut self, value: i128) -> Option<u64> {
        // Session nonces are negative as often as not; small magnitudes are too common to match.
        if value.unsigned_abs() < MIN_SCANNED_INT.unsigned_abs() {
            return None;
        }
        if let Ok(id) = u64::try_from(value) {
            let key = self.index.key(&id);
            if let Some(at) = find(&self.index.accounts, key, &self.accounts, |(o, _)| *o == id) {
                return Some(self.accounts[at].1);
            }
        }
        let key = self.index.key(&value);
        find(&self.index.tokens, key, &self.tokens, |(o, _)| *o == value)
            .map(|at| self.tokens[at].1)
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

/// `value` in decimal, padded on the left with `0` to `len` digits, so that a decimal account id in
/// text is replaced by its pseudonym, which parses to the same number; all `0` when the pseudonym
/// has more digits than `len`.
#[must_use]
pub fn padded_digits(value: u64, len: usize) -> Vec<u8> {
    let digits = value.to_string();
    if digits.len() > len {
        return vec![b'0'; len];
    }
    format!("{digits:0>len$}").into_bytes()
}

/// Number of distinct byte values in `bytes`.
fn distinct_bytes(bytes: &[u8]) -> usize {
    let mut seen = [false; 256];
    bytes.iter().for_each(|b| seen[usize::from(*b)] = true);
    seen.iter().filter(|s| **s).count()
}

/// Whether `text`, trimmed, is one email address and nothing else: a local part, `@`, and a host name
/// with a dot and a top-level label of two or more letters, without whitespace. Personal text that only
/// holds an address among other words (a chat line) is not one.
pub fn is_email_address(text: &str) -> bool {
    let text = text.trim();
    let Some((local, host)) = text.split_once('@') else {
        return false;
    };
    let local_ok = !local.is_empty()
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(&b));
    let labels: Vec<&str> = host.split('.').collect();
    let host_ok = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()));
    local_ok && host_ok
}

/// The words of `text` that are email addresses by themselves ([`is_email_address`]), split at
/// whitespace and at `<>"'(),;`.
pub fn email_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "<>\"'(),;".contains(c))
        .filter(|word| is_email_address(word))
}

/// Whether free personal text (a chat line) is specific enough to be searched for in unmarked data: at
/// least [`MIN_SCANNED_FREE_TEXT`] bytes, or more than one word. A shorter line is pseudonymised where it
/// is marked but not searched for elsewhere, where it would mostly hit unrelated data.
pub fn is_specific_free_text(text: &str) -> bool {
    text.len() >= MIN_SCANNED_FREE_TEXT || text.split_whitespace().count() > 1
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
    /// Unparseable bytes dropped: tails of nested sequences that may hold sensitive fields, structs and
    /// lists nested deeper than the redactor walks, blobs whose marked parts were not found, and (from
    /// [`Redactor::apply_payload`]) payload bytes that do not form a well-formed message. With limits
    /// ([`Redactor::apply_with_limits`]), also what lies beyond them.
    pub dropped_bytes: usize,
    /// Nested sequences re-encoded that were not their own canonical encoding (a non-minimal varint, say):
    /// the rewritten message changed bytes that redaction did not target.
    pub non_canonical: usize,
    /// Field paths and what was done there.
    pub notes: Vec<String>,
}

/// A schema set's own hints, the ones its generated `HINTS` table holds: a field of a type is a Float
/// or a Result where a type with that id names it `f32` or `result`, or a list of them
/// ([`FieldKind::hinted`]). trove-schema makes the types that share an id agree on the fields they both
/// name, so the first that names the field answers: the top-level type, else an inner type.
impl WireHints for SchemaSet {
    fn kind(&self, type_id: u32, field: u32) -> Option<Hint> {
        // The top-level type with the id, else the first inner type; the other inner types with the
        // id only when that one does not name the field.
        let first = self.embedded_message(type_id)?;
        let fd = first.field(field).or_else(|| {
            self.inner_types()
                .filter(|t| t.id == type_id)
                .filter_map(|t| self.message(&t.name))
                .find_map(|def| def.field(field))
        })?;
        match fd.kind.hinted()? {
            FieldKind::F32 => Some(Hint::Float),
            FieldKind::Result => Some(Hint::Result),
            _ => None,
        }
    }
}

/// What a redaction removes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every value the schema marks (secret, account id, personal), as the module documentation
    /// describes.
    #[default]
    Full,
    /// The Glyph ticket alone: the ticket XML and its signature where the schema marks them secret
    /// ([`TICKET_FIELDS`], `AUTH_LOGIN` and `WORLD_LOGIN`), and the ticket's signature and `<token>`
    /// wherever else they appear, with ticket-shaped text. The placeholder ticket carries a fixed
    /// placeholder identity ([`TICKET_ONLY_PLACEHOLDER_EMAIL`]). Nothing else is learned or rewritten: account ids, emails, names, chat,
    /// session tokens and the marked parts of blobs stay as they travelled (the owner's policy of
    /// 2026-10-23).
    TicketOnly,
    /// The Glyph ticket as under [`Scope::TicketOnly`], and every value marked `account_id` as
    /// under [`Scope::Full`]: the account ids the schema marks (the player's own: the Glyph
    /// account id and the social id, `AUTH_LOGIN`, `WORLD_LOGIN`, `WORLD_PERMISSION_STATE`, ...)
    /// become their pseudonyms, also where they appear unmarked as integers or decimal text, and
    /// the placeholder ticket carries the Glyph account id's pseudonym with the placeholder email
    /// ([`TICKET_ONLY_PLACEHOLDER_EMAIL`]). Nothing else is learned or rewritten (trove-contrib's
    /// policy of 2026-10-27; its emails are trovecap's to remove).
    TicketAndAccountIds,
}

/// The email of the placeholder ticket a [`Scope::TicketOnly`] redaction writes, with the account id
/// [`ACCOUNT_PSEUDONYM_BASE`]: a fixed placeholder identity, never learned or searched for.
pub const TICKET_ONLY_PLACEHOLDER_EMAIL: &str = "player@example.invalid";

/// The fields that carry a Glyph ticket, by their schema name, under a secret mark: the ticket XML
/// and its signature ([`Scope::TicketOnly`]).
pub const TICKET_FIELDS: [&str; 2] = ["ticket_xml", "signature"];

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
        ctx.learn_fields(def, fields, 0, Sensitivity::None);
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
        let fields = ctx.rewrite_fields(def, fields, &path, 0, Sensitivity::None);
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
        ctx.learn_fields(
            schema.message_by_id(raw.type_id),
            fields,
            0,
            Sensitivity::None,
        );
    }

    /// Redacts a whole segment payload (messages back to back, see [`crate::split_messages`]).
    ///
    /// The payload is split under the schema set's own hints ([`WireHints`] for [`SchemaSet`]), so the
    /// Floats and Results of its types parse. Every message that parses is learned from first, then
    /// rewritten as by [`Redactor::apply`] and re-encoded in order. Bytes that do not form a well-formed
    /// message are dropped and reported: without a parse nothing tells which of them are sensitive (a
    /// login message with a field this codec cannot parse still holds a ticket), so they never reach the
    /// output.
    pub fn apply_payload(
        schema: &SchemaSet,
        payload: impl Into<Bytes>,
        pseudonyms: &mut Pseudonyms,
    ) -> (Vec<u8>, RedactionReport) {
        Self::apply_payload_with_limits(schema, payload, pseudonyms, ParseLimits::UNLIMITED)
    }

    /// [`Redactor::apply_payload`] within `limits`. The payload is split with
    /// [`split_messages_hinted_with`] under the set's hints, so a message with too many fields, and
    /// everything after [`ParseLimits::max_messages`] items, is dropped and reported like any bytes that
    /// do not parse. Each message is redacted as by [`Redactor::apply_with_limits`].
    pub fn apply_payload_with_limits(
        schema: &SchemaSet,
        payload: impl Into<Bytes>,
        pseudonyms: &mut Pseudonyms,
        limits: ParseLimits,
    ) -> (Vec<u8>, RedactionReport) {
        let payload = payload.into();
        let items: Vec<_> = split_messages_hinted_with(payload.clone(), schema, limits).collect();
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
        self.non_canonical += other.non_canonical;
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

impl Ctx<'_, '_> {
    /// The mark a field is redacted under: its own or the enclosing `floor` ([`field_class`]), and
    /// under [`Scope::TicketOnly`] only a ticket field's secret mark ([`TICKET_FIELDS`]).
    fn class_of(
        &self,
        def: Option<&MessageDef>,
        fd: Option<&FieldDef>,
        floor: Sensitivity,
    ) -> Sensitivity {
        match self.pseudonyms.scope {
            Scope::Full => field_class(def, fd, floor),
            Scope::TicketOnly => ticket_class(fd),
            Scope::TicketAndAccountIds => match field_class(def, fd, floor) {
                Sensitivity::AccountId => Sensitivity::AccountId,
                _ => ticket_class(fd),
            },
        }
    }

    /// Whether the marked parts of blobs are learned and overwritten: not under
    /// [`Scope::TicketOnly`], since no blob carries a ticket.
    fn blob_parts(&self) -> bool {
        self.pseudonyms.scope == Scope::Full
    }
}

/// A ticket field's secret mark ([`TICKET_FIELDS`]), else none.
fn ticket_class(fd: Option<&FieldDef>) -> Sensitivity {
    match fd {
        Some(fd)
            if fd.sensitive == Sensitivity::Secret && TICKET_FIELDS.contains(&fd.name.as_str()) =>
        {
            Sensitivity::Secret
        }
        _ => Sensitivity::None,
    }
}

/// The schema field a raw field belongs to. A repeat of a non-repeated field still carries that field's
/// meaning (and sensitivity), so it maps to the same definition.
fn field_def<'d>(def: Option<&'d MessageDef>, raw: &RawField) -> Option<&'d FieldDef> {
    def.and_then(|d| d.field(raw.num))
}

/// The sensitivity a field is redacted with: its own mark, the sequence's mark for unknown fields, else
/// `floor`, the mark of a struct or list that holds the sequence.
fn field_class(def: Option<&MessageDef>, fd: Option<&FieldDef>, floor: Sensitivity) -> Sensitivity {
    let own = match (fd, def) {
        (Some(fd), _) => fd.sensitive,
        (None, Some(def)) => def.unknown_fields_sensitive,
        (None, None) => Sensitivity::None,
    };
    if own.is_sensitive() { own } else { floor }
}

/// Whether a kind holds a nested field sequence in a wire-6 value.
fn is_nested_kind(kind: &FieldKind) -> bool {
    matches!(kind, FieldKind::Message { .. } | FieldKind::EnvelopePayload)
}

/// The item kind of a list kind.
fn list_items(kind: Option<&FieldKind>) -> Option<&FieldKind> {
    match kind {
        Some(FieldKind::List { items }) => Some(items),
        _ => None,
    }
}

/// Whether a kind holds a number the redactor has no pseudonym for: a byte, a float or a double.
fn is_number_kind(kind: Option<&FieldKind>) -> bool {
    matches!(
        kind,
        Some(FieldKind::Byte | FieldKind::F32 | FieldKind::F64)
    )
}

/// The integer type of an integer kind.
fn int_type(kind: Option<&FieldKind>) -> Option<IntType> {
    match kind {
        Some(FieldKind::Int { ty, .. }) => Some(*ty),
        _ => None,
    }
}

/// The inner type id an envelope's type field gives among `fields`, when it holds one.
fn type_field_id(def: &MessageDef, fields: &[RawField]) -> Option<u32> {
    def.envelope
        .as_ref()
        .and_then(|env| fields.iter().find(|f| f.num == env.type_field))
        .and_then(|f| f.value.as_int())
        .and_then(|v| u32::try_from(v).ok())
}

fn inner_type_id(def: &MessageDef, fields: &[RawField]) -> u32 {
    type_field_id(def, fields).unwrap_or(0)
}

/// The type id the nested field sequence of field `fd` is laid out as, in a sequence laid out as `def`
/// whose fields are `siblings`: for an envelope's payload, the inner type its type field names (listed
/// for the envelope or not), and for a `message` field, the type it names when that type has an id. A
/// parse asks the set's hints ([`WireHints`] for [`SchemaSet`]) under that id, so the sequence's Floats
/// and Results read as such. `None` for every other field, and for a payload whose type field is
/// absent: a wire-6 value the schema gives no type id, which a walker that guesses it is a field
/// sequence parses without hints.
pub fn nested_type_id(
    schema: &SchemaSet,
    def: &MessageDef,
    fd: &FieldDef,
    siblings: &[RawField],
) -> Option<u32> {
    match &fd.kind {
        FieldKind::EnvelopePayload => type_field_id(def, siblings),
        FieldKind::Message { name } => schema.message(name).and_then(MessageDef::type_id),
        _ => None,
    }
}

/// [`nested_type_id`] for field `num` of a sequence of type `type_id` whose fields are `siblings`, laid
/// out as [`SchemaSet::embedded_message`] gives the id: for walkers that know a sequence by its type id
/// alone (a message, a struct, an envelope's inner message).
pub fn nested_type_id_in(
    schema: &SchemaSet,
    type_id: u32,
    num: u32,
    siblings: &[RawField],
) -> Option<u32> {
    let def = schema.embedded_message(type_id)?;
    nested_type_id(schema, def, def.field(num)?, siblings)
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

/// The definition of an embedded struct and the mark it is redacted under at least: the message its
/// `struct` kind names when the type ids agree; else the type its id names in the schema set, under the
/// strongest mark the named type carries (its fields could be the named type's).
fn struct_def<'s>(
    schema: &'s SchemaSet,
    kind: Option<&FieldKind>,
    embedded: &RawMessage,
) -> (Option<&'s MessageDef>, Sensitivity) {
    let named = match kind {
        Some(FieldKind::Struct {
            message: Some(name),
        }) => schema.message(name),
        _ => None,
    };
    match named {
        Some(def) if def.type_id() == Some(embedded.type_id) => (Some(def), Sensitivity::None),
        Some(def) => (
            schema.embedded_message(embedded.type_id),
            schema.strongest_sensitivity(def),
        ),
        None => (schema.embedded_message(embedded.type_id), Sensitivity::None),
    }
}

/// The blob codec of a blob kind whose layout marks parts of itself.
fn marked_codec<'k>(schema: &SchemaSet, kind: Option<&'k FieldKind>) -> Option<&'k str> {
    match kind {
        Some(FieldKind::Blob { codec }) if !schema.blob_marks(codec).is_empty() => Some(codec),
        _ => None,
    }
}

/// Whether an unknown wire-6 value at `depth` is read as a nested field sequence (both passes guess the
/// same way, so that what the rewrite finds inside was learned first).
fn guesses_sequence(bytes: &Bytes, depth: usize) -> bool {
    depth < MAX_DEPTH && bytes.len() >= 2 && raw::is_sequence_where(bytes, |_, _| true)
}

/// Whether bytes re-encoded from `fields`, a parse of `bytes` that stopped after `consumed` bytes (the end
/// marker included when it parsed whole), would differ from them.
fn non_canonical(bytes: &[u8], fields: &[RawField], consumed: usize, whole: bool) -> bool {
    let mut encoded = encode_fields(fields);
    if !whole {
        encoded.pop();
    }
    let original = if whole {
        bytes
    } else {
        bytes.get(..consumed).unwrap_or(bytes)
    };
    encoded != original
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
    /// The top-level fields whose slots (their own and those of their structs and lists) fit the pass's
    /// budget, charged.
    fn top_level<'f>(&mut self, fields: &'f [RawField]) -> &'f [RawField] {
        let room = self.budget.remaining();
        let mut keep = 0;
        let mut slots = 0usize;
        for field in fields {
            let next = slots.saturating_add(field.slots());
            if next > room {
                break;
            }
            slots = next;
            keep += 1;
        }
        // `slots` fits by construction.
        let _ = self.budget.charge(slots);
        fields.get(..keep).unwrap_or_default()
    }

    /// Scans a nested sequence one level below the current one, within the budget: laid out as type
    /// `layout` ([`nested_type_id`]) under the set's hints, or without hints when it has no type id.
    fn scan_nested(&mut self, bytes: &Bytes, layout: Option<u32>) -> raw::FieldScan {
        match layout {
            Some(type_id) => self.budget.scan_nested_hinted(bytes, type_id, self.schema),
            None => self.budget.scan_nested(bytes),
        }
    }

    /// Why the contents of a struct or list at `depth` may not be walked: below [`MAX_DEPTH`] or the
    /// budget's depth limit. Their slots were charged with the sequence that holds them.
    fn refuse_descent(&self, depth: usize) -> Option<String> {
        if depth >= MAX_DEPTH {
            return Some(format!("nested deeper than {MAX_DEPTH} levels"));
        }
        self.budget
            .check_child_depth()
            .err()
            .map(|err| err.to_string())
    }

    // ---------------------------------------------------------------- pass 1: learn the originals

    fn learn_fields(
        &mut self,
        def: Option<&MessageDef>,
        fields: &[RawField],
        depth: usize,
        floor: Sensitivity,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        for raw in fields {
            let fd = field_def(def, raw);
            let class = self.class_of(def, fd, floor);
            match (fd, def, raw.value.as_bytes()) {
                (Some(fd), Some(def), Some(bytes)) if is_nested_kind(&fd.kind) => {
                    let nested = nested_def(self.schema, def, fd, fields);
                    let layout = nested_type_id(self.schema, def, fd, fields);
                    self.learn_nested(nested, layout, bytes, depth, floor);
                }
                // An unknown field that reads as a nested sequence, as the rewrite reads it.
                (None, _, Some(bytes))
                    if class == Sensitivity::None && guesses_sequence(bytes, depth) =>
                {
                    self.learn_nested(None, None, bytes, depth, Sensitivity::None);
                }
                _ => self.learn_value(
                    fd.map(|f| &f.kind),
                    class,
                    fd.is_some_and(|f| f.free_text),
                    &raw.value,
                    depth,
                ),
            }
        }
    }

    /// Learns a nested field sequence laid out as `def` (parsed as type `layout`, see
    /// [`nested_type_id`]), one level below `depth`.
    fn learn_nested(
        &mut self,
        def: Option<&MessageDef>,
        layout: Option<u32>,
        bytes: &Bytes,
        depth: usize,
        floor: Sensitivity,
    ) {
        let scan = self.scan_nested(bytes, layout);
        self.budget.enter();
        self.learn_fields(def, &scan.fields, depth + 1, floor);
        self.budget.leave();
    }

    /// Learns a value of `kind` (`None` without a schema) marked `class`: a leaf, the marked parts of a
    /// blob, or what a struct or list holds.
    fn learn_value(
        &mut self,
        kind: Option<&FieldKind>,
        class: Sensitivity,
        free_text: bool,
        value: &RawValue,
        depth: usize,
    ) {
        match value {
            RawValue::Struct(embedded) => {
                if self.refuse_descent(depth).is_some() {
                    return;
                }
                let (def, floor) = struct_def(self.schema, kind, embedded);
                self.budget.enter();
                self.learn_fields(def, &embedded.fields, depth + 1, class.strongest(floor));
                self.budget.leave();
            }
            RawValue::List(items) => {
                if self.refuse_descent(depth).is_some() {
                    return;
                }
                let item_kind = list_items(kind);
                self.budget.enter();
                for item in items {
                    match (item_kind, item.as_bytes()) {
                        (Some(FieldKind::Message { name }), Some(bytes)) => {
                            let nested = self.schema.message(name);
                            let layout = nested.and_then(MessageDef::type_id);
                            self.learn_nested(nested, layout, bytes, depth + 1, class);
                        }
                        // An item without a schema that reads as a nested sequence, as the rewrite
                        // reads it.
                        (None, Some(bytes))
                            if class == Sensitivity::None && guesses_sequence(bytes, depth + 1) =>
                        {
                            self.learn_nested(None, None, bytes, depth + 1, Sensitivity::None);
                        }
                        _ => self.learn_value(item_kind, class, false, item, depth + 1),
                    }
                }
                self.budget.leave();
            }
            leaf => {
                if self.blob_parts()
                    && let (Some(codec), Some(bytes)) =
                        (marked_codec(self.schema, kind), leaf.as_bytes())
                    && let Ok(Some(found)) = crate::blob::marked_parts(self.schema, codec, bytes)
                {
                    for (_, part_class, part) in found.parts() {
                        self.learn_part(part_class, part);
                    }
                }
                self.learn_leaf(kind, class, free_text, leaf);
            }
        }
    }

    /// Learns a value of `kind` (`None` without a schema) marked `class`.
    fn learn_leaf(
        &mut self,
        kind: Option<&FieldKind>,
        class: Sensitivity,
        free_text: bool,
        value: &RawValue,
    ) {
        // A boolean, a byte, a float or a double has no pseudonym: under a mark it stays as it is or
        // becomes 0. Nor is it learned, not even a 0 or 1 that travelled as an integer on wire 0 or 1.
        if kind == Some(&FieldKind::Bool) || is_number_kind(kind) {
            return;
        }
        // A result's text is learned as any text is.
        if let RawValue::Result(result) = value {
            let text = RawValue::Bytes(result.text.clone());
            return self.learn_leaf(kind, class, free_text, &text);
        }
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
                        Some((text, Ok(identity))) if self.pseudonyms.scope != Scope::Full => {
                            // The ticket's own parts alone: its signature and `<token>`, and under
                            // Scope::TicketAndAccountIds its account id.
                            if self.pseudonyms.scope == Scope::TicketAndAccountIds {
                                self.pseudonyms.account_id(identity.account_id);
                            }
                            for value in ticket_secrets(text) {
                                self.pseudonyms.remember_varied_text(
                                    value.expose().as_bytes(),
                                    MIN_SCANNED_TICKET_VALUE,
                                );
                            }
                        }
                        Some((text, Ok(identity))) => {
                            self.pseudonyms.account_id(identity.account_id);
                            self.pseudonyms.email(identity.email.expose());
                            for value in scrub_candidates(text) {
                                self.pseudonyms.remember_varied_text(
                                    value.expose().as_bytes(),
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
                    self.personal_text(text, free_text);
                }
            }
        }
    }

    /// Learns a marked part of a blob, to be searched for elsewhere. The part itself is overwritten with
    /// the same length, never with a pseudonym, so none is assigned.
    fn learn_part(&mut self, class: Sensitivity, part: &[u8]) {
        match class {
            Sensitivity::Secret => self.pseudonyms.learn_secret_text(part),
            Sensitivity::Personal => self.pseudonyms.remember_varied_text(part, MIN_SCANNED_NAME),
            Sensitivity::AccountId | Sensitivity::None => {}
        }
    }

    /// The pseudonym of personal text: an email pseudonym when the whole text is one address, else a
    /// name's or free text's. Addresses inside a longer text are learned too, to be searched for alone.
    fn personal_text(&mut self, text: &str, free_text: bool) -> String {
        if is_email_address(text) {
            return self.pseudonyms.email(text.trim());
        }
        for word in email_words(text) {
            self.pseudonyms.remember_varied_text(word.as_bytes(), 1);
        }
        if free_text {
            self.pseudonyms.free_text(text)
        } else {
            self.pseudonyms.name(text)
        }
    }

    // ---------------------------------------------------------------- pass 2: rewrite

    /// Rewrites the fields of a sequence laid out as `def`, under `floor`, the mark of a struct or list
    /// that holds it. A struct or list beyond the depth limits is dropped and reported.
    fn rewrite_fields(
        &mut self,
        def: Option<&MessageDef>,
        fields: &[RawField],
        path: &str,
        depth: usize,
        floor: Sensitivity,
    ) -> Vec<RawField> {
        // The rewritten copy takes at most as many slots as the fields it replaces.
        let mut out = field_vec(fields.len());
        for raw in fields {
            let fd = field_def(def, raw);
            let fpath = format!(
                "{path}.{}",
                fd.map_or_else(|| format!("#{}", raw.num), |f| f.name.clone())
            );
            let class = self.class_of(def, fd, floor);
            let kind = fd.map(|f| &f.kind);
            let rewritten = match (&raw.value, fd, def) {
                (RawValue::Struct(_) | RawValue::List(_), _, _) => {
                    self.rewrite_container(kind, class, &raw.value, &fpath, depth)
                }
                (RawValue::Bytes(bytes), Some(fd), Some(def)) if is_nested_kind(&fd.kind) => {
                    let nested = nested_def(self.schema, def, fd, fields);
                    let layout = nested_type_id(self.schema, def, fd, fields);
                    Some(RawValue::Bytes(self.rewrite_nested(
                        nested,
                        layout,
                        bytes,
                        &fpath,
                        depth + 1,
                        floor,
                    )))
                }
                _ if class.is_sensitive() => {
                    Some(self.rewrite_sensitive(class, fd, kind, &raw.value, &fpath))
                }
                (RawValue::Bytes(bytes), Some(_), _)
                    if self.blob_parts() && marked_codec(self.schema, kind).is_some() =>
                {
                    self.rewrite_marked_blob(kind, bytes, &fpath)
                }
                // A field the schema names is not guessed at.
                (_, Some(_), _) => {
                    Some(self.rewrite_unmarked_value(&raw.value, &fpath, depth, false))
                }
                _ => Some(self.rewrite_unmarked_value(&raw.value, &fpath, depth, true)),
            };
            match rewritten {
                Some(value) => out.push(RawField::new(raw.num, value)),
                None => self.report.dropped_bytes += raw.encoded_len(),
            }
        }
        out
    }

    /// Rewrites what a struct or list holds, one level below `depth`. `None` when the contents lie
    /// beyond [`MAX_DEPTH`] or the parse limits (reported; the caller counts the bytes): they may hold
    /// values that only a rewrite replaces.
    fn rewrite_container(
        &mut self,
        kind: Option<&FieldKind>,
        class: Sensitivity,
        value: &RawValue,
        path: &str,
        depth: usize,
    ) -> Option<RawValue> {
        if let Some(why) = self.refuse_descent(depth) {
            let what = if value.as_list().is_some() {
                "list"
            } else {
                "struct"
            };
            self.report
                .notes
                .push(format!("{path}: {what} dropped ({why})"));
            return None;
        }
        self.budget.enter();
        let rewritten = match value {
            RawValue::Struct(embedded) => {
                let (def, floor) = struct_def(self.schema, kind, embedded);
                RawValue::Struct(RawMessage {
                    type_id: embedded.type_id,
                    fields: self.rewrite_fields(
                        def,
                        &embedded.fields,
                        path,
                        depth + 1,
                        class.strongest(floor),
                    ),
                })
            }
            RawValue::List(items) => {
                let item_kind = list_items(kind);
                let mut out = value_vec(items.len());
                for (index, item) in items.iter().enumerate() {
                    let ipath = format!("{path}[{index}]");
                    match self.rewrite_item(item_kind, class, item, &ipath, depth + 1) {
                        Some(item) => out.push(item),
                        // The item's one-byte tag and its payload.
                        None => self.report.dropped_bytes += 1 + item.payload_len(),
                    }
                }
                RawValue::List(out)
            }
            other => other.clone(),
        };
        self.budget.leave();
        Some(rewritten)
    }

    /// Rewrites a list item of `kind` (`None` without a schema) under the list's mark `class`.
    fn rewrite_item(
        &mut self,
        kind: Option<&FieldKind>,
        class: Sensitivity,
        item: &RawValue,
        path: &str,
        depth: usize,
    ) -> Option<RawValue> {
        match (item, kind) {
            (RawValue::Struct(_) | RawValue::List(_), _) => {
                self.rewrite_container(kind, class, item, path, depth)
            }
            (RawValue::Bytes(bytes), Some(FieldKind::Message { name })) => {
                let nested = self.schema.message(name);
                Some(RawValue::Bytes(self.rewrite_nested(
                    nested,
                    nested.and_then(MessageDef::type_id),
                    bytes,
                    path,
                    depth + 1,
                    class,
                )))
            }
            _ if class.is_sensitive() => {
                Some(self.rewrite_sensitive(class, None, kind, item, path))
            }
            (RawValue::Bytes(bytes), _)
                if self.blob_parts() && marked_codec(self.schema, kind).is_some() =>
            {
                self.rewrite_marked_blob(kind, bytes, path)
            }
            _ => Some(self.rewrite_unmarked_value(item, path, depth, kind.is_none())),
        }
    }

    /// A blob whose layout marks parts of itself, with the parts overwritten in place, then scanned like
    /// any unmarked value. `None` (reported) when the parts cannot be found or the blob not rebuilt.
    fn rewrite_marked_blob(
        &mut self,
        kind: Option<&FieldKind>,
        bytes: &Bytes,
        path: &str,
    ) -> Option<RawValue> {
        let codec = marked_codec(self.schema, kind)?;
        // Parts an earlier redaction overwrote already are left as they are: rebuilding them would
        // change only the compressed bytes.
        let rebuilt =
            crate::blob::marked_parts(self.schema, codec, bytes).and_then(|found| match found {
                Some(found) if found.non_empty() > 0 && !found.is_overwritten() => {
                    let parts = found.non_empty();
                    found.overwritten().map(|bytes| Some((bytes, parts)))
                }
                _ => Ok(None),
            });
        match rebuilt {
            Ok(Some((clean, parts))) => {
                self.report.replaced += parts;
                let clean = RawValue::Bytes(Bytes::from(clean));
                Some(self.rewrite_unmarked_value(&clean, path, 0, false))
            }
            Ok(None) => {
                Some(self.rewrite_unmarked_value(&RawValue::Bytes(bytes.clone()), path, 0, false))
            }
            Err(err) => {
                self.report
                    .notes
                    .push(format!("{path}: {codec} dropped ({err})"));
                None
            }
        }
    }

    fn rewrite_sensitive(
        &mut self,
        class: Sensitivity,
        fd: Option<&FieldDef>,
        kind: Option<&FieldKind>,
        raw: &RawValue,
        path: &str,
    ) -> RawValue {
        // A result's text is marked as any text is; its code stays.
        if let RawValue::Result(result) = raw {
            let text = RawValue::Bytes(result.text.clone());
            let text = self.rewrite_sensitive(class, fd, kind, &text, path);
            return RawValue::Result(Box::new(ResultValue {
                code: result.code,
                text: text.as_bytes().cloned().unwrap_or_default(),
            }));
        }
        // Personal marks cover text (emails, names). An integer there is no personal text, but it may still
        // be a known account id or token, exactly as in an unmarked field.
        if class == Sensitivity::Personal && raw.as_bytes().is_none() {
            return self.rewrite_unmarked_value(raw, path, 0, false);
        }
        // A boolean has no pseudonym, and a placeholder would not decode as one.
        if kind == Some(&FieldKind::Bool) {
            return raw.clone();
        }
        // Nor does a byte, a float or a double: it becomes 0 (below, on its own wire). One that travelled
        // as wire 0 or 1, the kind's 0 or 1, becomes wire 0, which the kind reads as 0.
        if is_number_kind(kind) && raw.as_int().is_some() {
            self.report.replaced += 1;
            return RawValue::Zero;
        }
        let force = fd.and_then(|f| f.force_wire);
        let ty = int_type(kind);
        // A placeholder must fit the field's integer type, or the result would not decode.
        let fit = |value: u64| match ty {
            Some(ty) if !ty.contains(i128::from(value)) => u64::try_from(ty.max()).unwrap_or(0),
            _ => value,
        };
        self.report.replaced += 1;
        match (raw, class) {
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
                Ok(text) => RawValue::Bytes(Bytes::from(
                    self.personal_text(text, fd.is_some_and(|f| f.free_text)),
                )),
                Err(_) => RawValue::Bytes(Bytes::from(vec![b'x'; b.len()])),
            },
            // A double, a float or a byte under a secret or account-id mark (inside a marked struct or
            // list) has no pseudonym; it becomes 0 on its own wire.
            (RawValue::F64(_), _) => RawValue::F64(F64Bits::default()),
            (RawValue::F32(_), _) => RawValue::F32(F32Bits::default()),
            (RawValue::Byte(_), _) => RawValue::Byte(0),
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
        }
    }

    fn replace_secret_text(&mut self, original: &Bytes, path: &str) -> Bytes {
        if let Ok(text) = std::str::from_utf8(original)
            && let Ok(identity) = GlyphTicket::parse(text)
        {
            // Under Scope::TicketOnly the placeholder carries a fixed placeholder identity, which
            // nothing learns: the real account id and email stay everywhere else.
            let (account, email) = match self.pseudonyms.scope {
                Scope::Full => (
                    self.pseudonyms.account_id(identity.account_id),
                    self.pseudonyms.email(identity.email.expose()),
                ),
                Scope::TicketOnly => (
                    ACCOUNT_PSEUDONYM_BASE,
                    TICKET_ONLY_PLACEHOLDER_EMAIL.to_owned(),
                ),
                Scope::TicketAndAccountIds => (
                    self.pseudonyms.account_id(identity.account_id),
                    TICKET_ONLY_PLACEHOLDER_EMAIL.to_owned(),
                ),
            };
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

    /// Values without a sensitivity mark: replace known integers, scan text, and (`guess_nested`, for
    /// unknown fields) look inside values that parse as nested field sequences. Structs and lists never
    /// come here; [`Ctx::rewrite_container`] walks them.
    fn rewrite_unmarked_value(
        &mut self,
        raw: &RawValue,
        path: &str,
        depth: usize,
        guess_nested: bool,
    ) -> RawValue {
        match raw {
            RawValue::Bytes(bytes) => {
                if guess_nested && guesses_sequence(bytes, depth) {
                    let rewritten =
                        self.rewrite_nested(None, None, bytes, path, depth + 1, Sensitivity::None);
                    return RawValue::Bytes(rewritten);
                }
                match self.scrub(bytes, path) {
                    Some(scrubbed) => RawValue::Bytes(scrubbed),
                    None => raw.clone(),
                }
            }
            // A result's text is scanned as any text is.
            RawValue::Result(result) => match self.scrub(&result.text, path) {
                Some(text) => RawValue::Result(Box::new(ResultValue {
                    code: result.code,
                    text,
                })),
                None => raw.clone(),
            },
            other => match int_value(other).and_then(|v| self.pseudonyms.known_int(v)) {
                Some(p) => {
                    self.report.scrubbed += 1;
                    self.report
                        .notes
                        .push(format!("{path}: known identifier replaced"));
                    int_raw(p, None)
                }
                None => other.clone(),
            },
        }
    }

    /// Redacts a nested field sequence laid out as `def` (parsed as type `layout`, see
    /// [`nested_type_id`]) under `floor`. When it does not parse, the parsed prefix is redacted and the
    /// rest is dropped if the schema says the sequence holds sensitive fields, or a mark covers it, else
    /// kept after a scan. What the parse limits stopped is always dropped. It parses, so it may hold
    /// integers a scan cannot see, such as a known account id that a parse would have replaced. A
    /// sequence re-encoded although it is not its own canonical encoding is counted in
    /// [`RedactionReport::non_canonical`].
    fn rewrite_nested(
        &mut self,
        def: Option<&MessageDef>,
        layout: Option<u32>,
        bytes: &Bytes,
        path: &str,
        depth: usize,
        floor: Sensitivity,
    ) -> Bytes {
        if depth > MAX_DEPTH {
            return self.scrub(bytes, path).unwrap_or_else(|| bytes.clone());
        }
        let scan = self.scan_nested(bytes, layout);
        self.budget.enter();
        let fields = self.rewrite_fields(def, &scan.fields, path, depth, floor);
        self.budget.leave();
        let whole = scan.outcome.is_ok();
        if (!whole || fields != scan.fields)
            && non_canonical(bytes, &scan.fields, scan.consumed, whole)
        {
            self.report.non_canonical += 1;
            self.report.notes.push(format!(
                "{path}: nested sequence re-encoded, but it is not its own canonical encoding"
            ));
        }
        match scan.outcome {
            Ok(()) if fields == scan.fields => bytes.clone(),
            Ok(()) => Bytes::from(encode_fields(&fields)),
            Err(err) => {
                let tail = bytes.slice(scan.consumed.min(bytes.len())..);
                let beyond_limits = err.is_limit();
                let drop_tail = beyond_limits
                    || floor.is_sensitive()
                    || def.is_some_and(|d| self.schema.holds_sensitive(d));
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
    /// `bytes`. Every occurrence is found in `bytes` as they were before any of them is overwritten, so a
    /// value that overlaps another is overwritten whole. `None` when nothing matched.
    fn scrub(&mut self, bytes: &Bytes, path: &str) -> Option<Bytes> {
        // (start, end, the known value's index, or `None` for ticket-shaped text: `x`).
        let mut spans: Vec<(usize, usize, Option<usize>)> = ticket_regions(bytes)
            .into_iter()
            .map(|(start, end)| (start, end, None))
            .collect();
        if bytes.len() >= 2 && !self.pseudonyms.known.is_empty() {
            let pseudonyms = &mut *self.pseudonyms;
            let known = &pseudonyms.known;
            // Built on first use after `known` changed.
            let prefixes = pseudonyms
                .prefixes
                .get_or_insert_with(|| PrefixIndex::new(known));
            for (at, pair) in bytes.windows(2).enumerate() {
                for &index in prefixes.get(pair[0], pair[1]) {
                    let Some((needle, _)) = known.get(index as usize) else {
                        continue;
                    };
                    let needle = needle.expose();
                    if bytes.get(at..at + needle.len()) == Some(needle.as_slice()) {
                        spans.push((at, at + needle.len(), Some(index as usize)));
                    }
                }
            }
        }
        if spans.is_empty() {
            return None;
        }
        let mut out = bytes.to_vec();
        for &(start, end, index) in &spans {
            let replacement = index.and_then(|i| self.pseudonyms.known.get(i));
            if let Some(region) = out.get_mut(start..end) {
                match replacement {
                    Some((_, with)) if with.len() == region.len() => region.copy_from_slice(with),
                    _ => region.fill(b'x'),
                }
            }
        }
        let hits = spans.len();
        self.report.scrubbed += hits;
        self.report.notes.push(format!(
            "{path}: {hits} known value(s) overwritten in place"
        ));
        Some(Bytes::from(out))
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
