//! A model of the client's reader of the objectives component 0x23A, for tests: every form trvd
//! writes must read whole through it, and it reads every official body and delta of the captures
//! whole (the gated tests in this module and in [`super`]).
//!
//! What it follows (FACT, 103-457; docs/research/protocol-map/encoding.md section 3):
//! - A key is a zigzag varint: wire `k & 7` and field `k >> 3`; wire 7 extends to `k & 0x3F`, field
//!   `k >> 6`; wire 15 is END. Wire 0 holds a zigzag int, 1 a varint, 2 four bytes, 3 eight, 4 a
//!   length and bytes, 6 a fixed array; 23 an object, 31 a vector, 39 a map, 47 a pointer, 55 an
//!   int map, 63 a string map.
//! - A polymorphic value is an object `{0: its class's name, 1: an object of that class}`: the
//!   object holds one END-closed section per class of the chain from the base down ([`sections`]),
//!   and the container's END follows. A wrong count shifts every later byte.
//! - A string map is its element tag, then entries `op key [element]`: op 0 clears, 1 inserts the
//!   element, 2 reads the element into the entry held, 3 removes, 4 ends. Any op above 4 stops the
//!   map (`FUN_14091d260`), and the component read fails ([`Broken`]).
//! - An op-2 element of a map of states is read into the state held, so its sections are that
//!   state's class's: the model keeps each held state's class from the bodies and inserts it read
//!   ([`Model`]).
//!
//! The captures' redacted states name no class (their names are all `x`): for those the model
//! takes the count after which the container closes and a map op follows, and marks the status
//! [`Status::inferred`].

use std::collections::BTreeMap;
use std::fmt;

use libretrv_content::varint::{read_uleb, unzigzag};

/// The sections a state of the objective class `kind` has, its base's among them: one per class
/// of its chain (FACT 103-457, each registered status class's visitor, slot 4 of its vtable, writes
/// its section after its parent's from the base's `FUN_1407081c0`: `objectivesetall`'s
/// `FUN_140709040` after `objectivesetany`'s `FUN_140707430`, and eight classes are the base
/// itself). `None` for a name the client registers no objective class for.
#[must_use]
pub fn sections(kind: &str) -> Option<usize> {
    let kind = kind.to_ascii_lowercase();
    match kind.as_str() {
        "bomberroyale" | "challengecompleted" | "cornerstoneclaimed" | "equipgem" | "mount"
        | "scriptable" | "starterclass" | "tutorialstory" => Some(1),
        "objectivesetall" => Some(3),
        "activeui"
        | "adventurecompleted"
        | "blockplaced"
        | "classlevel"
        | "classprestigelevel"
        | "clubmembership"
        | "collectionunlock"
        | "craft"
        | "craftingcomplete"
        | "deconstructlocked"
        | "emailoptinstatus"
        | "equipped"
        | "interacted"
        | "itemacquired"
        | "itemconsumed"
        | "itemdeconstructed"
        | "itemfished"
        | "itemlooted"
        | "itemupgrade"
        | "jump"
        | "mastery"
        | "metric"
        | "mounttype"
        | "npckilled"
        | "objectivesetany"
        | "professionrank"
        | "quest"
        | "quickslotmode"
        | "requestworld"
        | "stattotal"
        | "subclassequipped"
        | "tinyquestinstacompleted"
        | "tomelevel"
        | "trigger"
        | "upgradematerial"
        | "upgradepath"
        | "walk" => Some(2),
        _ => None,
    }
}

/// Where and why a read stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    /// The byte it stopped at.
    pub at: usize,
    /// Why.
    pub why: String,
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.why, self.at)
    }
}

impl std::error::Error for Broken {}

/// A field read: its number, its wire and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Its number.
    pub number: u64,
    /// Its wire (module docs).
    pub wire: u64,
    /// Its value.
    pub value: Value,
}

