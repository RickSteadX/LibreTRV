//! Component bodies and entities read back against the [`Schema`]: the reader beside [`Body`].
//!
//! [`ComponentView`] reads one body, whole ([`ComponentView::parse`]) or as a delta
//! ([`ComponentView::parse_delta`]), and gives a field as the [`Val`] its type makes of it
//! ([`ComponentView::get`]); a container a delta changes in part reads as a [`Patch`]
//! ([`ComponentView::patch`]). [`EntityView`] frames an entity as `WORLD_LOCAL_PLAYER_LOADED`
//! field 2 and the spawn messages carry it, [`UpdateView`] a bare run of delta components as
//! `WORLD_ENTITY_UPDATE` field 1 and a form-A spawn's field 1 carry it (FACT,
//! docs/research/protocol-map/entities.md sections 4 and 8). [`ObjectView`] reads one object of a
//! nested class that no component holds, as [`crate::ObjectBuilder`] writes it: the world
//! definition `WORLD_DATA` field 1 carries, the store's book. [`embedded`] lists the entities a
//! value embeds, and [`plot_lot`] reads the lot a plot's 0x92 puts it on.
//!
//! The reader takes what came and says what it did not expect ([`Note`]): a component the schema
//! does not have, a section or field the class does not have and a value the field's type does
//! not take are read by their wire types, and a field the client never writes (flag 0x1, two of
//! which troved sends: F2 of docs/refactor.md) by its type. Only bytes the grammar cannot read are
//! an error ([`ReadError`]). A reader that needs only some components of an entity or a run takes
//! [`EntityView::parse_lenient`] or [`UpdateView::parse_lenient`]: the framing must still parse,
//! but a body the grammar cannot read fails only itself ([`Note::Unread`]).
//!
//! [`Body`]: crate::Body

use trove_content::binfab::{
    self, DeltaEntry, Element, Failure, FailureKind, Field, Object, Pointer, Value,
};
use trove_content::varint::{self, VarintError, unzigzag, zigzag};

use crate::body::{EmbeddedEntity, Obj, Val};
use crate::schema::{
    ClassDef, ComponentDef, Expect, FieldDef, FieldType, POLYMORPHIC, Schema, container_element,
};

/// Embedded entities are searched for further embedded entities this deep, as trovecap's scan and
/// the profile template follow them.
const MAX_EMBED_DEPTH: usize = 8;

/// Why bytes cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The framing of the entity or of the component run does not parse.
    #[error("framing: {0}")]
    Framing(Failure),
    /// A component body stops before its end.
    #[error("component {wire:#x}: {failure}")]
    Body {
        /// The component.
        wire: u64,
        /// Where and why the grammar stopped, counted from the start of the body.
        failure: Failure,
    },
    /// An object of a nested class stops before its end ([`ObjectView`]).
    #[error("class {class:?}: {failure}")]
    Object {
        /// The class the object was read as.
        class: String,
        /// Where and why the grammar stopped, counted from the start of the object.
        failure: Failure,
    },
}

/// Something in a body the schema does not lead the reader to expect. A note never stops the
/// reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// The schema has no such component: every field is read by its wire type.
    UnknownComponent,
    /// The schema has no class of the name an [`ObjectView`] was given: every field is read by
    /// its wire type.
    UnknownClass,
    /// A section past the class's last (a class that reflects no field has one, empty); its
    /// fields are read by their wire types.
    ExtraSection(usize),
    /// A field the section does not have, read by its wire type.
    UnknownField {
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
    },
    /// A field the client never writes (flag 0x1), read by its type: whether the client's reader
    /// takes it is UNKNOWN (F2 of docs/refactor.md).
    NeverSent {
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
    },
    /// A field whose value, or a part of it, does not fit the field's type or a nested class, a
    /// container's element tag among them where the client's reader takes only one (FACT, the
    /// array, objectarray and map readers of docs/research/protocol-map/encoding.md section 3):
    /// that part is read by its wire type.
    Mistyped {
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
    },
    /// A field whose value, or a part of it, no [`Val`] holds: a class-tagged value, bytes that
    /// are not UTF-8 where text is due, a pointer payload that is neither null, an entity nor a
    /// prefab, a fixed array of other than floats or ints, a delta inside a value.
    /// [`ComponentView::get`] gives `None` for it.
    Unreadable {
        /// The section.
        section: usize,
        /// The field number.
        num: u64,
    },
    /// A body the grammar cannot read to its end, where [`ComponentView::parse`] fails
    /// ([`ReadError::Body`]): a lenient view ([`EntityView::parse_lenient`],
    /// [`UpdateView::parse_lenient`]) keeps the component with its bytes and no fields.
    Unread(Failure),
}

/// A container a delta changes in part ([`ComponentView::patch`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    /// The element tag's count: a vector's length after the change (FACT, the client resizes it
    /// to the count, so a smaller one truncates); a map's count after the change (OBSERVED in the
    /// AI state patches, INFERRED meaning).
    pub count: u64,
    /// The elements and entries that change, by index or key, in order.
    pub entries: Vec<(u64, Change)>,
    /// The keys of the entries removed, in order.
    pub removed: Vec<u64>,
}

/// A string-keyed map a delta changes in part ([`ComponentView::named_patch`]): a [`Patch`] whose
/// keys are names.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedPatch {
    /// The element tag's count: the map's count after the change (OBSERVED in the cooldown
    /// updates of 0x112, docs/research/abilities-icemage.md section 3.5; INFERRED meaning).
    pub count: u64,
    /// The entries that change, by name, in order.
    pub entries: Vec<(String, Change)>,
    /// The names of the entries removed, in order.
    pub removed: Vec<String>,
}

/// How a [`Patch`] changes an element or entry (FACT, docs/research/protocol-map/encoding.md
/// section 3.1).
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Map op 1: a fresh entry at the client's defaults, then the value read into it.
    Replace(Val),
    /// A vector's element, or map op 2: the value read into the element or entry the client
    /// holds (a missing entry is created), so it may be a partial object.
    Update(Val),
}

/// One component body read against the schema.
#[derive(Debug, Clone)]
pub struct ComponentView<'a> {
    wire: u64,
    body: &'a [u8],
    def: Option<&'static ComponentDef>,
    sections: Vec<Object<'a>>,
    notes: Vec<Note>,
}

impl<'a> ComponentView<'a> {
    /// Reads a whole body of component `wire`, as entities carry it.
    ///
    /// # Errors
    ///
    /// [`ReadError::Body`] where the grammar of [`binfab::parse_sections`] stops.
    pub fn parse(wire: u64, body: &'a [u8]) -> Result<Self, ReadError> {
        Self::read(wire, body, binfab::parse_sections(body))
    }

    /// Reads a delta of component `wire`, as `WORLD_ENTITY_UPDATE` and form-A spawns carry it:
    /// a container may name only what changes ([`ComponentView::patch`]).
    ///
    /// # Errors
    ///
    /// [`ReadError::Body`] where the grammar of [`binfab::parse_sections_delta`] stops.
    pub fn parse_delta(wire: u64, body: &'a [u8]) -> Result<Self, ReadError> {
        Self::read(wire, body, binfab::parse_sections_delta(body))
    }

    fn read(wire: u64, body: &'a [u8], doc: binfab::Document<'a>) -> Result<Self, ReadError> {
        if let Some(failure) = doc.failure {
            return Err(ReadError::Body { wire, failure });
        }
        Ok(Self::of(wire, body, doc.sections))
    }

    /// As [`ComponentView::read`], but a body the grammar cannot read is kept with no fields and
    /// noted ([`Note::Unread`]), for the lenient views.
    fn read_or_note(wire: u64, body: &'a [u8], doc: binfab::Document<'a>) -> Self {
        match doc.failure {
            None => Self::of(wire, body, doc.sections),
            Some(failure) => {
                let mut view = Self::of(wire, body, Vec::new());
                view.notes.push(Note::Unread(failure));
                view
            }
        }
    }

    fn of(wire: u64, body: &'a [u8], sections: Vec<Object<'a>>) -> Self {
        let mut view = Self {
            wire,
            body,
            def: Schema::get().component(wire),
            sections,
            notes: Vec::new(),
        };
        view.notes = view.check();
        view
    }

    /// The component's wire id.
    pub fn wire(&self) -> u64 {
        self.wire
    }

    /// The body as it came.
    pub fn body(&self) -> &'a [u8] {
        self.body
    }

    /// The component's class in the schema, if it has one.
    pub fn def(&self) -> Option<&'static ComponentDef> {
        self.def
    }

    /// The body's sections as the binfab tree, to change and write back with
    /// [`binfab::encode_sections`].
    pub fn sections(&self) -> &[Object<'a>] {
        &self.sections
    }

    /// The numbers of the fields section `section` holds, in body order.
    pub fn fields(&self, section: usize) -> Vec<u64> {
        self.sections
            .get(section)
            .map(|object| object.fields.iter().map(|f| f.number).collect())
            .unwrap_or_default()
    }

    /// Field `num` of section `section` as its type reads it (by its wire type when the schema
    /// does not know it or its type does not fit, [`Note`]); `None` when the body does not hold
    /// it, when it is a container in delta form ([`ComponentView::patch`]) or when no [`Val`]
    /// holds it ([`Note::Unreadable`]).
    pub fn get(&self, section: usize, num: u64) -> Option<Val> {
        let (value, expect) = self.lookup(section, num)?;
        if value.is_delta() {
            return None;
        }
        read(value, expect, &mut Flags::default())
    }

    /// Field `num` of the one section that has it, as [`ComponentView::get`] reads it: the
    /// schema's section, or for a field the schema does not know the body's; `None` when the
    /// schema names it in more than one section.
    pub fn field(&self, num: u64) -> Option<Val> {
        self.get(self.section_of(num)?, num)
    }

    /// Field `num` of section `section` when it is a container in delta form: the elements and
    /// entries that change, read as their types read them; `None` otherwise, and when no [`Val`]
    /// holds an element ([`Note::Unreadable`]).
    pub fn patch(&self, section: usize, num: u64) -> Option<Patch> {
        let (value, expect) = self.lookup(section, num)?;
        patch(value, expect, &mut Flags::default())
    }

    /// Field `num` of section `section` when it is a string-keyed map in delta form: the entries
    /// that change, by name, read as their types read them; `None` otherwise, and when no
    /// [`Val`] holds a name or an entry ([`Note::Unreadable`]).
    pub fn named_patch(&self, section: usize, num: u64) -> Option<NamedPatch> {
        let (value, expect) = self.lookup(section, num)?;
        named_patch(value, expect, &mut Flags::default())
    }

    /// What the body holds that the schema does not lead the reader to expect, in body order;
    /// empty for every body [`crate::Body`] writes.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The entities the body embeds anywhere, as [`embedded`] lists them.
    pub fn embedded(&self) -> Vec<EmbeddedEntity> {
        let mut out = Vec::new();
        for field in self.sections.iter().flat_map(|s| &s.fields) {
            in_tree(&field.value, 0, &mut out);
        }
        out
    }

    /// The first field `num` of section `section` and what the schema expects of it.
    fn lookup(&self, section: usize, num: u64) -> Option<(&Value<'a>, Expect<'static>)> {
        lookup(self.defs(), &self.sections, section, num)
    }

    /// The one section that holds field `num`: in the schema, or for a field it does not know in
    /// the body.
    fn section_of(&self, num: u64) -> Option<usize> {
        section_of(self.defs(), &self.sections, num)
    }

    /// The notes of the body, in body order.
    fn check(&self) -> Vec<Note> {
        let mut notes = Vec::new();
        if self.def.is_none() {
            notes.push(Note::UnknownComponent);
        }
        notes.extend(check_sections(self.defs(), &self.sections));
        notes
    }

    fn defs(&self) -> Option<&'static [Vec<FieldDef>]> {
        self.def.map(|def| def.sections.as_slice())
    }
}

