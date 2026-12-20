//! Component deltas built field by field and checked against the [`Schema`], and the run of
//! components an update carries.

use libretrv_content::binfab::{self, DeltaEntry, Field, Object, Value};
use libretrv_content::varint::zigzag;

use crate::body::{
    Body, BuildError, Payloads, Val, check, check_elements, check_value, element_tag, sent, tree,
    write_components,
};
use crate::schema::{ComponentDef, Expect, FieldDef, FieldType, Schema};
use crate::wires;

/// The never-sent fields (flag 0x1) [`Delta::set_observed`] takes, by wire, section and number:
/// the ones the official server sends and trvd sends after it.
const OBSERVED: [(u64, usize, u64); 11] = [
    // The locomotion state: raw 4 at each start of a mob and 16 at each stop (2,531 and
    // 2,642 times).
    (wires::LOCOMOTION, 0, 0),
    // The key of the state a mob's behaviour is in, in every state change and in the activation
    // after its birth.
    (wires::BEHAVIOUR, 0, 0),
    // The same for `minionMelee`'s states, a phoenix's (109 updates in capture N).
    (wires::MINION_BEHAVIOUR, 0, 0),
    // The same for a cave critter's `skittish` or `wanderer` states: state 1 in the first update
    // after its birth.
    (wires::WANDER_BEHAVIOUR, 0, 0),
    // The same for a cave companion's follower: 1 in its first update and 5 the next frame.
    (wires::FOLLOW_BEHAVIOUR, 0, 0),
    // A player's movement keys, in the official updates of other players' input with their
    // locomotion state (4,905 times over 50 players in the hub capture).
    (wires::INPUT, 0, 0),
    // The world time at which a projectile spawned, present in every mob bullet spawn: the
    // world clock in seconds. Two shots 2.01 s apart differ by 2.011 (31 times in S1).
    (wires::PROJECTILE, 0, 1),
    // The same field of a returning projectile, at its spawn.
    (wires::RETURNER, 0, 1),
    // A fisher's state 0x202 as other players receive it: 1, 2, 3 and 0 on every cast (9 casts
    // seen by an observer, s1).
    (0x202, 0, 0),
    // An entity's 0x00 f1, FLT_MAX, in the delves' awake re-sends of devices and mobs
    // (kinds 39 and 44).
    (wires::ENTITY, 0, 1),
    // The animation player's f2 (flags 0x3), set to 4 when a delve checkpoint or monolith is
    // re-sent on waking (delve captures).
    (0x52, 0, 2),
];

/// A component delta under construction. It is a component body in the form carried by
/// `WORLD_ENTITY_UPDATE` field 1 and by a form-A spawn's override list, which the client applies
/// on top of the component it already holds.
#[derive(Debug, Clone)]
pub struct Delta {
    wire: u64,
    sections: Vec<Vec<(u64, Edit)>>,
}

/// How a delta changes one field.
#[derive(Debug, Clone)]
enum Edit {
    /// The value whole, as a full body writes it.
    Whole(Val),
    /// Elements of a vector by index, read into the elements the client holds, and the vector's
    /// count after the change.
    Elements { count: u64, items: Vec<(u64, Val)> },
    /// Entries of an int-keyed map by key, and the map's count after the change where
    /// [`Delta::map_count`] gives it.
    Entries {
        count: Option<u64>,
        items: Vec<(u64, Entry)>,
    },
    /// Entries of a string-keyed map by name, and the map's count after the change where
    /// [`Delta::map_count`] gives it.
    Named {
        count: Option<u64>,
        items: Vec<(String, Entry)>,
    },
}

/// What a map delta does to one entry: the ops.
#[derive(Debug, Clone)]
enum Entry {
    /// Op 1: a fresh entry at the client's defaults, then the value read into it.
    Insert(Val),
    /// Op 2: the value read into the entry the client holds, which is created if missing.
    Patch(Val),
    /// Op 3: the entry removed.
    Remove,
}

impl Entry {
    fn value(&self) -> Option<&Val> {
        match self {
            Self::Insert(value) | Self::Patch(value) => Some(value),
            Self::Remove => None,
        }
    }
}

impl Delta {
    /// An empty delta of component `wire`: every field as the client holds it.
    pub fn new(wire: u64) -> Result<Self, BuildError> {
        let def = Schema::get()
            .component(wire)
            .ok_or(BuildError::UnknownComponent(wire))?;
        Ok(Self {
            wire,
            sections: vec![Vec::new(); def.sections.len()],
        })
    }

    /// The component's wire id.
    pub fn wire(&self) -> u64 {
        self.wire
    }

    /// Whether the delta changes nothing: no field of it is set.
    pub fn is_empty(&self) -> bool {
        self.sections.iter().all(Vec::is_empty)
    }

    /// Sets field `num` whole, in the one section that has it, as [`Body::set`] does; a vector or
    /// map set whole replaces the client's. It replaces any earlier change of the field.
    pub fn set(&mut self, num: u64, value: Val) -> Result<&mut Self, BuildError> {
        let (section, field) = self.section_of(num, |_| true, "a value")?;
        check(field, &value, &self.at())?;
        self.put(section, num, Edit::Whole(value));
        Ok(self)
    }

    /// Sets field `num` of section `section` whole, for a field more than one section numbers
    /// alike; else as [`Delta::set`].
    pub fn set_in(
        &mut self,
        section: usize,
        num: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let at = self.at();
        let field = self
            .def()
            .field(section, num)
            .ok_or_else(|| BuildError::NoSuchField {
                at: at.clone(),
                section,
                num,
            })?;
        check(field, &value, &at)?;
        self.put(section, num, Edit::Whole(value));
        Ok(self)
    }

    /// Sets element `index` of the vector `num`, whose count after the change is `count` (the
    /// client resizes the vector to it): the value is read into the element the client
    /// holds, so an object may be partial.
    pub fn set_index(
        &mut self,
        num: u64,
        count: u64,
        index: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let (section, field) = self.section_of(num, is_vector, "a vector element")?;
        self.set_element(section, field, num, count, index, value)
    }

    /// [`Delta::set_index`] of the vector `num` of section `section`, for a component whose
    /// sections both hold a field of that number (the Deleted list 0x2AA's slots and its
    /// timepoints, both field 0).
    pub fn set_index_in(
        &mut self,
        section: usize,
        num: u64,
        count: u64,
        index: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let at = self.at();
        let field = self
            .def()
            .field(section, num)
            .ok_or(BuildError::NoSuchField {
                at: at.clone(),
                section,
                num,
            })?;
        if !is_vector(field.kind) {
            return Err(BuildError::WrongType {
                at,
                num,
                expected: field.kind,
                got: "a vector element",
            });
        }
        self.set_element(section, field, num, count, index, value)
    }

