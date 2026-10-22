//! Other players as a client sees them: the entity of `WORLD_PLAYER_FULL_DATA` field 1,
//! rendered per player from the generic profile ([`OtherView`]), with the private components
//! cut to the stubs strangers carried ([`ComponentStubs`]).
//!
//! # What strangers' entities hold
//!
//! OBSERVED in the S1 golden (103-455: 138 `WORLD_PLAYER_FULL_DATA`, 90 players) and the s1b
//! golden (103-457: 11 messages, 7 players), counts only
//! (docs/research/showcase-profile-template.md section 7):
//!
//! - every entity has kind byte 0 and the own entity's component types in the own entity's order,
//!   the generic template's 130, plus 0x33c (one 1-byte body for all) last in about half of them;
//! - 13 types reach strangers with bodies that differ per player and that no three players share
//!   (0x00, 0x02, 0x194, 0x196, 0x1c0, 0x374, 0x50, 0xdc, 0x102, 0x1ac, 0x1cc, 0x0e, 0x354); the
//!   others are one body most or all of them share, private ones (inventories, collections,
//!   quests) a stub of 1 to 3 bytes;
//! - the ability bar 0x194 holds the class's ability entities, with the component sets of the own
//!   entity's; 0x00 lacks fields 21, 22, 26 and 28 of section 1; 0x02 lacks fields 5, 9, 11, 12
//!   and 21; 0x14 holds field 2 (the active class) and field 6 only, field 6 one value for all
//!   and the template's;
//! - the transform 0x2E has the own entity's fields.
//!
//! # The others' view
//!
//! [`OtherView::new`] builds, once, one part per component of the template, in the template's
//! order:
//!
//! | Component | Part | Per player |
//! |---|---|---|
//! | 0x00 name | the template's, in the strangers' fields ([`STRANGER_FIELDS`]) | the name, section 1 field 2 |
//! | 0x02 health | the template's, in the strangers' fields | the current health, field 22 |
//! | 0x14 class | the template's fields 2 and 6 | the active class, field 2 |
//! | 0x2E transform | the template's | the position (field 0), velocity 0 (field 1), the facing (field 6) |
//! | 0x194 ability bar | the template's | the ability ids the player's own entity got |
//! | any other | the template's body when it is one of the stubs of its type, else the type's modal stub, else the template's body | the entity id in own-id copies, ability ids in embedded entities (template bodies only) |
//!
//! Types strangers carry that the template lacks (0x33c) are left out: the stub file does not
//! say where they go, and the own entity lacks them too. Without a stub file every component is
//! the template's form. INFERRED throughout: that the real client takes this entity is unknown
//! until it shows one (capture D1 of docs/showcase.md gives the 103-457 bodies).
//!
//! # Stub file, `troveps-component-stubs/1`
//!
//! Written by `trovecap entity-census` (format in crates/trove-tools/src/entitycensus.rs): JSON
//! lines, a `meta` line, `stub` lines `{component, body (base64), modal, …}` and an `end` line.
//! The stubs are bodies at least three strangers carried byte for byte, so they hold no one
//! person's data; the file still comes from private captures, so it is read in place and
//! described by counts only.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use trove_content::binfab::{self, Element, Entity, Field, Value};

use super::captured::{HEALTH_COMPONENT, decode_base64, json_problem, parse_line};
use super::profile::{
    self, OwnIds, PlayerProfile, ProfileTemplate, parse_complete, with_class, with_name,
};
use crate::protocol;

/// The format name of the stub file's `meta` record.
pub const STUBS_FORMAT: &str = "troveps-component-stubs/1";

/// Largest stub file read (the S1 file is about 60 KiB).
const MAX_STUB_FILE: u64 = 16 << 20;
/// Most stubs (S1: 189), and most bytes of stub bodies together.
const MAX_STUBS: usize = 4096;
const MAX_STUB_BYTES: usize = 8 << 20;

/// The name component: section 1, field 2 is the name.
const NAME_COMPONENT: u64 = 0x00;
/// The class component: field 2 the active class.
const CLASS_COMPONENT: u64 = 0x14;
/// The transform: field 0 the position, 1 the velocity, 6 the facing.
const TRANSFORM_COMPONENT: u64 = 0x2E;
const POSITION_FIELD: u64 = 0;
const VELOCITY_FIELD: u64 = 1;
const ROTATION_FIELD: u64 = 6;
/// The health: field 22 the current health, an `f64`.
const HEALTH_FIELD: u64 = 22;
/// The ability bar.
const ABILITY_BAR: u64 = 0x194;