/// One object of a nested class read against the schema: the reader beside
/// [`crate::ObjectBuilder`], for objects no component holds, such as the world definition
/// `WORLD_DATA` field 1 carries (docs/research/w2-zone-layout-and-map.md section 2). It notes what
/// it does not expect as [`ComponentView`] does.
#[derive(Debug, Clone)]
pub struct ObjectView<'a> {
    class: String,
    bytes: &'a [u8],
    def: Option<&'static ClassDef>,
    sections: Vec<Object<'a>>,
    notes: Vec<Note>,
}

impl<'a> ObjectView<'a> {
    /// Reads `bytes` as one object of the schema's class `class`: its sections, each closed by
    /// END.
    ///
    /// # Errors
    ///
    /// [`ReadError::Object`] where the grammar of [`binfab::parse_sections`] stops.
    pub fn parse(class: &str, bytes: &'a [u8]) -> Result<Self, ReadError> {
        let doc = binfab::parse_sections(bytes);
        if let Some(failure) = doc.failure {
            return Err(ReadError::Object {
                class: class.to_owned(),
                failure,
            });
        }
        let mut view = Self {
            class: class.to_owned(),
            bytes,
            def: Schema::get().class(class),
            sections: doc.sections,
            notes: Vec::new(),
        };
        if view.def.is_none() {
            view.notes.push(Note::UnknownClass);
        }
        view.notes
            .extend(check_sections(view.defs(), &view.sections));
        Ok(view)
    }

    /// The class the object was read as.
    pub fn class(&self) -> &str {
        &self.class
    }

    /// The object as it came.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// The class in the schema, if it has one.
    pub fn def(&self) -> Option<&'static ClassDef> {
        self.def
    }

    /// The object's sections as the binfab tree.
    pub fn sections(&self) -> &[Object<'a>] {
        &self.sections
    }

    /// The numbers of the fields section `section` holds, in object order.
    pub fn fields(&self, section: usize) -> Vec<u64> {
        self.sections
            .get(section)
            .map(|object| object.fields.iter().map(|f| f.number).collect())
            .unwrap_or_default()
    }

    /// Field `num` of section `section` as its type reads it, as [`ComponentView::get`] does.
    pub fn get(&self, section: usize, num: u64) -> Option<Val> {
        let (value, expect) = lookup(self.defs(), &self.sections, section, num)?;
        read(value, expect, &mut Flags::default())
    }

    /// Field `num` of the one section that has it, as [`ComponentView::field`] reads it.
    pub fn field(&self, num: u64) -> Option<Val> {
        self.get(section_of(self.defs(), &self.sections, num)?, num)
    }

    /// The whole object as its class reads it, every section; `None` when no [`Val`] holds a
    /// part of it ([`Note::Unreadable`]).
    pub fn to_obj(&self) -> Option<Obj> {
        obj(
            &self.sections,
            self.def.map(|_| self.class.as_str()),
            &mut Flags::default(),
        )
    }

    /// What the object holds that the schema does not lead the reader to expect, in object order;
    /// empty for every object [`crate::ObjectBuilder`] writes.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    fn defs(&self) -> Option<&'static [Vec<FieldDef>]> {
        self.def.map(|def| def.sections.as_slice())
    }
}

/// The first field `num` of section `section` of `sections` and what `defs`, the class's
/// sections, expect of it.
fn lookup<'v, 'a>(
    defs: Option<&'static [Vec<FieldDef>]>,
    sections: &'v [Object<'a>],
    section: usize,
    num: u64,
) -> Option<(&'v Value<'a>, Expect<'static>)> {
    let value = sections.get(section)?.get(num)?;
    let expect = defs
        .and_then(|defs| defs.get(section)?.iter().find(|f| f.num == num))
        .map_or_else(Expect::default, Expect::field);
    Some((value, expect))
}

/// The one section that holds field `num`: in `defs`, or for a field they do not know in
/// `sections`.
fn section_of(defs: Option<&[Vec<FieldDef>]>, sections: &[Object<'_>], num: u64) -> Option<usize> {
    let in_schema: Vec<usize> = defs.map_or_else(Vec::new, |defs| {
        (0..defs.len())
            .filter(|&i| defs[i].iter().any(|f| f.num == num))
            .collect()
    });
    let holders = if in_schema.is_empty() {
        (0..sections.len())
            .filter(|&i| sections[i].get(num).is_some())
            .collect()
    } else {
        in_schema
    };
    match holders.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// The notes of `sections` read against `defs`, a class's sections (`None` when the schema has no
/// class for them), in order.
fn check_sections(defs: Option<&'static [Vec<FieldDef>]>, sections: &[Object<'_>]) -> Vec<Note> {
    let mut notes = Vec::new();
    for (section, object) in sections.iter().enumerate() {
        // A class that reflects no field (no section in the schema) writes one END (FACT,
        // docs/research/protocol-map/entities.md section 2), so its first section is its own.
        let extra = defs.is_some_and(|defs| section >= defs.len().max(1));
        if extra {
            notes.push(Note::ExtraSection(section));
        }
        let mut ranks = Ranks::default();
        for field in &object.fields {
            let num = field.number;
            let rank = ranks.next(num);
            let def = defs.and_then(|defs| nth_field(defs, section, num, rank));
            if defs.is_some() && def.is_none() && !extra {
                notes.push(Note::UnknownField { section, num });
            }
            if def.is_some_and(FieldDef::never_sent) {
                notes.push(Note::NeverSent { section, num });
            }
            let expect = def.map_or_else(Expect::default, Expect::field);
            let mut flags = Flags::default();
            if matches!(field.value, Value::StringMapDelta { .. }) {
                named_patch(&field.value, expect, &mut flags);
            } else if field.value.is_delta() {
                patch(&field.value, expect, &mut flags);
            } else {
                read(&field.value, expect, &mut flags);
            }
            if flags.mistyped {
                notes.push(Note::Mistyped { section, num });
            }
            if flags.unreadable {
                notes.push(Note::Unreadable { section, num });
            }
        }
    }
    notes
}

/// An entity read against the schema, its bodies whole: `[kind][zigzag id][uleb length]` and the
/// components (FACT, docs/research/protocol-map/entities.md section 1).
#[derive(Debug, Clone)]
pub struct EntityView<'a> {
    kind: u8,
    id: i64,
    components: Vec<ComponentView<'a>>,
}

impl<'a> EntityView<'a> {
    /// Frames an entity that fills all of `blob` ([`binfab::parse_entity`]) and reads every body.
    ///
    /// # Errors
    ///
    /// [`ReadError::Framing`] when the framing does not parse, [`ReadError::Body`] for the first
    /// body that does not.
    pub fn parse(blob: &'a [u8]) -> Result<Self, ReadError> {
        let entity = binfab::parse_entity(blob).map_err(ReadError::Framing)?;
        let components = entity
            .components
            .iter()
            .map(|(wire, body)| ComponentView::parse(*wire, body))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            kind: entity.kind,
            id: entity.id,
            components,
        })
    }

    /// Frames an entity as [`EntityView::parse`] does and reads each body on its own: a body the
    /// grammar cannot read is kept with no fields and noted ([`Note::Unread`]) instead of failing
    /// the entity, for a reader that needs only some of its components.
    ///
    /// # Errors
    ///
    /// [`ReadError::Framing`] when the framing does not parse.
    pub fn parse_lenient(blob: &'a [u8]) -> Result<Self, ReadError> {
        let entity = binfab::parse_entity(blob).map_err(ReadError::Framing)?;
        let components = entity
            .components
            .iter()
            .map(|&(wire, body)| {
                ComponentView::read_or_note(wire, body, binfab::parse_sections(body))
            })
            .collect();
        Ok(Self {
            kind: entity.kind,
            id: entity.id,
            components,
        })
    }

    /// The kind byte.
    pub fn kind(&self) -> u8 {
        self.kind
    }

    /// The entity id.
    pub fn id(&self) -> i64 {
        self.id
    }

    /// The first component of this wire id.
    pub fn component(&self, wire: u64) -> Option<&ComponentView<'a>> {
        self.components.iter().find(|c| c.wire == wire)
    }

    /// Every component, in order.
    pub fn components(&self) -> &[ComponentView<'a>] {
        &self.components
    }

    /// The component wire ids, in order.
    pub fn wires(&self) -> impl Iterator<Item = u64> + '_ {
        self.components.iter().map(ComponentView::wire)
    }
}

