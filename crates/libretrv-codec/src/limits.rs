//! Parse limits: how much memory parsing hostile input may take.
//!
//! Parsing keeps one field slot per field it reads, whatever the field's own size on the wire: a
//! [`RawField`] (48 bytes each on 64-bit targets), or a [`crate::RawValue`] (40 bytes) for a list
//! item. A one-byte field therefore costs about fifty times its wire size. A 1 MiB payload of
//! one-byte fields costs about 48 MiB, and a 32 MiB inflated payload about 1.5 GiB. [`ParseLimits`]
//! bounds that cost before anything is allocated:
//!
//! - [`ParseLimits::max_fields`]: field slots one message may hold: its fields, those of its nested
//!   sequences and structs, and the items of its lists. Every parser counts a sequence's slots
//!   before it allocates them, so a sequence over the limit costs a scan and no allocation;
//! - [`ParseLimits::max_depth`]: levels of nested field sequences, structs and lists parsed below a
//!   message body (the body is level 0; an envelope's inner message, a nested sequence (wire 6)
//!   and the contents of a top-level wire-23 struct or wire-31 list are level 1);
//! - [`ParseLimits::max_messages`]: items (messages and anomalies) one payload yields.
//!
//! Structs (wire 23) and lists (wire 31) carry no length: their contents are parsed with the
//! sequence that holds them, and their slots count against `max_fields` together with that
//! sequence's own. Whatever the limits, they nest at most [`MAX_INLINE_DEPTH`] levels inside one
//! sequence ([`FieldsError::InlineTooDeep`]), so that no parser, encoder or walker over a parsed
//! value recurses without bound.
//!
//! Each layer reports a limit reached as its own error or anomaly: schema decoding keeps what it
//! stopped as sealed bytes, and redaction drops it, since a scan of its bytes would miss the
//! integers (account ids, tokens) a parse replaces.
//!
//! [`ParseLimits::UNLIMITED`] (the default) bounds nothing beyond the input's own size and
//! [`MAX_INLINE_DEPTH`]; it is what the functions without limits (`split_messages`,
//! `parse_fields`, `from_raw`, `decode`, `Redactor::apply`, ...) use. [`ParseLimits::PRE_AUTH`] is
//! the strict preset for input that arrives before a peer has authenticated.
//!
//! The property tests count every field slot the parsers allocate. The numbers of
//! [`ParseLimits::PRE_AUTH`] are INFERRED from the schema set's login messages (prior art P1), not
//! from a capture.

use bytes::Bytes;

use crate::raw::{self, Caps, Ctx, FieldScan, FieldsError, RawField, RawValue, WireHints};

/// Most levels of structs (wire 23) and lists (wire 31) one field sequence may hold inside itself,
/// whatever the [`ParseLimits`], so that no recursive walk over a parsed value exhausts the stack.
/// Deeper input fails with [`FieldsError::InlineTooDeep`].
pub const MAX_INLINE_DEPTH: usize = 16;

/// Bounds on what parsing may allocate: per message (fields, nesting) and per payload (messages).
///
/// The fields are public; build a custom set with struct update syntax, for example
/// `ParseLimits { max_fields: 4096, ..ParseLimits::PRE_AUTH }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParseLimits {
    /// Most field slots one message may hold, counting the fields of every nested sequence parsed
    /// for it, of its structs and the items of its lists together with its top level.
    pub max_fields: usize,
    /// Most levels of nested field sequences, structs and lists parsed below a message body: 0
    /// parses none, 1 an envelope's inner message, a nested sequence (wire 6) or the contents of a
    /// top-level wire-23 struct or wire-31 list, and so on.
    pub max_depth: usize,
    /// Most items (messages and anomalies) one payload yields; the rest of the payload is reported
    /// as one trailing anomaly without being split.
    pub max_messages: usize,
}

impl ParseLimits {
    /// No bound beyond the input's own size and [`MAX_INLINE_DEPTH`]. The default, and what every
    /// function without limits uses.
    pub const UNLIMITED: Self = Self {
        max_fields: usize::MAX,
        max_depth: usize::MAX,
        max_messages: usize::MAX,
    };

