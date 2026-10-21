//! The ability bar of each class, for the own update of a class switch ([`ClassTemplates`]).
//!
//! The official server answers a switch with an update of the switcher's own entity whose ability
//! bar (component 0x194) holds the new class's abilities (OBSERVED,
//! docs/research/s1-gameplay-messages.md section 4.3). That bar is a delta against what the client
//! holds: a vector of the slots that change, each naming an ability as a prefab pointer (`00`, the
//! prefab path under `abilities/`, the entity id, what it changes against the prefab;
//! [`trove_content::binfab::DeltaPointer::Prefab`]). `trovecap class-templates` cuts one such bar
//! per class from a capture (format `troveps-class-templates/1`, documented in
//! crates/trove-tools/src/classtemplates.rs), the slots naming anything but an ability left out.
//!
//! [`ClassTemplate::render`] writes a class's bar for one player: the player's entity id at every
//! offset where the capture held its own, and a fresh id from troved's entity counter for every
//! ability, in the order of the file's `pointer_ids`. troved sends it in
//! [`crate::protocol::own_class_update`] with the class component; a class the file does not hold
//! gets the class-switch reply alone, as before.
//!
//! INFERRED: the client applies the captured delta to the bar it holds (the starter's, from the
//! generic profile) and ends up with the new class's abilities; capture shot D12 confirms the
//! update on 103-457.
//!
//! The file comes from the owner's captured updates: troved only reads it, and `Debug`, the
//! summary and every error describe it by counts and line numbers, never a class or a path.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use trove_content::binfab::{self, DeltaPointer};
use trove_content::varint;

use super::captured::{decode_base64, json_problem, parse_line};

/// The format name of the file's `meta` record.
pub const FORMAT: &str = "troveps-class-templates/1";

/// The ability bar: the component the template holds.
pub const ABILITY_BAR: u64 = 0x194;

/// Largest file read (the S1 file is about 7 KiB).
const MAX_FILE: u64 = 4 << 20;
/// Largest bar delta, and most abilities in one.
const MAX_BAR: usize = 256 << 10;
const MAX_ABILITIES: usize = 256;
/// The classes of the exe's enum.
const CLASS_COUNT: i64 = 18;

/// Why a class-template file cannot be used. Descriptions hold the path, line numbers and
/// counts, never a class number.
#[derive(Debug, thiserror::Error)]
pub enum ClassTemplatesError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable `troveps-class-templates/1` file.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

/// What the loaded templates hold, by counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClassTemplatesSummary {
    /// Classes with a template.
    pub classes: usize,
    /// Abilities in all their bars.
    pub abilities: usize,
    /// Bytes of all their bars.
    pub bytes: u64,
}

impl fmt::Display for ClassTemplatesSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} classes, {} abilities, {} bytes",
            self.classes, self.abilities, self.bytes
        )
    }
}

/// One class's ability bar (module docs).
pub struct ClassTemplate {
    bar: Vec<u8>,
    own_fixed64: Vec<usize>,
    abilities: usize,
}

impl fmt::Debug for ClassTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClassTemplate")
            .field("bytes", &self.bar.len())
            .field("abilities", &self.abilities)
            .finish_non_exhaustive()
    }
}

impl ClassTemplate {
    /// How many fresh ids [`ClassTemplate::render`] takes.
    #[must_use]
    pub fn abilities(&self) -> usize {
        self.abilities
    }