/// A value read.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Wire 0.
    Int(i64),
    /// Wire 1.
    Uint(u64),
    /// Wire 2.
    Fixed32(u32),
    /// Wire 3.
    Fixed64(u64),
    /// Wire 4 or 47: bytes.
    Bytes(Vec<u8>),
    /// Wire 6, 31 or 39: the elements, in order.
    List(Vec<Value>),
    /// Wire 23: an object's fields.
    Object(Vec<Field>),
    /// A polymorphic value.
    Status(Status),
    /// Wire 55 or 63: the entries, in order.
    Entries(Vec<Entry>),
}

/// A polymorphic value, or an op-2 element read into one.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// Its class, as named or as the model knew it; `None` when it did not.
    pub kind: Option<String>,
    /// Its sections, the base's first.
    pub sections: Vec<Vec<Field>>,
    /// Whether the count of its sections was taken from where the container closes, the class
    /// being unknown (module docs).
    pub inferred: bool,
}

impl Status {
    /// Each own section's (field, wire) pairs, the base's left out.
    #[must_use]
    pub fn own_signature(&self) -> Vec<Vec<(u64, u64)>> {
        let sections = self.sections.iter().skip(1);
        let pairs = |section: &Vec<Field>| section.iter().map(|f| (f.number, f.wire)).collect();
        sections.map(pairs).collect()
    }

    /// The int of `field` in section `section`, 0 the base.
    #[must_use]
    pub fn int(&self, section: usize, field: u64) -> Option<i64> {
        let found = self
            .sections
            .get(section)?
            .iter()
            .find(|f| f.number == field)?;
        match found.value {
            Value::Int(value) => Some(value),
            _ => None,
        }
    }
}

/// An entry of a map: its op, its key and its element.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Its op (module docs).
    pub op: u8,
    /// Its key: the string of a string map, the varint of an int map as text.
    pub key: String,
    /// Its element, for op 1 and 2.
    pub element: Option<Value>,
}

impl Entry {
    /// The status of an op-1 or op-2 element.
    #[must_use]
    pub fn status(&self) -> Option<&Status> {
        match &self.element {
            Some(Value::Status(status)) => Some(status),
            Some(Value::Object(fields)) => fields.iter().find_map(|f| match &f.value {
                Value::Status(status) => Some(status),
                _ => None,
            }),
            _ => None,
        }
    }
}

/// What one read gave: the component's fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    /// Its fields, in order.
    pub fields: Vec<Field>,
}

impl Read {
    /// The entries of the map `field` (6 the states, 8 the completions).
    #[must_use]
    pub fn entries(&self, field: u64) -> &[Entry] {
        let found = self.fields.iter().find(|f| f.number == field);
        match found.map(|f| &f.value) {
            Some(Value::Entries(entries)) => entries,
            _ => &[],
        }
    }

    /// The tracked id, f9, when the read held one.
    #[must_use]
    pub fn tracked(&self) -> Option<String> {
        let found = self.fields.iter().find(|f| f.number == 9)?;
        match &found.value {
            Value::Bytes(text) => Some(String::from_utf8_lossy(text).into_owned()),
            _ => None,
        }
    }
}

/// The client's map of states as far as the model follows it: each held state's id and class, in
/// insert order, f6 and f7 apart.
#[derive(Debug, Clone, Default)]
pub struct Model {
    held: BTreeMap<u64, Vec<(String, Option<String>)>>,
}

impl Model {
    /// A client that holds nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads a whole 0x23A or a delta of it, `bytes`: its root section to its END, which must end
    /// the bytes. The states it inserts, removes and clears change what the model holds.
    ///
    /// # Errors
    ///
    /// [`Broken`] where the client's read would fail or end early.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Read, Broken> {
        let mut cursor = Cursor {
            bytes,
            at: 0,
            held: &mut self.held,
        };
        let fields = cursor.section(Root::Yes)?;
        if cursor.at != bytes.len() {
            return Err(cursor.broken(format!("{} bytes after the END", bytes.len() - cursor.at)));
        }
        Ok(Read { fields })
    }

    /// The ids the map of states f6 holds, in insert order.
    #[must_use]
    pub fn held(&self) -> Vec<&str> {
        let states = self.held.get(&6).map(Vec::as_slice).unwrap_or_default();
        states.iter().map(|(id, _)| id.as_str()).collect()
    }

    /// The class of the held state `id`, as the model knows it.
    #[must_use]
    pub fn kind(&self, id: &str) -> Option<&str> {
        let states = self.held.get(&6)?;
        let found = states.iter().find(|(of, _)| of == id)?;
        found.1.as_deref()
    }
}

