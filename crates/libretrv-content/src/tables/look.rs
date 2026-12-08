//! What a class looks like: its skeleton, animation set, starter items and skin per level from the
//! class prefab, and the parts of each skin from `prefabs/skins/<skin>.binfab`.
//!
//! OBSERVED in the 103-457 install (docs/research/protocol-map/content-files.md section 2): a class
//! prefab's root has the starter items in field 2 (`equipment/starterweapon_knight.prefab`), the
//! skeleton in field 4 (`biped_medium.skeleton.gr2`), the animation set in field 5 (`biped_medium.gsf`)
//! and in field 7 a map keyed by level, 1 to 30, whose entries name a skin in their field 4 at the
//! levels where the look changes (`knight_lvl1` at 1, `knight_lvl2` at 10, ...) and `""` elsewhere.
//!
//! A skin file's root has in field 2 one object per rig: field 0 the skeleton and field 1 the parts,
//! each a `PartAttachment` (field 0 the part's model, 1 the attach point, 2 a string, 3 the scale, 5
//! a bool, 6 an object of three ints), the layout the player's model rig 0x50 carries (FACT,
//! components.md; the rig adds the owner-only field 4). The first is the player's; the others
//! dress the creatures the class's abilities spawn, whose prefabs hang no parts of their own on
//! those skeletons (OBSERVED: `chloromancer_flower_gatling.skeleton.gr2` in 38 chloromancer skins
//! and an empty 0x50 field 1 in its plant's prefab). FACT from the class switch (entities.md
//! section 7): the authority writes the class definition's skeleton into 0x50 and its animation set
//! into 0x52.
//!
//! A skin is also a costume (FACT, the install): its root's field 0 is
//! its class, field 1 is 1 for the class's own level skins and 0 for the costumes, field 5 its name
//! key, and its object's field 3 the effect mappings (`SpecialEffectMappings`: particles and sounds
//! the class's ability effects are drawn with). The secondary skins of `prefabs/skins/secondary`
//! add effect mappings to the abilities of a group (`basic_bomb`, ...): their root's field 0 is the
//! mappings, field 3 the name key, field 5 the group. A class prefab's field 14 holds the class's
//! own mappings.
//!
//! The head catalogue, [`HEADS_PATH`] (FACT, the 103-475 install): its 0xE0 field 0 lists the
//! barbershop's races, each `{0: name key, 1: [{0: kind, 2: colours, 3: [{0: name key, 1:
//! model}]}], 2: the classes that may pick it, 3: the class it belongs to, -1 none}`, kind 0 the
//! head, 1 the eyes and 2 the hair. Two races belong to a class: `$CustomHead_Race_Lunar_Lancer` to
//! the Lunar Lancer (11), whom no other race lists, and `$CustomHead_Race_Headless` to the
//! Revenant (12). The first piece of each kind of those races is the head the authority gives the
//! class the first time it is active (FACT 103-475 `0x140697b60`, called at the class change on
//! role 0 alone: 11 gets `C_P_head_lunarLancer_01`, `C_P_hair_male_02`, `C_P_eyes_lunarLancer`, 12
//! `empty`, `C_P_hair_bald`, `empty`): [`class_heads`].

use std::collections::BTreeMap;

use crate::binfab::{self, Object, Value};

/// Directory of the skin prefabs.
pub const SKIN_DIR: &str = "prefabs/skins";

/// A class prefab's look (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassLook {
    /// Field 4: the skeleton file.
    pub skeleton: String,
    /// Field 5: the animation set.
    pub animation_set: String,
    /// Field 2: the starter items' prefab paths.
    pub starter_items: Vec<String>,
    /// Field 7: per level, the skin it changes to (levels that name one only).
    pub skins: BTreeMap<u64, String>,
    /// Field 7: per level, the abilities it unlocks (each entry's field 1; OBSERVED in all 18
    /// classes, docs/research/protocol-map/player-build.md section 2.6).
    pub abilities: BTreeMap<u64, Vec<String>>,
    /// Field 7: per level, the abilities it takes away (each entry's field 0; FACT: the Dino
    /// Tamer's level 3 alone, its stand-in passive).
    pub removed: BTreeMap<u64, Vec<String>>,
}