/// A bare run of components read as deltas against the schema: `WORLD_ENTITY_UPDATE` field 1, a
/// form-A spawn's field 1, `{[zigzag type][uleb length][body]}*` (FACT, `FUN_1408c5f30`,
/// docs/research/protocol-map/entities.md sections 4 and 8).
#[derive(Debug, Clone)]
pub struct UpdateView<'a> {
    components: Vec<ComponentView<'a>>,
}

impl<'a> UpdateView<'a> {
    /// Frames a run that fills all of `run` and reads every body as a delta.
    ///
    /// # Errors
    ///
    /// [`ReadError::Framing`] when the run does not frame, [`ReadError::Body`] for the first body
    /// that does not parse.
    pub fn parse(run: &'a [u8]) -> Result<Self, ReadError> {
        let components = frame_run(run)
            .map_err(ReadError::Framing)?
            .into_iter()
            .map(|(wire, body)| ComponentView::parse_delta(wire, body))
            .collect::<Result<_, _>>()?;
        Ok(Self { components })
    }

    /// Frames a run as [`UpdateView::parse`] does and reads each body as a delta on its own: a body
    /// the grammar cannot read is kept with no fields and noted ([`Note::Unread`]) instead of
    /// failing the run, for a reader that needs only some of its components.
    ///
    /// # Errors
    ///
    /// [`ReadError::Framing`] when the run does not frame.
    pub fn parse_lenient(run: &'a [u8]) -> Result<Self, ReadError> {
        let components = frame_run(run)
            .map_err(ReadError::Framing)?
            .into_iter()
            .map(|(wire, body)| {
                ComponentView::read_or_note(wire, body, binfab::parse_sections_delta(body))
            })
            .collect();
        Ok(Self { components })
    }

    /// The first component of this wire id.
    pub fn component(&self, wire: u64) -> Option<&ComponentView<'a>> {
        self.components.iter().find(|c| c.wire == wire)
    }

    /// Every component, in order.
    pub fn components(&self) -> &[ComponentView<'a>] {
        &self.components
    }

    /// The component wire ids, in order.
    pub fn wires(&self) -> impl Iterator<Item = u64> + '_ {
        self.components.iter().map(ComponentView::wire)
    }
}

/// The entities `value` embeds, depth first in document order: each before the ones its own
/// components embed, which are searched eight entities deep, as trovecap's scan follows them.
pub fn embedded(value: &Val) -> Vec<EmbeddedEntity> {
    let mut out = Vec::new();
    in_val(value, &mut out);
    out
}