/// Where strangers' bodies of a rendered component carry fewer fields than the own entity's:
/// `(component, section, the fields they carry)`; the section's other fields are left out, the
/// other sections kept whole. OBSERVED in all 149 strangers' entities of S1 and s1b (module docs).
pub const STRANGER_FIELDS: &[(u64, usize, &[u64])] = &[
    (
        NAME_COMPONENT,
        1,
        &[0, 1, 2, 3, 4, 11, 12, 15, 18, 19, 20, 24, 25, 29],
    ),
    (
        HEALTH_COMPONENT,
        0,
        &[6, 15, 16, 18, 20, 22, 23, 24, 25, 26, 28],
    ),
    (CLASS_COMPONENT, 0, &[2, 6]),
];

/// Why a stub file cannot be used. Descriptions hold the path, line numbers, component types and
/// counts only.
#[derive(Debug, thiserror::Error)]
pub enum ComponentStubsError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-component-stubs/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What a stub file holds, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ComponentStubsSummary {
    /// Component types with stubs.
    pub types: usize,
    /// Stubs in all.
    pub stubs: usize,
    /// Their body bytes.
    pub bytes: u64,
}

impl fmt::Display for ComponentStubsSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} stubs of {} component types, {} bytes",
            self.stubs, self.types, self.bytes
        )
    }
}

/// The component stubs of a `troveps-component-stubs/1` file (module docs), read once by
/// [`ComponentStubs::load`]. `Debug` gives counts only.
pub struct ComponentStubs {
    /// Per component type, every stub body, the modal one first.
    stubs: BTreeMap<u64, Vec<Vec<u8>>>,
    summary: ComponentStubsSummary,
}

impl fmt::Debug for ComponentStubs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentStubs")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct TypeOnly {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct StubsMeta {
    format: String,
}

#[derive(Deserialize)]
struct StubLine {
    component: u64,
    body: String,
    #[serde(default)]
    modal: bool,
}

#[derive(Deserialize)]
struct StubsEnd {
    stubs: usize,
    bytes: u64,
}

impl ComponentStubs {
    /// Reads a stub file written by `trovecap entity-census`.
    ///
    /// # Errors
    ///
    /// [`ComponentStubsError::Io`] when the file cannot be read; [`ComponentStubsError::Format`]
    /// when it is not a complete `troveps-component-stubs/1` file (no end record, counts that
    /// disagree with it, a type with stubs but no modal one or two), is larger than 16 MiB, or
    /// holds more than 4096 stubs or 8 MiB of bodies.
    pub fn load(path: &Path) -> Result<Self, ComponentStubsError> {
        let io = |source| ComponentStubsError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| ComponentStubsError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_STUB_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_STUB_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_STUB_FILE)).lines().enumerate();
        let mut next = || -> Result<Option<(usize, String)>, ComponentStubsError> {
            match lines.next() {
                None => Ok(None),
                Some((n, line)) => line.map(|line| Some((n + 1, line))).map_err(io),
            }
        };
        let (_, first) = next()?.ok_or_else(|| bad("empty file".to_owned()))?;
        let kind: TypeOnly = serde_json::from_str(&first)
            .map_err(|e| bad(format!("line 1: {}", json_problem(&e))))?;
        if kind.kind != "meta" {
            return Err(bad("line 1: not a meta record".to_owned()));
        }
        let meta: StubsMeta =
            parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.format != STUBS_FORMAT {
            return Err(bad(format!("not a {STUBS_FORMAT} file")));
        }
        let mut stubs: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
        let mut modal: BTreeMap<u64, bool> = BTreeMap::new();
        let mut summary = ComponentStubsSummary::default();
        let mut ended = false;
        while let Some((n, line)) = next()? {
            if line.trim().is_empty() {
                continue;
            }
            if ended {
                return Err(bad(format!("line {n}: a record after the end record")));
            }
            let kind: TypeOnly = serde_json::from_str(&line)
                .map_err(|e| bad(format!("line {n}: {}", json_problem(&e))))?;
            match kind.kind.as_str() {
                "stub" => {
                    let record: StubLine =
                        parse_line(&line, "stub").map_err(|e| bad(format!("line {n}: {e}")))?;
                    let component = record.component;
                    if summary.stubs >= MAX_STUBS {
                        return Err(bad(format!("more than {MAX_STUBS} stubs")));
                    }
                    if record.body.len() / 4 * 3 > MAX_STUB_BYTES {
                        return Err(bad(format!(
                            "line {n}: the stub of component {component:#x} is too large"
                        )));
                    }
                    let body = decode_base64(&record.body).ok_or_else(|| {
                        bad(format!(
                            "line {n}: the stub of component {component:#x} is not valid base64"
                        ))
                    })?;
                    summary.bytes += body.len() as u64;
                    if summary.bytes > MAX_STUB_BYTES as u64 {
                        return Err(bad(format!(
                            "the stubs up to line {n} hold more than {} MiB",
                            MAX_STUB_BYTES >> 20
                        )));
                    }
                    summary.stubs += 1;
                    let list = stubs.entry(component).or_default();
                    let has_modal = modal.entry(component).or_default();
                    if record.modal {
                        if *has_modal {
                            return Err(bad(format!(
                                "line {n}: a second modal stub of component {component:#x}"
                            )));
                        }
                        *has_modal = true;
                        list.insert(0, body);
                    } else {
                        list.push(body);
                    }
                }
                "end" => {
                    let end: StubsEnd =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.stubs != summary.stubs || end.bytes != summary.bytes {
                        return Err(bad(format!(
                            "the end record counts {} stubs and {} bytes, the file holds {} and {}",
                            end.stubs, end.bytes, summary.stubs, summary.bytes
                        )));
                    }
                    ended = true;
                }
                _ => return Err(bad(format!("line {n}: unknown record type"))),
            }
        }
        if !ended {
            return Err(bad("no end record: the file is incomplete".to_owned()));
        }
        if let Some((component, _)) = modal.iter().find(|(_, has)| !**has) {
            return Err(bad(format!(
                "component {component:#x} has stubs but no modal one"
            )));
        }
        summary.types = stubs.len();
        Ok(Self { stubs, summary })
    }

    /// What the file holds, by counts.
    #[must_use]
    pub fn summary(&self) -> &ComponentStubsSummary {
        &self.summary
    }

    /// The stubs of `component`, the modal one first; empty when it has none.
    #[must_use]
    pub fn of(&self, component: u64) -> &[Vec<u8>] {
        self.stubs.get(&component).map_or(&[], Vec::as_slice)
    }
}