    /// The bar for the player of entity `entity`: its id where the capture held the captured own
    /// id, and the ids `fresh` gives for the abilities, in order (an ability `fresh` gives none
    /// for keeps the template's).
    #[must_use]
    pub fn render(&self, entity: u64, fresh: &mut dyn FnMut() -> Option<u64>) -> Vec<u8> {
        let mut bar = self.bar.clone();
        for at in &self.own_fixed64 {
            bar[*at..*at + 8].copy_from_slice(&entity.to_le_bytes());
        }
        let Ok(walk) = binfab::delta_pointers(&bar) else {
            return bar;
        };
        binfab::replace_pointers(&bar, &walk, |payload| {
            let new = |id: Option<u64>| id.and_then(|id| i64::try_from(id).ok());
            match binfab::read_delta_pointer(payload) {
                DeltaPointer::Prefab { id_at, .. } => {
                    let id = new(fresh())?;
                    let mut out = payload[..id_at.start].to_vec();
                    varint::write_uleb(varint::zigzag(id), &mut out);
                    out.extend_from_slice(&payload[id_at.end..]);
                    Some(out)
                }
                DeltaPointer::Entity(entity) => {
                    let id = new(fresh())?;
                    let mut out = binfab::Pointer::ENTITY.to_vec();
                    out.extend(binfab::assemble_entity(&binfab::Entity {
                        kind: entity.kind,
                        id,
                        components: entity.components,
                    }));
                    Some(out)
                }
                DeltaPointer::Null | DeltaPointer::Other(_) => None,
            }
        })
    }
}

/// The class templates (module docs), read once by [`ClassTemplates::load`].
pub struct ClassTemplates {
    classes: BTreeMap<i64, ClassTemplate>,
    summary: ClassTemplatesSummary,
    /// Whether a switch to a class without a template was logged.
    missing_logged: AtomicBool,
}

impl fmt::Debug for ClassTemplates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClassTemplates")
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
    own_entity: u64,
}

#[derive(Deserialize)]
struct ComponentLine {
    component: u64,
    body: String,
    #[serde(default)]
    own_fixed64: Vec<usize>,
    #[serde(default)]
    pointer_ids: Vec<i64>,
}

#[derive(Deserialize)]
struct ClassLine {
    class: i64,
    components: Vec<ComponentLine>,
}

#[derive(Deserialize)]
struct EndLine {
    classes: usize,
    bytes: u64,
}

