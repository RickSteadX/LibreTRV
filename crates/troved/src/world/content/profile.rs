//! The generic profile: a scrubbed own entity, rendered for each player ([`ProfileTemplate`]).
//!
//! `trovecap profile-template` scrubs the owner's captured own entity into a template (format
//! `troveps-profile-template/1`, documented in crates/trove-tools/src/profiletemplate.rs and
//! crates/trove-tools/src/scrub.rs): one JSON line per component with its body, the offsets of the
//! captured own id as eight little-endian bytes in it (`own_fixed64`), and the ids of the entities
//! embedded in its kind-5 pointers (`pointer_ids`: in the ability bar 0x194, the abilities, depth
//! first in document order). [`ProfileTemplate::render_own`] writes a player's own entity from
//! it, for `WORLD_LOCAL_PLAYER_LOADED` field 2:
//!
//! | Place | Value |
//! |---|---|
//! | entity header and every `own_fixed64` offset | the player's entity id |
//! | each embedded entity's header | a fresh id from troved's entity counter, in `pointer_ids` order |
//! | component 0x00, section 1, field 2 (empty in the template) | the player's display name |
//! | component 0x14, field 2 | the active class (wire number) |
//! | component 0x14, field 4, per-class levels (INFERRED) | 1 for every owned class still at 0 |
//! | component 0x2E, field 0 | the position |
//!
//! Everything else stays as the template has it, health included: component 0x02 field 22 is the
//! maximum ([`ProfileTemplate::max_health`]). The places are found by structure through the binfab
//! grammar (trove-content), never by offset, and [`ProfileTemplate::load`] refuses a template
//! where one is missing.
//!
//! The file is derived from the owner's profile: troved only reads it, and `Debug`,
//! [`ProfileTemplateSummary`] and every error describe it by counts, component types and line
//! numbers. The starter class is never printed.

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use trove_content::binfab::{self, Document, Entity, Object, Pointer, Value};
use trove_content::varint;

use super::captured::{
    HEALTH_COMPONENT, component_health, decode_base64, json_problem, parse_line,
};

/// The format name of the template's `meta` record.
pub const FORMAT: &str = "troveps-profile-template/1";

/// Largest template file read (the s1b template is about 100 KiB; a whole own entity about
/// 500 KB).
const MAX_FILE: u64 = 16 << 20;
/// Most components (the own entity of s1b has 130).
const MAX_COMPONENTS: usize = 1024;
/// Largest component body, and all bodies together.
const MAX_BODY: usize = 4 << 20;
const MAX_BYTES: usize = 8 << 20;
/// Most embedded entities, and most copies of the own id, in all components together.
const MAX_EMBEDDED: usize = 4096;
const MAX_OWN_COPIES: usize = 4096;
/// Embedded entities are followed this deep, as trovecap's scan follows them.
const MAX_EMBED_DEPTH: usize = 8;

/// The per-class vectors of the class component have one entry per class of the exe's enum.
const CLASS_COUNT: usize = 18;

/// The name component: field 2 of its second section is the character name.
const NAME_COMPONENT: u64 = 0x00;
const NAME_SECTION: usize = 1;
const NAME_FIELD: u64 = 2;
/// The class progression: field 2 the active class (zigzag), field 0 the per-class levels and
/// field 4 per class zigzag 1 when the class is owned (FACT, docs/research/protocol-map/symptom.md
/// section 4).
const CLASS_COMPONENT: u64 = 0x14;
const ACTIVE_CLASS_FIELD: u64 = 2;
const LEVEL_FIELD: u64 = 0;
const OWNED_FIELD: u64 = 4;
/// The transform: field 0 the position, three `f32`.
const TRANSFORM_COMPONENT: u64 = 0x2E;
const POSITION_FIELD: u64 = 0;

/// Why a template cannot be used. Descriptions hold the path, line numbers, component types and
/// counts only.
#[derive(Debug, thiserror::Error)]
pub enum ProfileTemplateError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-profile-template/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What a loaded template holds, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProfileTemplateSummary {
    /// Components of the own entity.
    pub components: usize,
    /// Their body bytes.
    pub bytes: u64,
    /// Entities embedded in them (the abilities of the ability bar): each player's get fresh
    /// ids.
    pub embedded: usize,
    /// Copies of the captured own id as eight bytes: each player's get its entity id.
    pub own_id_copies: usize,
    /// Whether trovecap scrubbed every component (`false` for a `--keep` variant, which keeps
    /// parts of the owner's profile and is for loopback tests only).
    pub scrubbed: bool,
    /// The scrub policy's version.
    pub policy_version: u32,
}

impl fmt::Display for ProfileTemplateSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} components, {} bytes, {} embedded entities, {} copies of the own id, ",
            self.components, self.bytes, self.embedded, self.own_id_copies
        )?;
        if self.scrubbed {
            write!(f, "scrubbed (policy {})", self.policy_version)
        } else {
            write!(
                f,
                "NOT scrubbed (a --keep variant, policy {}: loopback only)",
                self.policy_version
            )
        }
    }
}