/// Why an [`OtherView`] cannot be built from a template. Holds fixed text and component types.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the others' view of the profile template: {0}")]
pub struct OtherViewError(String);

/// What an [`OtherView`] holds, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OtherViewSummary {
    /// Components of the entity.
    pub components: usize,
    /// Of them, the ones troved writes per player (name, health, class, transform).
    pub rendered: usize,
    /// The template's body (the ability bar among them).
    pub from_template: usize,
    /// A stub of the stub file.
    pub from_stubs: usize,
    /// Entities embedded in the template bodies: each player's own entity's ids.
    pub embedded: usize,
    /// Whether a stub file was given.
    pub stub_file: bool,
}

impl fmt::Display for OtherViewSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} components: {} written per player, {} the template's, {} stubs; {} embedded \
             entities",
            self.components, self.rendered, self.from_template, self.from_stubs, self.embedded
        )?;
        if !self.stub_file {
            write!(f, " (no stub file: every component in the template's form)")?;
        }
        Ok(())
    }
}

/// One component of the others' view.
enum Part {
    /// The name component; the name goes in per player.
    Name(Vec<u8>),
    /// The health component; the current health goes in per player.
    Health(Vec<u8>),
    /// The class component; the active class goes in per player.
    Class(Vec<u8>),
    /// The transform; position, velocity and facing go in per player.
    Transform(Vec<u8>),
    /// A template body with the captured own id at `own_fixed64` and `embedded` entities whose
    /// ids are the player's from `first_id` on.
    Template {
        body: Vec<u8>,
        own_fixed64: Vec<usize>,
        embedded: usize,
        first_id: usize,
    },
    /// The same bytes for every player: a stub, or a template body without per-player places.
    Fixed(Vec<u8>),
}

/// The entity other players get of a player (module docs), built once from the generic profile
/// and the stub file. `Debug` gives counts only.
pub struct OtherView {
    kind: u8,
    components: Vec<(u64, Part)>,
    summary: OtherViewSummary,
}

impl fmt::Debug for OtherView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtherView")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