impl ClassTemplates {
    /// Reads a file written by `trovecap class-templates`.
    ///
    /// # Errors
    ///
    /// [`ClassTemplatesError::Io`] when the file cannot be read; [`ClassTemplatesError::Format`]
    /// when it is not a complete `troveps-class-templates/1` file (no end record, counts that
    /// disagree with it), does not say `scrubbed: true`, is larger than 4 MiB, names a class
    /// outside the class enum or twice, or holds a bar that does not walk as a delta, whose
    /// ability ids are not the ones it lists, or whose own-id offsets do not hold the captured
    /// own id.
    pub fn load(path: &Path) -> Result<Self, ClassTemplatesError> {
        let io = |source| ClassTemplatesError::Io {
            path: path.to_path_buf(),
            source,
        };
        let bad = |reason: String| ClassTemplatesError::Format {
            path: path.to_path_buf(),
            reason,
        };
        let file = File::open(path).map_err(io)?;
        if file.metadata().map_err(io)?.len() > MAX_FILE {
            return Err(bad(format!("larger than {} MiB", MAX_FILE >> 20)));
        }
        let mut lines = BufReader::new(file.take(MAX_FILE)).lines().enumerate();
        let (_, first) = lines.next().ok_or_else(|| bad("empty file".to_owned()))?;
        let first = first.map_err(io)?;
        let kind: TypeOnly = serde_json::from_str(&first)
            .map_err(|e| bad(format!("line 1: {}", json_problem(&e))))?;
        if kind.kind != "meta" {
            return Err(bad("line 1: not a meta record".to_owned()));
        }
        let meta: MetaLine = parse_line(&first, "meta").map_err(|e| bad(format!("line 1: {e}")))?;
        if meta.format != FORMAT {
            return Err(bad(format!("not a {FORMAT} file")));
        }
        if !meta.scrubbed {
            return Err(bad(
                "the meta record does not say scrubbed: true; cut the file again with trovecap \
                 class-templates"
                    .to_owned(),
            ));
        }
        let mut templates = Self {
            classes: BTreeMap::new(),
            summary: ClassTemplatesSummary::default(),
            missing_logged: AtomicBool::new(false),
        };
        let mut ended = false;
        for (n, line) in lines {
            let n = n + 1;
            let line = line.map_err(io)?;
            if line.trim().is_empty() {
                continue;
            }
            if ended {
                return Err(bad(format!("line {n}: a record after the end record")));
            }
            let kind: TypeOnly = serde_json::from_str(&line)
                .map_err(|e| bad(format!("line {n}: {}", json_problem(&e))))?;
            match kind.kind.as_str() {
                "class" => {
                    let record: ClassLine =
                        parse_line(&line, "class").map_err(|e| bad(format!("line {n}: {e}")))?;
                    templates
                        .add(record, meta.own_entity)
                        .map_err(|e| bad(format!("line {n}: {e}")))?;
                }
                "end" => {
                    let end: EndLine =
                        parse_line(&line, "end").map_err(|e| bad(format!("line {n}: {e}")))?;
                    if end.classes != templates.classes.len()
                        || end.bytes != templates.summary.bytes
                    {
                        return Err(bad(format!(
                            "the end record counts {} classes and {} bytes, the file holds {} and {}",
                            end.classes,
                            end.bytes,
                            templates.classes.len(),
                            templates.summary.bytes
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

    fn add(&mut self, record: ClassLine, own: u64) -> Result<(), String> {
        if !(0..CLASS_COUNT).contains(&record.class) {
            return Err(format!(
                "a class outside the {CLASS_COUNT} classes of the class enum"
            ));
        }
        if self.classes.contains_key(&record.class) {
            return Err("a class that comes twice".to_owned());
        }
        let Some(component) = record
            .components
            .into_iter()
            .find(|c| c.component == ABILITY_BAR)
        else {
            return Err(format!("no ability bar ({ABILITY_BAR:#x})"));
        };
        if component.body.len() / 4 * 3 > MAX_BAR {
            return Err(format!("a bar larger than {} KiB", MAX_BAR >> 10));
        }
        let bar = decode_base64(&component.body)
            .ok_or_else(|| "the bar is not valid base64".to_owned())?;
        let own_bytes = own.to_le_bytes();
        if component
            .own_fixed64
            .iter()
            .any(|at| bar.get(*at..at.saturating_add(8)) != Some(&own_bytes[..]))
        {
            return Err("an own-id offset that does not hold the captured own id".to_owned());
        }
        let walk = binfab::delta_pointers(&bar)
            .map_err(|failure| format!("the bar does not walk as a delta ({failure})"))?;
        let ids: Vec<i64> = walk
            .pointers
            .iter()
            .filter_map(
                |p| match binfab::read_delta_pointer(&bar[p.payload.clone()]) {
                    DeltaPointer::Prefab { id, .. } => Some(id),
                    DeltaPointer::Entity(entity) => Some(entity.id),
                    DeltaPointer::Null | DeltaPointer::Other(_) => None,
                },
            )
            .collect();
        if ids != component.pointer_ids {
            return Err("the bar's ability ids are not the ones the record lists".to_owned());
        }
        if ids.len() > MAX_ABILITIES {
            return Err(format!("more than {MAX_ABILITIES} abilities in a bar"));
        }
        self.summary.classes += 1;
        self.summary.abilities += ids.len();
        self.summary.bytes += bar.len() as u64;
        self.classes.insert(
            record.class,
            ClassTemplate {
                bar,
                own_fixed64: component.own_fixed64,
                abilities: ids.len(),
            },
        );
        Ok(())
    }

    /// What the templates hold, by counts.
    #[must_use]
    pub fn summary(&self) -> &ClassTemplatesSummary {
        &self.summary
    }

    /// The template of the class with wire number `class`, if the file holds one.
    #[must_use]
    pub fn get(&self, class: i64) -> Option<&ClassTemplate> {
        self.classes.get(&class)
    }

    /// The most abilities one bar holds: enough fresh ids for any class.
    #[must_use]
    pub fn max_abilities(&self) -> usize {
        self.classes
            .values()
            .map(ClassTemplate::abilities)
            .max()
            .unwrap_or(0)
    }

    /// The bar of class `class` for the player of `entity` with the ids `ids` gives (module
    /// docs), `None` when the file holds no template of the class; the first such miss of the
    /// process is reported once by [`ClassTemplates::first_miss`].
    #[must_use]
    pub fn render(&self, class: i64, entity: u64, ids: &[u64]) -> Option<Vec<u8>> {
        let mut ids = ids.iter().copied();
        Some(self.get(class)?.render(entity, &mut || ids.next()))
    }

    /// Whether this is the first time the process meets a class without a template (for a log
    /// line once per process; which class is not logged, since the file's classes are the
    /// capture's).
    #[must_use]
    pub fn first_miss(&self) -> bool {
        !self.missing_logged.swap(true, Ordering::Relaxed)
    }
}

/// Synthetic templates for tests: made-up bars in the delta layout, never captured bytes.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// The captured own id of the synthetic file.
    pub(crate) const CAPTURED_OWN: u64 = 0x0a0b_0c0d_0e0f;
    /// The ability ids of the synthetic bars.
    pub(crate) const ABILITY_IDS: [i64; 2] = [800_001, 800_002];

    fn prefab(path: &[u8], id: i64) -> Vec<u8> {
        let mut out = vec![0x00];
        varint::write_uleb(path.len() as u64, &mut out);
        out.extend_from_slice(path);
        varint::write_uleb(varint::zigzag(id), &mut out);
        out.extend([0x00]);
        out
    }

    /// A bar delta: field 1 a vector of 60 slot records, slots 0 and 3 set to abilities, slot 5
    /// emptied; plus the captured own id as eight bytes in a fixed64 field 2 of the section.
    pub(crate) fn bar(marker: &[u8]) -> Vec<u8> {
        let mut out = vec![0xbe, 0x01];
        varint::write_uleb((60 << 7) | 0x2e, &mut out);
        for (index, (path, id)) in [
            (0u8, (&b"abilities/zq/one"[..], ABILITY_IDS[0])),
            (3, (marker, ABILITY_IDS[1])),
        ] {
            out.push((index << 4) | 4);
            out.push(0x5e);
            let payload = prefab(path, id);
            varint::write_uleb(payload.len() as u64, &mut out);
            out.extend(payload);
            out.extend([0x10, 0x02, 0x1e]);
        }
        out.extend([0x54, 0x5e, 0x01, 0x00, 0x10, 0x00, 0x1e]);
        out.push(0x08);
        out.push(0x26);
        out.extend(CAPTURED_OWN.to_le_bytes());
        out.push(0x1e);
        out
    }

    /// The lines of a class-template file holding `bar` for each of `classes`.
    pub(crate) fn file_lines(classes: &[i64], bar: &[u8], scrubbed: bool) -> Vec<String> {
        use crate::world::content::spawns::testing::base64;
        let mut lines = vec![format!(
            r#"{{"type":"meta","format":"{FORMAT}","scrubbed":{scrubbed},"policy_version":1,"own_entity":{CAPTURED_OWN},"counts":{{}}}}"#
        )];
        let own: Vec<String> = bar
            .windows(8)
            .enumerate()
            .filter(|(_, w)| *w == CAPTURED_OWN.to_le_bytes())
            .map(|(at, _)| at.to_string())
            .collect();
        for (seq, class) in classes.iter().enumerate() {
            lines.push(format!(
                r#"{{"type":"class","seq":{seq},"class":{class},"source":"switch","components":[{{"component":404,"rule":"keep","body":"{}","own_fixed64":[{}],"pointer_ids":[{},{}]}}],"left_out":[{{"component":448,"rule":"empty"}}]}}"#,
                base64(bar),
                own.join(","),
                ABILITY_IDS[0],
                ABILITY_IDS[1]
            ));
        }
        lines.push(format!(
            r#"{{"type":"end","classes":{},"bytes":{}}}"#,
            classes.len(),
            bar.len() * classes.len()
        ));
        lines
    }

    /// Writes `lines` into a new temporary directory.
    pub(crate) fn write(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.class-templates.jsonl");
        let mut file = File::create(&path).unwrap();
        for line in lines {
            writeln!(file, "{line}").unwrap();
        }
        (dir, path)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const MARKER: &[u8] = b"abilities/zq.class.marker";

    fn load(lines: &[String]) -> Result<ClassTemplates, ClassTemplatesError> {
        let (_dir, path) = write(lines);
        ClassTemplates::load(&path)
    }

    fn ids_of(bar: &[u8]) -> Vec<i64> {
        let walk = binfab::delta_pointers(bar).unwrap();
        walk.pointers
            .iter()
            .filter_map(
                |p| match binfab::read_delta_pointer(&bar[p.payload.clone()]) {
                    DeltaPointer::Prefab { id, .. } => Some(id),
                    _ => None,
                },
            )
            .collect()
    }

    #[test]
    fn a_bar_renders_with_the_players_id_and_fresh_ability_ids() {
        let templates = load(&file_lines(&[1, 6], &bar(MARKER), true)).unwrap();
        let summary = templates.summary();
        assert_eq!((summary.classes, summary.abilities), (2, 4));
        assert_eq!(templates.max_abilities(), 2);
        assert!(templates.get(1).is_some() && templates.get(2).is_none());
        let rendered = templates.render(6, 77, &[1 << 40, 5]).unwrap();
        assert_eq!(ids_of(&rendered), [1 << 40, 5]);
        assert!(rendered.windows(8).any(|w| w == 77u64.to_le_bytes()));
        assert!(!rendered.windows(8).any(|w| w == CAPTURED_OWN.to_le_bytes()));
        // The template's ability ids are gone; the rest is as captured.
        for old in ABILITY_IDS {
            let mut encoded = Vec::new();
            varint::write_uleb(varint::zigzag(old), &mut encoded);
            assert!(!rendered.windows(encoded.len()).any(|w| w == encoded));
        }
        assert!(rendered.windows(MARKER.len()).any(|w| w == MARKER));
        assert_eq!(binfab::delta_pointers(&rendered).unwrap().elements.len(), 3);
        // Ids not given keep the template's.
        let partly = templates.render(1, 77, &[9]).unwrap();
        assert_eq!(ids_of(&partly), [9, ABILITY_IDS[1]]);
        assert!(templates.render(2, 77, &[]).is_none());
        assert!(templates.first_miss());
        assert!(!templates.first_miss());
        let text = format!("{templates:?} {summary}");
        assert!(!text.contains("zq"), "{text}");
    }

    #[test]
    fn unusable_files_are_refused_without_their_content() {
        let good = file_lines(&[1], &bar(MARKER), true);
        let refused = |lines: Vec<String>, expected: &str| {
            let error = load(&lines).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("zq"), "{error}");
        };
        refused(file_lines(&[1], &bar(MARKER), false), "scrubbed: true");
        refused(
            file_lines(&[18], &bar(MARKER), true),
            "outside the 18 classes",
        );
        refused(file_lines(&[1, 1], &bar(MARKER), true), "comes twice");
        let mut lines = good.clone();
        lines.pop();
        refused(lines, "no end record");
        let mut lines = good.clone();
        lines[1] = lines[1].replace(&ABILITY_IDS[1].to_string(), "800009");
        refused(lines, "ability ids are not the ones");
        let mut broken = bar(MARKER);
        broken.truncate(broken.len() - 12);
        refused(file_lines(&[1], &broken, true), "does not walk as a delta");
        let mut lines = good;
        lines[0] = lines[0].replace(FORMAT, "troveps-class-templates/9");
        refused(lines, "not a troveps-class-templates/1 file");
    }
}
