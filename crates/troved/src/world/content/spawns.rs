//! How the official server brought mobs into being, replayed for an admin's `!spawn`
//! ([`SpawnTemplates`]).

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use trove_codec::wire::{Reader, put_varint, zigzag_decode, zigzag_encode};

use super::captured::{decode_base64, json_problem, parse_line};

/// The format name in the file's `meta` record.
pub const FORMAT: &str = "troveps-spawn-templates/1";

/// Largest template file read. One template is a few hundred bytes (S1's npc births: 166 to 402
/// bytes of overrides, a 60-byte activation).
const MAX_FILE: u64 = 4 << 20;

/// Most templates, override bytes and components per template, activation bytes and ability
/// pointers per template, and asset path length read; ours, far above S1's.
const MAX_TEMPLATES: usize = 1024;
const MAX_OVERRIDES: usize = 16 << 10;
const MAX_COMPONENTS: usize = 64;
const MAX_ACTIVATION: usize = 4 << 10;
const MAX_ABILITIES: usize = 16;
const MAX_PATH: usize = 128;

/// The transform, the ability slots and the npc behaviour component of an override list
/// (docs/research/s7-spawn-and-chat.md section 3.2).
const TRANSFORM: u64 = 0x2E;
const ABILITY_SLOTS: u64 = 0x16;
const HOME: u64 = 0x56;
const HEALTH: u64 = 0x02;

/// 0x2E's position, field 0: an array of three f32 (`0c 34`). 0x56's home block, field 15: an
/// array of three zigzag integers (`fc 01 30`); its yaw, field 26: an f32 (`a4 03`).
const POSITION_TAG: [u8; 2] = [0x0c, 0x34];
const HOME_TAG: [u8; 3] = [0xfc, 0x01, 0x30];
const YAW_TAG: [u8; 2] = [0xa4, 0x03];
const HEALTH_TAG: [u8; 2] = [0xe6, 0x02];

/// Why a template file cannot be used. Descriptions hold the path, line numbers and component
/// types only, never bytes.
#[derive(Debug, thiserror::Error)]
pub enum SpawnTemplatesError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-spawn-templates/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What a loaded template file holds, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpawnTemplatesSummary {
    /// Templates, one per asset path.
    pub templates: usize,
    /// Of them, taken from a hub.
    pub in_hub: usize,
    /// Of them, with an activation update.
    pub with_activation: usize,
    /// Of them, whose AI states hold an attack.
    pub hostile: usize,
    /// Override and activation bytes.
    pub bytes: u64,
}

impl fmt::Display for SpawnTemplatesSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} templates ({} from a hub, {} with an activation update, {} hostile), {} bytes",
            self.templates, self.in_hub, self.with_activation, self.hostile, self.bytes
        )
    }
}

/// An ability pointer in the ability slots: `<uleb length> 00 <uleb path length> <path> <zigzag
/// id> <overrides>`, offsets in the component body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pointer {
    /// The length varint, which ends where the `00` starts.
    len_at: usize,
    zero_at: usize,
    /// The id varint.
    id_at: usize,
    id_end: usize,
    /// The length it declares, from the `00` on.
    len: usize,
    /// Its id.
    id: u64,
}

/// One mob birth: the override list of its `WORLD_SPAWN_ENTITY` and the activation update that
/// followed, ready to be written with another position and other ids.
#[derive(Clone)]
pub(crate) struct SpawnTemplate {
    components: Vec<(u64, Vec<u8>)>,
    transform: usize,
    home: usize,
    /// Where the home block's three varints end in 0x56's body.
    home_end: usize,
    /// The ability slots, when the list has ability pointers, and the pointers in body order.
    slots: Option<usize>,
    pointers: Vec<Pointer>,
    /// The template's ability ids, in the file's order: new ids go in this order.
    abilities: Vec<u64>,
    activation: Option<Vec<u8>>,
}

impl fmt::Debug for SpawnTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnTemplate")
            .field("components", &self.components.len())
            .field("abilities", &self.abilities.len())
            .field("activation", &self.activation.is_some())
            .finish_non_exhaustive()
    }
}