/// A player as its own entity shows it ([`ProfileTemplate::render_own`]), and as the other
/// players see it ([`super::OtherView::render`]). `Debug` leaves the name and the health out.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct PlayerProfile {
    /// The in-game name (the account's display name); empty leaves the template's empty slot.
    pub name: String,
    /// The active class's wire number (crate::world::classes).
    pub active_class: i64,
    /// The wire numbers of the classes the player owns, the active one included.
    pub owned_classes: Vec<i64>,
    /// Where the player stands.
    pub position: [f32; 3],
    /// Its facing, a yaw in radians (the others' view writes it; the own entity keeps the
    /// template's).
    pub facing: f32,
    /// Its current health, for the others' view; `None` keeps the template's.
    pub health: Option<f64>,
}

impl PlayerProfile {
    /// A player named `name` in class `active_class` (a wire number), owning that class only,
    /// at `position`, facing yaw 0, with the template's health.
    #[must_use]
    pub fn new(name: impl Into<String>, active_class: i64, position: [f32; 3]) -> Self {
        Self {
            name: name.into(),
            active_class,
            owned_classes: vec![active_class],
            position,
            facing: 0.0,
            health: None,
        }
    }

    /// This profile facing `yaw` (radians).
    #[must_use]
    pub fn facing(mut self, yaw: f32) -> Self {
        self.facing = yaw;
        self
    }

    /// This profile with `health` as its current health (`None`: the template's).
    #[must_use]
    pub fn with_health(mut self, health: Option<f64>) -> Self {
        self.health = health;
        self
    }

    /// This profile owning `owned` (wire numbers) besides its active class.
    #[must_use]
    pub fn with_owned(mut self, owned: impl IntoIterator<Item = i64>) -> Self {
        for class in owned {
            if !self.owned_classes.contains(&class) {
                self.owned_classes.push(class);
            }
        }
        self
    }
}

impl fmt::Debug for PlayerProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerProfile")
            .field("name_chars", &self.name.chars().count())
            .field("active_class", &self.active_class)
            .field("owned_classes", &self.owned_classes.len())
            .field("position", &self.position)
            .field("facing", &self.facing)
            .field("health", &self.health.map(|_| "given"))
            .finish()
    }
}

/// The ids of a player's own entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnIds {
    /// The player's entity id.
    pub entity: u64,
    /// Fresh ids for the entities its components embed, in the template's order
    /// ([`ProfileTemplate::embedded`] of them); a missing one keeps the template's id.
    pub embedded: Vec<u64>,
}

/// One component of the template.
pub(super) struct TemplateComponent {
    pub(super) kind: u64,
    pub(super) body: Vec<u8>,
    /// Offsets of the captured own id as eight little-endian bytes in `body`.
    pub(super) own_fixed64: Vec<usize>,
    /// How many entities `body` embeds.
    pub(super) embedded: usize,
}

/// The generic profile (module docs), read once by [`ProfileTemplate::load`].
pub struct ProfileTemplate {
    pub(super) kind: u8,
    pub(super) components: Vec<TemplateComponent>,
    starter_class: i64,
    captured_own: u64,
    max_health: Option<f64>,
    summary: ProfileTemplateSummary,
}

impl fmt::Debug for ProfileTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileTemplate")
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
struct MetaLine {
    format: String,
    scrubbed: bool,
    policy_version: u32,
    own_entity: u64,
    entity_kind: u8,
    starter_class: i64,
}

#[derive(Deserialize)]
struct ComponentLine {
    seq: usize,
    component: u64,
    body: String,
    #[serde(default)]
    own_fixed64: Vec<usize>,
    #[serde(default)]
    pointer_ids: Vec<i64>,
}

#[derive(Deserialize)]
struct EndLine {
    components: usize,
    bytes: u64,
}

