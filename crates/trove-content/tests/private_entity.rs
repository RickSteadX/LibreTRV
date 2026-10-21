//! The own entity of a private world-entry file, parsed and written back, reported by counts only.
//!
//! Skipped unless `TROVEPS_PRIVATE_ENTRY` names a `troveps-world-entry/1` file, as `trovecap
//! world-entry` writes them (crates/trove-tools/src/worldentry.rs): JSON lines whose `message`
//! records hold whole messages in base64. The own entity is field 2 of `WORLD_LOCAL_PLAYER_LOADED`
//! (docs/research/s1-gameplay-messages.md §12.2), the owner's profile. The file is read where it is
//! and nothing is copied. The output and every failure message hold counts, component types and
//! failure kinds only, never a value, string, byte, name or id from the entity.
//!
//! ```text
//! TROVEPS_PRIVATE_ENTRY=~/.local/share/troveps/content/<name>.world-entry.jsonl \
//!     cargo test -p trove-content --test private_entity -- --nocapture
//! ```

use std::collections::BTreeMap;

use trove_content::binfab::{self, Element, Entity, FailureKind, Pointer, Value};
use trove_content::varint;

const FORMAT: &str = "troveps-world-entry/1";

/// `WORLD_LOCAL_PLAYER_LOADED`, as the file names type ids.
const LOADED: &str = "0x08CB1808";

/// Standard base64 with padding.
fn base64(text: &str) -> Vec<u8> {
    let value = |c: u8| -> u32 {
        match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("a message is not base64"),
        }
    };
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6) | value(c);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// The bytes of wire-6 field `number` of a whole message, `[u32 total][u32 type id][field]*[0x0F]`
/// with the tags of docs/research/p1-message-layer.md §1.3. Reads only wires 0, 1, 2, 3, 5 and 6.
fn wire6_field(message: &[u8], number: u64) -> Option<&[u8]> {
    let mut pos = 8;
    let uleb = |pos: &mut usize| -> Option<u64> {
        let (value, len) = varint::read_uleb(message.get(*pos..)?).ok()?;
        *pos += len;
        Some(value)
    };
    while pos < message.len() {
        let tag = uleb(&mut pos)?;
        if tag == 0x0F {
            return None;
        }
        let (wire, field) = if tag & 7 == 7 {
            (tag & 0x3F, tag >> 6)
        } else {
            (tag & 7, tag >> 3)
        };
        match wire {
            0 | 1 => {}
            2 | 3 => {
                uleb(&mut pos)?;
            }
            5 => pos += 8,
            6 => {
                let len = usize::try_from(uleb(&mut pos)?).ok()?;
                let bytes = message.get(pos..pos.checked_add(len)?)?;
                if field == number {
                    return Some(bytes);
                }
                pos += len;
            }
            _ => return None,
        }
    }
    None
}

/// The kind of a failure without the token or length it holds, which come from the data.
fn label(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::CompositeKind(_) => "composite kind",
        FailureKind::IndexToken { .. } => "index token",
        FailureKind::Terminator(_) => "terminator",
        FailureKind::MapKey(_) => "map key",
        FailureKind::EntryToken(_) => "entry token",
        FailureKind::WireType(_) => "wire type",
        FailureKind::Truncated => "truncated",
        FailureKind::VarintTooLong => "varint too long",
        FailureKind::NonMinimalVarint => "non-minimal varint",
        FailureKind::LengthPastEnd(_) => "length past end",
        FailureKind::EntityLength(_) => "entity length",
        FailureKind::TooDeep => "too deep",
    }
}

#[derive(Default)]
struct Counts {
    components: u64,
    complete: u64,
    identical: u64,
    /// Composites of the own components by kind (not inside embedded entities).
    kinds: BTreeMap<&'static str, u64>,
    /// Components of embedded entities, at any depth.
    embedded: u64,
    embedded_complete: u64,
    embedded_identical: u64,
    /// Component types and failure kinds of the bodies that stop, own and embedded.
    failures: BTreeMap<String, u64>,
    /// Forms outside those the prefabs show, own and embedded: kind-5 payloads that are neither
    /// null nor an entity, and kind-6 or kind-7 maps of other elements or with `X` or `X2` set.
    unusual: BTreeMap<&'static str, u64>,
}

