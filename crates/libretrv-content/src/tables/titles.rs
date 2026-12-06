//! The titles a world's `TitleService` lists in its component 0x80C, which the client reads to
//! name a title by its id (FACT `FUN_1405e9920`, `FUN_140163e80`: a player's titles component
//! 0x80A holds ids, looked up there).
//!
//! FACT (the 103-457 exe and an October replay of the service, 653 titles): 0x80C's field 0 is an
//! object whose field 0 lists the titles, each a `class_1405e9aa0`:
//! - 0 the id;
//! - 1 `{0: the name's language key}`;
//! - 2 where it goes, `KTitleLocation` 1 prefix, 2 suffix, 3 either;
//! - 3 the rule that grants it, a polymorphic requirement node (`null` for none);
//! - 4 its search tags;
//! - 5 favourite and 6 new, the player's own flags (false and true in the service);
//! - 7 the description's key;
//! - 8 whether its rule grants it: set on 155 titles whose rule is a player's progress
//!   (counters, mastery, professions, collections, objectives, Patron, entitlements, privilege,
//!   other titles), clear on the 78 dragon titles of a `setany` rule, on `devgrant_ptshero` and on
//!   the 419 of no rule (OBSERVED, the hub capture's 653; INFERRED its meaning);
//! - 9 to 14 more (10 the metric of a number title, -1 for none).
//!
//! The polymorphic field 3 holds an END of its own, so the generic reader splits a title in two
//! sections, fields 0 to 3 and 4 to 14; it still writes every title back byte for byte.
//! A player's own 0x80A lists the titles it owns in the same form, with its flags in fields 5 and
//! 6 (FACT `FUN_1401c41d0`, the Titles window, reads them there): [`Title::element`].

use std::collections::HashMap;

use super::recipes::Requirement;
use crate::binfab::{self, Field, Object, Value};

/// Where a title goes on a name, `KTitleLocation` (FACT, the exe's enum).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitleLocation {
    /// Before the name (1).
    Prefix,
    /// After the name (2).
    Suffix,
    /// Either, as the player picks (3, the field's default).
    Both,
}

impl TitleLocation {
    /// The location of number `code`, if it is one.
    #[must_use]
    pub fn of_code(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Prefix),
            2 => Some(Self::Suffix),
            3 => Some(Self::Both),
            _ => None,
        }
    }

    /// Its number.
    #[must_use]
    pub fn code(self) -> i64 {
        match self {
            Self::Prefix => 1,
            Self::Suffix => 2,
            Self::Both => 3,
        }
    }

    /// Whether a title of this location may be worn at `slot` (a prefix or a suffix).
    #[must_use]
    pub fn fits(self, slot: Self) -> bool {
        self == Self::Both || self == slot
    }
}

/// One title of the service (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    /// Its id, field 0.
    pub id: String,
    /// Its name's language key, field 1's field 0.
    pub name: String,
    /// Where it goes, field 2.
    pub location: TitleLocation,
    /// The rule that grants it, field 3; `None` for `null`.
    pub requirement: Option<Requirement>,
    /// Whether its rule grants it, field 8 (module docs).
    pub earned: bool,
    /// The metric whose count a number title shows, field 10; `None` for -1.
    pub metric: Option<i64>,
    /// Its bytes before field 5 ...
    head: Vec<u8>,
    /// ... and after field 6, its END included.
    tail: Vec<u8>,
}

impl Title {
    /// The title as an element of a player's 0x80A list, with the player's favourite and new
    /// flags in fields 5 and 6 (module docs).
    #[must_use]
    pub fn element(&self, favorite: bool, new: bool) -> Vec<u8> {
        let mut out = self.head.clone();
        for (number, on) in [(5, favorite), (6, new)] {
            let value = Value::Varint(if on { 2 } else { 0 });
            binfab::encode_field(&Field { number, value }, &mut out);
        }
        out.extend_from_slice(&self.tail);
        out
    }

    /// Reads one element of the service's list; `None` when it lacks an id or a known location.
    fn read(value: &Value<'_>) -> Option<Self> {
        let sections = value.as_sections()?;
        let (last, before) = sections.split_last()?;
        let first = sections.first()?;
        let id = first.str(0)?.to_owned();
        let name = first
            .get(1)
            .and_then(Value::as_object)
            .and_then(|name| name.str(0))
            .unwrap_or_default()
            .to_owned();
        let location = match first.get(2) {
            Some(value) => TitleLocation::of_code(value.as_zigzag()?)?,
            None => TitleLocation::Both,
        };
        let requirement = first
            .get(3)
            .and_then(Requirement::read)
            .filter(|node| node.kind != "null");
        let earned = last.get(8).and_then(Value::as_zigzag) == Some(1);
        let metric = last
            .get(10)
            .and_then(Value::as_zigzag)
            .filter(|metric| *metric != -1);
        let mut head = Vec::new();
        for section in before {
            binfab::encode_object(section, &mut head);
        }
        let mut tail = Vec::new();
        for field in &last.fields {
            match field.number {
                0..5 => binfab::encode_field(field, &mut head),
                5 | 6 => {}
                _ => binfab::encode_field(field, &mut tail),
            }
        }
        tail.push(binfab::END as u8);
        Some(Self {
            id,
            name,
            location,
            requirement,
            earned,
            metric,
            head,
            tail,
        })
    }
}