impl ClassLook {
    /// The abilities a character of this class has at `level`: those of every level up to it, in
    /// level order, but those a level up to it takes away.
    pub fn abilities_at(&self, level: u64) -> impl Iterator<Item = &str> {
        self.abilities
            .range(..=level)
            .flat_map(|(_, paths)| paths.iter().map(String::as_str))
            .filter(move |path| self.removed_at(path).is_none_or(|at| at > level))
    }

    /// The first level that takes the ability `path` away, by its prefab key.
    pub fn removed_at(&self, path: &str) -> Option<u64> {
        let key = super::prefab_key(path);
        let mut levels = self.removed.iter();
        let at = levels.find(|(_, paths)| paths.iter().any(|p| super::prefab_key(p) == key));
        at.map(|(level, _)| *level)
    }

    /// The skin a character of this class wears at `level`: the one the highest level up to it
    /// names, else the lowest level's.
    pub fn skin_at(&self, level: u64) -> Option<&str> {
        self.skins
            .range(..=level)
            .next_back()
            .or_else(|| self.skins.iter().next())
            .map(|(_, skin)| skin.as_str())
    }
}

/// Reads a class prefab's look; `None` when it lacks the skeleton or the animation set.
pub fn class_look(data: &[u8]) -> Option<ClassLook> {
    let doc = binfab::parse_sections(data);
    let root = doc.root()?;
    let skeleton = root.str(4).filter(|s| !s.is_empty())?.to_owned();
    let animation_set = root.str(5).filter(|s| !s.is_empty())?.to_owned();
    let starter_items = root
        .items(2)
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_bytes())
        .filter_map(|b| std::str::from_utf8(b).ok())
        .map(str::to_owned)
        .collect();
    let mut skins = BTreeMap::new();
    let mut abilities = BTreeMap::new();
    let mut removed = BTreeMap::new();
    if let Some(Value::Map { entries, .. }) = root.get(7) {
        for (level, entry) in entries {
            let Some(entry) = first_section(entry) else {
                continue;
            };
            if let Some(skin) = entry.str(4)
                && !skin.is_empty()
            {
                skins.insert(*level, skin.to_owned());
            }
            let paths = |field| -> Vec<String> {
                (entry.items(field).unwrap_or_default().iter())
                    .filter_map(|v| v.as_bytes())
                    .filter_map(|b| std::str::from_utf8(b).ok())
                    .filter(|path| !path.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            for (field, by_level) in [(1, &mut abilities), (0, &mut removed)] {
                let paths = paths(field);
                if !paths.is_empty() {
                    by_level.insert(*level, paths);
                }
            }
        }
    }
    Some(ClassLook {
        skeleton,
        animation_set,
        starter_items,
        skins,
        abilities,
        removed,
    })
}

/// Directory of the secondary skins.
pub const SECONDARY_SKIN_DIR: &str = "prefabs/skins/secondary";

/// A skin (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skin {
    /// The skeleton the parts hang on.
    pub skeleton: String,
    /// The parts, in file order.
    pub parts: Vec<SkinPart>,
    /// Field 2 of the skin's object: the head's scale against the class's (0.5 to 0.59 in the
    /// level skins seen). INFERRED to be what the official server puts in component 0x178 field 2,
    /// which scales the head (FACT, `FUN_14026fb00`, `FUN_14073ea00`).
    pub head_scale: Option<f32>,
    /// The root's field 0: the class (its wire number) the skin is of.
    pub class: Option<i64>,
    /// The root's field 1 at 1: one of the class's own level skins, not a costume.
    pub level_skin: bool,
    /// The root's field 5: the name key.
    pub name_key: String,
    /// Field 3 of the skin's object: its effect mappings.
    pub effects: EffectMappings,
    /// The rigs of the root's field 2 after the first: each creature skeleton the skin dresses
    /// and its parts, in file order (module docs).
    pub creatures: Vec<SkinBody>,
}

impl Skin {
    /// The body the skin dresses a creature of `skeleton` with, when it dresses one.
    #[must_use]
    pub fn creature(&self, skeleton: &str) -> Option<&SkinBody> {
        (self.creatures.iter()).find(|body| body.skeleton.eq_ignore_ascii_case(skeleton))
    }