impl OtherView {
    /// The others' view of `template`, with the private components cut to `stubs` (module docs).
    ///
    /// # Errors
    ///
    /// [`OtherViewError`] when a component troved writes per player (name, health, class,
    /// transform) holds the captured own id or embedded entities, or loses its place (the name
    /// slot, the active class, the position) in the strangers' form.
    pub fn new(
        template: &ProfileTemplate,
        stubs: Option<&ComponentStubs>,
    ) -> Result<Self, OtherViewError> {
        let mut summary = OtherViewSummary {
            stub_file: stubs.is_some(),
            ..OtherViewSummary::default()
        };
        let mut components = Vec::with_capacity(template.components.len());
        let mut first_id = 0;
        for component in &template.components {
            let kind = component.kind;
            let rendered = matches!(
                kind,
                NAME_COMPONENT | HEALTH_COMPONENT | CLASS_COMPONENT | TRANSFORM_COMPONENT
            );
            if rendered && (component.embedded > 0 || !component.own_fixed64.is_empty()) {
                return Err(OtherViewError(format!(
                    "component {kind:#x} holds the captured own id or embedded entities"
                )));
            }
            let lost = |what: &str| OtherViewError(format!("component {kind:#x} loses {what}"));
            let template_part = || {
                if component.embedded == 0 && component.own_fixed64.is_empty() {
                    Part::Fixed(component.body.clone())
                } else {
                    Part::Template {
                        body: component.body.clone(),
                        own_fixed64: component.own_fixed64.clone(),
                        embedded: component.embedded,
                        first_id,
                    }
                }
            };
            let part = match kind {
                NAME_COMPONENT => {
                    let body =
                        strangers_form(kind, &component.body).ok_or_else(|| lost("its form"))?;
                    with_name(&body, "").ok_or_else(|| lost("the name slot"))?;
                    Part::Name(body)
                }
                HEALTH_COMPONENT => Part::Health(
                    strangers_form(kind, &component.body).ok_or_else(|| lost("its form"))?,
                ),
                CLASS_COMPONENT => {
                    let body =
                        strangers_form(kind, &component.body).ok_or_else(|| lost("its form"))?;
                    with_class(&body, 0, &[]).ok_or_else(|| lost("the active class"))?;
                    Part::Class(body)
                }
                TRANSFORM_COMPONENT => {
                    with_motion(&component.body, [0.0; 3], 0.0)
                        .ok_or_else(|| lost("the position"))?;
                    Part::Transform(component.body.clone())
                }
                ABILITY_BAR => template_part(),
                _ => {
                    let stubs = stubs.map_or(&[][..], |stubs| stubs.of(kind));
                    match stubs.first() {
                        Some(modal) if !stubs.contains(&component.body) => {
                            Part::Fixed(modal.clone())
                        }
                        _ => template_part(),
                    }
                }
            };
            match &part {
                Part::Name(_) | Part::Health(_) | Part::Class(_) | Part::Transform(_) => {
                    summary.rendered += 1;
                }
                Part::Template { embedded, .. } => {
                    summary.from_template += 1;
                    summary.embedded += embedded;
                }
                Part::Fixed(body) if *body == component.body => summary.from_template += 1,
                Part::Fixed(_) => summary.from_stubs += 1,
            }
            first_id += component.embedded;
            components.push((kind, part));
        }
        summary.components = components.len();
        Ok(Self {
            kind: template.kind,
            components,
            summary,
        })
    }

    /// What the view holds, by counts.
    #[must_use]
    pub fn summary(&self) -> &OtherViewSummary {
        &self.summary
    }

    /// The entity of `player` with `ids` (module docs): `[kind][zigzag id][uleb length]
    /// [components]`, for `WORLD_PLAYER_FULL_DATA` field 1 ([`protocol::player_full_data_of`]).
    /// `ids` are the ids its own entity got, so that every client names its abilities alike.
    #[must_use]
    pub fn render(&self, player: &PlayerProfile, ids: &OwnIds) -> Vec<u8> {
        let components = self
            .components
            .iter()
            .map(|(kind, part)| (*kind, render_part(part, player, ids)))
            .collect();
        binfab::assemble_entity(&Entity {
            kind: self.kind,
            id: i64::try_from(ids.entity).unwrap_or(i64::MAX),
            components,
        })
    }

    /// What a switch to `class` changes of the view, as `(component, body)` pairs for an entity
    /// update: the ability bar with `ids` when the view has one (the template's, whatever the
    /// class), then the class component with `class` active, in the order of the official
    /// update's leading components (0x194 before 0x14, s1-gameplay-messages section 4.3). `None`
    /// when the view has no class component.
    #[must_use]
    pub fn class_change(&self, class: i64, ids: &OwnIds) -> Option<Vec<(u64, Vec<u8>)>> {
        let player = PlayerProfile::new("", class, [0.0; 3]);
        let class = self.body(CLASS_COMPONENT, &player, ids)?;
        let mut components = Vec::with_capacity(2);
        if let Some(bar) = self.body(ABILITY_BAR, &player, ids) {
            components.push((ABILITY_BAR, bar));
        }
        components.push((CLASS_COMPONENT, class));
        Some(components)
    }

