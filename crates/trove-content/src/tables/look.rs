//! What a class looks like: its skeleton, animation set, starter items and skin per level from the
//! class prefab, and the parts of each skin from `prefabs/skins/<skin>.binfab`.
//!
//! OBSERVED in the 103-457 install (docs/research/protocol-map/content-files.md section 2): a class
//! prefab's root has the starter items in field 2 (`equipment/starterweapon_knight.prefab`), the
//! skeleton in field 4 (`biped_medium.skeleton.gr2`), the animation set in field 5 (`biped_medium.gsf`)
//! and in field 7 a map keyed by level, 1 to 30, whose entries name a skin in their field 4 at the
//! levels where the look changes (`knight_lvl1` at 1, `knight_lvl2` at 10, ...) and `""` elsewhere.
//!
//! A skin file's root has in field 2 one object: field 0 the skeleton and field 1 the parts, each a
//! `PartAttachment` (field 0 the part's model, 1 the attach point, 2 a string, 3 the scale, 5 a bool,
//! 6 an object of three ints), the layout the player's model rig 0x50 carries (FACT, components.md;
//! the rig adds the owner-only field 4). FACT from the class switch (entities.md section 7): the
//! authority writes the class definition's skeleton into 0x50 and its animation set into 0x52.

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
}

impl ClassLook {
    /// The abilities a character of this class has at `level`: those of every level up to it, in
    /// level order.
    pub fn abilities_at(&self, level: u64) -> impl Iterator<Item = &str> {
        self.abilities
            .range(..=level)
            .flat_map(|(_, paths)| paths.iter().map(String::as_str))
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
            let unlocked: Vec<String> = entry
                .items(1)
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_bytes())
                .filter_map(|b| std::str::from_utf8(b).ok())
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect();
            if !unlocked.is_empty() {
                abilities.insert(*level, unlocked);
            }
        }
    }
    Some(ClassLook {
        skeleton,
        animation_set,
        starter_items,
        skins,
        abilities,
    })
}

/// A skin (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    /// The skeleton the parts hang on.
    pub skeleton: String,
    /// The parts, in file order.
    pub parts: Vec<SkinPart>,
    /// Field 2 of the skin's object: the head's scale against the class's (0.5 to 0.59 in the
    /// level skins seen). INFERRED to be what the official server puts in component 0x178 field 2,
    /// which scales the head (FACT, `FUN_14026fb00`, `FUN_14073ea00`).
    pub head_scale: Option<f32>,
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
    let body = root.items(2)?.first().and_then(first_section)?;
    let skeleton = body.str(0).filter(|s| !s.is_empty())?.to_owned();
    let parts = body
        .items(1)
        .unwrap_or_default()
        .iter()
        .filter_map(first_section)
        .filter_map(|part| {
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
        })
        .collect();
    let head_scale = match body.get(2) {
        Some(Value::Fixed32(bits)) => Some(f32::from_bits(*bits)),
        _ => None,
    };
    Some(Skin {
        skeleton,
        parts,
        head_scale,
    })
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
    use crate::binfab::{Element, Field, encode_sections};

    fn field(number: u64, value: Value<'static>) -> Field<'static> {
        Field { number, value }
    }

    fn object(fields: Vec<Field<'static>>) -> Object<'static> {
        Object { fields }
    }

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
        let unlocks = |paths: &[&'static str]| {
            Value::Object(object(vec![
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
                        (2, level("")),
                        (3, unlocks(&["abilities/zq/two", "abilities/zq/three"])),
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
        assert_eq!(look.abilities_at(2).count(), 0);
        assert_eq!(
            look.abilities_at(30).collect::<Vec<_>>(),
            ["abilities/zq/two", "abilities/zq/three"]
        );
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
        ]));
        let file = encode_sections(&[object(vec![
            field(0, Value::Varint(0)),
            field(
                2,
                Value::Vector {
                    items: vec![body],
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
    }
}