/// The lot a plot's cornerstone component (0x92) puts it on, as its origin `(x, z)`, floor and
/// facing: its `CornerstoneInfo` (s1 f0) f1 `(x, 0, z)`, f2 and f3, a number it lacks 0
/// (OBSERVED, the official plot spawns). troved's captured plots and `trovecap cornerstone` read
/// plots with it.
///
/// # Errors
///
/// Why `plot` gives no lot: it holds no `CornerstoneInfo`, or no origin, floor and facing in range.
pub fn plot_lot(plot: &ComponentView<'_>) -> Result<([i32; 2], i32, u8), &'static str> {
    let Some(Val::Obj(info)) = plot.get(1, 0) else {
        return Err("its 0x92 holds no CornerstoneInfo");
    };
    let int = |num| match info.get(0, num) {
        Some(Val::Int(value) | Val::I64(value)) => i32::try_from(*value).ok(),
        None => Some(0),
        Some(_) => None,
    };
    let origin = match info.get(0, 1) {
        Some(Val::Ints(xyz)) => xyz.first().zip(xyz.get(2)),
        _ => None,
    };
    let lot = origin.and_then(|(x, z)| {
        let origin = [i32::try_from(*x).ok()?, i32::try_from(*z).ok()?];
        Some((origin, int(2)?, u8::try_from(int(3)?).ok()?))
    });
    lot.ok_or("its 0x92 holds no lot")
}

fn in_val(value: &Val, out: &mut Vec<EmbeddedEntity>) {
    match value {
        Val::Entity(entity) => push_entity(entity.clone(), 0, out),
        Val::Obj(obj) => {
            for (_, value) in obj.sections.iter().flatten() {
                in_val(value, out);
            }
        }
        Val::List(items) => items.iter().for_each(|item| in_val(item, out)),
        Val::Map(entries) => entries.iter().for_each(|(_, item)| in_val(item, out)),
        Val::StrMap(entries) => entries.iter().for_each(|(_, item)| in_val(item, out)),
        _ => {}
    }
}

fn in_tree(value: &Value<'_>, depth: usize, out: &mut Vec<EmbeddedEntity>) {
    if let Value::Pointer(Pointer::Entity(entity)) = value {
        push_entity(owned(entity), depth, out);
        return;
    }
    for child in children(value) {
        in_tree(child, depth, out);
    }
}

/// Lists `entity`, then the entities its components embed; a body that does not parse whole is
/// not searched.
fn push_entity(entity: EmbeddedEntity, depth: usize, out: &mut Vec<EmbeddedEntity>) {
    let mut nested = Vec::new();
    if depth < MAX_EMBED_DEPTH {
        for (_, body) in &entity.components {
            let doc = binfab::parse_sections(body);
            if doc.is_complete() {
                for field in doc.sections.iter().flat_map(|s| &s.fields) {
                    in_tree(&field.value, depth + 1, &mut nested);
                }
            }
        }
    }
    out.push(entity);
    out.extend(nested);
}

/// The values a composite holds, in document order.
fn children<'v, 'a>(value: &'v Value<'a>) -> Vec<&'v Value<'a>> {
    match value {
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter().collect(),
        Value::Tagged { object, .. } | Value::Object(object) => {
            object.fields.iter().map(|f| &f.value).collect()
        }
        Value::Sections(sections) => sections
            .iter()
            .flat_map(|s| &s.fields)
            .map(|f| &f.value)
            .collect(),
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            entries.iter().map(|(_, v)| v).collect()
        }
        Value::StringMap { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
        Value::VectorDelta { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
        Value::MapDelta { entries, .. } | Value::IntMapDelta { entries, .. } => {
            entries.iter().filter_map(|(_, e)| e.value()).collect()
        }
        Value::StringMapDelta { entries, .. } => {
            entries.iter().filter_map(|(_, e)| e.value()).collect()
        }
        _ => Vec::new(),
    }
}

fn owned(entity: &binfab::Entity<&[u8]>) -> EmbeddedEntity {
    EmbeddedEntity {
        kind: entity.kind,
        id: entity.id,
        components: entity
            .components
            .iter()
            .map(|(wire, body)| (*wire, body.to_vec()))
            .collect(),
    }
}

/// The components of a bare run, `{[uleb type][uleb length][body]}*`, every varint in its
/// shortest form as [`binfab::parse_entity`] takes them; offsets count from the run's start.
fn frame_run(run: &[u8]) -> Result<Vec<(u64, &[u8])>, Failure> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < run.len() {
        let wire = uleb(run, &mut pos)?;
        let len_at = pos;
        let len = uleb(run, &mut pos)?;
        let body = usize::try_from(len)
            .ok()
            .and_then(|n| run.get(pos..pos.checked_add(n)?))
            .ok_or(Failure {
                offset: len_at,
                kind: FailureKind::LengthPastEnd(len),
            })?;
        pos += body.len();
        out.push((wire, body));
    }
    Ok(out)
}

/// A uleb at `*pos` in its shortest form.
fn uleb(data: &[u8], pos: &mut usize) -> Result<u64, Failure> {
    let at = *pos;
    let fail = |kind| Failure { offset: at, kind };
    let (value, len) = varint::read_uleb(data.get(at..).unwrap_or_default()).map_err(|err| {
        fail(match err {
            VarintError::Truncated => FailureKind::Truncated,
            _ => FailureKind::VarintTooLong,
        })
    })?;
    if len != varint::uleb_len(value) {
        return Err(fail(FailureKind::NonMinimalVarint));
    }
    *pos += len;
    Ok(value)
}

/// What reading one field met: a part that does not fit its type, a part no [`Val`] holds.
#[derive(Debug, Default)]
struct Flags {
    mistyped: bool,
    unreadable: bool,
}

/// `value` as its expected type reads it, or as its wire type does where none is expected or the
/// expected one does not fit (`flags.mistyped`); `None` when no [`Val`] holds a part of it
/// (`flags.unreadable`).
fn read(value: &Value<'_>, expect: Expect<'_>, flags: &mut Flags) -> Option<Val> {
    use FieldType as T;
    if expect.kind.is_some_and(|kind| !fits(kind, value)) || !element_fits(expect, value) {
        flags.mistyped = true;
        return read(value, Expect::default(), flags);
    }
    let kind = expect.kind;
    let element = Expect::element(expect.element);
    let val = match value {
        Value::Varint(raw) if kind == Some(T::Bool) => Val::Bool(*raw != 0),
        Value::Varint(raw) => Val::Int(unzigzag(*raw)),
        // A uint on wire 1 is a plain varint (encoding.md section 3); the tree unzigzags it.
        Value::Signed(v) if kind == Some(T::Uint) => Val::Int(zigzag(*v) as i64),
        Value::Signed(v) => Val::Int(*v),
        Value::Fixed32(bits) if kind == Some(T::Color) => Val::Color(*bits),
        Value::Fixed32(bits) => Val::F32(f32::from_bits(*bits)),
        Value::Fixed64(bits) if kind == Some(T::Double) => Val::F64(f64::from_bits(*bits)),
        // Without a type, the eight bytes as an integer: an id more often than not.
        Value::Fixed64(bits) => Val::I64(*bits as i64),
        Value::Bytes(bytes) => Val::Str(text(bytes, flags)?),
        Value::FixedArray { items, element } => match element {
            Element::Scalar(0x4) => Val::Floats(items.iter().filter_map(Value::as_f32).collect()),
            Element::Scalar(0x0 | 0x2) => {
                Val::Ints(items.iter().filter_map(Value::as_zigzag).collect())
            }
            _ => return unreadable(flags),
        },
        Value::Object(object) => Val::Obj(obj(std::slice::from_ref(object), expect.class, flags)?),
        Value::Sections(sections) => Val::Obj(obj(sections, expect.class, flags)?),
        Value::Vector { items, .. } => Val::List(
            items
                .iter()
                .map(|item| read(item, element, flags))
                .collect::<Option<_>>()?,
        ),
        Value::Map { entries, .. } => Val::Map(
            entries
                .iter()
                .map(|(key, item)| Some((*key, read(item, element, flags)?)))
                .collect::<Option<_>>()?,
        ),
        Value::IntMap { entries, .. } => Val::Map(
            entries
                .iter()
                .map(|(key, item)| Some((int_key(*key), read(item, element, flags)?)))
                .collect::<Option<_>>()?,
        ),
        Value::StringMap { entries, .. } => Val::StrMap(
            entries
                .iter()
                .map(|(key, item)| Some((text(key, flags)?, read(item, element, flags)?)))
                .collect::<Option<_>>()?,
        ),
        Value::Pointer(Pointer::Null) => Val::Null,
        Value::Pointer(Pointer::Entity(entity)) => Val::Entity(owned(entity)),
        Value::Pointer(Pointer::Other(payload)) => {
            match prefab(payload).or_else(|| in_place(payload)) {
                Some(pointer) => pointer,
                None => return unreadable(flags),
            }
        }
        Value::Tagged { .. }
        | Value::VectorDelta { .. }
        | Value::MapDelta { .. }
        | Value::IntMapDelta { .. }
        | Value::StringMapDelta { .. } => return unreadable(flags),
    };
    Some(val)
}

fn unreadable<T>(flags: &mut Flags) -> Option<T> {
    flags.unreadable = true;
    None
}

/// Whether a value of this wire form is what a field of type `kind` reads (encoding.md section
/// 3: the wire each serializer type expects).
fn fits(kind: FieldType, value: &Value<'_>) -> bool {
    use FieldType as T;
    // A fixed array of `n` elements of this wire type: floats (4) or zigzag ints (0).
    let fixed = |wire: u8, n: usize| match value {
        Value::FixedArray { items, element } => {
            *element == Element::Scalar(wire) && items.len() == n
        }
        _ => false,
    };
    match kind {
        T::Int | T::Enum | T::Bool => matches!(value, Value::Varint(_)),
        T::Uint => matches!(value, Value::Varint(_) | Value::Signed(_)),
        T::Float | T::Color => matches!(value, Value::Fixed32(_)),
        T::Int64 | T::Double | T::Uint64 => matches!(value, Value::Fixed64(_)),
        T::String => matches!(value, Value::Bytes(_)),
        T::Formatstring => matches!(
            value,
            Value::Bytes(_) | Value::Vector { .. } | Value::VectorDelta { .. }
        ),
        T::Vector2 => fixed(0x4, 2),
        T::Vector3 => fixed(0x4, 3),
        T::Vector4 | T::Quaternion => fixed(0x4, 4),
        T::Coordinate => fixed(0x0, 3),
        T::Intpair => fixed(0x0, 2),
        T::Object => matches!(value, Value::Object(_) | Value::Sections(_)),
        T::Array | T::Objectarray => {
            matches!(value, Value::Vector { .. } | Value::VectorDelta { .. })
        }
        T::Map => matches!(value, Value::Map { .. } | Value::MapDelta { .. }),
        T::Bigmap => matches!(
            value,
            Value::Map { .. }
                | Value::MapDelta { .. }
                | Value::IntMap { .. }
                | Value::IntMapDelta { .. }
        ),
        T::Stringmap => matches!(
            value,
            Value::StringMap { .. } | Value::StringMapDelta { .. }
        ),
        T::Custom => matches!(value, Value::Pointer(_)),
        T::Unknown => true,
    }
}

/// Whether a container's element tag is the one the client's reader takes for the field `expect`
/// describes ([`container_element`]); true for any other value, and where the schema does not
/// say.
fn element_fits(expect: Expect<'_>, value: &Value<'_>) -> bool {
    let tag = match value {
        Value::Vector { element, .. }
        | Value::VectorDelta { element, .. }
        | Value::Map { element, .. }
        | Value::MapDelta { element, .. }
        | Value::IntMap { element, .. }
        | Value::IntMapDelta { element, .. }
        | Value::StringMap { element, .. }
        | Value::StringMapDelta { element, .. } => element,
        _ => return true,
    };
    container_element(expect.kind, expect.element).is_none_or(|want| *tag == want)
}

/// An object's sections, read by its class where the schema has the class's layout. A nested
/// class with no section in the schema lacks one because the export did not read it:
/// `class_unknown`, the export's name for a class it did not resolve, and classes such as
/// `TinyQuestsComponent.ActiveTinyQuest`, whose fields components.md and the mockups list. Every
/// field is kept, a repeated number too ([`nth_field`]); [`Obj::get`] gives the first.
///
/// A polymorphicobject whose f0 names a class of the schema has f1 read as that class
/// ([`polymorphic`]).
fn obj(sections: &[Object<'_>], class: Option<&str>, flags: &mut Flags) -> Option<Obj> {
    if class == Some(POLYMORPHIC)
        && let Some(held) = polymorphic(sections)
    {
        let inner = obj_of(&held.parts, Some(held.class), flags)?;
        let mut out = Obj::new();
        out.put(0, 0, Val::Str(held.name.to_owned()));
        out.put(0, 1, Val::Obj(inner));
        return Some(out);
    }
    let parts: Vec<&[Field<'_>]> = sections.iter().map(|s| s.fields.as_slice()).collect();
    obj_of(&parts, class, flags)
}

/// An object's sections, given as their fields, read by its class as [`obj`] reads them.
fn obj_of(parts: &[&[Field<'_>]], class: Option<&str>, flags: &mut Flags) -> Option<Obj> {
    let def = class
        .and_then(|name| Schema::get().class(name))
        .filter(|def| !def.sections.is_empty());
    let mut out = Obj {
        sections: vec![Vec::new(); parts.len().max(1)],
    };
    for (i, fields) in parts.iter().enumerate() {
        let mut ranks = Ranks::default();
        for field in *fields {
            let rank = ranks.next(field.number);
            let expect = match def.map(|def| nth_field(&def.sections, i, field.number, rank)) {
                Some(Some(def)) => Expect::field(def),
                Some(None) => {
                    flags.mistyped = true;
                    Expect::default()
                }
                None => Expect::default(),
            };
            let value = read(&field.value, expect, flags)?;
            out.sections[i].push((field.number, value));
        }
    }
    Some(out)
}

/// The object a polymorphicobject's f1 holds, and the class its f0 names: as written, and by its
/// name in the schema ([`Schema::polymorphic_class`]).
struct Held<'v, 'a> {
    name: &'v str,
    class: &'static str,
    parts: Vec<&'v [Field<'a>]>,
}

/// A polymorphicobject's f1 as the client reads it, from the sections the tree reader makes of the
/// polymorphicobject. The client reads f1 as every section of the class f0 names (FACT,
/// [`POLYMORPHIC`]); the tree reader, which knows no class, ends f1 at its first END, so the fields
/// of the named class's second section land in the polymorphicobject's first section after f1,
/// those of each further section in a section of the polymorphicobject's own, and its own END
/// closes one more, empty (OBSERVED: the requirements of the atlas, docs/research/
/// w1-world-change-and-atlas.md section 5). `None` when the sections are not of that form or f0
/// names no class of the schema.
fn polymorphic<'v, 'a>(sections: &'v [Object<'a>]) -> Option<Held<'v, 'a>> {
    let (first, later) = sections.split_first()?;
    let [f0, f1, rest @ ..] = first.fields.as_slice() else {
        return None;
    };
    let (0, 1, Value::Bytes(name), Value::Object(base)) =
        (f0.number, f1.number, &f0.value, &f1.value)
    else {
        return None;
    };
    let name = std::str::from_utf8(name).ok()?;
    let (class, def) = Schema::get().polymorphic_class(name)?;
    let mut parts = vec![base.fields.as_slice()];
    match later.split_last() {
        None if rest.is_empty() => {}
        Some((last, middle)) if last.fields.is_empty() => {
            parts.push(rest);
            parts.extend(middle.iter().map(|s| s.fields.as_slice()));
        }
        _ => return None,
    }
    (parts.len() <= def.sections.len().max(1)).then_some(Held { name, class, parts })
}

/// The `rank`-th field numbered `num` of section `section` (0 the first). A class may list a
/// number more than once (0x836's section 1 has three field 0; entities.md section 6), and the
/// client's reader takes a body's fields against its descriptors in order (FACT, encoding.md
/// section 3), so the `rank`-th of a body's fields of that number is that one.
fn nth_field(
    sections: &[Vec<FieldDef>],
    section: usize,
    num: u64,
    rank: usize,
) -> Option<&FieldDef> {
    sections
        .get(section)?
        .iter()
        .filter(|f| f.num == num)
        .nth(rank)
}

/// How many fields of each number a section has shown so far.
#[derive(Default)]
struct Ranks(Vec<(u64, usize)>);

impl Ranks {
    /// The rank of the next field numbered `num`: 0 for the first.
    fn next(&mut self, num: u64) -> usize {
        match self.0.iter_mut().find(|(n, _)| *n == num) {
            Some((_, seen)) => {
                *seen += 1;
                *seen - 1
            }
            None => {
                self.0.push((num, 1));
                0
            }
        }
    }
}

/// A container in delta form as a [`Patch`], its elements read as `expect`'s element.
fn patch(value: &Value<'_>, expect: Expect<'_>, flags: &mut Flags) -> Option<Patch> {
    let expect =
        if expect.kind.is_some_and(|kind| !fits(kind, value)) || !element_fits(expect, value) {
            flags.mistyped = true;
            Expect::default()
        } else {
            expect
        };
    let element = Expect::element(expect.element);
    let (count, keyed): (u64, Vec<(u64, &DeltaEntry<'_>)>) = match value {
        Value::VectorDelta { count, entries, .. } => {
            let entries = entries
                .iter()
                .map(|(index, item)| Some((*index, Change::Update(read(item, element, flags)?))))
                .collect::<Option<_>>()?;
            return Some(Patch {
                count: *count,
                entries,
                removed: Vec::new(),
            });
        }
        Value::MapDelta { count, entries, .. } => {
            (*count, entries.iter().map(|(key, e)| (*key, e)).collect())
        }
        Value::IntMapDelta { count, entries, .. } => (
            *count,
            entries.iter().map(|(key, e)| (int_key(*key), e)).collect(),
        ),
        // A string-keyed map's keys are names, which [`named_patch`] reads.
        _ => return None,
    };
    let mut out = Patch {
        count,
        entries: Vec::new(),
        removed: Vec::new(),
    };
    for (key, entry) in keyed {
        match entry {
            DeltaEntry::Replace(item) => {
                let item = read(item, element, flags)?;
                out.entries.push((key, Change::Replace(item)));
            }
            DeltaEntry::Update(item) => {
                let item = read(item, element, flags)?;
                out.entries.push((key, Change::Update(item)));
            }
            DeltaEntry::Remove => out.removed.push(key),
        }
    }
    Some(out)
}

/// A string-keyed map in delta form as a [`NamedPatch`], its entries read as `expect`'s element.
fn named_patch(value: &Value<'_>, expect: Expect<'_>, flags: &mut Flags) -> Option<NamedPatch> {
    let expect =
        if expect.kind.is_some_and(|kind| !fits(kind, value)) || !element_fits(expect, value) {
            flags.mistyped = true;
            Expect::default()
        } else {
            expect
        };
    let element = Expect::element(expect.element);
    let Value::StringMapDelta { count, entries, .. } = value else {
        return None;
    };
    let mut out = NamedPatch {
        count: *count,
        entries: Vec::new(),
        removed: Vec::new(),
    };
    for (name, entry) in entries {
        let name = text(name, flags)?;
        match entry {
            DeltaEntry::Replace(item) => {
                let item = read(item, element, flags)?;
                out.entries.push((name, Change::Replace(item)));
            }
            DeltaEntry::Update(item) => {
                let item = read(item, element, flags)?;
                out.entries.push((name, Change::Update(item)));
            }
            DeltaEntry::Remove => out.removed.push(name),
        }
    }
    Some(out)
}

/// A kind-6 map's key as the client reads it: zigzag on the wire (FACT, encoding.md section 3.1),
/// as `u64` like a kind-4 key.
fn int_key(raw: u64) -> u64 {
    unzigzag(raw) as u64
}

/// Bytes due as text, if they are UTF-8.
fn text(bytes: &[u8], flags: &mut Flags) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(_) => unreadable(flags),
    }
}

/// A pointer payload in the prefab form, `00 [uleb len][path][zigzag id][component*]` (FACT,
/// docs/research/protocol-map/player-build.md section 2.2).
fn prefab(payload: &[u8]) -> Option<Val> {
    let binfab::DeltaPointer::Prefab { path, id, rest, .. } = binfab::read_delta_pointer(payload)
    else {
        return None;
    };
    let path = std::str::from_utf8(path).ok()?;
    let overrides = frame_run(rest)
        .ok()?
        .into_iter()
        .map(|(wire, body)| (wire, body.to_vec()))
        .collect();
    Some(Val::prefab_with(path, id, overrides))
}

/// A [`Val::Patch`] of a payload `01 00 [component*]`.
fn in_place(payload: &[u8]) -> Option<Val> {
    let rest = payload.strip_prefix(&[0x01, 0x00])?;
    let changes = frame_run(rest)
        .ok()?
        .into_iter()
        .map(|(wire, body)| (wire, body.to_vec()))
        .collect();
    Some(Val::Patch { changes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, BuildError, EntityBuilder, ObjectBuilder, wires};

    // The delta forms troved sends today, copied from crates/troved/src/protocol/, where steps
    // 2.2 and 2.3 replace them: OBSERVED forms of the official server already in the repository
    // (docs/research/s8-mob-motion.md section 3.3, s7-net-events.md section 3.3), not goldens.

    /// `HIDE_MASK_VECTOR`: 0x84 f2, a vector of 53 varints, index 0; `hide_mask_component` adds
    /// the zigzag mask, `08` and END.
    const HIDE_MASK_VECTOR: [u8; 5] = [0xbe, 0x02, 0xd0, 0x06, 0x04];
    /// `SLOW_ON`: 0x0E f1, modifier 0 added, the `npcmovement` slow (×0.3 on stat 8).
    const SLOW_ON: [u8; 41] = [
        0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38,
        0x0b, b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
    ];
    /// `SLOW_OFF`: modifier 0 removed.
    const SLOW_OFF: [u8; 6] = [0xce, 0x01, 0x2e, 0x06, 0x08, 0x1e];
    /// `AI_IDLE`, `AI_CHASE`, `AI_RETURN`, `AI_DEAD`: 0x76 with the state's key in section 0 and
    /// the patch of the states' entries in section 1.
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

    /// `[uleb wire][uleb length][body]`, as an update frames a component.
    fn framed(wire: u64, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        varint::write_uleb(wire, &mut out);
        varint::write_uleb(body.len() as u64, &mut out);
        out.extend_from_slice(body);
        out
    }

    /// Builds component `wire` with `fields` (section, number, value), reads it back and checks
    /// that every field reads as it was set and that nothing is reported; the body.
    fn reads_back(wire: u64, fields: &[(usize, u64, Val)]) -> Vec<u8> {
        let mut body = Body::new(wire).unwrap();
        for (section, num, value) in fields {
            body.set_in(*section, *num, value.clone()).unwrap();
        }
        let bytes = body.encode();
        let view = ComponentView::parse(wire, &bytes).unwrap();
        assert_eq!(view.notes(), [], "{wire:#x}");
        assert_eq!(binfab::encode_sections(view.sections()), bytes);
        for (section, num, value) in fields {
            assert_eq!(
                view.get(*section, *num).as_ref(),
                Some(value),
                "{wire:#x} s{section} f{num}"
            );
            assert_eq!(view.patch(*section, *num), None);
        }
        bytes
    }

    #[test]
    fn view_reads_what_body_wrote() {
        // Health: int, bool, float, double, int64, vector3, and an object of class DamageTypes
        // holding a list and a bool.
        let damage = Obj::new()
            .with(0, Val::List(vec![Val::Int(3), Val::Int(-1)]))
            .with(1, Val::Bool(false));
        let health = reads_back(
            wires::HEALTH,
            &[
                (0, 5, Val::F32(80.5)),
                (0, 6, Val::Bool(true)),
                (0, 12, Val::Int(-15)),
                (0, 16, Val::Obj(damage)),
                (0, 20, Val::Floats(vec![1.0, -2.0, 0.5])),
                (0, 22, Val::F64(1234.5)),
                (0, 23, Val::I64(-7)),
            ],
        );
        let view = ComponentView::parse(wires::HEALTH, &health).unwrap();
        assert_eq!(view.fields(0), [5, 6, 12, 16, 20, 22, 23]);
        assert_eq!(view.field(22), Some(Val::F64(1234.5)));
        assert_eq!(view.get(0, 9), None);
        assert_eq!(view.body(), health);
        // An int64, a string and a colour; a coordinate; an int pair in the second of two
        // sections; a uint; a vector2; a quaternion.
        reads_back(
            0x5a,
            &[
                (0, 0, Val::I64(1 << 40)),
                (0, 2, Val::Str("zq made up".into())),
                (0, 20, Val::Color(0xff10_2030)),
            ],
        );
        reads_back(
            wires::AI,
            &[(0, 8, Val::I64(99)), (0, 15, Val::Ints(vec![10, -64, 3]))],
        );
        reads_back(0x134, &[(1, 13, Val::Ints(vec![4, -5]))]);
        reads_back(0x184, &[(1, 25, Val::Int(250))]);
        reads_back(0x16c, &[(0, 2, Val::Floats(vec![0.25, 4.0]))]);
        reads_back(
            wires::TRANSFORM,
            &[(0, 6, Val::Floats(vec![0.0, 0.6, 0.0, 0.8]))],
        );
        // A string map, of objects as the client reads them; format strings as one string and
        // as a list.
        reads_back(
            0x52,
            &[(
                0,
                4,
                Val::StrMap(vec![(
                    "zq_a".into(),
                    Val::Obj(Obj::new().with(0, Val::Str("x".into()))),
                )]),
            )],
        );
        reads_back(
            0xce,
            &[
                (0, 0, Val::Str("$zq_title".into())),
                (
                    0,
                    1,
                    Val::List(vec![Val::Str("a".into()), Val::Str("b".into())]),
                ),
            ],
        );
        // A list of floats; a map of objects read by their class, ModData.
        let modifier = Obj::new()
            .with(0, Val::Int(8))
            .with(1, Val::Int(4))
            .with(2, Val::F32(0.3))
            .with(3, Val::Str("npcmovement".into()))
            .with(4, Val::I64(-1))
            .with(5, Val::Int(51));
        reads_back(
            wires::STATS,
            &[
                (0, 0, Val::List(vec![Val::F32(6.0); 47])),
                (0, 1, Val::Map(vec![(0, Val::Obj(modifier))])),
            ],
        );
        // A bigmap written as a map.
        reads_back(0x96, &[(0, 0, Val::Map(vec![(7, Val::Obj(Obj::new()))]))]);

        // Pointers: null, an entity the client builds from its prefab with an override, and an
        // embedded entity whose own ability bar embeds another.
        let prefab = Val::prefab_with(
            "abilities/npc/made_up_bite",
            7,
            vec![(0x62, vec![0xe0, 0x02, 0x02, 0x1e])],
        );
        reads_back(0x126, &[(0, 0, Val::Null)]);
        reads_back(0x126, &[(0, 0, prefab.clone())]);
        let inner = EmbeddedEntity {
            kind: 0x36,
            id: 501,
            components: vec![(0x62, vec![0x1e])],
        };
        let mut bar = Body::new(wires::ABILITY_BAR).unwrap();
        bar.set(
            0,
            Val::List(vec![Val::Obj(
                Obj::new()
                    .with(0, Val::Entity(inner.clone()))
                    .with(1, Val::Int(1)),
            )]),
        )
        .unwrap();
        let outer = EmbeddedEntity {
            kind: 0x4e,
            id: 500,
            components: vec![(wires::ABILITY_BAR, bar.encode())],
        };
        let pointer = reads_back(0x126, &[(0, 0, Val::Entity(outer.clone()))]);
        let view = ComponentView::parse(0x126, &pointer).unwrap();
        assert_eq!(view.embedded(), [outer.clone(), inner.clone()]);
        assert_eq!(embedded(&view.get(0, 0).unwrap()), [outer, inner]);

        // The ability bar's slots have no class: their fields read by wire type; a slot of two
        // sections reads as one.
        let mut two = Obj::new().with(0, Val::Null).with(1, Val::Int(2));
        two.put(1, 3, Val::Int(5));
        let slots = Val::List(vec![
            Val::Obj(Obj::new().with(0, prefab).with(1, Val::Int(1))),
            Val::Obj(two),
        ]);
        reads_back(wires::ABILITY_BAR, &[(0, 0, slots)]);

        // An entity of two components.
        let mut transform = Body::new(wires::TRANSFORM).unwrap();
        transform
            .set(0, Val::Floats(vec![10.5, 40.0, -3.5]))
            .unwrap();
        let mut entity = EntityBuilder::new(0x58, 640_001);
        entity
            .push(&transform)
            .push_raw(wires::HEALTH, health.clone());
        let blob = entity.assemble();
        let view = EntityView::parse(&blob).unwrap();
        assert_eq!((view.kind(), view.id()), (0x58, 640_001));
        assert_eq!(
            view.wires().collect::<Vec<_>>(),
            [wires::TRANSFORM, wires::HEALTH]
        );
        assert_eq!(
            view.component(wires::TRANSFORM).unwrap().get(0, 0),
            Some(Val::Floats(vec![10.5, 40.0, -3.5]))
        );
        assert_eq!(
            view.component(wires::HEALTH).unwrap().field(22),
            Some(Val::F64(1234.5))
        );
        assert!(view.component(wires::STATS).is_none());
        assert!(view.components().iter().all(|c| c.notes().is_empty()));
    }

    #[test]
    fn delta_forms_parse_and_write_back() {
        let hide: Vec<u8> = [&HIDE_MASK_VECTOR[..], &[0x12, 0x08, 0x1e]].concat();
        // The class form of a bought class: 0x14 f2 = 3 and f4, 18 entries, entry 3 = 1
        // (`owned_class_component`, which builds it in code).
        let owned = [0x20, 0x06, 0xbe, 0x04, 0xa0, 0x02, 0x34, 0x02, 0x08, 0x1e];
        let forms: [(u64, &[u8]); 8] = [
            (wires::EQUIPMENT, &hide),
            (wires::STATS, &SLOW_ON),
            (wires::STATS, &SLOW_OFF),
            (wires::BEHAVIOUR, &AI_IDLE),
            (wires::BEHAVIOUR, &AI_CHASE),
            (wires::BEHAVIOUR, &AI_RETURN),
            (wires::BEHAVIOUR, &AI_DEAD),
            (wires::CLASS, &owned),
        ];
        // Each form reads to its end as a delta and writes back to its bytes.
        for (wire, body) in forms {
            let doc = binfab::parse_sections_delta(body);
            assert!(doc.is_complete(), "{wire:#x}: {doc}");
            assert_eq!(binfab::encode_document(&doc), body, "{wire:#x}");
            assert!(ComponentView::parse_delta(wire, body).is_ok());
        }
        // The full reader refuses the sparse forms, and takes the removal `06` of SLOW_OFF for
        // the header varint of an empty map.
        for body in [&hide[..], &SLOW_ON, &AI_CHASE, &AI_RETURN, &AI_DEAD, &owned] {
            assert!(binfab::parse_sections(body).failure.is_some());
        }
        assert!(ComponentView::parse(wires::EQUIPMENT, &hide).is_err());
        assert!(matches!(
            binfab::parse_sections(&SLOW_OFF)
                .root()
                .and_then(|r| r.get(1)),
            Some(Value::Map {
                header_extra: 6,
                ..
            })
        ));

        let delta = |wire, body| ComponentView::parse_delta(wire, body).unwrap();
        // The hide mask: element 0 of 53 set to 9.
        let mask = delta(wires::EQUIPMENT, &hide);
        assert_eq!(mask.notes(), []);
        assert_eq!(mask.get(0, 2), None);
        assert_eq!(
            mask.patch(0, 2),
            Some(Patch {
                count: 53,
                entries: vec![(0, Change::Update(Val::Int(9)))],
                removed: Vec::new(),
            })
        );
        // The slow: modifier 0 added as a fresh ModData, then removed.
        let modifier = Obj::new()
            .with(0, Val::Int(8))
            .with(1, Val::Int(4))
            .with(2, Val::F32(0.3))
            .with(3, Val::Str("npcmovement".into()))
            .with(4, Val::I64(-1))
            .with(5, Val::Int(51));
        let on = delta(wires::STATS, &SLOW_ON);
        assert_eq!(on.notes(), []);
        assert_eq!(
            on.patch(0, 1),
            Some(Patch {
                count: 1,
                entries: vec![(0, Change::Replace(Val::Obj(modifier)))],
                removed: Vec::new(),
            })
        );
        let off = delta(wires::STATS, &SLOW_OFF);
        assert_eq!(off.notes(), []);
        assert_eq!(
            off.patch(0, 1),
            Some(Patch {
                count: 0,
                entries: Vec::new(),
                removed: vec![0],
            })
        );
        // The AI states: the key in section 0 (never written by the client: reported), the
        // attack (2) and return (6) entries patched in place with an empty f1.
        let state = || Change::Update(Val::Obj(Obj::new().with(1, Val::Obj(Obj::new()))));
        for (body, key, patched) in [
            (&AI_IDLE[..], 1, &[][..]),
            (&AI_CHASE, 2, &[2][..]),
            (&AI_RETURN, 6, &[2, 6]),
            (&AI_DEAD, 4, &[2]),
        ] {
            let view = delta(wires::BEHAVIOUR, body);
            assert_eq!(view.notes(), [Note::NeverSent { section: 0, num: 0 }]);
            assert_eq!(view.get(0, 0), Some(Val::Int(key)));
            let patch = view.patch(1, 0);
            if patched.is_empty() {
                assert_eq!(patch, None);
                assert_eq!(view.fields(1), []);
            } else {
                assert_eq!(
                    patch,
                    Some(Patch {
                        count: 4,
                        entries: patched.iter().map(|k| (*k, state())).collect(),
                        removed: Vec::new(),
                    })
                );
            }
        }
        // The bought class: the active class whole, ownership patched.
        let class = delta(wires::CLASS, &owned);
        assert_eq!(class.notes(), []);
        assert_eq!(class.field(2), Some(Val::Int(3)));
        assert_eq!(
            class.patch(0, 4),
            Some(Patch {
                count: 18,
                entries: vec![(3, Change::Update(Val::Int(1)))],
                removed: Vec::new(),
            })
        );

        // As updates frame them: a chase (target, slow off, state) and the activation that
        // follows a mob's birth (s7-spawn-and-chat.md section 4.1: 0x58, 0x26, 0x0E, 0x76).
        let mut target = vec![0x86, 0x01];
        target.extend(4242u64.to_le_bytes());
        target.extend([0xa0, 0x02, 0x02, 0x1e]);
        let chase = [
            framed(wires::AI, &target),
            framed(wires::STATS, &SLOW_OFF),
            framed(wires::BEHAVIOUR, &AI_CHASE),
        ]
        .concat();
        let update = UpdateView::parse(&chase).unwrap();
        assert_eq!(
            update.wires().collect::<Vec<_>>(),
            [wires::AI, wires::STATS, wires::BEHAVIOUR]
        );
        let ai = update.component(wires::AI).unwrap();
        assert_eq!(ai.get(0, 8), Some(Val::I64(4242)));
        assert_eq!(ai.get(0, 18), Some(Val::Bool(true)));
        assert_eq!(
            update
                .component(wires::STATS)
                .unwrap()
                .patch(0, 1)
                .unwrap()
                .removed,
            [0]
        );
        let activation = [
            framed(wires::LOCOMOTION, &[0x00, 0x10, 0x1e, 0x1e]),
            framed(wires::GROUND, &[0x10, 0x00, 0x1e]),
            framed(wires::STATS, &SLOW_ON),
            framed(wires::BEHAVIOUR, &AI_IDLE),
        ]
        .concat();
        let update = UpdateView::parse(&activation).unwrap();
        assert_eq!(
            update.wires().collect::<Vec<_>>(),
            [
                wires::LOCOMOTION,
                wires::GROUND,
                wires::STATS,
                wires::BEHAVIOUR
            ]
        );
        assert_eq!(
            update.component(wires::GROUND).unwrap().get(0, 1),
            Some(Val::Int(0))
        );

        // A form-A spawn's deltas (made-up values, the forms of s7-spawn-and-chat.md section
        // 3.2): base stats 0 to 2 of 47 over the prefab's, and ability slot 0 of 16 built from
        // the prefab with an override.
        let mut stats = vec![0x3e, 0xf4, 0x05];
        for (index, value) in [(0u8, 6.0f32), (1, 6.0), (2, 500.0)] {
            stats.push((index << 4) | 4);
            stats.extend(value.to_le_bytes());
        }
        stats.extend([0x08, 0x1e]);
        assert_eq!(
            delta(wires::STATS, &stats).patch(0, 0),
            Some(Patch {
                count: 47,
                entries: vec![
                    (0, Change::Update(Val::F32(6.0))),
                    (1, Change::Update(Val::F32(6.0))),
                    (2, Change::Update(Val::F32(500.0))),
                ],
                removed: Vec::new(),
            })
        );
        let mut payload = vec![0x00, 26];
        payload.extend_from_slice(b"abilities/npc/made_up_bite");
        payload.extend([0x0e, 0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
        let mut slots = vec![0x3e, 0xae, 0x10, 0x04, 0x5e];
        varint::write_uleb(payload.len() as u64, &mut slots);
        slots.extend(&payload);
        slots.extend([0x10, 0x02, 0x1e, 0x08, 0x1e]);
        let view = delta(wires::ABILITY_SLOTS, &slots);
        assert_eq!(view.notes(), []);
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
        assert_eq!(
            view.patch(0, 0),
            Some(Patch {
                count: 16,
                entries: vec![(0, Change::Update(Val::Obj(slot)))],
                removed: Vec::new(),
            })
        );
        assert_eq!(
            binfab::encode_document(&binfab::parse_sections_delta(&slots)),
            slots
        );
    }

    #[test]
    fn unknown_components_and_never_sent_fields_are_reported() {
        // F2: the locomotion state and the AI state's key are never written by the client (flag
        // 0x1), and troved sends both: Body refuses them, the reader reads and reports them.
        let motion =
            ComponentView::parse_delta(wires::LOCOMOTION, &[0x00, 0x10, 0x1e, 0x1e]).unwrap();
        assert_eq!(motion.get(0, 0), Some(Val::Int(8)));
        assert_eq!(motion.notes(), [Note::NeverSent { section: 0, num: 0 }]);
        assert!(matches!(
            Body::new(wires::LOCOMOTION)
                .unwrap()
                .set_in(0, 0, Val::Int(8)),
            Err(BuildError::NeverSent { num: 0, .. })
        ));
        let idle = ComponentView::parse_delta(wires::BEHAVIOUR, &AI_IDLE).unwrap();
        assert_eq!(idle.notes(), [Note::NeverSent { section: 0, num: 0 }]);
        assert_eq!(idle.get(0, 0), Some(Val::Int(1)));
        // The schema names f0 in both sections: `field` does not choose.
        assert_eq!(idle.field(0), None);

        // A component the schema does not have (wire 0x4, registry index 2): read by wire type.
        let mut own = vec![0x1e, 0x28, 0x02, b'z', b'q', 0x36];
        own.extend(7i64.to_le_bytes());
        own.push(0x1e);
        let view = ComponentView::parse(0x4, &own).unwrap();
        assert_eq!(view.notes(), [Note::UnknownComponent]);
        assert!(view.def().is_none());
        assert_eq!(view.fields(0), []);
        assert_eq!(view.fields(1), [2, 3]);
        assert_eq!(view.get(1, 2), Some(Val::Str("zq".into())));
        assert_eq!(view.field(3), Some(Val::I64(7)));
        // The same bytes as the entity's own sections read against the player's entry: s1 f2 the
        // name, f3 the social id; nothing to report.
        let view = ComponentView::parse(wires::ENTITY, &own).unwrap();
        assert_eq!(view.notes(), []);
        assert!(view.def().is_some_and(|def| def.index.is_none()));
        assert_eq!(view.get(1, 2), Some(Val::Str("zq".into())));
        assert_eq!(view.field(3), Some(Val::I64(7)));
        // s0 f1 never travels: read and reported.
        let mut sent = vec![0x16];
        sent.extend(1.5f64.to_le_bytes());
        sent.extend([0x1e, 0x1e]);
        let view = ComponentView::parse(wires::ENTITY, &sent).unwrap();
        assert_eq!(view.notes(), [Note::NeverSent { section: 0, num: 1 }]);
        assert_eq!(view.get(0, 1), Some(Val::F64(1.5)));

        // In health: f22 as four bytes where its type takes eight (read as a float), f3 the
        // class does not have, and a second section past the class's one.
        let mut odd = vec![0xe4, 0x02];
        odd.extend(10.0f32.to_le_bytes());
        odd.extend([0x30, 0x02, 0x1e, 0x00, 0x02, 0x1e]);
        let view = ComponentView::parse(wires::HEALTH, &odd).unwrap();
        assert_eq!(
            view.notes(),
            [
                Note::Mistyped {
                    section: 0,
                    num: 22
                },
                Note::UnknownField { section: 0, num: 3 },
                Note::ExtraSection(1),
            ]
        );
        assert_eq!(view.get(0, 22), Some(Val::F32(10.0)));
        assert_eq!(view.get(0, 3), Some(Val::Int(1)));
        assert_eq!(view.get(1, 0), Some(Val::Int(1)));
        // A class that reflects no field (0x6A) writes one END, which is not reported; a second
        // section is, and so is a field in the first.
        let notes = |body: &[u8]| ComponentView::parse(0x6a, body).unwrap().notes().to_vec();
        assert_eq!(notes(&[0x1e]), []);
        assert_eq!(notes(&[0x1e, 0x1e]), [Note::ExtraSection(1)]);
        assert_eq!(
            notes(&[0x00, 0x02, 0x1e]),
            [Note::UnknownField { section: 0, num: 0 }]
        );
        // A string that is not UTF-8, and a nested class field ModData does not have.
        let view = ComponentView::parse(0x5a, &[0x28, 0x02, 0xff, 0xfe, 0x1e]).unwrap();
        assert_eq!(view.notes(), [Note::Unreadable { section: 0, num: 2 }]);
        assert_eq!(view.get(0, 2), None);
        // 0x0E f1, a map of one ModData whose field 15 (token `f0 01`) the class does not have.
        let bytes = [
            0xce, 0x01, 0xae, 0x01, 0x00, 0x02, 0xf0, 0x01, 0x04, 0x1e, 0x08, 0x1e,
        ];
        let view = ComponentView::parse(wires::STATS, &bytes).unwrap();
        assert_eq!(view.notes(), [Note::Mistyped { section: 0, num: 1 }]);
        assert_eq!(
            view.get(0, 1),
            Some(Val::Map(vec![(
                0,
                Val::Obj(Obj::new().with(15, Val::Int(2)))
            )]))
        );

        // In an entity: the component the schema lacks is reported, the own sections and health
        // are not.
        let mut entity = EntityBuilder::new(0, 77);
        entity
            .push_raw(wires::ENTITY, own.clone())
            .push_raw(0x4, own.clone())
            .push_default(wires::HEALTH)
            .unwrap();
        let blob = entity.assemble();
        let view = EntityView::parse(&blob).unwrap();
        assert_eq!(view.component(wires::ENTITY).unwrap().notes(), []);
        assert_eq!(
            view.component(0x4).unwrap().notes(),
            [Note::UnknownComponent]
        );
        assert_eq!(view.component(wires::HEALTH).unwrap().notes(), []);

        // Bytes the grammar cannot read are an error, with where it stopped.
        assert!(matches!(
            ComponentView::parse(wires::HEALTH, &[0x00]),
            Err(ReadError::Body {
                wire: wires::HEALTH,
                failure: Failure {
                    kind: FailureKind::Truncated,
                    ..
                }
            })
        ));
        assert!(matches!(
            EntityView::parse(&[0x00, 0x02, 0x05]),
            Err(ReadError::Framing(_))
        ));
        assert_eq!(
            UpdateView::parse(&[0x02, 0x05, 0x1e]).err(),
            Some(ReadError::Framing(Failure {
                offset: 1,
                kind: FailureKind::LengthPastEnd(5)
            }))
        );
        assert!(matches!(
            UpdateView::parse(&[0x02, 0x01, 0x00]),
            Err(ReadError::Body { wire: 0x02, .. })
        ));
        assert_eq!(UpdateView::parse(&[]).map(|u| u.components().len()), Ok(0));
    }

    #[test]
    fn lenient_views_keep_a_body_that_does_not_read() {
        // An entity whose transform stops inside its position, between two bodies that read:
        // the strict view fails, the lenient one keeps the transform's bytes and no fields.
        let mut health = Body::new(wires::HEALTH).unwrap();
        health.set(22, Val::F64(1234.5)).unwrap();
        let cut = [0x0c, 0x34, 0x00, 0x00];
        let mut entity = EntityBuilder::new(0, 77);
        entity
            .push(&health)
            .push_raw(wires::TRANSFORM, cut.to_vec())
            .push_default(wires::LOCOMOTION)
            .unwrap();
        let blob = entity.assemble();
        assert!(matches!(
            EntityView::parse(&blob),
            Err(ReadError::Body {
                wire: wires::TRANSFORM,
                ..
            })
        ));
        let view = EntityView::parse_lenient(&blob).unwrap();
        assert_eq!((view.kind(), view.id()), (0, 77));
        assert_eq!(
            view.wires().collect::<Vec<_>>(),
            [wires::HEALTH, wires::TRANSFORM, wires::LOCOMOTION]
        );
        let transform = view.component(wires::TRANSFORM).unwrap();
        assert_eq!(transform.body(), cut);
        assert!(matches!(
            transform.notes(),
            [Note::Unread(Failure {
                kind: FailureKind::Truncated,
                ..
            })]
        ));
        assert!(transform.sections().is_empty());
        assert_eq!(transform.get(0, 0), None);
        assert_eq!(transform.fields(0), []);
        assert_eq!(
            view.component(wires::HEALTH).unwrap().field(22),
            Some(Val::F64(1234.5))
        );
        assert_eq!(view.component(wires::LOCOMOTION).unwrap().notes(), []);

        // A run read as deltas: the hide mask beside a stats body whose bytes run past its end
        // and a component the schema does not have that stops at once.
        let hide: Vec<u8> = [&HIDE_MASK_VECTOR[..], &[0x12, 0x08, 0x1e]].concat();
        let run = [
            framed(wires::EQUIPMENT, &hide),
            framed(wires::STATS, &[0x08, 0x1e]),
            framed(0x2f, &[0x00]),
        ]
        .concat();
        assert!(matches!(
            UpdateView::parse(&run),
            Err(ReadError::Body {
                wire: wires::STATS,
                ..
            })
        ));
        let update = UpdateView::parse_lenient(&run).unwrap();
        assert_eq!(
            update.wires().collect::<Vec<_>>(),
            [wires::EQUIPMENT, wires::STATS, 0x2f]
        );
        assert_eq!(
            update
                .component(wires::EQUIPMENT)
                .unwrap()
                .patch(0, 2)
                .map(|p| p.entries),
            Some(vec![(0, Change::Update(Val::Int(9)))])
        );
        let stats = update.component(wires::STATS).unwrap();
        assert!(matches!(
            stats.notes(),
            [Note::Unread(Failure {
                kind: FailureKind::LengthPastEnd(30),
                ..
            })]
        ));
        assert_eq!(stats.patch(0, 1), None);
        assert!(matches!(
            update.component(0x2f).unwrap().notes(),
            [Note::UnknownComponent, Note::Unread(_)]
        ));

        // What reads to its end reads the same either way.
        let mut target = vec![0x86, 0x01];
        target.extend(4242u64.to_le_bytes());
        target.extend([0xa0, 0x02, 0x02, 0x1e]);
        let whole = [
            framed(wires::AI, &target),
            framed(wires::BEHAVIOUR, &AI_CHASE),
        ]
        .concat();
        let strict = UpdateView::parse(&whole).unwrap();
        let lenient = UpdateView::parse_lenient(&whole).unwrap();
        assert_eq!(strict.components().len(), lenient.components().len());
        for (a, b) in strict.components().iter().zip(lenient.components()) {
            assert_eq!(
                (a.wire(), a.notes(), a.sections()),
                (b.wire(), b.notes(), b.sections())
            );
        }
        let mut entity = EntityBuilder::new(0x58, 9);
        entity.push(&health).push_default(wires::BEHAVIOUR).unwrap();
        let blob = entity.assemble();
        let strict = EntityView::parse(&blob).unwrap();
        let lenient = EntityView::parse_lenient(&blob).unwrap();
        assert_eq!((strict.kind(), strict.id()), (lenient.kind(), lenient.id()));
        for (a, b) in strict.components().iter().zip(lenient.components()) {
            assert_eq!(
                (a.wire(), a.notes(), a.sections()),
                (b.wire(), b.notes(), b.sections())
            );
        }

        // The framing must still parse.
        assert!(matches!(
            EntityView::parse_lenient(&[0x00, 0x02, 0x05]),
            Err(ReadError::Framing(_))
        ));
        assert_eq!(
            UpdateView::parse_lenient(&[0x02, 0x05, 0x1e]).err(),
            Some(ReadError::Framing(Failure {
                offset: 1,
                kind: FailureKind::LengthPastEnd(5)
            }))
        );
    }

    #[test]
    fn every_component_mockup_reads_as_its_class() {
        // The protocol map's mockups: a made-up body for every component class the exe
        // registers, from its field visitor (owner-only fields in, never-sent ones out).
        let fixtures = include_str!("../../trove-content/tests/fixtures/protomap/components.txt");
        let mut noted = Vec::new();
        let mut read = 0;
        for line in fixtures
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let (id, hex) = line.split_once(' ').expect("<wire> <hex>");
            let wire = u64::from_str_radix(id.trim_start_matches("0x"), 16).expect("wire");
            let body: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
                .collect();
            let view = ComponentView::parse(wire, &body).unwrap_or_else(|e| panic!("{id}: {e}"));
            noted.extend(view.notes().iter().map(|note| (wire, note.clone())));
            read += 1;
        }
        assert_eq!(read, 665);
        // The one difference: 0x1BC f26 maps names to `ItemLevel`, which the schema gives fields
        // 0 and 1 and the mockup a float field 2 besides.
        assert_eq!(
            noted,
            [(
                0x1bc,
                Note::Mistyped {
                    section: 0,
                    num: 26
                }
            )]
        );
    }

    /// A made-up world definition: its id, seed, cell seeds, level and spawn, and a scenario of
    /// one zone.
    fn world_definition() -> ObjectBuilder {
        let mut zone = ObjectBuilder::new("ScenarioObjective").unwrap();
        zone.set(0, Val::Str("$Zq_zone".into()))
            .unwrap()
            .set(3, Val::Ints(vec![2, 5]))
            .unwrap()
            .set(4, Val::Int(0))
            .unwrap()
            .set(11, Val::Color(0xff10_2030))
            .unwrap()
            .set(14, Val::Bool(false))
            .unwrap()
            .set(17, Val::List(vec![Val::Str("zq".into())]))
            .unwrap()
            .set(27, Val::List(Vec::new()))
            .unwrap();
        let mut scenario = ObjectBuilder::new("Scenario").unwrap();
        scenario
            .set(2, Val::List(vec![zone.into_val()]))
            .unwrap()
            .set(5, Val::Floats(vec![120.0, 120.0]))
            .unwrap()
            .set(10, Val::Int(12))
            .unwrap()
            .set(12, Val::F32(0.5))
            .unwrap()
            .set(19, Val::Str("$Zq_world".into()))
            .unwrap();
        let mut world = ObjectBuilder::new("class_14094d980").unwrap();
        world
            .set(0, Val::I64(-80_007))
            .unwrap()
            .set(4, Val::Int(-7))
            .unwrap()
            .set(8, scenario.into_val())
            .unwrap()
            .set(13, Val::Bool(true))
            .unwrap()
            .set(14, Val::Int(2))
            .unwrap()
            .set(15, Val::Ints(vec![10, -1, -20]))
            .unwrap();
        world
    }

    #[test]
    fn objects_of_nested_classes_read_back_as_built() {
        let world = world_definition();
        let bytes = world.encode();
        let view = ObjectView::parse("class_14094d980", &bytes).unwrap();
        assert_eq!(view.notes(), []);
        assert_eq!(view.class(), "class_14094d980");
        assert!(view.def().is_some());
        assert_eq!(view.bytes(), &bytes[..]);
        assert_eq!(view.fields(0), [0, 4, 8, 13, 14, 15]);
        for num in [0, 4, 8, 13, 14, 15] {
            assert_eq!(view.field(num).as_ref(), world.get(0, num), "f{num}");
        }
        assert_eq!(
            view.to_obj(),
            Some(world.into_val()).and_then(|v| match v {
                Val::Obj(obj) => Some(obj),
                _ => None,
            })
        );
        assert_eq!(binfab::encode_sections(view.sections()), bytes);
    }

    #[test]
    fn element_tags_the_client_refuses_are_noted() {
        let vector = |number: u64, element: Element| Field {
            number,
            value: Value::Vector {
                items: Vec::new(),
                element,
                header_extra: 0,
            },
        };
        let map = |number: u64, element: Element| Field {
            number,
            value: Value::Map {
                entries: Vec::new(),
                element,
                header_extra: 0,
            },
        };
        // Scenario f31 holds enums, f24 strings, f2 zones and f28 a map of objects: the client's
        // readers fail each under another tag (FACT, container_element).
        let wrong = Object {
            fields: vec![
                vector(2, Element::Scalar(0x0)),
                vector(24, Element::Scalar(0x0)),
                map(28, Element::Scalar(0x8)),
                vector(31, Element::Scalar(0x8)),
            ],
        };
        let bytes = binfab::encode_sections(&[wrong]);
        let view = ObjectView::parse("Scenario", &bytes).unwrap();
        let mistyped = |num| Note::Mistyped { section: 0, num };
        assert_eq!(
            view.notes(),
            [mistyped(2), mistyped(24), mistyped(28), mistyped(31)]
        );
        let right = Object {
            fields: vec![
                vector(2, Element::Composite(2)),
                vector(24, Element::Scalar(0x8)),
                map(28, Element::Composite(2)),
                vector(31, Element::Scalar(0x0)),
            ],
        };
        let bytes = binfab::encode_sections(&[right]);
        assert_eq!(ObjectView::parse("Scenario", &bytes).unwrap().notes(), []);
    }

    #[test]
    fn a_polymorphic_object_reads_as_the_class_its_f0_names() {
        // portaldata f29 with one requirement in the form the tree reader makes of the official
        // bytes: f0 the class's name, f1 the requirement's base section (empty), then its own
        // section's fields, f0 3 and f1 false, in the holder's first section, and the holder's
        // END closing an empty second one.
        let holder = |name: &'static [u8]| {
            Value::Sections(vec![
                Object {
                    fields: vec![
                        Field {
                            number: 0,
                            value: Value::Bytes(name),
                        },
                        Field {
                            number: 1,
                            value: Value::Object(Object { fields: Vec::new() }),
                        },
                        Field {
                            number: 0,
                            value: Value::Varint(6),
                        },
                        Field {
                            number: 1,
                            value: Value::Varint(0),
                        },
                    ],
                },
                Object { fields: Vec::new() },
            ])
        };
        let portal = |name: &'static [u8]| {
            binfab::encode_sections(&[Object {
                fields: vec![Field {
                    number: 29,
                    value: Value::Vector {
                        items: vec![holder(name)],
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                }],
            }])
        };
        let bytes = portal(b"ZoneRankPowerRank");
        let view = ObjectView::parse("portaldata", &bytes).unwrap();
        assert_eq!(view.notes(), []);
        let level = Obj {
            sections: vec![Vec::new(), vec![(0, Val::Int(3)), (1, Val::Bool(false))]],
        };
        let requirement = Val::Obj(
            Obj::new()
                .with(0, Val::Str("ZoneRankPowerRank".into()))
                .with(1, Val::Obj(level)),
        );
        assert_eq!(view.get(0, 29), Some(Val::List(vec![requirement.clone()])));
        // The builder writes the same bytes.
        let mut built = ObjectBuilder::new("portaldata").unwrap();
        built.set(29, Val::List(vec![requirement])).unwrap();
        assert_eq!(built.encode(), bytes);

        // Named a class of one section, the same holder does not fit: read as it came, noted.
        let bytes = portal(b"timepoint");
        let view = ObjectView::parse("portaldata", &bytes).unwrap();
        assert_eq!(
            view.notes(),
            [Note::Mistyped {
                section: 0,
                num: 29
            }]
        );
    }

    #[test]
    fn an_object_of_no_class_reads_by_its_wire_types() {
        let bytes = world_definition().encode();
        let view = ObjectView::parse("ZqNoSuchClass", &bytes).unwrap();
        assert_eq!(view.notes(), [Note::UnknownClass]);
        assert_eq!(view.get(0, 14), Some(Val::Int(2)));
        assert!(view.def().is_none());
        assert!(matches!(
            ObjectView::parse("Scenario", &bytes[..bytes.len() - 1]),
            Err(ReadError::Object { class, .. }) if class == "Scenario"
        ));
    }
}