    /// The body of component `kind` for `player` with `ids`; `None` when the view has none.
    fn body(&self, kind: u64, player: &PlayerProfile, ids: &OwnIds) -> Option<Vec<u8>> {
        let (_, part) = self.components.iter().find(|(k, _)| *k == kind)?;
        Some(render_part(part, player, ids))
    }
}

/// One part for `player` with `ids`; a per-player place that cannot be written leaves the part
/// as built (each was checked at [`OtherView::new`]).
fn render_part(part: &Part, player: &PlayerProfile, ids: &OwnIds) -> Vec<u8> {
    match part {
        Part::Name(body) => with_name(body, &player.name).unwrap_or_else(|| body.clone()),
        Part::Class(body) => {
            with_class(body, player.active_class, &[]).unwrap_or_else(|| body.clone())
        }
        Part::Transform(body) => {
            with_motion(body, player.position, player.facing).unwrap_or_else(|| body.clone())
        }
        Part::Health(body) => player
            .health
            .and_then(|health| with_health(body, health))
            .unwrap_or_else(|| body.clone()),
        Part::Template {
            body,
            own_fixed64,
            embedded,
            first_id,
        } => {
            let mut body = body.clone();
            for at in own_fixed64 {
                body[*at..*at + 8].copy_from_slice(&ids.entity.to_le_bytes());
            }
            if *embedded == 0 {
                return body;
            }
            let mut fresh = ids
                .embedded
                .iter()
                .skip(*first_id)
                .take(*embedded)
                .map(|id| i64::try_from(*id).unwrap_or(i64::MAX));
            let mut next = || fresh.next();
            profile::renumber(&body, &mut next, 0).unwrap_or(body)
        }
        Part::Fixed(body) => body.clone(),
    }
}

/// `body` in the strangers' fields of its type ([`STRANGER_FIELDS`]); `None` when it does not
/// parse completely.
fn strangers_form(kind: u64, body: &[u8]) -> Option<Vec<u8>> {
    let mut doc = parse_complete(body)?;
    for (component, section, keep) in STRANGER_FIELDS {
        if *component != kind {
            continue;
        }
        if let Some(section) = doc.sections.get_mut(*section) {
            section.fields.retain(|field| keep.contains(&field.number));
        }
    }
    Some(binfab::encode_document(&doc))
}

/// A fixed array of `f32`s.
fn f32_array(values: &[f32]) -> Value<'static> {
    Value::FixedArray {
        items: values.iter().map(|v| Value::Fixed32(v.to_bits())).collect(),
        element: Element::Scalar(4),
    }
}

/// The transform with `position` in field 0, a velocity of 0 in field 1 when it has one, and the
/// facing `yaw` as the quaternion of [`protocol::yaw_quaternion`] in field 6 (added in field order
/// when missing); `None` without three `f32` in field 0.
fn with_motion(body: &[u8], position: [f32; 3], yaw: f32) -> Option<Vec<u8>> {
    let mut doc = parse_complete(body)?;
    let root = doc.sections.first_mut()?;
    let three_f32 = |value: &Value<'_>| {
        matches!(value, Value::FixedArray { items, .. }
            if items.len() == 3 && items.iter().all(|item| matches!(item, Value::Fixed32(_))))
    };
    let mut placed = false;
    let mut turned = false;
    for field in &mut root.fields {
        match field.number {
            POSITION_FIELD if three_f32(&field.value) => {
                field.value = f32_array(&position);
                placed = true;
            }
            VELOCITY_FIELD if three_f32(&field.value) => field.value = f32_array(&[0.0; 3]),
            ROTATION_FIELD => {
                field.value = f32_array(&protocol::yaw_quaternion(yaw));
                turned = true;
            }
            _ => {}
        }
    }
    if !placed {
        return None;
    }
    if !turned {
        let at = root
            .fields
            .iter()
            .position(|field| field.number > ROTATION_FIELD)
            .unwrap_or(root.fields.len());
        root.fields.insert(
            at,
            Field {
                number: ROTATION_FIELD,
                value: f32_array(&protocol::yaw_quaternion(yaw)),
            },
        );
    }
    Some(binfab::encode_document(&doc))
}

/// The health component with `health` in field 22; `None` without an `f64` there or for a
/// health that is not finite.
fn with_health(body: &[u8], health: f64) -> Option<Vec<u8>> {
    if !health.is_finite() {
        return None;
    }
    let mut doc = parse_complete(body)?;
    let field = doc
        .sections
        .iter_mut()
        .flat_map(|section| section.fields.iter_mut())
        .find(|field| field.number == HEALTH_FIELD)?;
    let Value::Fixed64(value) = &mut field.value else {
        return None;
    };
    *value = health.to_bits();
    Some(binfab::encode_document(&doc))
}

