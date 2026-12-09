//! The delve records' wire (D6c): the own 0x272's delve fields, at the entry and as a run writes
//! them (OBSERVED runs 1, 2 and 4; gap-1-12 §7, rewards.md §8).
//!
//! - f2, the week's vault entries `{f0 the week's index, f1 its kind, f2 the heavy chest's boss
//!   frame ms, f3 opened}`, each field at its default left out: appended after the ones the client
//!   holds (the token `from<<4`), an open patched in place.
//! - f3, f4 and f5, maps of `{f0 seconds, f1 depth, f2 ms}`: a new key inserted (op 1), a changed
//!   one patched whole (op 2), the map's size in its count; a map whose week ended goes whole.
//!
//! The world's facts ([`RecordsPart`]) carry no component: the host keeps them
//! (`world/host/delves/records.rs`), its karma in the lockbox's 0x2A4 (`protocol::karma_body`)
//! and its Star Bar in 0x148 (`protocol::star_bar_update`). The own 0x2D4's trackers are not
//! sent (`world/host/delves/records.rs`).

use std::collections::BTreeMap;

use libretrv_codec::RawMessage;
use libretrv_entity::{Body, BuildError, Delta, Obj, Val};
use libretrv_world::EntityId;
use libretrv_world::delves::records::RecordsPart;
use libretrv_world::delves::store::{Best, DelveRecord, VaultEntry};

/// The own entity's Shadow Tower and delve records (FACT, component 0x272, index 313).
pub const RECORDS_COMPONENT: u64 = 0x272;

/// The component `part` writes, its wire and body: none, the host keeps the facts.
#[must_use]
pub fn component(part: &RecordsPart) -> Option<(u64, Vec<u8>)> {
    let _ = part;
    None
}

/// The net event `part` on `entity`: none.
#[must_use]
pub fn net(entity: EntityId, part: &RecordsPart) -> Option<RawMessage> {
    let _ = (entity, part);
    None
}

/// What the own 0x272 shows of an account's delves in a week: f2 to f5.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shown {
    /// f2.
    pub vault: Vec<VaultEntry>,
    /// f3.
    pub three: BTreeMap<u64, Best>,
    /// f4.
    pub depth: BTreeMap<u64, Best>,
    /// f5.
    pub class: BTreeMap<u64, Best>,
}

impl Shown {
    /// What `record` shows at Unix ms `now`: its week's entries and records.
    #[must_use]
    pub fn of(record: &DelveRecord, now: i64) -> Self {
        let records = record.records.at(now);
        Self {
            vault: record.vault.entries(now).to_vec(),
            three: records.three,
            depth: records.depth,
            class: records.class,
        }
    }

    /// What `record` holds, whatever its week: what its player was last told.
    #[must_use]
    pub fn kept(record: &DelveRecord) -> Self {
        Self::of(record, i64::MIN)
    }

    /// Whether it shows nothing (the client's defaults).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vault.is_empty()
            && self.three.is_empty()
            && self.depth.is_empty()
            && self.class.is_empty()
    }

    /// Writes its fields into the own 0x272 `body`, the ones it holds.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a field does not fit the client's class, a bug here.
    pub fn put(&self, body: &mut Body) -> Result<(), BuildError> {
        if !self.vault.is_empty() {
            body.set(2, Val::List(self.vault.iter().map(vault_element).collect()))?;
        }
        for (num, map) in self.maps() {
            if !map.is_empty() {
                body.set(num, whole(map))?;
            }
        }
        Ok(())
    }

    /// f3, f4 and f5, each with its field.
    fn maps(&self) -> [(u64, &BTreeMap<u64, Best>); 3] {
        [(3, &self.three), (4, &self.depth), (5, &self.class)]
    }
}

/// The own 0x272 delta from `before` to `after` (module docs); `None` when nothing changed.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn records_delta(before: &Shown, after: &Shown) -> Result<Option<Delta>, BuildError> {
    let mut delta = Delta::new(RECORDS_COMPONENT)?;
    let mut any = vault_delta(&mut delta, &before.vault, &after.vault)?;
    for ((num, was), (_, now)) in before.maps().into_iter().zip(after.maps()) {
        any |= map_delta(&mut delta, num, was, now)?;
    }
    Ok(any.then_some(delta))
}

/// f2 from `before` to `after`: the new entries appended, or the entries changed in place, or
/// the list whole when neither holds (a week's end); whether anything changed.
fn vault_delta(
    delta: &mut Delta,
    before: &[VaultEntry],
    after: &[VaultEntry],
) -> Result<bool, BuildError> {
    if before == after {
        return Ok(false);
    }
    let count = after.len() as u64;
    let kept = after.len() >= before.len() && after[..before.len()] == *before;
    if kept && !before.is_empty() {
        let from = before.len() as u64;
        let items = after[before.len()..].iter().map(vault_element).collect();
        delta.set(2, Val::Appended { count, from, items })?;
        return Ok(true);
    }
    // An open: the same entries, some opened since.
    let same = |(was, now): (&VaultEntry, &VaultEntry)| {
        (was.index, was.kind, was.at_ms) == (now.index, now.kind, now.at_ms)
    };
    if before.len() == after.len() && before.iter().zip(after).all(same) {
        let opened = before.iter().zip(after).enumerate();
        for (at, (_, now)) in opened.filter(|(_, (was, now))| was != now) {
            let value = Val::Obj(Obj::new().with(3, Val::Bool(now.opened)));
            delta.set_index(2, count, at as u64, value)?;
        }
        return Ok(true);
    }
    delta.set(2, Val::List(after.iter().map(vault_element).collect()))?;
    Ok(true)
}

/// Map `num` from `before` to `after`: each new key inserted and each changed one patched, the
/// map's size the count, or the map whole when a key went (a week's end); whether anything
/// changed.
fn map_delta(
    delta: &mut Delta,
    num: u64,
    before: &BTreeMap<u64, Best>,
    after: &BTreeMap<u64, Best>,
) -> Result<bool, BuildError> {
    if before == after {
        return Ok(false);
    }
    if before.keys().any(|key| !after.contains_key(key)) {
        delta.set(num, whole(after))?;
        return Ok(true);
    }
    for (&key, best) in after {
        match before.get(&key) {
            None => delta.insert_entry(num, key, best_element(best))?,
            Some(was) if was != best => delta.patch_entry(num, key, best_element(best))?,
            Some(_) => continue,
        };
    }
    delta.map_count(num, after.len() as u64)?;
    Ok(true)
}

/// A map whole.
fn whole(map: &BTreeMap<u64, Best>) -> Val {
    Val::Map(
        map.iter()
            .map(|(&key, best)| (key, best_element(best)))
            .collect(),
    )
}

/// An f2 element, its fields at their defaults (f0 0, f3 false) left out (OBSERVED).
fn vault_element(entry: &VaultEntry) -> Val {
    let mut element = Obj::new();
    if entry.index != 0 {
        element = element.with(0, Val::Int(entry.index));
    }
    element = element
        .with(1, Val::Int(entry.kind))
        .with(2, Val::I64(entry.at_ms));
    if entry.opened {
        element = element.with(3, Val::Bool(true));
    }
    Val::Obj(element)
}

/// An f3, f4 or f5 element: the seconds' f32 as the double (OBSERVED 267.905 → its f64).
fn best_element(best: &Best) -> Val {
    let element = Obj::new().with(0, Val::F64(f64::from(best.seconds)));
    let element = element.with(1, Val::Int(i64::from(best.depth)));
    Val::Obj(element.with(2, Val::I64(best.at_ms)))
}