impl ProfileTemplate {
    /// Reads a template written by `trovecap profile-template`.
    ///
    /// # Errors
    ///
    /// [`ProfileTemplateError::Io`] when the file cannot be read; [`ProfileTemplateError::Format`]
    /// when it is not a complete `troveps-profile-template/1` file (no `scrubbed` flag, no end
    /// record, counts that disagree with it), is larger than 16 MiB, holds more than 1024
    /// components or 8 MiB of bodies, a starter class outside the class enum, an own-id offset
    /// that does not hold the captured own id, embedded entity ids other than the body's, or
    /// lacks the name slot, the active class or the position.
    pub fn load(path: &Path) -> Result<Self, ProfileTemplateError> {
        let io = |source| ProfileTemplateError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| ProfileTemplateError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_FILE)).lines().enumerate();
        let mut next = || -> Result<Option<(usize, String)>, ProfileTemplateError> {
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
        let meta: MetaLine = parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.format != FORMAT {
            return Err(bad(format!("not a {FORMAT} file")));
        }
        if !usize::try_from(meta.starter_class).is_ok_and(|class| class < CLASS_COUNT) {
            return Err(bad(format!(
                "the starter class is not one of the {CLASS_COUNT} classes of the class enum"
            )));
        }
        let mut template = Self {
            kind: meta.entity_kind,
            components: Vec::new(),
            starter_class: meta.starter_class,
            captured_own: meta.own_entity,
            max_health: None,
            summary: ProfileTemplateSummary {
                scrubbed: meta.scrubbed,
                policy_version: meta.policy_version,
                ..ProfileTemplateSummary::default()
            },
        };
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
                "component" => {
                    let record: ComponentLine = parse_line(&line, "component")
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                    template
                        .add(record)
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                }
                "end" => {
                    let end: EndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.components != template.components.len()
                        || end.bytes != template.summary.bytes
                    {
                        return Err(bad(format!(
                            "the end record counts {} components and {} bytes, the file holds {} \
                             and {}",
                            end.components,
                            end.bytes,
                            template.components.len(),
                            template.summary.bytes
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
        template.check().map_err(bad)?;
        Ok(template)
    }

    /// Adds one component record.
    fn add(&mut self, record: ComponentLine) -> Result<(), String> {
        let kind = record.component;
        if record.seq != self.components.len() {
            return Err(format!(
                "component {kind:#x} is numbered {}, expected {}",
                record.seq,
                self.components.len()
            ));
        }
        if self.components.len() >= MAX_COMPONENTS {
            return Err(format!("more than {MAX_COMPONENTS} components"));
        }
        if record.body.len() / 4 * 3 > MAX_BODY {
            return Err(format!(
                "component {kind:#x} is larger than {} MiB",
                MAX_BODY >> 20
            ));
        }
        let body = decode_base64(&record.body)
            .ok_or_else(|| format!("component {kind:#x}: the body is not valid base64"))?;
        let bytes = self.summary.bytes + body.len() as u64;
        if bytes > MAX_BYTES as u64 {
            return Err(format!(
                "the components up to here hold more than {} MiB",
                MAX_BYTES >> 20
            ));
        }
        let own = self.captured_own.to_le_bytes();
        if record
            .own_fixed64
            .iter()
            .any(|at| body.get(*at..at.saturating_add(8)) != Some(&own[..]))
        {
            return Err(format!(
                "component {kind:#x}: an own-id offset that does not hold the captured own id"
            ));
        }
        let embedded = match embedded_ids(&body) {
            Some(ids) => ids,
            None if record.pointer_ids.is_empty() => Vec::new(),
            None => {
                return Err(format!(
                    "component {kind:#x} lists embedded entities but does not parse completely"
                ));
            }
        };
        if embedded != record.pointer_ids {
            return Err(format!(
                "component {kind:#x}: the embedded entity ids are not the ones its body holds"
            ));
        }
        self.summary.embedded += embedded.len();
        self.summary.own_id_copies += record.own_fixed64.len();
        if self.summary.embedded > MAX_EMBEDDED || self.summary.own_id_copies > MAX_OWN_COPIES {
            return Err(format!(
                "more than {MAX_EMBEDDED} embedded entities or copies of the own id"
            ));
        }
        if kind == HEALTH_COMPONENT && self.max_health.is_none() {
            self.max_health = component_health(&body);
        }
        self.summary.bytes = bytes;
        self.summary.components += 1;
        self.components.push(TemplateComponent {
            kind,
            body,
            own_fixed64: record.own_fixed64,
            embedded: embedded.len(),
        });
        Ok(())
    }

    /// The places [`ProfileTemplate::render_own`] writes must be there, and the class component
    /// must name the starter.
    fn check(&self) -> Result<(), String> {
        let body = |kind: u64| {
            self.components
                .iter()
                .find(|c| c.kind == kind)
                .map(|c| c.body.as_slice())
                .ok_or_else(|| format!("no component {kind:#x}"))
        };
        if with_name(body(NAME_COMPONENT)?, "").is_none() {
            return Err(format!(
                "component {NAME_COMPONENT:#x} has no name at section {NAME_SECTION}, field \
                 {NAME_FIELD}"
            ));
        }
        let class = body(CLASS_COMPONENT)?;
        if active_class(class) != Some(self.starter_class)
            || with_class(class, self.starter_class, &[]).is_none()
        {
            return Err(format!(
                "component {CLASS_COMPONENT:#x} does not name the meta record's starter class \
                 in field {ACTIVE_CLASS_FIELD}"
            ));
        }
        if with_position(body(TRANSFORM_COMPONENT)?, [0.0; 3]).is_none() {
            return Err(format!(
                "component {TRANSFORM_COMPONENT:#x} has no position in field {POSITION_FIELD}"
            ));
        }
        Ok(())
    }

    /// What the template holds, by counts.
    #[must_use]
    pub fn summary(&self) -> &ProfileTemplateSummary {
        &self.summary
    }

    /// Whether trovecap scrubbed every component (module docs of trove-tools'
    /// `profiletemplate`): `false` for a `--keep` variant.
    #[must_use]
    pub fn is_scrubbed(&self) -> bool {
        self.summary.scrubbed
    }

    /// The starter class's wire number: the class the captured entity was in, whose ability bar
    /// the template keeps. Never printed.
    #[must_use]
    pub fn starter_class(&self) -> i64 {
        self.starter_class
    }

    /// The captured own entity's id, which the template's `own_fixed64` offsets held and the
    /// shared entry it was written with names in its meta record.
    #[must_use]
    pub fn captured_own(&self) -> u64 {
        self.captured_own
    }

    /// How many entities the components embed: each rendering needs as many fresh ids
    /// ([`OwnIds::embedded`]).
    #[must_use]
    pub fn embedded(&self) -> usize {
        self.summary.embedded
    }

    /// The health the own entity gives the player, field 22 of the health component 0x02 as
    /// captured (the scrub keeps it): the player's maximum. `None` when it has none that is
    /// finite and positive.
    #[must_use]
    pub fn max_health(&self) -> Option<f64> {
        self.max_health
    }

    /// The own entity of `profile` with `ids` (module docs), in the framing of
    /// `WORLD_LOCAL_PLAYER_LOADED` field 2: `[kind][zigzag id][uleb length][components]`.
    #[must_use]
    pub fn render_own(&self, profile: &PlayerProfile, ids: &OwnIds) -> Vec<u8> {
        let entity_id = i64::try_from(ids.entity).unwrap_or(i64::MAX);
        let mut fresh = ids
            .embedded
            .iter()
            .map(|id| i64::try_from(*id).unwrap_or(i64::MAX));
        let mut next_id = || fresh.next();
        let mut components = Vec::with_capacity(self.components.len());
        for component in &self.components {
            let mut body = component.body.clone();
            for at in &component.own_fixed64 {
                body[*at..*at + 8].copy_from_slice(&ids.entity.to_le_bytes());
            }
            let edited = match component.kind {
                NAME_COMPONENT => with_name(&body, &profile.name),
                CLASS_COMPONENT => with_class(&body, profile.active_class, &profile.owned_classes),
                TRANSFORM_COMPONENT => with_position(&body, profile.position),
                _ => None,
            };
            if let Some(edited) = edited {
                body = edited;
            }
            if component.embedded > 0
                && let Some(renumbered) = renumber(&body, &mut next_id, 0)
            {
                body = renumbered;
            }
            components.push((component.kind, body));
        }
        binfab::assemble_entity(&Entity {
            kind: self.kind,
            id: entity_id,
            components,
        })
    }
}

/// A complete parse of a body that writes back to the same bytes, or `None`.
pub(super) fn parse_complete(body: &[u8]) -> Option<Document<'_>> {
    let doc = binfab::parse_sections(body);
    (doc.is_complete() && binfab::encode_document(&doc) == body).then_some(doc)
}

/// The fields of `sections`, in order.
fn fields<'v, 'a>(sections: &'v [Object<'a>]) -> impl Iterator<Item = &'v Value<'a>> {
    sections
        .iter()
        .flat_map(|section| &section.fields)
        .map(|field| &field.value)
}

/// The values a composite holds, in document order.
fn children<'v, 'a>(value: &'v Value<'a>) -> Vec<&'v Value<'a>> {
    match value {
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter().collect(),
        Value::Tagged { object, .. } | Value::Object(object) => {
            object.fields.iter().map(|field| &field.value).collect()
        }
        Value::Sections(sections) => fields(sections).collect(),
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            entries.iter().map(|(_, value)| value).collect()
        }
        Value::StringMap { entries, .. } => entries.iter().map(|(_, value)| value).collect(),
        _ => Vec::new(),
    }
}

/// The values a composite holds, in document order, to change.
fn children_mut<'v, 'a>(value: &'v mut Value<'a>) -> Vec<&'v mut Value<'a>> {
    match value {
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter_mut().collect(),
        Value::Tagged { object, .. } | Value::Object(object) => object
            .fields
            .iter_mut()
            .map(|field| &mut field.value)
            .collect(),
        Value::Sections(sections) => sections
            .iter_mut()
            .flat_map(|section| &mut section.fields)
            .map(|field| &mut field.value)
            .collect(),
        Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
            entries.iter_mut().map(|(_, value)| value).collect()
        }
        Value::StringMap { entries, .. } => entries.iter_mut().map(|(_, value)| value).collect(),
        _ => Vec::new(),
    }
}