    /// The parts the skin hangs on a creature of `skeleton`, when it dresses one.
    #[must_use]
    pub fn creature_parts(&self, skeleton: &str) -> Option<&[SkinPart]> {
        self.creature(skeleton).map(|body| body.parts.as_slice())
    }
}

/// A creature body of a skin, laid out as its first ([`Skin`]): field 0 the skeleton, 1 the
/// parts, 2 the head's scale, 3 the effect mappings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinBody {
    /// Field 0.
    pub skeleton: String,
    /// Field 1, in file order.
    pub parts: Vec<SkinPart>,
    /// Field 2: the scale its parts at [`HEAD_POINTS`] are drawn at (FACT `FUN_14073e820`).
    pub head_scale: Option<f32>,
    /// Field 3.
    pub effects: EffectMappings,
}

/// The attach points of a body's head: a part at one is drawn at the body's head scale, not its
/// own (FACT `FUN_14073ea40`, `FUN_14073e820`).
pub const HEAD_POINTS: [&str; 4] = ["AP_head", "AP_hair", "AP_hat", "AP_face"];

/// The effect mappings of a skin, a secondary skin or a class (`SpecialEffectMappings`, module
/// docs): field 0 the particles, field 1 the sounds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffectMappings {
    /// Field 0.
    pub particles: Vec<ParticleMapping>,
    /// Field 1.
    pub sounds: Vec<SoundMapping>,
}

impl EffectMappings {
    /// Whether it maps nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.particles.is_empty() && self.sounds.is_empty()
    }
}

/// One `ParticleEffectMapping`: an effect's name, the particle file drawn for it and its two
/// colours (`ParticleEffectColors`, as their four bytes).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParticleMapping {
    /// Field 0: the effect's name (`$VFX_...`).
    pub name: String,
    /// Field 1: the particle file.
    pub effect: String,
    /// Field 2's fields 0 and 1, when given.
    pub colors: Option<[u32; 2]>,
}

/// One `SoundEffectMapping`: an effect's name, the sound played for it and its parameters
/// (`SoundEffectRtpc`, a name and a value each).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundMapping {
    /// Field 0: the effect's name (`$SFX_...`).
    pub name: String,
    /// Field 1: the sound.
    pub sound: String,
    /// Field 2: its parameters.
    pub rtpcs: Vec<(String, f32)>,
}

/// A secondary skin (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SecondarySkin {
    /// Field 0: its effect mappings.
    pub effects: EffectMappings,
    /// Field 3: the name key.
    pub name_key: String,
    /// Field 5: the group of abilities it dresses; one secondary skin of a group at a time.
    pub group: String,
}

/// The effect mappings of a `SpecialEffectMappings` object.
fn effect_mappings(object: &Object<'_>) -> EffectMappings {
    let objects = |num| {
        object
            .items(num)
            .unwrap_or_default()
            .iter()
            .filter_map(first_section)
            .collect::<Vec<_>>()
    };
    let particles = objects(0)
        .into_iter()
        .map(|mapping| ParticleMapping {
            name: mapping.str(0).unwrap_or_default().to_owned(),
            effect: mapping.str(1).unwrap_or_default().to_owned(),
            colors: match mapping.get(2) {
                Some(Value::Object(colors)) => Some([0, 1].map(|n| match colors.get(n) {
                    Some(Value::Fixed32(bits)) => *bits,
                    _ => 0,
                })),
                _ => None,
            },
        })
        .collect();
    let sounds = objects(1)
        .into_iter()
        .map(|mapping| SoundMapping {
            name: mapping.str(0).unwrap_or_default().to_owned(),
            sound: mapping.str(1).unwrap_or_default().to_owned(),
            rtpcs: mapping
                .items(2)
                .unwrap_or_default()
                .iter()
                .filter_map(first_section)
                .map(|rtpc| {
                    let value = match rtpc.get(1) {
                        Some(Value::Fixed32(bits)) => f32::from_bits(*bits),
                        _ => 0.0,
                    };
                    (rtpc.str(0).unwrap_or_default().to_owned(), value)
                })
                .collect(),
        })
        .collect();
    EffectMappings { particles, sounds }
}