/// Counts the composites of a value by kind, and checks the entities its pointers embed.
fn walk(value: &Value<'_>, own: bool, counts: &mut Counts) {
    let kind = match value {
        Value::Object(_) => Some("kind 2 objects"),
        Value::Sections(_) => Some("multi-section elements"),
        Value::Vector { .. } => Some("kind 3 vectors"),
        Value::Map { .. } => Some("kind 4 maps"),
        Value::Pointer(_) => Some("kind 5 pointers"),
        Value::IntMap { .. } => Some("kind 6 int maps"),
        Value::StringMap { .. } => Some("kind 7 string maps"),
        _ => None,
    };
    if let (true, Some(kind)) = (own, kind) {
        *counts.kinds.entry(kind).or_default() += 1;
    }
    let unusual = match value {
        Value::Pointer(Pointer::Other(_)) => Some("kind 5 other payload"),
        Value::IntMap {
            element,
            header_extra,
            ..
        }
        | Value::StringMap {
            element,
            header_extra,
            ..
        } if *element != Element::Composite(2) || *header_extra != [0, 0] => {
            Some("kind 6 or 7 header")
        }
        _ => None,
    };
    if let Some(unusual) = unusual {
        *counts.unusual.entry(unusual).or_default() += 1;
    }
    let children: Vec<&Value<'_>> = match value {
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter().collect(),
        Value::Tagged { object, .. } | Value::Object(object) => {
            object.fields.iter().map(|f| &f.value).collect()
        }
        Value::Sections(sections) => sections
            .iter()
            .flat_map(|s| s.fields.iter().map(|f| &f.value))
            .collect(),
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            entries.iter().map(|(_, v)| v).collect()
        }
        Value::StringMap { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
        Value::Pointer(Pointer::Entity(entity)) => {
            check_entity(entity, false, counts);
            vec![]
        }
        _ => vec![],
    };
    for child in children {
        walk(child, own, counts);
    }
}

/// Parses and writes back every component body of an entity.
fn check_entity(entity: &Entity<&[u8]>, own: bool, counts: &mut Counts) {
    for (kind, body) in &entity.components {
        let doc = binfab::parse_sections(body);
        let identical = doc.is_complete() && binfab::encode_document(&doc) == *body;
        if own {
            counts.components += 1;
            counts.complete += u64::from(doc.is_complete());
            counts.identical += u64::from(identical);
        } else {
            counts.embedded += 1;
            counts.embedded_complete += u64::from(doc.is_complete());
            counts.embedded_identical += u64::from(identical);
        }
        if let Some(failure) = doc.failure {
            let key = format!("{kind:#x}: {}", label(failure.kind));
            *counts.failures.entry(key).or_default() += 1;
        }
        for section in &doc.sections {
            for field in &section.fields {
                walk(&field.value, own, counts);
            }
        }
    }
}

#[test]
fn own_entity_parses_and_writes_back() {
    let Some(path) = std::env::var_os("TROVEPS_PRIVATE_ENTRY") else {
        eprintln!("TROVEPS_PRIVATE_ENTRY is not set: skipping the own-entity check");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the entry file reads");
    let mut lines = text.lines().map(|line| {
        serde_json::from_str::<serde_json::Value>(line).expect("a line of the entry file is JSON")
    });
    let meta = lines.next().expect("the entry file has a meta line");
    assert_eq!(meta["format"], FORMAT, "not a {FORMAT} file");
    let loaded: Vec<Vec<u8>> = lines
        .filter(|record| record["type"] == "message" && record["type_id"] == LOADED)
        .map(|record| {
            base64(
                record["bytes"]
                    .as_str()
                    .expect("message bytes are a string"),
            )
        })
        .collect();
    assert_eq!(loaded.len(), 1, "WORLD_LOCAL_PLAYER_LOADED messages");
    let own = wire6_field(&loaded[0], 2).expect("WORLD_LOCAL_PLAYER_LOADED has field 2");

    let entity = binfab::parse_entity(own).unwrap_or_else(|failure| {
        panic!(
            "the own entity does not frame: {} at byte {}",
            label(failure.kind),
            failure.offset
        );
    });
    let reassembled = binfab::assemble_entity(&entity) == own;
    let mut counts = Counts::default();
    check_entity(&entity, true, &mut counts);

    eprintln!(
        "own entity: {} components, {} parsed fully, {} re-encoded identically; framing \
         reassembled identically: {reassembled}",
        counts.components, counts.complete, counts.identical
    );
    eprintln!("own components' composites: {:?}", counts.kinds);
    eprintln!(
        "embedded entities: every component parsed fully: {}, re-encoded identically: {}",
        counts.embedded_complete == counts.embedded,
        counts.embedded_identical == counts.embedded
    );
    eprintln!(
        "kind-5 payloads other than null or an entity, kind-6 or kind-7 maps with another \
         header: {:?}",
        counts.unusual
    );
    assert!(reassembled, "the own entity's framing does not reassemble");
    assert!(
        counts.failures.is_empty(),
        "bodies that stop: {:?}",
        counts.failures
    );
    assert!(counts.unusual.is_empty(), "{:?}", counts.unusual);
    assert_eq!(counts.complete, counts.components);
    assert_eq!(counts.identical, counts.components);
    assert!(
        counts.embedded_identical == counts.embedded,
        "embedded bodies that do not re-encode identically"
    );
}

#[test]
fn readers_of_the_entry_format() {
    assert_eq!(base64("AAEC/w=="), [0x00, 0x01, 0x02, 0xFF]);
    assert_eq!(base64("YWJj"), b"abc");
    // [total][type id] then field 0 (wire 3) = 5, field 1 (wire 5), field 2 (wire 6) = "xy".
    let mut message = vec![0, 0, 0, 0, 0x08, 0x18, 0xCB, 0x08, 0x03, 0x05, 0x0D];
    message.extend([0; 8]);
    message.extend([0x16, 0x02, b'x', b'y', 0x0F]);
    assert_eq!(wire6_field(&message, 2), Some(&b"xy"[..]));
    assert_eq!(wire6_field(&message, 3), None);
}