/// The ids of the entities embedded in `body`'s kind-5 pointers, depth first in document order
/// and inside embedded entities' components too: the order trovecap records as `pointer_ids`
/// (crates/trove-tools/src/scrub.rs). `None` when the body does not parse completely.
pub(super) fn embedded_ids(body: &[u8]) -> Option<Vec<i64>> {
    fn collect(value: &Value<'_>, ids: &mut Vec<i64>, depth: usize) {
        if let Value::Pointer(Pointer::Entity(entity)) = value {
            ids.push(entity.id);
            if depth < MAX_EMBED_DEPTH {
                for (_, body) in &entity.components {
                    if let Some(doc) = parse_complete(body) {
                        for value in fields(&doc.sections) {
                            collect(value, ids, depth + 1);
                        }
                    }
                }
            }
            return;
        }
        for child in children(value) {
            collect(child, ids, depth);
        }
    }
    let doc = parse_complete(body)?;
    let mut ids = Vec::new();
    for value in fields(&doc.sections) {
        collect(value, &mut ids, 0);
    }
    Some(ids)
}

/// `body` with every embedded entity's id taken from `fresh`, in the order of [`embedded_ids`];
/// an id `fresh` does not give stays. `None` when the body does not parse completely.
///
/// Two passes over the tree: the first writes each embedded entity anew (its id, then its
/// components with their own embedded entities renumbered) as the payload of its pointer; the
/// second puts those payloads in place, so that the pointers' lengths follow the new ids.
pub(super) fn renumber(
    body: &[u8],
    fresh: &mut dyn FnMut() -> Option<i64>,
    depth: usize,
) -> Option<Vec<u8>> {
    fn payloads(
        value: &Value<'_>,
        fresh: &mut dyn FnMut() -> Option<i64>,
        depth: usize,
        out: &mut Vec<Vec<u8>>,
    ) {
        if let Value::Pointer(Pointer::Entity(entity)) = value {
            let id = fresh().unwrap_or(entity.id);
            let components = entity
                .components
                .iter()
                .map(|(kind, body)| {
                    let body = if depth < MAX_EMBED_DEPTH {
                        renumber(body, fresh, depth + 1).unwrap_or_else(|| body.to_vec())
                    } else {
                        body.to_vec()
                    };
                    (*kind, body)
                })
                .collect();
            let mut payload = Pointer::ENTITY.to_vec();
            payload.extend(binfab::assemble_entity(&Entity {
                kind: entity.kind,
                id,
                components,
            }));
            out.push(payload);
            return;
        }
        for child in children(value) {
            payloads(child, fresh, depth, out);
        }
    }
    fn put<'a>(value: &mut Value<'a>, next: &mut std::slice::Iter<'a, Vec<u8>>) {
        if let Value::Pointer(pointer @ Pointer::Entity(_)) = value {
            if let Some(payload) = next.next() {
                // Written as `uleb length, payload`, as an entity pointer is.
                *pointer = Pointer::Other(payload);
            }
            return;
        }
        for child in children_mut(value) {
            put(child, next);
        }
    }
    let new = {
        let doc = parse_complete(body)?;
        let mut new = Vec::new();
        for value in fields(&doc.sections) {
            payloads(value, fresh, depth, &mut new);
        }
        new
    };
    if new.is_empty() {
        return Some(body.to_vec());
    }
    let mut doc = binfab::parse_sections(body);
    let mut next = new.iter();
    for section in &mut doc.sections {
        for field in &mut section.fields {
            put(&mut field.value, &mut next);
        }
    }
    Some(binfab::encode_document(&doc))
}