    /// The strict preset for parsing before the peer has authenticated: the AS handshake and
    /// login, the world handshake and login, and the map-data connection's first message.
    ///
    /// INFERRED from schema set `p1-103-453` (prior art P1, msg §3.1 to §3.3): the largest login
    /// message, `WORLD_LOGIN`, has at most 8 fields, and `AUTH_SESSION_DATA` holds 6 over two
    /// levels. The preset allows eight times those fields, four levels and 16 messages a payload; a
    /// real client's message that needs more is refused with a typed error naming the limit.
    ///
    /// Bound: one payload costs at most `16 × 64` field slots (48 KiB) whatever its size.
    pub const PRE_AUTH: Self = Self {
        max_fields: 64,
        max_depth: 4,
        max_messages: 16,
    };
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self::UNLIMITED
    }
}

/// What one message may still allocate while its nested sequences are parsed: the field slots left
/// of [`ParseLimits::max_fields`] and the nesting level reached.
///
/// A budget starts at level 0, the message body, with nothing charged. Callers charge the slots
/// they hold ([`FieldBudget::charge`]), parse nested sequences through
/// [`FieldBudget::parse_nested`] or [`FieldBudget::scan_nested`], which count before they allocate,
/// and decode one level deeper in [`FieldBudget::descend`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldBudget {
    limits: ParseLimits,
    used: usize,
    depth: usize,
}

impl FieldBudget {
    /// A budget for one message under `limits`, at level 0 with nothing charged.
    pub fn new(limits: ParseLimits) -> Self {
        Self {
            limits,
            used: 0,
            depth: 0,
        }
    }

    /// A budget without limits.
    pub fn unlimited() -> Self {
        Self::new(ParseLimits::UNLIMITED)
    }

    /// The limits this budget enforces.
    pub fn limits(&self) -> ParseLimits {
        self.limits
    }

    /// Fields charged so far.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Fields that may still be charged.
    pub fn remaining(&self) -> usize {
        self.limits.max_fields.saturating_sub(self.used)
    }

    /// The nesting level whose fields are being read: 0 for the message body.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Charges `slots` already held (a message's own, for instance: [`crate::RawMessage::slots`]).
    ///
    /// # Errors
    ///
    /// [`FieldsError::TooManyFields`] when they do not fit; nothing is charged then.
    pub fn charge(&mut self, slots: usize) -> Result<(), FieldsError> {
        if slots > self.remaining() {
            return Err(FieldsError::TooManyFields {
                limit: self.limits.max_fields,
            });
        }
        self.used += slots;
        Ok(())
    }