/// A class prefab's own effect mappings, its root's field 14 (module docs); none when it has
/// none.
#[must_use]
pub fn class_effects(data: &[u8]) -> EffectMappings {
    let doc = binfab::parse_sections(data);
    match doc.root().and_then(|root| root.get(14)) {
        Some(Value::Object(object)) => effect_mappings(object),
        _ => EffectMappings::default(),
    }
}

/// Reads a secondary skin prefab; `None` when its root has no mappings.
#[must_use]
pub fn secondary_skin(data: &[u8]) -> Option<SecondarySkin> {
    let doc = binfab::parse_sections(data);
    let root = doc.root()?;
    let Some(Value::Object(mappings)) = root.get(0) else {
        return None;
    };
    Some(SecondarySkin {
        effects: effect_mappings(mappings),
        name_key: root.str(3).unwrap_or_default().to_owned(),
        group: root.str(5).unwrap_or_default().to_owned(),
    })
}

/// The skins and the secondary skins of an install, each by its file stem ([`load_skins`]).
pub type Skins = (BTreeMap<String, Skin>, BTreeMap<String, SecondarySkin>);

/// Every skin prefab directly in [`SKIN_DIR`] that reads, by its file stem (the name 0x1AC and the
/// collections hold), and every secondary skin of [`SECONDARY_SKIN_DIR`], by its stem.
///
/// # Errors
///
/// [`crate::Error`] when an archive entry cannot be read.
pub fn load_skins(install: &crate::Install) -> Result<Skins, crate::Error> {
    let mut skins = BTreeMap::new();
    let mut secondary = BTreeMap::new();
    let selected = install
        .entries_in_dir(SKIN_DIR)
        .chain(install.entries_in_dir(SECONDARY_SKIN_DIR))
        .filter(|entry| entry.extension() == Some("binfab"));
    for (entry, data) in install.scan(selected) {
        let data = data?;
        let stem = entry
            .name()
            .strip_suffix(".binfab")
            .unwrap_or(entry.name())
            .to_owned();
        if entry.dir().eq_ignore_ascii_case(SECONDARY_SKIN_DIR) {
            if let Some(found) = secondary_skin(&data) {
                secondary.insert(stem, found);
            }
        } else if let Some(found) = skin(&data) {
            skins.insert(stem, found);
        }
    }
    Ok((skins, secondary))
}

/// One part of a skin: a `PartAttachment`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinPart {
    /// Field 0: the part's model (a blueprint name).
    pub model: String,
    /// Field 1: the attach point on the skeleton (`AP_chest`, ...).
    pub attach_point: String,
    /// Field 2: a string, empty in every skin part seen.
    pub extra: String,
    /// Field 3: the scale (default 1).
    pub scale: f32,
    /// Field 5: a bool (default true).
    pub flag: bool,
    /// Field 6: three ints of a `ParticleRenderPriorities` object, as written (zigzag-decoded).
    pub priorities: Vec<(u64, i64)>,
}

/// Reads a skin prefab; `None` when it has no skeleton.
pub fn skin(data: &[u8]) -> Option<Skin> {
    let doc = binfab::parse_sections(data);
    let root = doc.root()?;
    let rigs = root.items(2)?;
    let body = rigs.first().and_then(first_section)?;
    let skeleton = body.str(0).filter(|s| !s.is_empty())?.to_owned();
    let parts = skin_parts(body);
    let creatures = rigs
        .iter()
        .skip(1)
        .filter_map(first_section)
        .filter_map(|rig| {
            let skeleton = rig.str(0).filter(|s| !s.is_empty())?;
            let (head_scale, effects) = head_and_effects(rig);
            let (skeleton, parts) = (skeleton.to_owned(), skin_parts(rig));
            Some(SkinBody {
                skeleton,
                parts,
                head_scale,
                effects,
            })
        })
        .collect();
    let (head_scale, effects) = head_and_effects(body);
    Some(Skin {
        skeleton,
        parts,
        head_scale,
        class: root.get(0).and_then(Value::as_zigzag),
        level_skin: root.get(1).and_then(Value::as_zigzag) == Some(1),
        name_key: root.str(5).unwrap_or_default().to_owned(),
        effects,
        creatures,
    })
}