/// A synthetic stub file for tests: made-up bodies, never captured ones.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::world::content::spawns::testing::base64;

    /// The lines of a stub file holding `stubs` (component, body, modal).
    pub(crate) fn lines(stubs: &[(u64, Vec<u8>, bool)]) -> Vec<String> {
        let mut lines = vec![format!(
            r#"{{"type":"meta","format":"{STUBS_FORMAT}","created_utc":"2026-10-21T00:00:00Z","tool":"synthetic","source":{{}},"min_players":3,"counts":{{}}}}"#
        )];
        let mut bytes = 0;
        for (component, body, modal) in stubs {
            bytes += body.len();
            lines.push(format!(
                r#"{{"type":"stub","component":{component},"size":{},"players":3,"of":3,"modal":{modal},"own_identical":false,"body":"{}"}}"#,
                body.len(),
                base64(body)
            ));
        }
        lines.push(format!(
            r#"{{"type":"end","stubs":{},"bytes":{bytes}}}"#,
            stubs.len()
        ));
        lines
    }

    /// Writes `lines` to a file in a new temporary directory.
    pub(crate) fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.component-stubs.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        (dir, path)
    }

    /// A loaded stub file of `stubs`.
    pub(crate) fn stubs(stubs: &[(u64, Vec<u8>, bool)]) -> ComponentStubs {
        let (_dir, path) = write(&lines(stubs));
        ComponentStubs::load(&path).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::super::profile::embedded_ids;
    use super::super::profile::testing as template;
    use super::testing::*;
    use super::*;

    const MARKER: &[u8] = b"zq.template.marker.others";

    /// The synthetic template's components, with fields strangers do not carry added to the name
    /// (section 1, field 21), the health (field 5) and the class (fields 6 and 13 besides the
    /// levels), and a full transform (fields 0, 1, 3 and 6).
    fn components() -> Vec<(u64, Vec<u8>)> {
        let field = |number, value| Field { number, value };
        let mut components = template::components(MARKER);
        for (kind, body) in &mut components {
            let mut doc = binfab::parse_sections(body);
            match *kind {
                NAME_COMPONENT => doc.sections[1].fields.push(field(21, Value::Varint(9))),
                HEALTH_COMPONENT => doc.sections[0]
                    .fields
                    .insert(0, field(5, Value::Fixed32(1.5f32.to_bits()))),
                CLASS_COMPONENT => {
                    doc.sections[0].fields.push(field(6, Value::Varint(2)));
                    doc.sections[0].fields.push(field(13, Value::Varint(4)));
                }
                TRANSFORM_COMPONENT => {
                    doc.sections[0].fields = vec![
                        field(0, f32_array(&[1.0, 2.0, 3.0])),
                        field(1, f32_array(&[0.0, -9.8, 0.0])),
                        field(3, Value::Fixed32(0)),
                        field(6, f32_array(&[0.0, 0.0, 0.0, 1.0])),
                    ];
                }
                _ => continue,
            }
            *body = binfab::encode_document(&doc);
        }
        components
    }

    fn template_with(components: &[(u64, Vec<u8>)]) -> ProfileTemplate {
        let (_dir, path) = template::write(&template::file_lines(components, true));
        ProfileTemplate::load(&path).unwrap()
    }

    /// Stubs: 0x30 (holds the own id in the template) and 0x84 cut to strangers' stubs, a stub of
    /// 0x14 that the class's rendering ignores, one of 0x33c the template lacks, and 0x84's
    /// second stub, which the test sets to the template's body where it wants it kept.
    fn stub_list() -> Vec<(u64, Vec<u8>, bool)> {
        vec![
            (0x14, vec![0x20, 0x08, 0x1e], true),
            (0x30, vec![0x1e], true),
            (0x84, vec![0x00, 0x01, 0x1e], true),
            (0x33c, vec![0x1e], true),
        ]
    }

    fn player() -> PlayerProfile {
        PlayerProfile::new("Zq Other", 6, [10.5, 90.0, -3.25])
            .facing(1.5)
            .with_health(Some(617.25))
    }

    fn ids() -> OwnIds {
        OwnIds {
            entity: 4242,
            embedded: vec![8_001, 8_002, 8_003],
        }
    }

    fn body<'e>(entity: &'e Entity<&[u8]>, kind: u64) -> &'e [u8] {
        entity.component(kind).unwrap()
    }

    fn numbers(body: &[u8], section: usize) -> Vec<u64> {
        let doc = parse_complete(body).unwrap();
        doc.sections[section]
            .fields
            .iter()
            .map(|f| f.number)
            .collect()
    }

    #[test]
    fn the_view_writes_the_players_values_in_the_strangers_form() {
        let template = template_with(&components());
        let view = OtherView::new(&template, Some(&stubs(&stub_list()))).unwrap();
        let blob = view.render(&player(), &ids());
        let entity = binfab::parse_entity(&blob).unwrap();
        assert_eq!((entity.kind, entity.id), (0, 4242));

        // The template's components in its order; 0x33c, which it lacks, left out.
        let kinds: Vec<u64> = entity.components.iter().map(|(k, _)| *k).collect();
        assert_eq!(kinds, [0x00, 0x02, 0x14, 0x2e, 0x194, 0x30, 0x84]);
        for (kind, body) in &entity.components {
            assert!(parse_complete(body).is_some(), "{kind:#x} parses");
        }

        // The name, in the strangers' fields of section 1.
        let name = parse_complete(body(&entity, 0x00)).unwrap();
        assert_eq!(
            name.sections[1].get(2).unwrap().as_bytes(),
            Some(&b"Zq Other"[..])
        );
        assert_eq!(numbers(body(&entity, 0x00), 1), [1, 2]);
        // The class: fields 2 and 6 only, the player's class.
        let class = parse_complete(body(&entity, 0x14)).unwrap();
        assert_eq!(class.root().unwrap().get(2).unwrap().as_zigzag(), Some(6));
        assert_eq!(numbers(body(&entity, 0x14), 0), [2, 6]);
        // The health: the current one, field 5 left out.
        assert_eq!(
            super::super::captured::component_health(body(&entity, 0x02)),
            Some(617.25)
        );
        assert_eq!(numbers(body(&entity, 0x02), 0), [22]);
        // The transform: position, no velocity, the facing.
        let transform = parse_complete(body(&entity, 0x2e)).unwrap();
        let root = transform.root().unwrap();
        let floats = |n: u64| -> Vec<f32> {
            root.items(n)
                .unwrap()
                .iter()
                .map(|v| v.as_f32().unwrap())
                .collect()
        };
        assert_eq!(floats(0), [10.5, 90.0, -3.25]);
        assert_eq!(floats(1), [0.0; 3]);
        assert_eq!(floats(6), protocol::yaw_quaternion(1.5));
        assert!(root.get(3).is_some(), "other fields stay");

        // The ability bar: the ids the own entity got.
        assert_eq!(
            embedded_ids(body(&entity, 0x194)),
            Some(vec![8_001, 8_002, 8_003])
        );
        // 0x30 and 0x84 are the strangers' stubs: the template's own-id copy and its marker go.
        assert_eq!(body(&entity, 0x30), [0x1e]);
        assert_eq!(body(&entity, 0x84), [0x00, 0x01, 0x1e]);
        assert!(!blob.windows(MARKER.len()).any(|w| w == MARKER));
        assert!(
            !blob
                .windows(8)
                .any(|w| w == template::CAPTURED_OWN.to_le_bytes())
        );

        let summary = view.summary();
        assert_eq!(
            (
                summary.components,
                summary.rendered,
                summary.from_template,
                summary.from_stubs,
                summary.embedded
            ),
            (7, 4, 1, 2, 3)
        );
        let text = format!("{summary} {view:?}");
        assert!(text.contains("7 components"), "{text}");
        assert!(!text.contains("zq."), "{text}");
    }

    #[test]
    fn a_template_body_that_strangers_carry_stays_and_keeps_its_own_ids() {
        let components = components();
        let owner = components
            .iter()
            .find(|(k, _)| *k == 0x30)
            .unwrap()
            .1
            .clone();
        let kept = components
            .iter()
            .find(|(k, _)| *k == 0x84)
            .unwrap()
            .1
            .clone();
        // 0x84's template body is one of its stubs (not the modal one); 0x30 has none.
        let mut list: Vec<_> = stub_list()
            .into_iter()
            .filter(|(k, ..)| *k != 0x30)
            .collect();
        list.push((0x84, kept.clone(), false));
        let template = template_with(&components);
        let view = OtherView::new(&template, Some(&stubs(&list))).unwrap();
        let entity_blob = view.render(&player(), &ids());
        let entity = binfab::parse_entity(&entity_blob).unwrap();
        assert_eq!(body(&entity, 0x84), kept.as_slice());
        // 0x30 is the template's, with the player's entity id in its own-id copy.
        let rendered = body(&entity, 0x30);
        assert_eq!(rendered.len(), owner.len());
        assert_eq!(&rendered[1..9], &4242u64.to_le_bytes());
        assert_eq!(view.summary().from_stubs, 0);
    }

    #[test]
    fn without_stubs_every_component_is_the_templates_form() {
        let template = template_with(&components());
        let view = OtherView::new(&template, None).unwrap();
        let summary = view.summary();
        assert_eq!((summary.from_stubs, summary.stub_file), (0, false));
        assert!(summary.to_string().contains("no stub file"));
        let blob = view.render(&player(), &ids());
        let entity = binfab::parse_entity(&blob).unwrap();
        assert_eq!(entity.components.len(), 7);
        assert_eq!(&body(&entity, 0x30)[1..9], &4242u64.to_le_bytes());
        // The template's health when the player has none.
        let still = view.render(&PlayerProfile::new("x", 1, [0.0; 3]), &ids());
        let entity = binfab::parse_entity(&still).unwrap();
        assert_eq!(
            super::super::captured::component_health(body(&entity, 0x02)),
            Some(template::HEALTH)
        );
    }

    #[test]
    fn the_bar_and_class_of_a_class_update_match_the_view() {
        let template = template_with(&components());
        let view = OtherView::new(&template, Some(&stubs(&stub_list()))).unwrap();
        let change = view.class_change(9, &ids()).unwrap();
        let blob = view.render(&player().facing(0.0), &ids());
        let entity = binfab::parse_entity(&blob).unwrap();
        // The bar first, as the entity carries it with the player's ids; then the class
        // component in the strangers' fields, with the class.
        let kinds: Vec<u64> = change.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [0x194, 0x14]);
        assert_eq!(change[0].1, body(&entity, 0x194));
        let doc = parse_complete(&change[1].1).unwrap();
        assert_eq!(doc.root().unwrap().get(2).unwrap().as_zigzag(), Some(9));
        assert_eq!(numbers(&change[1].1, 0), [2, 6]);
        // A view without an ability bar: the class alone.
        let barless: Vec<_> = components()
            .into_iter()
            .filter(|(kind, _)| *kind != 0x194)
            .collect();
        let view = OtherView::new(&template_with(&barless), None).unwrap();
        let alone = view.class_change(9, &ids()).unwrap();
        assert_eq!(
            alone.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
            [0x14]
        );
    }

    #[test]
    fn a_rendered_component_with_per_player_ids_is_refused() {
        let mut components = components();
        // The captured own id inside the name component.
        let name = components.iter_mut().find(|(k, _)| *k == 0x00).unwrap();
        let mut doc = binfab::parse_sections(&name.1);
        doc.sections[0].fields.push(Field {
            number: 7,
            value: Value::Fixed64(template::CAPTURED_OWN),
        });
        name.1 = binfab::encode_document(&doc);
        let template = template_with(&components);
        let error = OtherView::new(&template, None).unwrap_err().to_string();
        assert!(
            error.contains("component 0x0 holds the captured own id"),
            "{error}"
        );
        // The strangers' form keeps the name slot.
        assert!(STRANGER_FIELDS[0].2.contains(&2));
    }

    #[test]
    fn unusable_stub_files_are_refused_without_their_content() {
        let good = lines(&stub_list());
        let refused = |lines: Vec<String>, expected: &str| {
            let (_dir, path) = write(&lines);
            let error = ComponentStubs::load(&path).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        };
        let mut lines = good.clone();
        lines.pop();
        refused(lines, "no end record");
        let mut lines = good.clone();
        lines[0] = lines[0].replace(STUBS_FORMAT, "troveps-component-stubs/9");
        refused(lines, "not a troveps-component-stubs/1 file");
        let mut lines = good.clone();
        lines[2] = lines[2].replace(r#""modal":true"#, r#""modal":false"#);
        refused(lines, "component 0x30 has stubs but no modal one");
        let mut lines = good.clone();
        lines.insert(2, lines[2].clone());
        refused(lines, "line 4: a second modal stub of component 0x30");
        let mut lines = good.clone();
        let end = lines.len() - 1;
        lines[end] = lines[end].replace(r#""stubs":4"#, r#""stubs":3"#);
        refused(lines, "the end record counts 3 stubs");
        let mut lines = good;
        lines[1] = lines[1].replace(r#""body":""#, r#""body":"!"#);
        refused(
            lines,
            "line 2: the stub of component 0x14 is not valid base64",
        );

        let loaded = stubs(&stub_list());
        assert_eq!(loaded.summary().types, 4);
        assert_eq!(loaded.summary().stubs, 4);
        assert_eq!(loaded.of(0x84), [vec![0x00, 0x01, 0x1e]]);
        assert!(loaded.of(0x99).is_empty());
        assert!(format!("{loaded:?}").contains("stubs: 4"));
    }
}