    fn set_element(
        &mut self,
        section: usize,
        field: &'static FieldDef,
        num: u64,
        count: u64,
        index: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let at = self.at();
        sent(field, &at)?;
        let bad = |why| BuildError::BadDelta {
            at: at.clone(),
            num,
            why,
        };
        if index >= count {
            return Err(bad("the index is not below the count"));
        }
        let mut items = match self.slot(section, num) {
            None => Vec::new(),
            Some(Edit::Elements {
                count: before,
                items,
            }) if *before == count => items.clone(),
            Some(Edit::Elements { .. }) => {
                return Err(bad("the count is not the one given before"));
            }
            Some(_) => return Err(bad("the field holds another form of change")),
        };
        match items.iter_mut().find(|(i, _)| *i == index) {
            Some(item) => item.1 = value,
            None => items.push((index, value)),
        }
        check_elements(field, items.iter().map(|(_, value)| value), &at)?;
        self.put(section, num, Edit::Elements { count, items });
        Ok(self)
    }

    /// Inserts entry `key` of the map `num` (op 1): a fresh entry at the client's defaults, then
    /// the value read into it. The field is the one int-keyed map `num` of the component's
    /// sections; a later change of the same key replaces this one.
    pub fn insert_entry(
        &mut self,
        num: u64,
        key: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        self.entry(num, key, Entry::Insert(value))
    }

    /// Patches entry `key` of the map `num` (op 2): the value is read into the entry the client
    /// holds, which it creates if missing, so an object may be partial. The field is found as
    /// [`Delta::insert_entry`] finds it.
    pub fn patch_entry(&mut self, num: u64, key: u64, value: Val) -> Result<&mut Self, BuildError> {
        self.entry(num, key, Entry::Patch(value))
    }

    /// Removes entry `key` of the map `num` (op 3). The field is found as [`Delta::insert_entry`]
    /// finds it.
    pub fn remove_entry(&mut self, num: u64, key: u64) -> Result<&mut Self, BuildError> {
        self.entry(num, key, Entry::Remove)
    }

    /// Inserts entry `name` of the string-keyed map `num` (op 1): a fresh entry at the client's
    /// defaults, then the value read into it. The field is the one `stringmap` `num` of the
    /// component's sections; a later change of the same name replaces this one.
    pub fn insert_named_entry(
        &mut self,
        num: u64,
        name: &str,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        self.named(num, name, Entry::Insert(value))
    }

    /// Patches entry `name` of the string-keyed map `num` (op 2): the value is read into the entry
    /// the client holds, which it creates if missing, so an object may be partial. The field is
    /// found as [`Delta::insert_named_entry`] finds it.
    pub fn patch_named_entry(
        &mut self,
        num: u64,
        name: &str,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        self.named(num, name, Entry::Patch(value))
    }

    /// Removes entry `name` of the string-keyed map `num` (op 3). The field is found as
    /// [`Delta::insert_named_entry`] finds it.
    pub fn remove_named_entry(&mut self, num: u64, name: &str) -> Result<&mut Self, BuildError> {
        self.named(num, name, Entry::Remove)
    }

    /// The count the element tag of the map `num` carries: the map's size after the change, as the
    /// official server wrote it ([`Delta`]); without it, the number of entries the delta inserts or
    /// patches. The field is the one map `num` of the component's sections.
    pub fn map_count(&mut self, num: u64, count: u64) -> Result<&mut Self, BuildError> {
        let (section, field) = self.section_of(num, is_map, "a map count")?;
        let at = self.at();
        sent(field, &at)?;
        let named = field.kind == FieldType::Stringmap;
        match self.slot(section, num) {
            Some(Edit::Entries { count: slot, .. } | Edit::Named { count: slot, .. }) => {
                *slot = Some(count);
            }
            Some(_) => {
                return Err(BuildError::BadDelta {
                    at,
                    num,
                    why: "the field holds another form of change",
                });
            }
            None if named => self.put(
                section,
                num,
                Edit::Named {
                    count: Some(count),
                    items: Vec::new(),
                },
            ),
            None => self.put(
                section,
                num,
                Edit::Entries {
                    count: Some(count),
                    items: Vec::new(),
                },
            ),
        }
        Ok(self)
    }

    /// Sets field `num` of section `section` whole, a never-sent field (flag 0x1) the official
    /// server was seen sending: section 0's field 0 of 0x58, 0x76, 0x24 and 0x202, and field 1 of
    /// 0xAE and 0x22A. Whether the client's reader takes them is unknown.
    pub fn set_observed(
        &mut self,
        section: usize,
        num: u64,
        value: Val,
    ) -> Result<&mut Self, BuildError> {
        let at = self.at();
        let field = self
            .def()
            .field(section, num)
            .ok_or_else(|| BuildError::NoSuchField {
                at: at.clone(),
                section,
                num,
            })?;
        let refused = |why| BuildError::NotObserved {
            at: at.clone(),
            section,
            num,
            why,
        };
        if !field.never_sent() {
            return Err(refused("is sent: set it with `set`"));
        }
        if !OBSERVED.contains(&(self.wire, section, num)) {
            return Err(refused(
                "is never sent, and the official server was not seen sending it",
            ));
        }
        check_value(field, &value, &at)?;
        self.put(section, num, Edit::Whole(value));
        Ok(self)
    }