/// What a section is: an object field's, a map's element or an op-2 element of a map of states,
/// read into the state held of the class it names, if the model knows it.
enum Head {
    Field,
    Element,
    Patch(Option<String>),
}

/// Whether a section is the component's root, whose maps 6 and 7 hold states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Yes,
    No,
}

/// Whether `name` is a redacted one, all `x`.
fn redacted(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b == b'x')
}

struct Cursor<'a, 'm> {
    bytes: &'a [u8],
    at: usize,
    held: &'m mut BTreeMap<u64, Vec<(String, Option<String>)>>,
}

impl Cursor<'_, '_> {
    fn broken(&self, why: impl Into<String>) -> Broken {
        Broken {
            at: self.at,
            why: why.into(),
        }
    }

    fn uleb(&mut self) -> Result<u64, Broken> {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let (value, len) = read_uleb(rest).map_err(|_| self.broken("a varint runs out"))?;
        self.at += len;
        Ok(value)
    }

    fn take(&mut self, len: usize) -> Result<&[u8], Broken> {
        let end = self
            .at
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len());
        let end = end.ok_or_else(|| self.broken(format!("{len} bytes run out")))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Broken> {
        Ok(self.take(1)?[0])
    }

    /// A key: its field and wire (module docs).
    fn key(&mut self) -> Result<(u64, u64), Broken> {
        let value = unzigzag(self.uleb()?);
        let value = u64::try_from(value).map_err(|_| self.broken("a negative key"))?;
        if value & 7 == 7 {
            Ok((value >> 6, value & 0x3F))
        } else {
            Ok((value >> 3, value & 7))
        }
    }

    /// The next key, not read.
    fn peek_key(&mut self) -> Option<(u64, u64)> {
        let at = self.at;
        let key = self.key().ok();
        self.at = at;
        key
    }

    fn length(&mut self) -> Result<usize, Broken> {
        let len = self.uleb()?;
        usize::try_from(len).map_err(|_| self.broken("a length past memory"))
    }

    /// A section's fields to its END.
    fn section(&mut self, root: Root) -> Result<Vec<Field>, Broken> {
        self.section_of(root, &Head::Field)
    }

    /// A section's fields to its END, the section being `head`: a field 1 object after a lone
    /// string field 0 is read as a polymorphic value's object, and one first in an op-2 element of
    /// a map of states as a state of the class held (module docs).
    fn section_of(&mut self, root: Root, head: &Head) -> Result<Vec<Field>, Broken> {
        let mut fields: Vec<Field> = Vec::new();
        loop {
            let (number, wire) = self.key()?;
            if wire == 15 {
                return Ok(fields);
            }
            let named = match (fields.as_slice(), head) {
                (
                    [
                        Field {
                            number: 0,
                            wire: 4,
                            value: Value::Bytes(name),
                        },
                    ],
                    _,
                ) => Some(Some(String::from_utf8_lossy(name).into_owned())),
                ([], Head::Patch(kind)) => Some(kind.clone()),
                _ => None,
            };
            let element = !matches!(head, Head::Field);
            let value = match named {
                Some(kind) if number == 1 && wire == 23 => {
                    Value::Status(self.status(kind, element)?)
                }
                _ => self.value(number, wire, root)?,
            };
            fields.push(Field {
                number,
                wire,
                value,
            });
        }
    }

    /// A polymorphic value's object of the class `kind`, its sections (module docs); `element`
    /// when it is a map's element, which a map op follows.
    fn status(&mut self, kind: Option<String>, element: bool) -> Result<Status, Broken> {
        let known = kind.as_deref().filter(|kind| !redacted(kind));
        let count = known.and_then(sections);
        let (count, inferred) = match (count, known) {
            (Some(count), _) => (count, false),
            // A class that is no objective's (a requirement's): its sections until the
            // container's END, none of them empty in a state.
            (None, Some(_)) => return self.loose(kind, false),
            (None, None) if element => (self.closing_count()?, true),
            (None, None) => return self.loose(kind, true),
        };
        let mut sections = Vec::with_capacity(count);
        for _ in 0..count {
            sections.push(self.section(Root::No)?);
        }
        Ok(Status {
            kind,
            sections,
            inferred,
        })
    }