    /// Charges the longest prefix of `fields` whose slots (their own and those of their structs and
    /// lists) fit, and returns it.
    pub(crate) fn charge_fitting<'f>(&mut self, fields: &'f [RawField]) -> &'f [RawField] {
        let room = self.remaining();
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
        self.used += slots;
        fields.get(..keep).unwrap_or_default()
    }

    /// Whether what lies one level below the current one may be read: a nested sequence, or the
    /// contents of a struct or list held at the current level. The latter were charged with their
    /// sequence, so descending into them charges nothing more.
    ///
    /// # Errors
    ///
    /// [`FieldsError::TooDeep`] below [`ParseLimits::max_depth`].
    pub fn check_child_depth(&self) -> Result<(), FieldsError> {
        if self.depth >= self.limits.max_depth {
            Err(FieldsError::TooDeep {
                limit: self.limits.max_depth,
            })
        } else {
            Ok(())
        }
    }

    /// The caps of a sequence one level below the current one.
    fn child_caps(&self) -> Caps {
        Caps::at(self.depth + 1, self.remaining(), self.limits)
    }

    /// Parses a nested field sequence one level below the current one and charges its slots, those
    /// of its structs and lists included. The sequence is counted first: one that does not fit
    /// allocates nothing and charges nothing.
    ///
    /// # Errors
    ///
    /// [`FieldsError::TooDeep`] when the sequence, or a struct or list in it, lies below
    /// [`ParseLimits::max_depth`], [`FieldsError::TooManyFields`] when its slots do not fit, or why
    /// the sequence does not parse.
    pub fn parse_nested(&mut self, bytes: &Bytes) -> Result<Vec<RawField>, FieldsError> {
        self.parse_nested_in(bytes, Ctx::UNHINTED)
    }

    /// [`FieldBudget::parse_nested`] for a sequence laid out as type `type_id`, asking `hints`
    /// which of its fields, and of its structs', are Floats and Results.
    ///
    /// # Errors
    ///
    /// As [`FieldBudget::parse_nested`].
    pub fn parse_nested_hinted(
        &mut self,
        bytes: &Bytes,
        type_id: u32,
        hints: &dyn WireHints,
    ) -> Result<Vec<RawField>, FieldsError> {
        self.parse_nested_in(bytes, Ctx::new(hints, type_id))
    }

    fn parse_nested_in(
        &mut self,
        bytes: &Bytes,
        ctx: Ctx<'_>,
    ) -> Result<Vec<RawField>, FieldsError> {
        self.check_child_depth()?;
        let (fields, slots) = raw::parse_fields_capped(bytes, self.child_caps(), ctx)?;
        self.used += slots;
        Ok(fields)
    }

    /// Like [`crate::scan_fields`] for a nested sequence one level below the current one: keeps
    /// the fields that parse and fit, charges their slots, and reports where and why it stopped.
    /// Below [`ParseLimits::max_depth`] nothing is parsed (`consumed` 0, [`FieldsError::TooDeep`]).
    pub fn scan_nested(&mut self, bytes: &Bytes) -> FieldScan {
        self.scan_nested_in(bytes, Ctx::UNHINTED)
    }

    /// [`FieldBudget::scan_nested`] for a sequence laid out as type `type_id`, asking `hints`
    /// which of its fields, and of its structs', are Floats and Results.
    pub fn scan_nested_hinted(
        &mut self,
        bytes: &Bytes,
        type_id: u32,
        hints: &dyn WireHints,
    ) -> FieldScan {
        self.scan_nested_in(bytes, Ctx::new(hints, type_id))
    }

    fn scan_nested_in(&mut self, bytes: &Bytes, ctx: Ctx<'_>) -> FieldScan {
        if let Err(error) = self.check_child_depth() {
            return FieldScan {
                fields: Vec::new(),
                consumed: 0,
                outcome: Err(error),
            };
        }
        let (scan, slots) = raw::scan_fields_capped(bytes, self.child_caps(), ctx);
        self.used += slots;
        scan
    }

    /// Runs `f` one nesting level deeper: the decoding of a nested sequence's own fields, whose
    /// nested sequences are then parsed one more level down.
    pub fn descend<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.enter();
        let result = f(self);
        self.leave();
        result
    }

    /// Moves one nesting level down; [`FieldBudget::leave`] moves back. For walkers that hold the
    /// budget inside a larger context, where [`FieldBudget::descend`] would borrow it twice.
    pub(crate) fn enter(&mut self) {
        self.depth = self.depth.saturating_add(1);
    }

    /// Moves one nesting level up again.
    pub(crate) fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
}

/// A vector for `capacity` fields: with [`value_vec`], the one place parsing allocates field slots,
/// so that the tests can count them.
pub(crate) fn field_vec(capacity: usize) -> Vec<RawField> {
    #[cfg(test)]
    slots::add(capacity);
    Vec::with_capacity(capacity)
}

/// A vector for `capacity` list items, counted as field slots.
pub(crate) fn value_vec(capacity: usize) -> Vec<RawValue> {
    #[cfg(test)]
    slots::add(capacity);
    Vec::with_capacity(capacity)
}

/// Field slots allocated by this thread, for the property tests.
#[cfg(test)]
pub(crate) mod slots {
    use std::cell::Cell;