    /// Encodes the delta: each section's changed fields in ascending field number, a vector's
    /// elements in ascending index and a map's entries in ascending key, with every section of
    /// the component closed by END, as [`Body::encode`] writes a body ([`Delta`]).
    pub fn encode(&self) -> Vec<u8> {
        let def = self.def();
        let payloads = Payloads::of(
            self.sections
                .iter()
                .flatten()
                .flat_map(|(_, edit)| edit.values()),
        );
        let sections: Vec<Object<'_>> = self
            .sections
            .iter()
            .enumerate()
            .map(|(i, fields)| {
                let defs = def.sections.get(i).map_or(&[][..], Vec::as_slice);
                let mut fields: Vec<&(u64, Edit)> = fields.iter().collect();
                fields.sort_by_key(|(num, _)| *num);
                Object {
                    fields: fields
                        .into_iter()
                        .map(|(num, edit)| {
                            let expect = defs
                                .iter()
                                .find(|f| f.num == *num)
                                .map_or_else(Expect::default, Expect::field);
                            Field {
                                number: *num,
                                value: edit.as_tree(expect, &payloads),
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        binfab::encode_sections(&sections)
    }

    fn entry(&mut self, num: u64, key: u64, entry: Entry) -> Result<&mut Self, BuildError> {
        let (section, field) = self.section_of(num, is_int_map, "a map entry")?;
        let at = self.at();
        sent(field, &at)?;
        let (count, mut items) = match self.slot(section, num) {
            None => (None, Vec::new()),
            Some(Edit::Entries { count, items }) => (*count, items.clone()),
            Some(_) => {
                return Err(BuildError::BadDelta {
                    at,
                    num,
                    why: "the field holds another form of change",
                });
            }
        };
        match items.iter_mut().find(|(k, _)| *k == key) {
            Some(item) => item.1 = entry,
            None => items.push((key, entry)),
        }
        check_elements(field, items.iter().filter_map(|(_, e)| e.value()), &at)?;
        self.put(section, num, Edit::Entries { count, items });
        Ok(self)
    }

    fn named(&mut self, num: u64, name: &str, entry: Entry) -> Result<&mut Self, BuildError> {
        let (section, field) = self.section_of(num, is_string_map, "a named map entry")?;
        let at = self.at();
        sent(field, &at)?;
        let (count, mut items) = match self.slot(section, num) {
            None => (None, Vec::new()),
            Some(Edit::Named { count, items }) => (*count, items.clone()),
            Some(_) => {
                return Err(BuildError::BadDelta {
                    at,
                    num,
                    why: "the field holds another form of change",
                });
            }
        };
        match items.iter_mut().find(|(k, _)| k == name) {
            Some(item) => item.1 = entry,
            None => items.push((name.to_owned(), entry)),
        }
        check_elements(field, items.iter().filter_map(|(_, e)| e.value()), &at)?;
        self.put(section, num, Edit::Named { count, items });
        Ok(self)
    }

    /// The one section whose field `num` has a type `fits` accepts, with the field; `got` names
    /// the change in a [`BuildError::WrongType`].
    fn section_of(
        &self,
        num: u64,
        fits: fn(FieldType) -> bool,
        got: &'static str,
    ) -> Result<(usize, &'static FieldDef), BuildError> {
        let at = self.at();
        let holders: Vec<(usize, &'static FieldDef)> = self
            .def()
            .sections
            .iter()
            .enumerate()
            .filter_map(|(i, fields)| Some((i, fields.iter().find(|f| f.num == num)?)))
            .collect();
        let mut fitting = holders.iter().filter(|(_, field)| fits(field.kind));
        match (fitting.next(), fitting.next()) {
            (Some(&one), None) => Ok(one),
            (Some(_), Some(_)) => Err(BuildError::Ambiguous { at, num }),
            (None, _) => Err(match holders.first() {
                Some((_, field)) => BuildError::WrongType {
                    at,
                    num,
                    expected: field.kind,
                    got,
                },
                None => BuildError::NoSuchField {
                    at,
                    section: 0,
                    num,
                },
            }),
        }
    }

    fn slot(&mut self, section: usize, num: u64) -> Option<&mut Edit> {
        self.sections[section]
            .iter_mut()
            .find(|(n, _)| *n == num)
            .map(|(_, edit)| edit)
    }

    fn put(&mut self, section: usize, num: u64, edit: Edit) {
        match self.slot(section, num) {
            Some(slot) => *slot = edit,
            None => self.sections[section].push((num, edit)),
        }
    }

    fn at(&self) -> String {
        format!("{:#x}", self.wire)
    }

    fn def(&self) -> &'static ComponentDef {
        Schema::get()
            .component(self.wire)
            .expect("a delta's component is in the schema")
    }
}

impl Edit {
    fn values(&self) -> Vec<&Val> {
        match self {
            Self::Whole(value) => vec![value],
            Self::Elements { items, .. } => items.iter().map(|(_, value)| value).collect(),
            Self::Entries { items, .. } => items.iter().filter_map(|(_, e)| e.value()).collect(),
            Self::Named { items, .. } => items.iter().filter_map(|(_, e)| e.value()).collect(),
        }
    }

    /// The change as the binfab tree: a whole value as [`Body`] writes it, a container in delta
    /// form.
    fn as_tree<'a>(&'a self, expect: Expect<'_>, payloads: &'a Payloads<'_>) -> Value<'a> {
        let element = Expect::element(expect.element);
        match self {
            Self::Whole(value) => tree(value, expect, payloads),
            Self::Elements { count, items } => {
                let mut items: Vec<&(u64, Val)> = items.iter().collect();
                items.sort_by_key(|(index, _)| *index);
                Value::VectorDelta {
                    count: *count,
                    reset: None,
                    element: element_tag(items.first().map(|(_, value)| value), expect, payloads),
                    entries: items
                        .into_iter()
                        .map(|(index, value)| (*index, tree(value, element, payloads)))
                        .collect(),
                }
            }
            Self::Entries { count, items } => {
                let mut items: Vec<&(u64, Entry)> = items.iter().collect();
                items.sort_by_key(|(key, _)| *key);
                let named = items.iter().filter(|(_, e)| e.value().is_some()).count();
                let count = count.unwrap_or(named as u64);
                let tag = element_tag(items.iter().find_map(|(_, e)| e.value()), expect, payloads);
                let change = |entry| entry_tree(entry, element, payloads);
                if expect.kind == Some(FieldType::Bigmap) {
                    // The op-byte form, its key the zigzag of the 64-bit key.
                    Value::IntMapDelta {
                        count,
                        element: tag,
                        entries: items
                            .into_iter()
                            .map(|(key, entry)| (zigzag(*key as i64), change(entry)))
                            .collect(),
                    }
                } else {
                    Value::MapDelta {
                        count,
                        element: tag,
                        entries: items
                            .into_iter()
                            .map(|(key, entry)| (*key, change(entry)))
                            .collect(),
                    }
                }
            }
            Self::Named { count, items } => {
                let mut items: Vec<&(String, Entry)> = items.iter().collect();
                items.sort_by(|(a, _), (b, _)| a.cmp(b));
                let named = items.iter().filter(|(_, e)| e.value().is_some()).count();
                Value::StringMapDelta {
                    count: count.unwrap_or(named as u64),
                    element: element_tag(
                        items.iter().find_map(|(_, e)| e.value()),
                        expect,
                        payloads,
                    ),
                    entries: items
                        .into_iter()
                        .map(|(name, entry)| {
                            (name.as_bytes(), entry_tree(entry, element, payloads))
                        })
                        .collect(),
                }
            }
        }
    }
}

/// A map entry's change as the binfab tree, its value read as `element`.
fn entry_tree<'a>(
    entry: &'a Entry,
    element: Expect<'_>,
    payloads: &'a Payloads<'_>,
) -> DeltaEntry<'a> {
    match entry {
        Entry::Insert(value) => DeltaEntry::Replace(tree(value, element, payloads)),
        Entry::Patch(value) => DeltaEntry::Update(tree(value, element, payloads)),
        Entry::Remove => DeltaEntry::Remove,
    }
}

fn is_vector(kind: FieldType) -> bool {
    matches!(
        kind,
        FieldType::Array | FieldType::Objectarray | FieldType::Formatstring
    )
}

fn is_int_map(kind: FieldType) -> bool {
    matches!(kind, FieldType::Map | FieldType::Bigmap)
}

fn is_string_map(kind: FieldType) -> bool {
    kind == FieldType::Stringmap
}

fn is_map(kind: FieldType) -> bool {
    is_int_map(kind) || is_string_map(kind)
}

/// A run of components as `WORLD_ENTITY_UPDATE` field 1 and a form-A spawn's field 1 carry it,
/// `{[uleb wire][uleb length][body]}*`, the client reading each body over the component it holds
/// (`FUN_1408c5f30`): the framing
/// of [`crate::EntityBuilder`]'s components, without the entity's header.
#[derive(Debug, Clone, Default)]
pub struct UpdateBuilder {
    components: Vec<(u64, Vec<u8>)>,
}

impl UpdateBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a body built whole: the fields it sets replace the client's, every other field
    /// keeps its value.
    pub fn push(&mut self, body: &Body) -> &mut Self {
        self.components.push((body.wire(), body.encode()));
        self
    }

    pub fn push_delta(&mut self, delta: &Delta) -> &mut Self {
        self.components.push((delta.wire(), delta.encode()));
        self
    }

    /// Appends a component whose body was encoded elsewhere.
    pub fn push_raw(&mut self, wire: u64, body: Vec<u8>) -> &mut Self {
        self.components.push((wire, body));
        self
    }

    /// The component wire ids, in order.
    pub fn wires(&self) -> impl Iterator<Item = u64> + '_ {
        self.components.iter().map(|(wire, _)| *wire)
    }

    /// The framed run.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_components(&self.components, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, ComponentView, EntityBuilder, NamedPatch, Note, Obj, Patch, UpdateView};
    use libretrv_content::varint;

    // Delta forms the official server was seen to send, as view.rs's tests read them,
    // not captures.

    /// 0x84 f2, a vector of 53 varints, element 0 set to 9: the hide mask of a conveyance in
    /// build mode.
    const HIDE_MASK: [u8; 8] = [0xbe, 0x02, 0xd0, 0x06, 0x04, 0x12, 0x08, 0x1e];
    /// 0x0E f1, modifier 0 added: the `npcmovement` slow ( * 0.3 on stat 8).
    const SLOW_ON: [u8; 41] = [
        0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38,
        0x0b, b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
    ];
    /// Modifier 0 removed.
    const SLOW_OFF: [u8; 6] = [0xce, 0x01, 0x2e, 0x06, 0x08, 0x1e];
    /// 0x76 with the state's key in section 0 and the patch of the states' entries in section 1:
    /// idle (key 1), chasing (2, entry 2 touched), returning (6, entries 2 and 6), dead (4).
    const AI_IDLE: [u8; 4] = [0x00, 0x02, 0x1e, 0x1e];
    const AI_CHASE: [u8; 13] = [
        0x00, 0x04, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
    ];
    const AI_RETURN: [u8; 18] = [
        0x00, 0x0c, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x64, 0xae, 0x01, 0x1e,
        0x1e, 0x08, 0x1e,
    ];
    const AI_DEAD: [u8; 13] = [
        0x00, 0x08, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
    ];
    /// 0x58, section 0 f0: a mob that moves (raw 4) and one that stands (raw 16).
    const MOVING: [u8; 4] = [0x00, 0x04, 0x1e, 0x1e];
    const STANDING: [u8; 4] = [0x00, 0x10, 0x1e, 0x1e];
    /// 0x14 of a bought class as trvd's `owned_class_component` writes it: f2 = 3 and f4, 18
    /// entries, entry 3 set to 1.
    const OWNED: [u8; 10] = [0x20, 0x06, 0xbe, 0x04, 0xa0, 0x02, 0x34, 0x02, 0x08, 0x1e];

    /// The slow of [`SLOW_ON`] as a `ModData`.
    fn slow() -> Obj {
        Obj::new()
            .with(0, Val::Int(8))
            .with(1, Val::Int(4))
            .with(2, Val::F32(0.3))
            .with(3, Val::Str("npcmovement".into()))
            .with(4, Val::I64(-1))
            .with(5, Val::Int(51))
    }

    /// A state as the AI patches touch it: an empty f1.
    fn touched() -> Val {
        Val::Obj(Obj::new().with(1, Val::Obj(Obj::new())))
    }

    fn read(wire: u64, body: &[u8]) -> ComponentView<'_> {
        ComponentView::parse_delta(wire, body).unwrap()
    }

    #[test]
    fn deltas_write_the_observed_forms() {
        // The hide mask: element 0 of 53.
        let mut mask = Delta::new(wires::EQUIPMENT).unwrap();
        mask.set_index(2, 53, 0, Val::Int(9)).unwrap();
        let bytes = mask.encode();
        assert_eq!(bytes, HIDE_MASK);
        let view = read(wires::EQUIPMENT, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(
            view.patch(0, 2),
            Some(Patch {
                count: 53,
                entries: vec![(0, Change::Update(Val::Int(9)))],
                removed: Vec::new(),
            })
        );

        // The slow added as a fresh ModData, then removed: the counts after the change, 1 and 0,
        // without `map_count`.
        let mut on = Delta::new(wires::STATS).unwrap();
        on.insert_entry(1, 0, Val::Obj(slow())).unwrap();
        let bytes = on.encode();
        assert_eq!(bytes, SLOW_ON);
        let view = read(wires::STATS, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(
            view.patch(0, 1),
            Some(Patch {
                count: 1,
                entries: vec![(0, Change::Replace(Val::Obj(slow())))],
                removed: Vec::new(),
            })
        );
        let mut off = Delta::new(wires::STATS).unwrap();
        off.remove_entry(1, 0).unwrap();
        let bytes = off.encode();
        assert_eq!(bytes, SLOW_OFF);
        let view = read(wires::STATS, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(
            view.patch(0, 1),
            Some(Patch {
                count: 0,
                entries: Vec::new(),
                removed: vec![0],
            })
        );

        // The locomotion state, which the client never writes: the reader reports it.
        for (state, form) in [(2, MOVING), (8, STANDING)] {
            let mut motion = Delta::new(wires::LOCOMOTION).unwrap();
            motion.set_observed(0, 0, Val::Int(state)).unwrap();
            let bytes = motion.encode();
            assert_eq!(bytes, form);
            let view = read(wires::LOCOMOTION, &bytes);
            assert_eq!(view.notes(), [Note::NeverSent { section: 0, num: 0 }]);
            assert_eq!(view.get(0, 0), Some(Val::Int(state)));
        }

        // The AI states: the key in section 0, and the states map, section 1's f0 (the one map
        // f0 beside section 0's int), patched with the map's size, 4. Patched in any order, the
        // entries go out by key.
        for (key, patched, form) in [
            (1, &[][..], &AI_IDLE[..]),
            (2, &[2], &AI_CHASE),
            (6, &[6, 2], &AI_RETURN),
            (4, &[2], &AI_DEAD),
        ] {
            let mut behaviour = Delta::new(wires::BEHAVIOUR).unwrap();
            behaviour.set_observed(0, 0, Val::Int(key)).unwrap();
            for &state in patched {
                behaviour.patch_entry(0, state, touched()).unwrap();
            }
            if !patched.is_empty() {
                behaviour.map_count(0, 4).unwrap();
            }
            let bytes = behaviour.encode();
            assert_eq!(bytes, form, "state {key}");
            let view = read(wires::BEHAVIOUR, &bytes);
            assert_eq!(view.notes(), [Note::NeverSent { section: 0, num: 0 }]);
            assert_eq!(view.get(0, 0), Some(Val::Int(key)));
            let mut keys = patched.to_vec();
            keys.sort_unstable();
            let expected = (!keys.is_empty()).then(|| Patch {
                count: 4,
                entries: keys
                    .iter()
                    .map(|k| (*k, Change::Update(touched())))
                    .collect(),
                removed: Vec::new(),
            });
            assert_eq!(view.patch(1, 0), expected, "state {key}");
        }

        // A bought class: f2 whole and element 3 of f4's 18, fields in ascending number whatever
        // the order they were set in.
        let mut owned = Delta::new(wires::CLASS).unwrap();
        owned
            .set_index(4, 18, 3, Val::Int(1))
            .unwrap()
            .set(2, Val::Int(3))
            .unwrap();
        let bytes = owned.encode();
        assert_eq!(bytes, OWNED);
        let view = read(wires::CLASS, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(view.field(2), Some(Val::Int(3)));
        assert_eq!(
            view.patch(0, 4),
            Some(Patch {
                count: 18,
                entries: vec![(3, Change::Update(Val::Int(1)))],
                removed: Vec::new(),
            })
        );
    }

    #[test]
    fn birth_deltas_round_trip() {
        // The deltas of a form-A spawn (with made-up values):
        // base stats 0 to 2 of 47 over the prefab's, set in any order.
        let mut stats = Delta::new(wires::STATS).unwrap();
        for (index, value) in [(2, 500.0f32), (0, 6.0), (1, 6.0)] {
            stats.set_index(0, 47, index, Val::F32(value)).unwrap();
        }
        let mut expected = vec![0x3e, 0xf4, 0x05];
        for (index, value) in [(0u8, 6.0f32), (1, 6.0), (2, 500.0)] {
            expected.push((index << 4) | 4);
            expected.extend(value.to_le_bytes());
        }
        expected.extend([0x08, 0x1e]);
        let bytes = stats.encode();
        assert_eq!(bytes, expected);
        assert_eq!(
            read(wires::STATS, &bytes)
                .patch(0, 0)
                .map(|p| (p.count, p.entries.len())),
            Some((47, 3))
        );

        // Ability slot 0 of 16, an entity the client builds from its prefab with an override.
        let slot = Obj::new()
            .with(
                0,
                Val::prefab_with(
                    "abilities/npc/made_up_bite",
                    7,
                    vec![(0x62, vec![0xe0, 0x02, 0x02, 0x1e])],
                ),
            )
            .with(1, Val::Int(1));
        let mut slots = Delta::new(wires::ABILITY_SLOTS).unwrap();
        slots.set_index(0, 16, 0, Val::Obj(slot.clone())).unwrap();
        let mut payload = vec![0x00, 26];
        payload.extend_from_slice(b"abilities/npc/made_up_bite");
        payload.extend([0x0e, 0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
        let mut expected = vec![0x3e, 0xae, 0x10, 0x04, 0x5e];
        varint::write_uleb(payload.len() as u64, &mut expected);
        expected.extend(&payload);
        expected.extend([0x10, 0x02, 0x1e, 0x08, 0x1e]);
        let bytes = slots.encode();
        assert_eq!(bytes, expected);
        let view = read(wires::ABILITY_SLOTS, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(
            view.patch(0, 0),
            Some(Patch {
                count: 16,
                entries: vec![(0, Change::Update(Val::Obj(slot)))],
                removed: Vec::new(),
            })
        );

        // The mob's four states inserted: the count, 4, without `map_count`.
        let state = |name: &str| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::Str(name.into()))
                    .with(1, Val::Obj(Obj::new())),
            )
        };
        let mut states = Delta::new(wires::BEHAVIOUR).unwrap();
        for (key, name) in [
            (6, "return"),
            (1, "idlewander"),
            (3, "heal"),
            (2, "meleeattack"),
        ] {
            states.insert_entry(0, key, state(name)).unwrap();
        }
        let mut expected = vec![0x1e, 0x4e, 0xae, 0x04];
        for (key, name) in [
            (1u8, "idlewander"),
            (2, "meleeattack"),
            (3, "heal"),
            (6, "return"),
        ] {
            expected.extend([(key << 4) | 2, 0x08, name.len() as u8]);
            expected.extend(name.as_bytes());
            expected.extend([0xae, 0x01, 0x1e, 0x1e]);
        }
        expected.extend([0x08, 0x1e]);
        let bytes = states.encode();
        assert_eq!(bytes, expected);
        let view = read(wires::BEHAVIOUR, &bytes);
        assert_eq!(view.notes(), []);
        let patch = view.patch(1, 0).unwrap();
        assert_eq!(patch.count, 4);
        assert_eq!(
            patch.entries,
            [
                (1, "idlewander"),
                (2, "meleeattack"),
                (3, "heal"),
                (6, "return")
            ]
            .map(|(key, name)| (key, Change::Replace(state(name))))
        );
    }

    #[test]
    fn slot_changes_entity_in_place() {
        // Bar slot 3 of 60: the item keeps its entity and id; its 0x68 field 1 goes false.
        let changes = vec![(0x68, vec![0x10, 0x00, 0x1e])];
        let slot = Obj::new().with(
            0,
            Val::Patch {
                changes: changes.clone(),
            },
        );
        let mut bar = Delta::new(0x194).unwrap();
        bar.set_index(0, 60, 3, Val::Obj(slot.clone())).unwrap();
        let bytes = bar.encode();
        // The element's pointer: `01 00`, then the change framed as an update's component.
        let payload = [0x01, 0x00, 0x68, 0x03, 0x10, 0x00, 0x1e];
        assert!(
            bytes.windows(payload.len()).any(|w| w == payload),
            "{bytes:02x?}"
        );
        let view = read(0x194, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(
            view.patch(0, 0),
            Some(Patch {
                count: 60,
                entries: vec![(3, Change::Update(Val::Obj(slot)))],
                removed: Vec::new(),
            })
        );
    }

    #[test]
    fn numbered_section_vector_elements() {
        // The Deleted list holds a field 0 in each of its two sections: its slots and their
        // timepoints. `set_index` cannot tell them apart; `set_index_in` names the section.
        let mut deleted = Delta::new(0x2aa).unwrap();
        let slot = Obj::new().with(0, Val::Null).with(1, Val::Int(0));
        assert!(matches!(
            deleted.set_index(0, 100, 4, Val::Obj(slot.clone())),
            Err(BuildError::Ambiguous { num: 0, .. })
        ));
        deleted.set_index_in(0, 0, 100, 4, Val::Obj(slot)).unwrap();
        let when = Obj::new().with(0, Val::I64(1_000));
        deleted.set_index_in(1, 0, 100, 4, Val::Obj(when)).unwrap();
        assert!(matches!(
            deleted.set_index_in(1, 7, 100, 4, Val::Int(0)),
            Err(BuildError::NoSuchField { num: 7, .. })
        ));
        assert!(matches!(
            deleted.set_index_in(0, 1, 100, 4, Val::Bool(true)),
            Err(BuildError::WrongType { num: 1, .. })
        ));
        let bytes = deleted.encode();
        let doc = binfab::parse_sections_delta(&bytes);
        assert!(doc.is_complete());
        assert_eq!(doc.sections.len(), 2);
        for section in &doc.sections {
            assert!(matches!(
                section.get(0),
                Some(Value::VectorDelta { count: 100, entries, .. }) if entries.len() == 1 && entries[0].0 == 4
            ));
        }
    }

    #[test]
    fn map_patch_changes_named_elements() {
        // The gem inventory 0x2D8: a class's entry patched in place, slot 5 of its twelve.
        let mut gems = Delta::new(0x2d8).unwrap();
        let slot = Obj::new().with(0, Val::Null).with(1, Val::Int(0));
        let entry = Obj::new().with(
            0,
            Val::Elements {
                count: 12,
                items: vec![(5, Val::Obj(slot.clone()))],
            },
        );
        gems.patch_entry(0, 3, Val::Obj(entry)).unwrap();
        let bytes = gems.encode();
        let doc = binfab::parse_sections_delta(&bytes);
        assert!(doc.is_complete());
        let Some(Value::MapDelta { entries, .. }) = doc.sections[0].get(0) else {
            panic!("not a map delta: {:?}", doc.sections[0].get(0));
        };
        assert_eq!(entries.len(), 1);
        let (key, change) = &entries[0];
        assert_eq!(*key, 3);
        let Some(Value::Object(object)) = change.value() else {
            panic!("not an object: {change:?}");
        };
        assert!(
            matches!(
                object.get(0),
                Some(Value::VectorDelta { count: 12, entries, .. }) if entries.len() == 1 && entries[0].0 == 5
            ),
            "{:?}",
            object.get(0)
        );
    }

    #[test]
    fn deltas_are_checked_against_the_schema() {
        assert!(matches!(
            Delta::new(0x3),
            Err(BuildError::UnknownComponent(0x3))
        ));
        // A field the component does not have, or not of the kind the change takes.
        let mut equipment = Delta::new(wires::EQUIPMENT).unwrap();
        assert!(matches!(
            equipment.set_index(9, 53, 0, Val::Int(1)),
            Err(BuildError::NoSuchField { num: 9, .. })
        ));
        let mut stats = Delta::new(wires::STATS).unwrap();
        assert!(matches!(
            stats.set_index(1, 1, 0, Val::Int(1)),
            Err(BuildError::WrongType {
                num: 1,
                expected: FieldType::Map,
                ..
            })
        ));
        assert!(matches!(
            stats.insert_entry(0, 0, Val::F32(1.0)),
            Err(BuildError::WrongType {
                num: 0,
                expected: FieldType::Array,
                ..
            })
        ));
        assert!(matches!(
            stats.map_count(5, 1),
            Err(BuildError::WrongType {
                num: 5,
                expected: FieldType::Enum,
                ..
            })
        ));
        // Fields that never travel.
        let mut health = Delta::new(wires::HEALTH).unwrap();
        assert!(matches!(
            health.set(7, Val::Map(Vec::new())),
            Err(BuildError::NeverSent { num: 7, .. })
        ));
        assert!(matches!(
            health.insert_entry(7, 0, Val::Obj(slow())),
            Err(BuildError::NeverSent { num: 7, .. })
        ));
        assert!(matches!(
            stats.remove_entry(6, 0),
            Err(BuildError::NeverSent { num: 6, .. })
        ));
        // A field number in two sections, for a change any field takes.
        let mut behaviour = Delta::new(wires::BEHAVIOUR).unwrap();
        assert!(matches!(
            behaviour.set(0, Val::Int(1)),
            Err(BuildError::Ambiguous { num: 0, .. })
        ));
        // Values that do not fit: another type, an element of another kind than the ones before,
        // an element the map's class does not take or that is not of its class.
        assert!(matches!(
            health.set(22, Val::F32(1.0)),
            Err(BuildError::WrongType {
                num: 22,
                expected: FieldType::Double,
                ..
            })
        ));
        stats.set_index(0, 47, 0, Val::F32(6.0)).unwrap();
        assert!(matches!(
            stats.set_index(0, 47, 1, Val::Int(6)),
            Err(BuildError::BadElements { num: 0, .. })
        ));
        assert!(matches!(
            stats.insert_entry(1, 1, Val::Obj(Obj::new().with(9, Val::Int(1)))),
            Err(BuildError::NoSuchField { num: 9, .. })
        ));
        assert!(matches!(
            stats.patch_entry(1, 1, Val::Int(1)),
            Err(BuildError::BadElements { num: 1, .. })
        ));
        // A delta's own rules: an index below the count, one count per vector, one form of
        // change per field.
        assert!(matches!(
            equipment.set_index(2, 53, 53, Val::Int(1)),
            Err(BuildError::BadDelta { num: 2, .. })
        ));
        equipment.set_index(2, 53, 0, Val::Int(9)).unwrap();
        assert!(matches!(
            equipment.set_index(2, 54, 1, Val::Int(1)),
            Err(BuildError::BadDelta { num: 2, .. })
        ));
        stats.set(1, Val::Map(Vec::new())).unwrap();
        assert!(matches!(
            stats.insert_entry(1, 0, Val::Obj(slow())),
            Err(BuildError::BadDelta { num: 1, .. })
        ));
        assert!(matches!(
            stats.map_count(1, 0),
            Err(BuildError::BadDelta { num: 1, .. })
        ));
        // A refused change leaves the delta as it was, and a whole value replaces any change.
        assert_eq!(equipment.encode(), HIDE_MASK);
        equipment.set(2, Val::List(vec![Val::Int(0); 53])).unwrap();
        let mut whole = Body::new(wires::EQUIPMENT).unwrap();
        whole.set(2, Val::List(vec![Val::Int(0); 53])).unwrap();
        assert_eq!(equipment.encode(), whole.encode());
        assert!(matches!(
            equipment.set_index(2, 53, 0, Val::Int(9)),
            Err(BuildError::BadDelta { num: 2, .. })
        ));

        // `set_observed` takes the never-sent fields the official server sends, and no other.
        for (wire, section, num) in OBSERVED {
            let field = Schema::get().component(wire).unwrap().field(section, num);
            assert!(field.is_some_and(FieldDef::never_sent), "{wire:#x}");
        }
        let mut locomotion = Delta::new(wires::LOCOMOTION).unwrap();
        assert!(matches!(
            locomotion.set_observed(1, 1, Val::Int(0)),
            Err(BuildError::NotObserved {
                section: 1,
                num: 1,
                ..
            })
        ));
        assert!(matches!(
            locomotion.set_observed(1, 0, Val::Int(0)),
            Err(BuildError::NotObserved {
                section: 1,
                num: 0,
                ..
            })
        ));
        assert!(matches!(
            health.set_observed(0, 7, Val::Map(Vec::new())),
            Err(BuildError::NotObserved {
                section: 0,
                num: 7,
                ..
            })
        ));
        assert!(matches!(
            locomotion.set_observed(0, 5, Val::Int(0)),
            Err(BuildError::NoSuchField { num: 5, .. })
        ));
        assert!(matches!(
            locomotion.set_observed(0, 0, Val::Str("x".into())),
            Err(BuildError::WrongType { num: 0, .. })
        ));
        assert!(behaviour.set_observed(0, 0, Val::Int(1)).is_ok());
        // A field the client writes goes through `set`: 0x58's section 1 f1.
        locomotion.set(1, Val::Int(0)).unwrap();
        assert_eq!(locomotion.encode(), [0x1e, 0x10, 0x00, 0x1e]);
    }

    #[test]
    fn whole_values_write_like_body() {
        // Nothing changed: an END per section, as an empty body.
        for wire in [
            wires::HEALTH,
            wires::LOCOMOTION,
            wires::BEHAVIOUR,
            wires::TRANSFORM,
        ] {
            assert_eq!(
                Delta::new(wire).unwrap().encode(),
                Body::new(wire).unwrap().encode(),
                "{wire:#x}"
            );
        }
        // Whole values: floats with a negative zero, a double, an int64, a vector and a map
        // written whole, a prefab pointer.
        let fields = [
            (wires::TRANSFORM, 0, Val::Floats(vec![63.5, 85.0, -0.0])),
            (wires::HEALTH, 22, Val::F64(1100.0)),
            (wires::AI, 8, Val::I64(-1)),
            (wires::CLASS, 0, Val::List(vec![Val::Int(1); 18])),
            (wires::STATS, 1, Val::Map(vec![(0, Val::Obj(slow()))])),
            (0x126, 0, Val::prefab("abilities/zq/made_up", 9)),
        ];
        for (wire, num, value) in fields {
            let mut delta = Delta::new(wire).unwrap();
            delta.set(num, value.clone()).unwrap();
            let mut body = Body::new(wire).unwrap();
            body.set(num, value).unwrap();
            assert_eq!(delta.encode(), body.encode(), "{wire:#x} f{num}");
        }
    }

    #[test]
    fn update_frames_like_entity() {
        let mut transform = Body::new(wires::TRANSFORM).unwrap();
        transform
            .set(0, Val::Floats(vec![66.5, 87.0, 3.5]))
            .unwrap();
        let mut mask = Delta::new(wires::EQUIPMENT).unwrap();
        mask.set_index(2, 53, 0, Val::Int(9)).unwrap();
        // A wire id and a length of two bytes each.
        let long = vec![0x1e; 200];
        let mut run = UpdateBuilder::new();
        run.push(&transform)
            .push_delta(&mask)
            .push_raw(wires::ABILITY_BAR, long.clone());
        assert_eq!(
            run.wires().collect::<Vec<_>>(),
            [wires::TRANSFORM, wires::EQUIPMENT, wires::ABILITY_BAR]
        );
        let bytes = run.bytes();
        let mut expected = vec![0x2e, 0x0f, 0x0c, 0x34];
        for value in [66.5f32, 87.0, 3.5] {
            expected.extend(value.to_le_bytes());
        }
        expected.extend([0x1e, 0x84, 0x01, 0x08]);
        expected.extend(HIDE_MASK);
        expected.extend([0x94, 0x03, 0xc8, 0x01]);
        expected.extend(&long);
        assert_eq!(bytes, expected);
        // An entity's components after its header: kind, zigzag id, length.
        let mut entity = EntityBuilder::new(0x00, 0);
        entity
            .push(&transform)
            .push_raw(wires::EQUIPMENT, mask.encode())
            .push_raw(wires::ABILITY_BAR, long);
        let blob = entity.assemble();
        assert_eq!(blob[2 + varint::uleb_len(bytes.len() as u64)..], bytes);
        // The reader takes the run back.
        let update = UpdateView::parse(&bytes).unwrap();
        assert_eq!(
            update.wires().collect::<Vec<_>>(),
            [wires::TRANSFORM, wires::EQUIPMENT, wires::ABILITY_BAR]
        );
        assert_eq!(
            update.component(wires::TRANSFORM).unwrap().get(0, 0),
            Some(Val::Floats(vec![66.5, 87.0, 3.5]))
        );
        assert_eq!(
            update
                .component(wires::EQUIPMENT)
                .unwrap()
                .patch(0, 2)
                .map(|p| p.entries),
            Some(vec![(0, Change::Update(Val::Int(9)))])
        );
        assert_eq!(UpdateBuilder::new().bytes(), []);
    }

    #[test]
    fn bigmap_op_byte_round_trip() {
        // 0x102 f1, the holder's second effect map: an effect added as a prefab reference, one
        // patched in place, one removed, two held after the change (made-up ids and paths).
        let mut effect = Body::new(0x110).unwrap();
        effect.set_in(0, 0, Val::I64(70)).unwrap();
        let added = Obj::new().with(
            0,
            Val::prefab_with(
                "abilities/zq/made_up_snare",
                300,
                vec![(0x110, effect.encode())],
            ),
        );
        let patched = Obj::new().with(
            0,
            Val::Patch {
                changes: vec![(0x110, effect.encode())],
            },
        );
        let mut delta = Delta::new(0x102).unwrap();
        delta
            .insert_entry(1, 300, Val::Obj(added.clone()))
            .unwrap()
            .patch_entry(1, 301, Val::Obj(patched.clone()))
            .unwrap()
            .remove_entry(1, 302)
            .unwrap()
            .map_count(1, 2)
            .unwrap();
        let bytes = delta.encode();
        // Field 1 on wire 55 (`ee 01`), the element tag of two objects (`ae 02`), then op 1 and the
        // zigzag key 300 (`01 d8 04`).
        assert_eq!(bytes[..7], [0xee, 0x01, 0xae, 0x02, 0x01, 0xd8, 0x04]);
        let doc = binfab::parse_sections_delta(&bytes);
        assert!(doc.is_complete(), "{:?}", doc.failure);
        let Some(Value::IntMapDelta { entries, .. }) = doc.sections[0].get(1) else {
            panic!("not the op-byte form: {:?}", doc.sections[0].get(1));
        };
        assert_eq!(
            entries.iter().map(|(_, e)| e.op()).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        // And the reader takes it back, keys and all.
        let view = read(0x102, &bytes);
        assert_eq!(view.notes(), []);
        let patch = view.patch(0, 1).unwrap();
        assert_eq!(patch.count, 2);
        assert_eq!(patch.removed, [302]);
        assert_eq!(
            patch.entries,
            [
                (300, Change::Replace(Val::Obj(added))),
                (301, Change::Update(Val::Obj(patched)))
            ]
        );
        // A map keeps the token form: 0x0E f1 as before.
        let mut on = Delta::new(wires::STATS).unwrap();
        on.insert_entry(1, 0, Val::Obj(slow())).unwrap();
        assert_eq!(on.encode(), SLOW_ON);
    }

    #[test]
    fn stringmap_name_change_round_trip() {
        // 0x112 f2, the cooldowns by item path: one started whole, one patched, one removed,
        // two held after the change (made-up paths and values).
        let entry = Obj::new()
            .with(0, Val::Str("abilities/zq/made_up_bolt".into()))
            .with(2, Val::F64(2.5))
            .with(5, Val::F64(2.25))
            .with(6, Val::Int(0))
            .with(7, Val::Int(1));
        let remaining = Obj::new().with(5, Val::F64(1.5));
        let mut delta = Delta::new(0x112).unwrap();
        delta
            .insert_named_entry(2, "abilities/zq/made_up_bolt", Val::Obj(entry.clone()))
            .unwrap()
            .patch_named_entry(2, "abilities/zq/made_up_ward", Val::Obj(remaining.clone()))
            .unwrap()
            .remove_named_entry(2, "abilities/zq/made_up_dash")
            .unwrap()
            .map_count(2, 2)
            .unwrap();
        let bytes = delta.encode();
        let doc = binfab::parse_sections_delta(&bytes);
        assert!(doc.is_complete(), "{:?}", doc.failure);
        let Some(Value::StringMapDelta { count, entries, .. }) = doc.sections[0].get(2) else {
            panic!("not a string map delta: {:?}", doc.sections[0].get(2));
        };
        assert_eq!(*count, 2);
        // In the order of their names.
        assert_eq!(
            entries.iter().map(|(_, e)| e.op()).collect::<Vec<_>>(),
            [1, 3, 2]
        );
        let view = read(0x112, &bytes);
        assert_eq!(view.notes(), []);
        assert_eq!(view.patch(0, 2), None, "names are no int keys");
        assert_eq!(
            view.named_patch(0, 2),
            Some(NamedPatch {
                count: 2,
                entries: vec![
                    (
                        "abilities/zq/made_up_bolt".into(),
                        Change::Replace(Val::Obj(entry))
                    ),
                    (
                        "abilities/zq/made_up_ward".into(),
                        Change::Update(Val::Obj(remaining))
                    ),
                ],
                removed: vec!["abilities/zq/made_up_dash".into()],
            })
        );
        // Named entries only where the map is string-keyed, and a count only on a map.
        let mut stats = Delta::new(wires::STATS).unwrap();
        assert!(matches!(
            stats.insert_named_entry(1, "x", Val::Obj(slow())),
            Err(BuildError::WrongType { num: 1, .. })
        ));
        assert!(matches!(
            Delta::new(wires::HEALTH).unwrap().map_count(22, 1),
            Err(BuildError::WrongType { num: 22, .. })
        ));
        let mut cooldowns = Delta::new(0x112).unwrap();
        assert!(matches!(
            cooldowns.insert_entry(2, 0, Val::Obj(Obj::new())),
            Err(BuildError::WrongType { num: 2, .. })
        ));
        // A count alone: the last cooldown removed elsewhere.
        cooldowns.map_count(2, 0).unwrap();
        let bytes = cooldowns.encode();
        assert_eq!(
            read(0x112, &bytes).named_patch(0, 2).map(|p| p.count),
            Some(0)
        );
    }
}