    /// A requirement's object: sections until the next key is END.
    fn loose(&mut self, kind: Option<String>, inferred: bool) -> Result<Status, Broken> {
        let mut sections = vec![self.section(Root::No)?];
        while self.peek_key().is_some_and(|(_, wire)| wire != 15) {
            sections.push(self.section(Root::No)?);
        }
        Ok(Status {
            kind,
            sections,
            inferred,
        })
    }

    /// The count of sections after which the container closes and a map op follows (module
    /// docs), from 1 to 3.
    fn closing_count(&mut self) -> Result<usize, Broken> {
        let start = self.at;
        for count in 1..=3 {
            self.at = start;
            let read = (0..count).try_for_each(|_| self.section(Root::No).map(drop));
            let closes = read.is_ok()
                && self.key().is_ok_and(|(_, wire)| wire == 15)
                && self.bytes.get(self.at).is_some_and(|op| *op <= 4);
            if closes {
                self.at = start;
                return Ok(count);
            }
        }
        self.at = start;
        Err(self.broken("a state of an unknown class closes after no count of sections"))
    }

    fn scalar(&mut self, wire: u64) -> Result<Value, Broken> {
        Ok(match wire {
            0 => Value::Int(unzigzag(self.uleb()?)),
            1 => Value::Uint(self.uleb()?),
            2 => Value::Fixed32(u32::from_le_bytes(
                self.take(4)?.try_into().unwrap_or_default(),
            )),
            3 => Value::Fixed64(u64::from_le_bytes(
                self.take(8)?.try_into().unwrap_or_default(),
            )),
            4 => {
                let len = self.length()?;
                Value::Bytes(self.take(len)?.to_vec())
            }
            6 => {
                let header = unzigzag(self.uleb()?);
                let header = u64::try_from(header).map_err(|_| self.broken("a negative array"))?;
                let items = (0..header >> 3).map(|_| self.scalar(header & 7));
                Value::List(items.collect::<Result<_, _>>()?)
            }
            other => return Err(self.broken(format!("no value of wire {other}"))),
        })
    }

    fn value(&mut self, number: u64, wire: u64, root: Root) -> Result<Value, Broken> {
        match wire {
            23 => Ok(Value::Object(self.section(Root::No)?)),
            31 => self.vector(),
            39 => self.map(),
            47 => {
                let len = self.length()?;
                Ok(Value::Bytes(self.take(len)?.to_vec()))
            }
            55 => self.int_map(),
            63 => self.string_map(number, root),
            _ => self.scalar(wire),
        }
    }

    /// An element of the element wire `wire`.
    fn element(&mut self, wire: u64) -> Result<Value, Broken> {
        match wire {
            23 => Ok(Value::Object(self.section_of(Root::No, &Head::Element)?)),
            _ => self.value(0, wire, Root::No),
        }
    }

    /// An element tag's element wire.
    fn element_wire(&mut self) -> Result<u64, Broken> {
        let tag = unzigzag(self.uleb()?);
        let tag = u64::try_from(tag).map_err(|_| self.broken("a negative element tag"))?;
        Ok(if tag & 7 == 7 { tag & 0x3F } else { tag & 7 })
    }

    fn vector(&mut self) -> Result<Value, Broken> {
        let wire = self.element_wire()?;
        let mut items = Vec::new();
        loop {
            let token = unzigzag(self.uleb()?);
            match token & 7 {
                4 => return Ok(Value::List(items)),
                0 => {}
                2 => items.push(self.element(wire)?),
                op => return Err(self.broken(format!("vector op {op}"))),
            }
        }
    }