impl SpawnTemplate {
    /// How many ability entities a mob of this template has (each needs an entity id).
    pub(crate) fn abilities(&self) -> usize {
        self.abilities.len()
    }

    /// The activation update's field 1, when the birth had one.
    pub(crate) fn activation(&self) -> Option<&[u8]> {
        self.activation.as_deref()
    }

    /// The mob's health at birth: f22 of its health component 0x02 (`e6 02 <f64>`, OBSERVED in every
    /// mob birth, docs/research/s7-spawn-and-chat.md section 3.2), when the list has one that is
    /// finite and positive.
    pub(crate) fn health(&self) -> Option<f64> {
        let (_, body) = self.components.iter().find(|(kind, _)| *kind == HEALTH)?;
        let bytes = body.strip_prefix(&HEALTH_TAG)?.get(..8)?;
        let health = f64::from_le_bytes(bytes.try_into().ok()?);
        (health.is_finite() && health > 0.0).then_some(health)
    }

    /// The override list of a new mob: the template's, with `position` in the transform, `home`
    /// and `yaw` in the npc behaviour component, and `abilities` (in the template's order) as the
    /// ability entities' ids; a missing id leaves the template's. Lengths that change with the
    /// varints are written anew (docs/research/s7-spawn-and-chat.md section 5.2).
    pub(crate) fn render(
        &self,
        abilities: &[u64],
        position: [f32; 3],
        home: [i32; 3],
        yaw: f32,
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        for (index, (kind, body)) in self.components.iter().enumerate() {
            let body = if index == self.transform {
                let mut body = body.clone();
                for (axis, value) in position.iter().enumerate() {
                    let at = POSITION_TAG.len() + 4 * axis;
                    body[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
                body
            } else if index == self.home {
                let mut new = HOME_TAG.to_vec();
                for value in home {
                    put_varint(&mut new, zigzag_encode(i64::from(value)));
                }
                let mut tail = body[self.home_end..].to_vec();
                if tail.starts_with(&YAW_TAG) && tail.len() >= YAW_TAG.len() + 4 {
                    tail[2..6].copy_from_slice(&yaw.to_le_bytes());
                }
                new.extend(tail);
                new
            } else if Some(index) == self.slots {
                self.with_abilities(body, abilities)
            } else {
                body.clone()
            };
            put_varint(&mut out, *kind);
            put_varint(&mut out, body.len() as u64);
            out.extend(body);
        }
        out
    }

    /// The ability slots with new ids; from the last pointer back, so earlier offsets hold.
    fn with_abilities(&self, body: &[u8], abilities: &[u64]) -> Vec<u8> {
        let mut out = body.to_vec();
        for pointer in self.pointers.iter().rev() {
            let Some(id) = self
                .abilities
                .iter()
                .position(|id| *id == pointer.id)
                .and_then(|index| abilities.get(index))
            else {
                continue;
            };
            let mut id_bytes = Vec::new();
            put_varint(
                &mut id_bytes,
                zigzag_encode(i64::try_from(*id).unwrap_or(i64::MAX)),
            );
            let len = pointer.len - (pointer.id_end - pointer.id_at) + id_bytes.len();
            out.splice(pointer.id_at..pointer.id_end, id_bytes);
            let mut len_bytes = Vec::new();
            put_varint(&mut len_bytes, len as u64);
            out.splice(pointer.len_at..pointer.zero_at, len_bytes);
        }
        out
    }
}

/// Mob births as the official server sent them, one per asset path, from a file `trovecap
/// spawn-templates` wrote out of a redacted capture (format `troveps-spawn-templates/1`, documented
/// in crates/trove-tools/src/spawntemplates.rs).
///
/// A template is the override list of a form-A `WORLD_SPAWN_ENTITY` (the components that apply on
/// top of the client's own prefab file) and the activation update that followed it. An admin's
/// `!spawn` writes a copy with the mob's position, home block, yaw and ability entity ids; the
/// rest stays as the official server sent it (docs/research/s7-spawn-and-chat.md section 5.2).
/// [`SpawnTemplates::load`] finds those places by structure, never by offset, and refuses a
/// template where they are not as expected.
///
/// The file holds bytes of a private capture: troved only reads it, and `Debug`,
/// [`SpawnTemplatesSummary`] and every error describe it by counts, line numbers and component
/// types.
pub struct SpawnTemplates {
    templates: BTreeMap<String, Arc<SpawnTemplate>>,
    summary: SpawnTemplatesSummary,
}

impl fmt::Debug for SpawnTemplates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnTemplates")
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
}

#[derive(Deserialize)]
struct TemplateLine {
    asset_path: String,
    world_kind: Option<i64>,
    abilities: Vec<u64>,
    components: Vec<u64>,
    #[serde(default)]
    hostile: bool,
    overrides: String,
    activation: Option<String>,
}

#[derive(Deserialize)]
struct EndLine {
    templates: usize,
}

impl SpawnTemplates {
    /// Reads a template file written by `trovecap spawn-templates`.
    ///
    /// # Errors
    ///
    /// [`SpawnTemplatesError::Io`] when the file cannot be read; [`SpawnTemplatesError::Format`]
    /// when it is not a complete `troveps-spawn-templates/1` file, is larger than 4 MiB, holds more
    /// than 1024 templates or two for one asset path, or a template's override list does not
    /// frame as at most 64 components in 16 KiB, its component types differ from the record's,
    /// it lacks one transform with a position or one home block, an ability pointer lies outside
    /// one ability slot component, overlaps another or holds an id the record does not list once
    /// (or the record lists one no pointer holds), or its activation does not frame as components
    /// in 4 KiB.
    pub fn load(path: &Path) -> Result<Self, SpawnTemplatesError> {
        let io = |source| SpawnTemplatesError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| SpawnTemplatesError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_FILE)).lines().enumerate();
        let mut next = || -> Result<Option<(usize, String)>, SpawnTemplatesError> {
            match lines.next() {
                None => Ok(None),
                Some((n, line)) => line.map(|line| Some((n + 1, line))).map_err(io),
            }
        };
        let (_, first) = next()?.ok_or_else(|| bad("empty file".to_owned()))?;
        let meta: MetaLine = parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.format != FORMAT {
            return Err(bad(format!("not a {FORMAT} file")));
        }
        let mut templates = Self {
            templates: BTreeMap::new(),
            summary: SpawnTemplatesSummary::default(),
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
                "template" => {
                    if templates.templates.len() == MAX_TEMPLATES {
                        return Err(bad(format!("more than {MAX_TEMPLATES} templates")));
                    }
                    let record: TemplateLine =
                        parse_line(&line, "template").map_err(|e| bad(format!("line {n}: {e}")))?;
                    templates
                        .add(record)
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                }
                "end" => {
                    let end: EndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.templates != templates.templates.len() {
                        return Err(bad(format!(
                            "the end record counts {} templates, the file holds {}",
                            end.templates,
                            templates.templates.len()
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
        Ok(templates)
    }

    /// Adds one template record.
    fn add(&mut self, record: TemplateLine) -> Result<(), String> {
        let path = record.asset_path;
        let valid = !path.is_empty()
            && path.len() <= MAX_PATH
            && path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b));
        if !valid {
            return Err("the asset path is not one troved sends".to_owned());
        }
        if self.templates.contains_key(&path) {
            return Err("a second template for one asset path".to_owned());
        }
        let overrides = decode_base64(&record.overrides)
            .filter(|bytes| bytes.len() <= MAX_OVERRIDES)
            .ok_or_else(|| {
                format!("the overrides are not base64 of at most {MAX_OVERRIDES} bytes")
            })?;
        let activation = record
            .activation
            .as_deref()
            .map(|text| {
                decode_base64(text)
                    .filter(|bytes| bytes.len() <= MAX_ACTIVATION)
                    .filter(|bytes| component_list(bytes).is_some())
                    .ok_or_else(|| {
                        format!(
                            "the activation is not base64 of components in at most \
                             {MAX_ACTIVATION} bytes"
                        )
                    })
            })
            .transpose()?;
        if record.abilities.len() > MAX_ABILITIES {
            return Err(format!("more than {MAX_ABILITIES} abilities"));
        }
        let template = template(&overrides, &record.components, record.abilities, activation)?;
        self.summary.templates += 1;
        self.summary.in_hub += usize::from(record.world_kind == Some(10));
        self.summary.with_activation += usize::from(template.activation.is_some());
        self.summary.hostile += usize::from(record.hostile);
        self.summary.bytes +=
            (overrides.len() + template.activation.as_ref().map_or(0, Vec::len)) as u64;
        self.templates.insert(path, Arc::new(template));
        Ok(())
    }

    /// What the file holds, by counts.
    #[must_use]
    pub fn summary(&self) -> &SpawnTemplatesSummary {
        &self.summary
    }

    /// Whether the file holds a template for `asset_path`.
    #[must_use]
    pub fn contains(&self, asset_path: &str) -> bool {
        self.templates.contains_key(asset_path)
    }

    /// The template for `asset_path`.
    pub(crate) fn get(&self, asset_path: &str) -> Option<Arc<SpawnTemplate>> {
        self.templates.get(asset_path).cloned()
    }
}

/// Checks an override list (module docs of [`SpawnTemplates`]) and finds the places troved writes.
fn template(
    overrides: &[u8],
    types: &[u64],
    abilities: Vec<u64>,
    activation: Option<Vec<u8>>,
) -> Result<SpawnTemplate, String> {
    let list = component_list(overrides).ok_or("the overrides do not frame as components")?;
    if list.len() > MAX_COMPONENTS {
        return Err(format!("more than {MAX_COMPONENTS} components"));
    }
    let listed: Vec<u64> = list.iter().map(|(kind, _)| *kind).collect();
    if listed != types {
        return Err("the components differ from the record's".to_owned());
    }
    let one = |kind: u64, what: &str| {
        let mut found = list.iter().enumerate().filter(|(_, (k, _))| *k == kind);
        match (found.next(), found.next()) {
            (Some((index, (_, body))), None) => Ok((index, *body)),
            _ => Err(format!("not one {what} (component 0x{kind:X})")),
        }
    };
    let (transform, body) = one(TRANSFORM, "transform")?;
    if !body.starts_with(&POSITION_TAG) || body.len() < POSITION_TAG.len() + 12 {
        return Err("the transform does not start with a position".to_owned());
    }
    let (home, body) = one(HOME, "npc behaviour component")?;
    let mut reader = Reader::new(
        body.strip_prefix(&HOME_TAG)
            .ok_or("the npc behaviour component does not start with a home block")?,
    );
    for _ in 0..3 {
        reader
            .read_varint()
            .map_err(|_| "the home block is cut short")?;
    }
    let home_end = HOME_TAG.len() + reader.position();

    let mut slots = None;
    let mut pointers = Vec::new();
    for (index, (kind, body)) in list.iter().enumerate() {
        let found = ability_pointers(body);
        if found.is_empty() {
            continue;
        }
        if *kind != ABILITY_SLOTS || slots.is_some() {
            return Err("ability pointers outside one ability slot component".to_owned());
        }
        if found
            .windows(2)
            .any(|pair| pair[1].len_at < pair[0].zero_at + pair[0].len)
        {
            return Err("overlapping ability pointers".to_owned());
        }
        slots = Some(index);
        pointers = found;
    }
    for id in &abilities {
        if pointers.iter().filter(|p| p.id == *id).count() != 1 {
            return Err(
                "an ability id the overrides do not hold in exactly one pointer".to_owned(),
            );
        }
    }
    if pointers.iter().any(|p| !abilities.contains(&p.id)) {
        return Err("an ability pointer whose id the record does not list".to_owned());
    }
    Ok(SpawnTemplate {
        components: list
            .into_iter()
            .map(|(kind, body)| (kind, body.to_vec()))
            .collect(),
        transform,
        home,
        home_end,
        slots,
        pointers,
        abilities,
        activation,
    })
}

/// A bare component list `([uleb type][uleb length][body])*`, or `None` when `bytes` does not
/// frame that way to its end.
fn component_list(bytes: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut reader = Reader::new(bytes);
    let mut list = Vec::new();
    while !reader.is_empty() {
        let kind = reader.read_varint().ok()?;
        let len = usize::try_from(reader.read_varint().ok()?).ok()?;
        list.push((kind, reader.read_slice(len).ok()?));
    }
    Some(list)
}

/// Every ability pointer in `body`, by the rule trovecap keeps templates by: `<uleb length> 00
/// <uleb path length> <path> <zigzag id> ...`, a path that starts `abilities/` (any case), and a
/// length that covers the id and stays in `body`; in order.
fn ability_pointers(body: &[u8]) -> Vec<Pointer> {
    let mut found = Vec::new();
    for zero_at in 1..body.len() {
        if body[zero_at] != 0x00 || body[zero_at - 1] >= 0x80 {
            continue;
        }
        let mut reader = Reader::new(&body[zero_at + 1..]);
        let Some(path) = reader
            .read_varint()
            .ok()
            .and_then(|len| usize::try_from(len).ok())
            .filter(|len| (1..=MAX_PATH).contains(len))
            .and_then(|len| reader.read_slice(len).ok())
        else {
            continue;
        };
        let prefix = b"abilities/";
        if !(path.len() > prefix.len()
            && path[..prefix.len()].eq_ignore_ascii_case(prefix)
            && path.iter().all(u8::is_ascii_graphic))
        {
            continue;
        }
        let id_at = zero_at + 1 + reader.position();
        let Some(id) = reader
            .read_varint()
            .ok()
            .and_then(|zz| u64::try_from(zigzag_decode(zz)).ok())
            .filter(|id| *id > 0)
        else {
            continue;
        };
        let id_end = zero_at + 1 + reader.position();
        // The length varint ends right before the `00`: its earlier bytes have the high bit set.
        let mut len_at = zero_at - 1;
        while len_at > 0 && body[len_at - 1] >= 0x80 {
            len_at -= 1;
        }
        let Some(len) = Reader::new(&body[len_at..zero_at])
            .read_varint()
            .ok()
            .and_then(|len| usize::try_from(len).ok())
        else {
            continue;
        };
        if len >= id_end - zero_at && zero_at + len <= body.len() {
            found.push(Pointer {
                len_at,
                zero_at,
                id_at,
                id_end,
                len,
                id,
            });
        }
    }
    found
}

/// Synthetic template files for tests: made-up component bodies in the official framing, never
/// captured bytes.
#[cfg(test)]
pub(crate) mod testing {
    use std::io::Write;

    use super::*;

    pub(crate) fn base64(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let mut word = [0u8; 3];
            word[..chunk.len()].copy_from_slice(chunk);
            let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    pub(crate) fn component(kind: u64, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint(&mut out, kind);
        put_varint(&mut out, body.len() as u64);
        out.extend_from_slice(body);
        out
    }

    /// A made-up override list with a transform at `[1, 2, 3]`, ability pointers to `abilities`,
    /// a home block with a yaw, and two components troved leaves alone.
    pub(crate) fn overrides(abilities: &[u64]) -> Vec<u8> {
        let mut transform = POSITION_TAG.to_vec();
        for value in [1.0f32, 2.0, 3.0] {
            transform.extend(value.to_le_bytes());
        }
        transform.push(0x1e);
        let mut slots = vec![0x3e, 0x04];
        for id in abilities {
            let mut pointer = vec![0x00];
            let path = b"abilities/npc/made_up_swipe";
            put_varint(&mut pointer, path.len() as u64);
            pointer.extend_from_slice(path);
            put_varint(&mut pointer, zigzag_encode(*id as i64));
            pointer.extend_from_slice(&[0x71, 0x02, 0x1e]);
            slots.push(0x5e);
            put_varint(&mut slots, pointer.len() as u64);
            slots.extend(pointer);
        }
        slots.extend_from_slice(&[0x08, 0x1e]);
        let mut home = HOME_TAG.to_vec();
        home.extend([0x02, 0x04, 0x06]);
        home.extend(YAW_TAG);
        home.extend(0.5f32.to_le_bytes());
        home.push(0x1e);
        [
            component(TRANSFORM, &transform),
            component(ABILITY_SLOTS, &slots),
            component(HOME, &home),
            component(0xD4, b"\x13\x1e"),
            component(0x76, b"\x1e\x0bmeleeattack\x1e"),
        ]
        .concat()
    }

    /// A made-up activation with the four components of the official one.
    pub(crate) fn activation() -> Vec<u8> {
        [
            component(0x58, b"\x00\x12\x1e"),
            component(0x26, b"\x10\x02\x1e"),
            component(0x0E, b"\x08\x1e"),
            component(0x76, b"\x00\x04\x1e"),
        ]
        .concat()
    }

    /// A template record for `asset_path` with one ability (id 501).
    pub(crate) fn line(asset_path: &str, with_activation: bool) -> String {
        let activation = if with_activation {
            format!(r#","activation":"{}""#, base64(&activation()))
        } else {
            String::new()
        };
        format!(
            r#"{{"type":"template","seq":0,"asset_path":"{asset_path}","world_kind":10,"entity":500,"abilities":[501],"components":[46,22,86,212,118],"hostile":true,"overrides":"{}"{activation}}}"#,
            base64(&overrides(&[501]))
        )
    }

    /// A whole file of `templates` lines.
    pub(crate) fn file(templates: &[String]) -> Vec<String> {
        let mut lines = vec![format!(r#"{{"type":"meta","format":"{FORMAT}"}}"#)];
        lines.extend(templates.iter().cloned());
        lines.push(format!(
            r#"{{"type":"end","templates":{}}}"#,
            templates.len()
        ));
        lines
    }

    pub(crate) fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mobs.jsonl");
        let mut out = File::create(&path).unwrap();
        for line in lines {
            writeln!(out, "{line}").unwrap();
        }
        (dir, path)
    }

    /// Templates for the two mobs of S1 the mob table borrows from, both with an activation.
    pub(crate) fn templates() -> SpawnTemplates {
        let (_dir, path) = write(&file(&[
            line("npc/fae_shadow_mwarrior", true),
            line("npc/spider_brown", true),
        ]));
        SpawnTemplates::load(&path).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn load(lines: &[String]) -> Result<SpawnTemplates, SpawnTemplatesError> {
        let (_dir, path) = write(lines);
        SpawnTemplates::load(&path)
    }

    #[test]
    fn templates_load_with_their_counts() {
        let templates = templates();
        assert_eq!(
            templates.summary(),
            &SpawnTemplatesSummary {
                templates: 2,
                in_hub: 2,
                with_activation: 2,
                hostile: 2,
                bytes: 2 * (overrides(&[501]).len() + activation().len()) as u64,
            }
        );
        assert!(templates.contains("npc/spider_brown"));
        assert!(!templates.contains("npc/tortoise_giant"));
        let fae = templates.get("npc/fae_shadow_mwarrior").unwrap();
        assert_eq!(fae.abilities(), 1);
        assert_eq!(fae.activation(), Some(activation().as_slice()));
        // Debug shows counts only.
        let text = format!("{templates:?} {fae:?}");
        assert!(!text.contains("made_up"), "{text}");
    }

    #[test]
    fn a_rendered_list_holds_the_new_position_home_yaw_and_ids() {
        let templates = templates();
        let fae = templates.get("npc/fae_shadow_mwarrior").unwrap();
        // An id whose varint is longer than the template's: the pointer's length grows with it.
        let rendered = fae.render(&[1 << 30], [66.5, 85.0, -3.5], [66, 85, -4], 1.25);
        let expected = {
            let template = overrides(&[1 << 30]);
            let list = component_list(&template).unwrap();
            let mut transform = POSITION_TAG.to_vec();
            for value in [66.5f32, 85.0, -3.5] {
                transform.extend(value.to_le_bytes());
            }
            transform.push(0x1e);
            let mut home = HOME_TAG.to_vec();
            for value in [66i64, 85, -4] {
                put_varint(&mut home, zigzag_encode(value));
            }
            home.extend(YAW_TAG);
            home.extend(1.25f32.to_le_bytes());
            home.push(0x1e);
            [
                component(TRANSFORM, &transform),
                component(ABILITY_SLOTS, list[1].1),
                component(HOME, &home),
                component(0xD4, list[3].1),
                component(0x76, list[4].1),
            ]
            .concat()
        };
        assert_eq!(rendered, expected);
        // Without ids the template's stay.
        let unchanged = fae.render(&[], [1.0, 2.0, 3.0], [1, 2, 3], 0.5);
        assert_eq!(unchanged, overrides(&[501]));
    }

    #[test]
    fn templates_with_another_layout_are_refused() {
        let refused = |template: String, expected: &str| {
            let error = load(&file(&[template])).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("made_up"), "{error}");
        };
        let good = line("npc/spider_brown", true);
        let with = |overrides: &[u8], types: &str| {
            good.replace(
                &base64(&super::testing::overrides(&[501])),
                &base64(overrides),
            )
            .replace("[46,22,86,212,118]", types)
        };
        let list = overrides(&[501]);
        refused(
            with(&list[..list.len() - 1], "[46,22,86,212,118]"),
            "line 2: the overrides do not frame as components",
        );
        refused(
            good.replace("[46,22,86,212,118]", "[46,22,86,118]"),
            "the components differ from the record's",
        );
        let parts = component_list(&list).unwrap();
        let without = |skip: u64| -> Vec<u8> {
            parts
                .iter()
                .filter(|(kind, _)| *kind != skip)
                .flat_map(|(kind, body)| component(*kind, body))
                .collect()
        };
        refused(
            with(&without(TRANSFORM), "[22,86,212,118]"),
            "not one transform",
        );
        refused(
            with(&without(HOME), "[46,22,212,118]"),
            "not one npc behaviour component",
        );
        let moved = [list.clone(), component(0xD5, parts[1].1)].concat();
        refused(
            with(&moved, "[46,22,86,212,118,213]"),
            "ability pointers outside one ability slot component",
        );
        refused(
            good.replace("\"abilities\":[501]", "\"abilities\":[502]"),
            "an ability id the overrides do not hold in exactly one pointer",
        );
        refused(
            good.replace("\"abilities\":[501]", "\"abilities\":[]"),
            "an ability pointer whose id the record does not list",
        );
        refused(
            good.replace("npc/spider_brown", "npc/spider brown"),
            "the asset path is not one troved sends",
        );
        refused(
            good.replace(&base64(&activation()), &base64(&[0x58, 0x09])),
            "the activation is not base64 of components",
        );
        let twice = load(&file(&[good.clone(), good.clone()])).unwrap_err();
        assert!(
            twice.to_string().contains("line 3: a second template"),
            "{twice}"
        );
        let mut lines = file(std::slice::from_ref(&good));
        lines.pop();
        assert!(
            load(&lines)
                .unwrap_err()
                .to_string()
                .contains("no end record")
        );
        let mut lines = file(&[good]);
        lines[0] = lines[0].replace(FORMAT, "troveps-spawn-templates/9");
        assert!(
            load(&lines)
                .unwrap_err()
                .to_string()
                .contains("not a troveps-spawn-templates/1 file")
        );
    }

    #[test]
    fn pointers_find_their_lengths() {
        let list = overrides(&[1 << 40, 7]);
        let parts = component_list(&list).unwrap();
        let pointers = ability_pointers(parts[1].1);
        let ids: Vec<u64> = pointers.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1 << 40, 7]);
        // No pointer reads past its slot body, and they follow each other.
        assert!(pointers[0].zero_at + pointers[0].len <= pointers[1].len_at);
        assert!(pointers[1].zero_at + pointers[1].len <= parts[1].1.len());
        // A path that is no ability, or a length that does not cover the id, is no pointer.
        assert!(ability_pointers(b"\x5e\x10\x00\x05items\x02\x1e").is_empty());
        assert!(ability_pointers(b"\x5e\x02\x00\x0babilities/x\x02\x1e").is_empty());
    }
}