/// The titles of a world's `TitleService`, by id (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitleBook {
    titles: Vec<Title>,
    by_id: HashMap<String, usize>,
}

impl TitleBook {
    /// The titles of the service's 0x80C `body`, in its order; a title that does not read is left
    /// out, as is a second one of the same id. Empty when the body holds no list.
    #[must_use]
    pub fn read(body: &[u8]) -> Self {
        let document = binfab::parse_sections(body);
        let items = document
            .root()
            .and_then(|root| root.get(0))
            .and_then(Value::as_object)
            .and_then(|list| list.items(0))
            .unwrap_or_default();
        let mut book = Self::default();
        for title in items.iter().filter_map(Title::read) {
            if !book.by_id.contains_key(&title.id) {
                book.by_id.insert(title.id.clone(), book.titles.len());
                book.titles.push(title);
            }
        }
        book
    }

    /// The title of id `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Title> {
        self.by_id.get(id).map(|&at| &self.titles[at])
    }

    /// Every title, in the service's order.
    pub fn iter(&self) -> impl Iterator<Item = &Title> {
        self.titles.iter()
    }

    /// How many titles it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.titles.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.titles.is_empty()
    }
}

/// An object `{0: text}`, the form of a title's name and of 0x80A's worn titles.
#[must_use]
pub fn text_object(text: &str) -> Object<'_> {
    Object {
        fields: vec![Field {
            number: 0,
            value: Value::Bytes(text.as_bytes()),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Element, encode_value};

    /// A service body of two titles in the service's form: a `playermetric` one and a `null` one.
    fn service() -> Vec<u8> {
        let rule = |kind: &'static str, own: Vec<Field<'static>>| {
            let mut fields = vec![
                Field {
                    number: 0,
                    value: Value::Bytes(kind.as_bytes()),
                },
                Field {
                    number: 1,
                    value: Value::Object(text_object("")),
                },
            ];
            fields.extend(own);
            Value::Object(Object { fields })
        };
        let varint = |number, value| Field {
            number,
            value: Value::Varint(value),
        };
        let title = |id: &'static str, location: u64, rule: Value<'static>, metric: u64| {
            Value::Sections(vec![
                Object {
                    fields: vec![
                        Field {
                            number: 0,
                            value: Value::Bytes(id.as_bytes()),
                        },
                        Field {
                            number: 1,
                            value: Value::Object(text_object("$name")),
                        },
                        varint(2, location),
                        Field {
                            number: 3,
                            value: rule,
                        },
                    ],
                },
                Object {
                    fields: vec![
                        Field {
                            number: 4,
                            value: Value::Vector {
                                items: vec![Value::Bytes(b"metric")],
                                element: Element::Scalar(8),
                                header_extra: 0,
                            },
                        },
                        varint(5, 0),
                        varint(6, 2),
                        varint(8, if id == "metric_one" { 2 } else { 0 }),
                        varint(10, metric),
                        varint(14, 0),
                    ],
                },
            ])
        };
        let threshold = vec![varint(0, 2_000_000), varint(2, 2)];
        let list = Value::Vector {
            items: vec![
                title("metric_one", 4, rule("playermetric", threshold), 1),
                title("free_one", 6, rule("null", Vec::new()), 30),
            ],
            element: Element::Composite(2),
            header_extra: 0,
        };
        let inner = Object {
            fields: vec![Field {
                number: 0,
                value: list,
            }],
        };
        let root = Object {
            fields: vec![Field {
                number: 0,
                value: Value::Object(inner),
            }],
        };
        binfab::encode_sections(&[root])
    }

    #[test]
    fn the_service_titles_read_and_write_back_byte_for_byte() {
        let body = service();
        let book = TitleBook::read(&body);
        assert_eq!(book.len(), 2);
        let metric = book.get("metric_one").unwrap();
        assert_eq!(metric.location, TitleLocation::Suffix);
        assert_eq!(metric.name, "$name");
        assert_eq!(metric.metric, None);
        assert!(metric.earned);
        let rule = metric.requirement.as_ref().unwrap();
        assert_eq!(rule.kind, "playermetric");
        let free = book.get("free_one").unwrap();
        assert_eq!(free.location, TitleLocation::Both);
        assert!(!free.earned);
        assert_eq!((free.requirement.as_ref(), free.metric), (None, Some(15)));
        // As the service holds them: not a favourite, new.
        let document = binfab::parse_sections(&body);
        let items = document
            .root()
            .unwrap()
            .get(0)
            .unwrap()
            .as_object()
            .unwrap();
        for (title, item) in book.iter().zip(items.items(0).unwrap()) {
            let mut original = Vec::new();
            encode_value(item, &mut original);
            assert_eq!(title.element(false, true), original);
        }
        // A favourite seen: fields 5 and 6 change, nothing else.
        let element = metric.element(true, false);
        let reread = binfab::parse_sections(&element);
        assert!(reread.is_complete());
        let fields: Vec<_> = reread.sections.iter().flat_map(|s| &s.fields).collect();
        let flag = |n| {
            fields
                .iter()
                .find(|f| f.number == n)
                .unwrap()
                .value
                .as_zigzag()
        };
        assert_eq!((flag(5), flag(6)), (Some(1), Some(0)));
        assert!(TitleLocation::Both.fits(TitleLocation::Prefix));
        assert!(!TitleLocation::Suffix.fits(TitleLocation::Prefix));
    }
}