    fn map(&mut self) -> Result<Value, Broken> {
        let wire = self.element_wire()?;
        let mut entries = Vec::new();
        loop {
            let token = unzigzag(self.uleb()?);
            let op = u8::try_from(token & 7).unwrap_or_default();
            let key = (token >> 3).to_string();
            match op {
                4 => return Ok(Value::Entries(entries)),
                0 | 3 => entries.push(Entry {
                    op,
                    key,
                    element: None,
                }),
                1 | 2 => {
                    let element = Some(self.element(wire)?);
                    entries.push(Entry { op, key, element });
                }
                op => return Err(self.broken(format!("map op {op}"))),
            }
        }
    }

    fn int_map(&mut self) -> Result<Value, Broken> {
        let wire = self.element_wire()?;
        let mut entries = Vec::new();
        loop {
            let op = self.byte()?;
            let key = self.uleb()?.to_string();
            match op {
                4 => return Ok(Value::Entries(entries)),
                0 | 3 => entries.push(Entry {
                    op,
                    key,
                    element: None,
                }),
                1 | 2 => {
                    let element = Some(self.element(wire)?);
                    entries.push(Entry { op, key, element });
                }
                op => return Err(self.broken(format!("int map op {op}"))),
            }
        }
    }

    /// A string map; at the root, maps 6 and 7 hold states, and the model follows them.
    fn string_map(&mut self, number: u64, root: Root) -> Result<Value, Broken> {
        let wire = self.element_wire()?;
        let states = root == Root::Yes && matches!(number, 6 | 7);
        let mut entries = Vec::new();
        loop {
            let at = self.at;
            let op = self.byte()?;
            if op > 4 {
                self.at = at;
                return Err(self.broken(format!("string map op {op:#x}: the map stops here")));
            }
            let len = self.length()?;
            let key = String::from_utf8_lossy(self.take(len)?).into_owned();
            let element = match op {
                2 if wire == 23 && states => {
                    let held = (self.held.get(&number).into_iter().flatten())
                        .find(|(id, _)| *id == key && !redacted(id));
                    let kind = held.and_then(|(_, kind)| kind.clone());
                    Some(Value::Object(
                        self.section_of(Root::No, &Head::Patch(kind))?,
                    ))
                }
                1 | 2 => Some(self.element(wire)?),
                _ => None,
            };
            if states {
                self.follow(number, op, &key, element.as_ref());
            }
            if op == 4 {
                return Ok(Value::Entries(entries));
            }
            entries.push(Entry { op, key, element });
        }
    }

    /// What the model holds after the entry `op key element` of the map of states `number`.
    fn follow(&mut self, number: u64, op: u8, key: &str, element: Option<&Value>) {
        let states = self.held.entry(number).or_default();
        match op {
            0 => states.clear(),
            1 => {
                states.retain(|(id, _)| id != key);
                let entry = Entry {
                    op,
                    key: key.to_owned(),
                    element: element.cloned(),
                };
                let kind = entry.status().and_then(|status| status.kind.clone());
                states.push((key.to_owned(), kind));
            }
            3 => states.retain(|(id, _)| id != key),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    /// The c1 golden's accept (made-up id and times) reads whole, its quest with its two sections;
    /// the same state with its own section left out does not: its container's END is read as the
    /// own section's, and the map's next bytes as the container's fields.
    #[test]
    fn a_state_one_section_short_does_not_read() {
        let state = concat!(
            "08057175657374ae01",
            "0803616476662c00000000000000700a",
            "ae0806000001109a0100001eae0906000000109a0100001e",
            "1e",
        );
        let accept = hex(&format!("fe06ae250103616476{state}3e080008200a1e1e04001e"));
        let mut client = Model::new();
        let read = client.read(&accept).unwrap();
        let status = read.entries(6)[0].status().unwrap();
        assert_eq!(status.sections.len(), 2);
        assert_eq!(status.own_signature(), [vec![(0, 31), (2, 0)]]);
        assert_eq!(client.kind("adv"), Some("quest"));

        let short = hex(&format!("fe06ae250103616476{state}1e04001e"));
        assert!(Model::new().read(&short).is_err());
    }
}