/// The head's scale and the effect mappings of a skin's rig object, its fields 2 and 3.
fn head_and_effects(rig: &Object<'_>) -> (Option<f32>, EffectMappings) {
    let head_scale = match rig.get(2) {
        Some(Value::Fixed32(bits)) => Some(f32::from_bits(*bits)),
        _ => None,
    };
    let effects = match rig.get(3) {
        Some(Value::Object(object)) => effect_mappings(object),
        _ => EffectMappings::default(),
    };
    (head_scale, effects)
}

/// The parts of a skin's rig object, its field 1.
fn skin_parts(rig: &Object<'_>) -> Vec<SkinPart> {
    rig.items(1)
        .unwrap_or_default()
        .iter()
        .filter_map(first_section)
        .filter_map(skin_part)
        .collect()
}

/// The parts of a prefab's rig 0x50 (its field 1, a map of `PartAttachment`s by key), in key
/// order.
pub(crate) fn rig_parts(rig: &Object<'_>) -> Vec<SkinPart> {
    match rig.get(1) {
        Some(Value::Map { entries, .. }) => {
            let mut parts: Vec<(u64, &Value<'_>)> =
                entries.iter().map(|(key, part)| (*key, part)).collect();
            parts.sort_by_key(|(key, _)| *key);
            (parts.into_iter())
                .filter_map(|(_, part)| skin_part(first_section(part)?))
                .collect()
        }
        _ => skin_parts(rig),
    }
}

/// One `PartAttachment`; `None` without a model.
fn skin_part(part: &Object<'_>) -> Option<SkinPart> {
    Some(SkinPart {
        model: part.str(0)?.to_owned(),
        attach_point: part.str(1).unwrap_or_default().to_owned(),
        extra: part.str(2).unwrap_or_default().to_owned(),
        scale: match part.get(3) {
            Some(Value::Fixed32(bits)) => f32::from_bits(*bits),
            _ => 1.0,
        },
        flag: part
            .get(5)
            .and_then(Value::as_zigzag)
            .is_none_or(|v| v != 0),
        priorities: match part.get(6) {
            Some(Value::Object(o)) => o
                .fields
                .iter()
                .filter_map(|f| Some((f.number, f.value.as_zigzag()?)))
                .collect(),
            _ => Vec::new(),
        },
    })
}

/// The head catalogue (module docs).
pub const HEADS_PATH: &str = "prefabs/custom_heads_service.binfab";
/// Its component, the races.
const HEAD_RACES: u64 = 0xe0;

/// A class's own head: the first piece of each kind of the race that belongs to it (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassHead {
    /// The race's name key.
    pub race: String,
    /// The head's model, kind 0.
    pub head: String,
    /// The eyes' model, kind 1.
    pub eyes: String,
    /// The hair's model, kind 2.
    pub hair: String,
}

/// The heads of the classes a race of the catalogue `data` belongs to, by class (the client's
/// class enum), each from its first such race (module docs).
#[must_use]
pub fn class_heads(data: &[u8]) -> BTreeMap<i64, ClassHead> {
    let binfab::Binfab::Entity { components, .. } = binfab::parse(data) else {
        return BTreeMap::new();
    };
    let Some(races) = components.iter().find(|c| c.kind == HEAD_RACES) else {
        return BTreeMap::new();
    };
    let doc = races.parse();
    let mut heads = BTreeMap::new();
    let races = doc
        .root()
        .and_then(|root| root.items(0))
        .unwrap_or_default();
    for race in races.iter().filter_map(first_section) {
        let Some(class) = race.get(3).and_then(Value::as_zigzag).filter(|c| *c >= 0) else {
            continue;
        };
        let kinds = race.items(1).unwrap_or_default().iter();
        let first = |kind: i64| {
            let mut kinds = kinds.clone().filter_map(first_section);
            let category = kinds.find(|c| c.get(0).and_then(Value::as_zigzag) == Some(kind))?;
            let piece = category.items(3)?.iter().find_map(first_section)?;
            piece.str(1).map(str::to_owned)
        };
        let head = ClassHead {
            race: race.str(0).unwrap_or_default().to_owned(),
            head: first(0).unwrap_or_default(),
            eyes: first(1).unwrap_or_default(),
            hair: first(2).unwrap_or_default(),
        };
        heads.entry(class).or_insert(head);
    }
    heads
}