    thread_local! {
        static ALLOCATED: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn add(count: usize) {
        ALLOCATED.with(|cell| cell.set(cell.get().saturating_add(count)));
    }

    /// Slots allocated since the last call (and resets the count).
    pub(crate) fn take() -> usize {
        ALLOCATED.with(|cell| cell.replace(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` fields of two bytes each (tag `0x0b`, the varint 7), then the end marker.
    fn sequence(count: usize) -> Bytes {
        let fields = vec![RawField::uint(1, 7); count];
        Bytes::from(raw::encode_fields(&fields))
    }

    #[test]
    fn field_slots_cost_forty_eight_bytes() {
        // The figures the module documentation quotes (64-bit targets): a struct or list held inline
        // does not make a slot larger.
        if cfg!(target_pointer_width = "64") {
            assert_eq!(std::mem::size_of::<RawField>(), 48);
            assert_eq!(std::mem::size_of::<RawValue>(), 40);
        }
    }

    #[test]
    fn struct_contents_are_charged_with_their_sequence() {
        // A sequence of one field holding a struct of two: three slots, the struct one level down.
        let fields = vec![RawField::embedded(
            0,
            crate::RawMessage {
                type_id: 9,
                fields: vec![RawField::uint(1, 7); 2],
            },
        )];
        let bytes = Bytes::from(raw::encode_fields(&fields));
        let mut budget = FieldBudget::new(ParseLimits {
            max_fields: 3,
            max_depth: 2,
            ..ParseLimits::UNLIMITED
        });
        slots::take();
        assert_eq!(budget.parse_nested(&bytes), Ok(fields));
        assert_eq!((budget.used(), slots::take()), (3, 3));
        // Descending into the struct charges nothing more; the level still counts.
        assert_eq!(budget.check_child_depth(), Ok(()));
        let inside = budget.descend(|b| b.descend(|b| b.check_child_depth()));
        assert_eq!(inside, Err(FieldsError::TooDeep { limit: 2 }));
        // One level less, and the struct inside the nested sequence is too deep.
        let mut budget = FieldBudget::new(ParseLimits {
            max_depth: 1,
            ..ParseLimits::UNLIMITED
        });
        assert_eq!(
            budget.parse_nested(&bytes),
            Err(FieldsError::TooDeep { limit: 1 })
        );
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_budget_charges_and_refuses_without_charging() {
        let limits = ParseLimits {
            max_fields: 5,
            ..ParseLimits::UNLIMITED
        };
        let mut budget = FieldBudget::new(limits);
        assert_eq!(budget.charge(2), Ok(()));
        assert_eq!(
            budget.charge(4),
            Err(FieldsError::TooManyFields { limit: 5 })
        );
        assert_eq!((budget.used(), budget.remaining()), (2, 3));
        slots::take();
        assert_eq!(
            budget.parse_nested(&sequence(4)),
            Err(FieldsError::TooManyFields { limit: 5 })
        );
        assert_eq!(slots::take(), 0, "a refused sequence allocates nothing");
        assert_eq!(budget.parse_nested(&sequence(3)).map(|f| f.len()), Ok(3));
        assert_eq!(slots::take(), 3);
        assert_eq!(budget.remaining(), 0);
        assert_eq!(budget.parse_nested(&sequence(0)), Ok(Vec::new()));
    }

    #[test]
    fn depth_is_counted_from_the_body() {
        let limits = ParseLimits {
            max_depth: 1,
            ..ParseLimits::UNLIMITED
        };
        let mut budget = FieldBudget::new(limits);
        assert!(
            budget.parse_nested(&sequence(1)).is_ok(),
            "level 1 is allowed"
        );
        let deeper = budget.descend(|b| {
            assert_eq!(b.depth(), 1);
            b.parse_nested(&sequence(1))
        });
        assert_eq!(deeper, Err(FieldsError::TooDeep { limit: 1 }));
        assert_eq!(budget.depth(), 0);
        let scan = budget.descend(|b| b.scan_nested(&sequence(2)));
        assert!(scan.fields.is_empty());
        assert_eq!(scan.consumed, 0);
        assert_eq!(scan.outcome, Err(FieldsError::TooDeep { limit: 1 }));
    }

    #[test]
    fn a_scan_keeps_what_fits() {
        let mut budget = FieldBudget::new(ParseLimits {
            max_fields: 3,
            ..ParseLimits::UNLIMITED
        });
        budget.charge(1).expect("fits");
        let bytes = sequence(5);
        let scan = budget.scan_nested(&bytes);
        assert_eq!(scan.fields.len(), 2);
        assert_eq!(scan.outcome, Err(FieldsError::TooManyFields { limit: 3 }));
        // The third field, the first that does not fit, starts at byte 4.
        assert_eq!(scan.consumed, 4);
        assert_eq!(budget.remaining(), 0);
    }

    #[test]
    fn presets() {
        assert_eq!(ParseLimits::default(), ParseLimits::UNLIMITED);
        let strict = ParseLimits::PRE_AUTH;
        assert!(strict.max_fields >= 8 * 8 && strict.max_depth >= 2 && strict.max_messages >= 4);
        assert!(strict.max_fields * strict.max_messages <= 1024);
    }
}