/// The name component with `name` in its name slot; `None` without the slot.
pub(super) fn with_name(body: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut doc = parse_complete(body)?;
    let field = doc
        .sections
        .get_mut(NAME_SECTION)?
        .fields
        .iter_mut()
        .find(|field| field.number == NAME_FIELD)?;
    let Value::Bytes(slot) = &mut field.value else {
        return None;
    };
    *slot = name.as_bytes();
    Some(binfab::encode_document(&doc))
}

/// The active class of a class component.
fn active_class(body: &[u8]) -> Option<i64> {
    parse_complete(body)?
        .root()?
        .get(ACTIVE_CLASS_FIELD)?
        .as_zigzag()
}

/// The class component with `class` active and each of `owned` and `class` marked owned, at level
/// 1 where its level is 0; `None` when the component has no active class in one section.
pub(super) fn with_class(body: &[u8], class: i64, owned: &[i64]) -> Option<Vec<u8>> {
    let mut doc = parse_complete(body)?;
    let [root] = doc.sections.as_mut_slice() else {
        return None;
    };
    for field in &mut root.fields {
        match (field.number, &mut field.value) {
            (ACTIVE_CLASS_FIELD, Value::Varint(value)) => *value = varint::zigzag(class),
            (ACTIVE_CLASS_FIELD, Value::Signed(value)) => *value = class,
            (ACTIVE_CLASS_FIELD, _) => return None,
            (LEVEL_FIELD | OWNED_FIELD, Value::Vector { items, .. })
                if items.len() == CLASS_COUNT =>
            {
                for owned in owned.iter().chain([&class]) {
                    if let Some(Value::Varint(value)) = usize::try_from(*owned)
                        .ok()
                        .and_then(|index| items.get_mut(index))
                        && *value == 0
                    {
                        *value = varint::zigzag(1);
                    }
                }
            }
            _ => {}
        }
    }
    root.get(ACTIVE_CLASS_FIELD)?;
    Some(binfab::encode_document(&doc))
}