/// An object element: an object, or the first of its sections.
fn first_section<'v, 'a>(value: &'v Value<'a>) -> Option<&'v Object<'a>> {
    match value {
        Value::Object(object) => Some(object),
        Value::Sections(sections) => sections.first(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, object};
    use crate::binfab::{Element, encode_sections};

    fn strings(items: &[&'static str]) -> Value<'static> {
        Value::Vector {
            items: items.iter().map(|s| Value::Bytes(s.as_bytes())).collect(),
            element: Element::Scalar(8),
            header_extra: 0,
        }
    }

    #[test]
    fn a_class_look_names_its_skin_per_level() {
        let level = |skin: &'static str| {
            Value::Object(object(vec![field(4, Value::Bytes(skin.as_bytes()))]))
        };
        let unlocks = |removed: &[&'static str], paths: &[&'static str]| {
            Value::Object(object(vec![
                field(0, strings(removed)),
                field(1, strings(paths)),
                field(4, Value::Bytes(b"")),
            ]))
        };
        let class = encode_sections(&[object(vec![
            field(0, Value::Bytes(b"$DisplayName_Zq")),
            field(2, strings(&["equipment/starterweapon_zq.prefab"])),
            field(4, Value::Bytes(b"zq_medium.skeleton.gr2")),
            field(5, Value::Bytes(b"zq_medium.gsf")),
            field(
                7,
                Value::Map {
                    entries: vec![
                        (1, level("zq_lvl1")),
                        (2, unlocks(&[], &["abilities/zq/one"])),
                        (
                            3,
                            unlocks(&["abilities/zq/one.prefab"], &["abilities/zq/two"]),
                        ),
                        (10, level("zq_lvl2")),
                    ],
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
        ])]);
        let look = class_look(&class).expect("a look");
        assert_eq!(look.skeleton, "zq_medium.skeleton.gr2");
        assert_eq!(look.animation_set, "zq_medium.gsf");
        assert_eq!(look.starter_items, ["equipment/starterweapon_zq.prefab"]);
        assert_eq!(look.skins.len(), 2);
        assert_eq!(look.skin_at(1), Some("zq_lvl1"));
        assert_eq!(look.skin_at(9), Some("zq_lvl1"));
        assert_eq!(look.skin_at(30), Some("zq_lvl2"));
        assert_eq!(look.skin_at(0), Some("zq_lvl1"));
        assert_eq!(look.abilities_at(1).count(), 0);
        // Level 3's field 0 takes level 2's ability away from it on.
        assert_eq!(
            look.abilities_at(2).collect::<Vec<_>>(),
            ["abilities/zq/one"]
        );
        assert_eq!(
            look.abilities_at(30).collect::<Vec<_>>(),
            ["abilities/zq/two"]
        );
        assert_eq!(look.removed_at("abilities/zq/one"), Some(3));
        // Without a skeleton there is no look.
        assert_eq!(class_look(&encode_sections(&[object(Vec::new())])), None);
    }

    #[test]
    fn a_skin_lists_its_parts() {
        let part = |model: &'static str, point: &'static str| {
            Value::Object(object(vec![
                field(0, Value::Bytes(model.as_bytes())),
                field(1, Value::Bytes(point.as_bytes())),
                field(2, Value::Bytes(b"")),
                field(3, Value::Fixed32(1.0f32.to_bits())),
                field(5, Value::Varint(2)),
                field(
                    6,
                    Value::Object(object(vec![
                        field(0, Value::Varint(4)),
                        field(1, Value::Varint(4)),
                        field(2, Value::Varint(6)),
                    ])),
                ),
            ]))
        };
        let body = Value::Object(object(vec![
            field(0, Value::Bytes(b"zq_medium.skeleton.gr2")),
            field(
                1,
                Value::Vector {
                    items: vec![
                        part("C_P_zq_torso", "AP_chest"),
                        part("C_P_zq_L_hand", "AP_l_hand"),
                    ],
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
            field(2, Value::Fixed32(0.5f32.to_bits())),
            field(3, mappings("$VFX_ZQ_SWORD")),
        ]));
        // A creature's rig after the player's.
        let flower = Value::Object(object(vec![
            field(0, Value::Bytes(b"zq_flower.skeleton.gr2")),
            field(
                1,
                Value::Vector {
                    items: vec![part("C_P_zq_flower_top", "AP_top")],
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
        ]));
        let file = encode_sections(&[object(vec![
            field(0, Value::Varint(6)),
            field(1, Value::Varint(2)),
            field(5, Value::Bytes(b"$zq_skin_name")),
            field(
                2,
                Value::Vector {
                    items: vec![body, flower],
                    element: Element::Composite(2),
                    header_extra: 0,
                },
            ),
            field(4, Value::Bytes(b"C_P_zq_ui")),
        ])]);
        let skin = skin(&file).expect("a skin");
        assert_eq!(skin.skeleton, "zq_medium.skeleton.gr2");
        assert_eq!(skin.head_scale, Some(0.5));
        assert_eq!(skin.parts.len(), 2);
        let torso = &skin.parts[0];
        assert_eq!(
            (torso.model.as_str(), torso.attach_point.as_str()),
            ("C_P_zq_torso", "AP_chest")
        );
        assert_eq!((torso.scale, torso.flag), (1.0, true));
        assert_eq!(torso.priorities, [(0, 2), (1, 2), (2, 3)]);
        let flower = skin
            .creature_parts("zq_flower.skeleton.gr2")
            .expect("the flower's");
        assert_eq!(flower.len(), 1);
        assert_eq!(flower[0].model, "C_P_zq_flower_top");
        assert_eq!(skin.creature_parts("zq_medium.skeleton.gr2"), None);
        // Of class 3, a level skin, with its name key and its effect mappings.
        assert_eq!(
            (skin.class, skin.level_skin, skin.name_key.as_str()),
            (Some(3), true, "$zq_skin_name")
        );
        assert_eq!(skin.effects.particles.len(), 1);
        assert_eq!(skin.effects.particles[0].effect, "zq_effect.pkfx");
        assert_eq!(skin.effects.particles[0].colors, Some([7, 9]));
        assert_eq!(skin.effects.sounds[0].rtpcs, [("zq_pitch".to_owned(), 0.5)]);
    }

    /// A `SpecialEffectMappings` object of one particle mapping named `name` and one sound.
    fn mappings(name: &'static str) -> Value<'static> {
        let list = |items: Vec<Value<'static>>| Value::Vector {
            items,
            element: Element::Composite(2),
            header_extra: 0,
        };
        let particle = Value::Object(object(vec![
            field(0, Value::Bytes(name.as_bytes())),
            field(1, Value::Bytes(b"zq_effect.pkfx")),
            field(
                2,
                Value::Object(object(vec![
                    field(0, Value::Fixed32(7)),
                    field(1, Value::Fixed32(9)),
                ])),
            ),
        ]));
        let rtpc = Value::Object(object(vec![
            field(0, Value::Bytes(b"zq_pitch")),
            field(1, Value::Fixed32(0.5f32.to_bits())),
        ]));
        let sound = Value::Object(object(vec![
            field(0, Value::Bytes(b"$SFX_ZQ")),
            field(1, Value::Bytes(b"zq_sound")),
            field(2, list(vec![rtpc])),
        ]));
        Value::Object(object(vec![
            field(0, list(vec![particle])),
            field(1, list(vec![sound])),
        ]))
    }

    #[test]
    fn a_secondary_skin_and_a_class_carry_their_mappings() {
        let file = encode_sections(&[object(vec![
            field(0, mappings("$VFX_ZQ_BOMB")),
            field(3, Value::Bytes(b"@Zq Bomb")),
            field(5, Value::Bytes(b"basic_bomb")),
        ])]);
        let found = secondary_skin(&file).expect("a secondary skin");
        assert_eq!(
            (found.group.as_str(), found.name_key.as_str()),
            ("basic_bomb", "@Zq Bomb")
        );
        assert_eq!(found.effects.particles[0].name, "$VFX_ZQ_BOMB");
        let class = encode_sections(&[object(vec![field(14, mappings("$VFX_ZQ_DODGE"))])]);
        assert_eq!(class_effects(&class).particles[0].name, "$VFX_ZQ_DODGE");
        assert!(class_effects(&encode_sections(&[object(Vec::new())])).is_empty());
        assert_eq!(
            secondary_skin(&encode_sections(&[object(Vec::new())])),
            None
        );
    }
}