/// The transform with `position` in field 0; `None` without three `f32` there.
pub(super) fn with_position(body: &[u8], position: [f32; 3]) -> Option<Vec<u8>> {
    let mut doc = parse_complete(body)?;
    let field = doc
        .sections
        .first_mut()?
        .fields
        .iter_mut()
        .find(|field| field.number == POSITION_FIELD)?;
    let Value::FixedArray { items, .. } = &mut field.value else {
        return None;
    };
    if items.len() != 3 || !items.iter().all(|item| matches!(item, Value::Fixed32(_))) {
        return None;
    }
    for (item, value) in items.iter_mut().zip(position) {
        *item = Value::Fixed32(value.to_bits());
    }
    Some(binfab::encode_document(&doc))
}

/// Synthetic templates for tests: made-up components in the binfab grammar, never captured bytes.
#[cfg(test)]
pub(crate) mod testing {
    use std::io::Write;

    use trove_content::binfab::{Element, Field};

    use super::*;
    use crate::world::content::spawns::testing::base64;

    /// The captured own id of the synthetic templates.
    pub(crate) const CAPTURED_OWN: u64 = 0x0102_0304_0506;
    /// Their starter class (a wire number).
    pub(crate) const STARTER: i64 = 1;
    /// Their health (f22 of 0x02).
    pub(crate) const HEALTH: f64 = 1234.5;
    /// The ids of their embedded entities: two abilities in the bar, the second with an
    /// embedded entity of its own.
    pub(crate) const ABILITY_IDS: [i64; 3] = [900_001, 900_002, 900_003];

    fn field(number: u64, value: Value<'static>) -> Field<'static> {
        Field { number, value }
    }

    fn object(fields: Vec<Field<'static>>) -> Object<'static> {
        Object { fields }
    }

    fn sections(sections: Vec<Object<'static>>) -> Vec<u8> {
        binfab::encode_sections(&sections)
    }

    fn ability(id: i64, path: &'static [u8], inner: Option<i64>) -> Value<'static> {
        let mut body = vec![field(0, Value::Bytes(path))];
        if let Some(inner) = inner {
            body.push(field(1, ability_ref(inner)));
        }
        let component = sections(vec![object(body)]);
        Value::Pointer(Pointer::Entity(Entity {
            kind: 0x58,
            id,
            components: vec![(0, Box::leak(component.into_boxed_slice()) as &[u8])],
        }))
    }

    fn ability_ref(id: i64) -> Value<'static> {
        let component = sections(vec![object(vec![field(3, Value::Varint(7))])]);
        Value::Pointer(Pointer::Entity(Entity {
            kind: 0x36,
            id,
            components: vec![(0x10, Box::leak(component.into_boxed_slice()) as &[u8])],
        }))
    }

    /// The components of a synthetic own entity, in order: name (empty slot), health, class
    /// progression (starter owned at level 1), transform, the ability bar, and one holding the captured
    /// own id as eight bytes at offset 1; plus `marker` as a string of a kept component.
    pub(crate) fn components(marker: &'static [u8]) -> Vec<(u64, Vec<u8>)> {
        let name = sections(vec![
            object(vec![field(0, Value::Varint(4))]),
            object(vec![
                field(1, Value::Varint(2)),
                field(2, Value::Bytes(b"")),
            ]),
        ]);
        let mut health = vec![0xe6, 0x02];
        health.extend(HEALTH.to_le_bytes());
        health.push(0x1e);
        let mut levels = vec![Value::Varint(0); CLASS_COUNT];
        levels[STARTER as usize] = Value::Varint(varint::zigzag(1));
        let per_class = |items: Vec<Value<'static>>| Value::Vector {
            items,
            element: Element::Scalar(0),
            header_extra: 0,
        };
        let class = sections(vec![object(vec![
            field(0, per_class(levels.clone())),
            field(2, Value::Varint(varint::zigzag(STARTER))),
            field(4, per_class(levels)),
        ])]);
        let transform = sections(vec![object(vec![field(
            0,
            Value::FixedArray {
                items: vec![Value::Fixed32(0); 3],
                element: Element::Scalar(4),
            },
        )])]);
        let bar = sections(vec![object(vec![field(
            1,
            Value::Vector {
                items: vec![
                    ability(ABILITY_IDS[0], b"abilities/zq_one", None),
                    ability(ABILITY_IDS[1], b"abilities/zq_two", Some(ABILITY_IDS[2])),
                    Value::Pointer(Pointer::Null),
                ],
                element: Element::Composite(5),
                header_extra: 0,
            },
        )])]);
        let mut owner = vec![0x06];
        owner.extend(CAPTURED_OWN.to_le_bytes());
        owner.push(0x1e);
        let kept = sections(vec![object(vec![field(0, Value::Bytes(marker))])]);
        vec![
            (0x00, name),
            (0x02, health),
            (0x14, class),
            (0x2e, transform),
            (0x194, bar),
            (0x30, owner),
            (0x84, kept),
        ]
    }

    /// The template file of `components`: meta, one line per component, end.
    pub(crate) fn file_lines(components: &[(u64, Vec<u8>)], scrubbed: bool) -> Vec<String> {
        let mut lines = vec![format!(
            r#"{{"type":"meta","format":"{FORMAT}","scrubbed":{scrubbed},"policy_version":1,"own_entity":{CAPTURED_OWN},"entity_kind":0,"starter_class":{STARTER},"keep":[],"counts":{{}}}}"#
        )];
        let mut bytes = 0;
        for (seq, (kind, body)) in components.iter().enumerate() {
            bytes += body.len();
            let own: Vec<String> = body
                .windows(8)
                .enumerate()
                .filter(|(_, w)| *w == CAPTURED_OWN.to_le_bytes())
                .map(|(at, _)| at.to_string())
                .collect();
            let ids: Vec<String> = embedded_ids(body)
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect();
            lines.push(format!(
                r#"{{"type":"component","seq":{seq},"component":{kind},"rule":"keep","reason":"synthetic","body":"{}","own_fixed64":[{}],"pointer_ids":[{}]}}"#,
                base64(body),
                own.join(","),
                ids.join(",")
            ));
        }
        lines.push(format!(
            r#"{{"type":"end","components":{},"bytes":{bytes}}}"#,
            components.len()
        ));
        lines
    }

    /// Writes `lines` to a file in a new temporary directory.
    pub(crate) fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.profile-template.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        (dir, path)
    }

    /// A loaded synthetic template.
    pub(crate) fn template(marker: &'static [u8]) -> ProfileTemplate {
        let (_dir, path) = write(&file_lines(&components(marker), true));
        ProfileTemplate::load(&path).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const MARKER: &[u8] = b"zq.template.marker.unit";

    fn load(lines: &[String]) -> Result<ProfileTemplate, ProfileTemplateError> {
        let (_dir, path) = write(lines);
        ProfileTemplate::load(&path)
    }

    fn component<'e>(entity: &'e Entity<&[u8]>, kind: u64) -> &'e [u8] {
        entity.component(kind).unwrap()
    }

    #[test]
    fn a_template_loads_with_its_counts() {
        let template = template(MARKER);
        let summary = template.summary();
        assert_eq!(summary.components, 7);
        assert_eq!(summary.embedded, 3);
        assert_eq!(summary.own_id_copies, 1);
        assert!(summary.scrubbed && template.is_scrubbed());
        assert_eq!(template.embedded(), 3);
        assert_eq!(template.starter_class(), STARTER);
        assert_eq!(template.captured_own(), CAPTURED_OWN);
        assert_eq!(template.max_health(), Some(HEALTH));
        let text = format!("{summary} {template:?}");
        assert!(text.contains("7 components"), "{text}");
        assert!(text.contains("3 embedded entities"), "{text}");
        assert!(!text.contains("zq.template"), "{text}");
    }

    #[test]
    fn render_own_writes_the_players_values_and_fresh_ability_ids() {
        let template = template(MARKER);
        let profile = PlayerProfile::new("Zq Player", 4, [10.5, 90.0, -3.25]).with_owned([1, 6]);
        let ids = OwnIds {
            entity: 77,
            embedded: vec![5_000, 5_001, 300],
        };
        let blob = template.render_own(&profile, &ids);
        let entity = binfab::parse_entity(&blob).unwrap();
        assert_eq!((entity.kind, entity.id), (0, 77));
        assert_eq!(entity.components.len(), 7);

        // The name, the class and its levels, the position.
        let name = parse_complete(component(&entity, 0x00)).unwrap();
        assert_eq!(
            name.sections[1].get(2).unwrap().as_bytes(),
            Some(&b"Zq Player"[..])
        );
        let class = parse_complete(component(&entity, 0x14)).unwrap();
        let root = class.root().unwrap();
        assert_eq!(root.get(2).unwrap().as_zigzag(), Some(4));
        // Levels (field 0) and the owned marker (field 4).
        for number in [0, 4] {
            let values: Vec<i64> = root
                .items(number)
                .unwrap()
                .iter()
                .map(|value| value.as_zigzag().unwrap())
                .collect();
            for (class, value) in values.iter().enumerate() {
                let owned = [1, 4, 6].contains(&class);
                assert_eq!(*value, i64::from(owned), "field {number}, class {class}");
            }
        }
        let transform = parse_complete(component(&entity, 0x2e)).unwrap();
        let position: Vec<f32> = transform
            .root()
            .unwrap()
            .items(0)
            .unwrap()
            .iter()
            .map(|v| v.as_f32().unwrap())
            .collect();
        assert_eq!(position, [10.5, 90.0, -3.25]);
        // The health stays the template's maximum.
        assert_eq!(component_health(component(&entity, 0x02)), Some(HEALTH));

        // The own id's copy and the ability ids.
        let owner = component(&entity, 0x30);
        assert_eq!(&owner[1..9], &77u64.to_le_bytes());
        assert!(!blob.windows(8).any(|w| w == CAPTURED_OWN.to_le_bytes()));
        assert_eq!(
            embedded_ids(component(&entity, 0x194)),
            Some(vec![5_000, 5_001, 300])
        );
        for old in ABILITY_IDS {
            let encoded = {
                let mut out = Vec::new();
                varint::write_uleb(varint::zigzag(old), &mut out);
                out
            };
            assert!(
                !component(&entity, 0x194)
                    .windows(encoded.len())
                    .any(|w| w == encoded),
                "template id {old} left"
            );
        }
        // Everything else as the template has it.
        let components = components(MARKER);
        assert_eq!(component(&entity, 0x84), components[6].1.as_slice());

        // Another player gets other ids; ids a caller did not give stay the template's.
        let other = template.render_own(
            &PlayerProfile::new("", STARTER, [0.0; 3]),
            &OwnIds {
                entity: 78,
                embedded: vec![6_000],
            },
        );
        let entity = binfab::parse_entity(&other).unwrap();
        assert_eq!(entity.id, 78);
        assert_eq!(
            embedded_ids(component(&entity, 0x194)),
            Some(vec![6_000, ABILITY_IDS[1], ABILITY_IDS[2]])
        );
        let name = parse_complete(component(&entity, 0x00)).unwrap();
        assert_eq!(name.sections[1].get(2).unwrap().as_bytes(), Some(&b""[..]));
    }

    #[test]
    fn renumbering_keeps_lengths_right_for_ids_of_any_size() {
        let template = template(MARKER);
        for ids in [
            vec![1, 2, 3],
            vec![u64::from(u32::MAX) * 1000, 70_000, 1 << 40],
        ] {
            let blob = template.render_own(
                &PlayerProfile::new("x", STARTER, [0.0; 3]),
                &OwnIds {
                    entity: 1 << 33,
                    embedded: ids.clone(),
                },
            );
            let entity = binfab::parse_entity(&blob).unwrap();
            let expected: Vec<i64> = ids.iter().map(|id| *id as i64).collect();
            assert_eq!(embedded_ids(component(&entity, 0x194)), Some(expected));
        }
    }

    #[test]
    fn unusable_templates_are_refused_without_their_content() {
        let good = file_lines(&components(MARKER), true);
        let refused = |lines: Vec<String>, expected: &str| {
            let error = load(&lines).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("zq.template"), "{error}");
        };
        let mut lines = good.clone();
        lines.pop();
        refused(lines, "no end record");

        let mut lines = good.clone();
        lines[0] = lines[0].replace(FORMAT, "troveps-profile-template/9");
        refused(lines, "not a troveps-profile-template/1 file");

        let mut lines = good.clone();
        lines[0] = lines[0].replace(r#""scrubbed":true,"#, "");
        refused(lines, "line 1: not a meta record");

        let mut lines = good.clone();
        lines[0] = lines[0].replace(r#""starter_class":1"#, r#""starter_class":18"#);
        refused(lines, "the starter class is not one of the 18 classes");

        // The class component names another class than the meta record.
        let mut lines = good.clone();
        lines[0] = lines[0].replace(r#""starter_class":1"#, r#""starter_class":2"#);
        refused(lines, "does not name the meta record's starter class");

        let mut lines = good.clone();
        let end = lines.len() - 1;
        lines[end] = lines[end].replace(r#""components":7"#, r#""components":6"#);
        refused(lines, "the end record counts 6 components");

        let mut lines = good.clone();
        lines[6] = lines[6].replace(r#""own_fixed64":[1]"#, r#""own_fixed64":[2]"#);
        refused(lines, "line 7: component 0x30: an own-id offset");

        let mut lines = good.clone();
        lines[5] = lines[5].replace("900001,", "900009,");
        refused(lines, "line 6: component 0x194: the embedded entity ids");

        let mut lines = good.clone();
        lines[2] = lines[2].replace(r#""seq":1"#, r#""seq":3"#);
        refused(lines, "line 3: component 0x2 is numbered 3, expected 1");

        // A template without the places render_own writes.
        for missing in [0x00, 0x14, 0x2e] {
            let components: Vec<(u64, Vec<u8>)> = components(MARKER)
                .into_iter()
                .filter(|(kind, _)| *kind != missing)
                .collect();
            refused(
                file_lines(&components, true),
                &format!("no component {missing:#x}"),
            );
        }
        let mut components = components(MARKER);
        components[3].1 = binfab::encode_sections(&[Object::default()]);
        refused(file_lines(&components, true), "has no position");

        // An unscrubbed variant loads, and says so.
        let template = load(&file_lines(&testing::components(MARKER), false)).unwrap();
        assert!(!template.is_scrubbed());
        assert!(template.summary().to_string().contains("NOT scrubbed"));
    }

    #[test]
    fn debug_of_a_profile_leaves_the_name_out() {
        let text = format!("{:?}", PlayerProfile::new("Zqnamemarker", 3, [0.0; 3]));
        assert!(!text.contains("Zqnamemarker"), "{text}");
        assert!(text.contains("name_chars: 12"), "{text}");
    }
}
