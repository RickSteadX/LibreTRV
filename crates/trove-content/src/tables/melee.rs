//! The volume a melee attack hits: the melee component 0x6C's shape (field 22, a `KShape`) and the
//! bone it hangs on (field 15), as the install's ability prefabs hold them.
//!
//! FACT, the 103-457 exe. The melee component's hit (`FUN_14076e410`, from `FUN_14076e360` on an
//! animation event) gathers what overlaps its shape (`FUN_14076f060`; the shape at component
//! `+0x960`, field 22) placed by `FUN_14076ebe0`: at the bone that field 15 names when the entity
//! has the component of index 0x29 (INFERRED: its animated model) and field 15 is not empty, else at the entity's position
//! turned by its yaw alone (a quaternion about the vertical axis). A second pass takes the bone of
//! field 20 when it is set. The overlap is the physics library's (Bullet: shape type 10 is its
//! capsule, `FUN_140f56830`), built per kind of `KShape` field 0 (`FUN_14090cec0`, `FUN_14090b390`):
//!
//! | Kind | Shape | Fields |
//! |---:|---|---|
//! | 0 | none | |
//! | 1 | a sphere about the anchor | f1 radius |
//! | 2 | a box about the anchor | f3 its size (`FUN_14090b390` takes half of it each way) |
//! | 3 | an upright capsule from the anchor up | f1 radius, f2 the length between its caps' centres (its centre at half f2 up, `FUN_14090c840`) |
//! | 4 | a capsule from the anchor forward | f1 radius, f2 the length between its caps' centres (its centre at half f2 ahead, `FUN_14090ca10`; axis z) |
//! | 5 | a wedge forward from the anchor | the hull of (±f1, 0..f2, 0) and (±f4, 0..f2, f5): f1 half the near width, f4 half the far width, f5 the length, f2 the height (`FUN_1407f3360`, `FUN_14090d120`) |
//!
//! Forward is the anchor's +z, which for an anchor without a bone is the facing, (sin yaw, 0, cos
//! yaw). The enum is written zigzag (OBSERVED: the knight's `basic_melee` holds 8, kind 4). The
//! attached shapes of field 6 are empty in every ability prefab of the install (OBSERVED).
//!
//! Where a bone is during a swing is the animation's: [`super::Swings`] reads it from the Granny
//! `.gr2` files (docs/research/w13c-granny-swings.md): the melee component's field 7 names the
//! animation state (`melee_swing`), the class's animation set the files it plays, and their text
//! events the hit windows (`hit_begin` to `hit_end`, or a single `hit`). The shape is placed at the
//! bone's position and turn alone (FACT, `FUN_14076ebe0`: `FUN_1405fa2f0` gives the entity matrix
//! times the bone's model-space translation, `FUN_1405fa600` the entity turn times the bone's
//! rotation; no scale reaches the shape). The consumer decides how to sweep it.

use crate::binfab::{self, Object, Value};

use super::attacks::MELEE_COMPONENT;
use super::{MELEE_STATE_FIELD, Modifier, NamedModifier};

/// MovementSpeed, the stat a swing's slow takes (FACT, the stat names of `FUN_140873600`).
const MOVEMENT_SPEED: i64 = 8;

/// The melee component's field holding its shape (FACT, module docs).
pub const MELEE_SHAPE_FIELD: u64 = 22;
/// The melee component's field naming the bone its shape hangs on (FACT, module docs).
pub const MELEE_BONE_FIELD: u64 = 15;
/// The melee component's field naming the bone of its second pass (FACT, module docs).
pub const MELEE_SECOND_BONE_FIELD: u64 = 20;

/// A `KShape` (module docs), lengths in blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeleeShape {
    /// Kind 1: a sphere about the anchor.
    Sphere {
        /// Field 1.
        radius: f32,
    },
    /// Kind 2: a box about the anchor.
    Box {
        /// Field 3: its whole size along x, y and z.
        size: [f32; 3],
    },
    /// Kind 3: an upright capsule from the anchor up.
    Upright {
        /// Field 1.
        radius: f32,
        /// Field 2: between its caps' centres.
        length: f32,
    },
    /// Kind 4: a capsule from the anchor forward.
    Lengthwise {
        /// Field 1.
        radius: f32,
        /// Field 2: between its caps' centres.
        length: f32,
    },
    /// Kind 5: a wedge forward from the anchor, from its feet up.
    Wedge {
        /// Field 1: half its width at the anchor.
        near: f32,
        /// Field 4: half its width at its far end.
        far: f32,
        /// Field 5: how far forward it reaches.
        length: f32,
        /// Field 2: how high it reaches.
        height: f32,
    },
}

impl MeleeShape {
    /// How far from its anchor the shape reaches, at most, along the ground.
    #[must_use]
    pub fn extent(&self) -> f32 {
        match *self {
            Self::Sphere { radius } | Self::Upright { radius, .. } => radius,
            Self::Box { size } => size[0].hypot(size[2]) * 0.5,
            Self::Lengthwise { radius, length } => length + radius,
            Self::Wedge { far, length, .. } => length.hypot(far),
        }
    }

    /// The shape with each of its lengths times `by`.
    #[must_use]
    pub fn scaled(self, by: f32) -> Self {
        match self {
            Self::Sphere { radius } => Self::Sphere {
                radius: radius * by,
            },
            Self::Box { size } => Self::Box {
                size: size.map(|side| side * by),
            },
            Self::Upright { radius, length } => Self::Upright {
                radius: radius * by,
                length: length * by,
            },
            Self::Lengthwise { radius, length } => Self::Lengthwise {
                radius: radius * by,
                length: length * by,
            },
            Self::Wedge {
                near,
                far,
                length,
                height,
            } => Self::Wedge {
                near: near * by,
                far: far * by,
                length: length * by,
                height: height * by,
            },
        }
    }
}

/// A melee attack's volume (module docs): its shape and the bone it hangs on, `None` for the
/// entity's own position and facing.
#[derive(Debug, Clone, PartialEq)]
pub struct MeleeVolume {
    /// Field 22.
    pub shape: MeleeShape,
    /// Field 15, when not empty.
    pub bone: Option<String>,
}

/// What a brain's melee ability does beside its volume and its hit ([`super::Prefab::swing`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BrainSwing {
    /// Field 7: the animation state it plays, whose text events time its hits.
    pub state: String,
    /// Field 19: the factor on the swinger's MovementSpeed while it plays (FACT, as a player's
    /// [`super::Melee::cast_modifiers`]; OBSERVED, on at the use, off 1.3 s on, 69 chickens' uses).
    pub slow: Option<f32>,
    /// That modifier itself, which a mob's sheet takes (Shadow Titans step PG3).
    pub mods: Vec<Modifier>,
    /// Field 23: its cooldown in seconds, 0 for none (OBSERVED, a phoenix's next use 3.52 s or more
    /// after the last, its `CooldownComplete` at 3.52 s, 5 of 5).
    pub cooldown: f64,
    /// Whether it holds what a walker does not run: another modifier in field 19.
    pub unread: bool,
    /// Field 20, when not empty: the bone its shape is placed at again at each hit moment, the
    /// two passes taking a target once (FACT `FUN_14076e360`, module docs).
    pub second: Option<String>,
}

/// The [`BrainSwing`] of the ability prefab `entity`, if it has a melee component.
pub(super) fn swing_of(entity: &binfab::Entity<&[u8]>) -> Option<BrainSwing> {
    let doc = binfab::parse_sections(entity.component(MELEE_COMPONENT)?);
    let section = doc.sections.get(1).or(doc.sections.first())?;
    let modifiers = section
        .get(19)
        .and_then(Value::as_object)
        .map(|group| Modifier::read_list(group, 0))
        .unwrap_or_default();
    let (slow, other) = match modifiers.as_slice() {
        [] => (None, false),
        [one] if one.stat == MOVEMENT_SPEED && one.op == NamedModifier::MULTIPLY => {
            (Some(one.amount), false)
        }
        _ => (None, true),
    };
    Some(BrainSwing {
        state: section.str(MELEE_STATE_FIELD).unwrap_or("").to_owned(),
        slow,
        mods: if other { Vec::new() } else { modifiers },
        cooldown: section.get(23).and_then(Value::as_f64).unwrap_or(0.0),
        unread: other,
        second: (section.str(MELEE_SECOND_BONE_FIELD))
            .filter(|bone| !bone.is_empty())
            .map(str::to_owned),
    })
}

/// The melee volume of the ability prefab `entity` ([`super::Prefab::melee`]), if it has a melee
/// component with a shape.
pub(super) fn volume_of(entity: &binfab::Entity<&[u8]>) -> Option<MeleeVolume> {
    let doc = binfab::parse_sections(entity.component(MELEE_COMPONENT)?);
    let section = doc.sections.get(1).or(doc.sections.first())?;
    let shape = shape(section.get(MELEE_SHAPE_FIELD)?.as_object()?)?;
    let bone = section
        .str(MELEE_BONE_FIELD)
        .filter(|bone| !bone.is_empty())
        .map(str::to_owned);
    Some(MeleeVolume { shape, bone })
}

/// A `KShape` object, each field left out at its constructor's value (FACT, the exe's visitor:
/// kind 1, f1 1, f2 0, f4 1, f5 1, f3 zero); `None` for kind 0, an unknown kind or a size that
/// is not a finite length.
pub(super) fn shape(object: &Object<'_>) -> Option<MeleeShape> {
    let float = |field, default: f32| object.get(field).and_then(Value::as_f32).unwrap_or(default);
    let kind = object.get(0).map_or(Some(1), Value::as_zigzag)?;
    let (f1, f2, f4, f5) = (float(1, 1.0), float(2, 0.0), float(4, 1.0), float(5, 1.0));
    let size = object
        .get(3)
        .and_then(Value::as_items)
        .map(|items| {
            let mut size = [0.0f32; 3];
            for (to, item) in size.iter_mut().zip(items) {
                *to = item.as_f32().unwrap_or(0.0);
            }
            size
        })
        .unwrap_or_default();
    let shape = match kind {
        1 => MeleeShape::Sphere { radius: f1 },
        2 => MeleeShape::Box { size },
        3 => MeleeShape::Upright {
            radius: f1,
            length: f2,
        },
        4 => MeleeShape::Lengthwise {
            radius: f1,
            length: f2,
        },
        5 => MeleeShape::Wedge {
            near: f1,
            far: f4,
            length: f5,
            height: f2,
        },
        _ => return None,
    };
    let lengths = [f1, f2, f4, f5, size[0], size[1], size[2]];
    lengths
        .iter()
        .all(|v| v.is_finite() && *v >= 0.0)
        .then_some(shape)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::{Element, Entity, Field, assemble_entity, encode_sections};
    use crate::varint::zigzag;

    fn field(number: u64, value: Value<'static>) -> Field<'static> {
        Field { number, value }
    }

    fn float(v: f32) -> Value<'static> {
        Value::Fixed32(v.to_bits())
    }

    /// The melee volume of the prefab `data`, read as the table reads it.
    fn melee_volume(data: &[u8]) -> Option<MeleeVolume> {
        crate::tables::Prefab::read("abilities/zq/melee", data)?.melee
    }

    fn prefab(shape: Vec<Field<'static>>, bone: &'static str) -> Vec<u8> {
        let section = Object {
            fields: vec![
                field(MELEE_BONE_FIELD, Value::Bytes(bone.as_bytes())),
                field(MELEE_SHAPE_FIELD, Value::Object(Object { fields: shape })),
            ],
        };
        assemble_entity(&Entity {
            kind: 0x36,
            id: 0,
            components: vec![(
                MELEE_COMPONENT,
                encode_sections(&[Object::default(), section]),
            )],
        })
    }

    #[test]
    fn reads_each_kind_of_shape() {
        // The knight's basic attack: a capsule of 0.4 forward from the hand, 2.45 long.
        let knight = prefab(
            vec![
                field(0, Value::Varint(zigzag(4))),
                field(1, float(0.4)),
                field(2, float(2.45)),
            ],
            "AP_r_prop",
        );
        let volume = melee_volume(&knight).unwrap();
        assert_eq!(
            volume.shape,
            MeleeShape::Lengthwise {
                radius: 0.4,
                length: 2.45
            }
        );
        assert_eq!(volume.bone.as_deref(), Some("AP_r_prop"));
        assert!((volume.shape.extent() - 2.85).abs() < 1e-6);
        // The bard's: a wedge on the bard itself.
        let bard = prefab(
            vec![
                field(0, Value::Varint(zigzag(5))),
                field(1, float(0.5)),
                field(2, float(1.9)),
                field(4, float(1.4)),
                field(5, float(2.0)),
            ],
            "",
        );
        let volume = melee_volume(&bard).unwrap();
        assert_eq!(
            volume.shape,
            MeleeShape::Wedge {
                near: 0.5,
                far: 1.4,
                length: 2.0,
                height: 1.9
            }
        );
        assert_eq!(volume.bone, None);
        // A sphere of the default radius, a box, an upright capsule.
        let sphere = prefab(vec![], "");
        assert_eq!(
            melee_volume(&sphere).unwrap().shape,
            MeleeShape::Sphere { radius: 1.0 }
        );
        let size = Value::FixedArray {
            items: vec![float(2.0), float(1.0), float(4.0)],
            element: Element::Scalar(4),
        };
        let block = prefab(vec![field(0, Value::Varint(zigzag(2))), field(3, size)], "");
        assert_eq!(
            melee_volume(&block).unwrap().shape,
            MeleeShape::Box {
                size: [2.0, 1.0, 4.0]
            }
        );
        let upright = prefab(
            vec![field(0, Value::Varint(zigzag(3))), field(2, float(3.0))],
            "",
        );
        assert_eq!(
            melee_volume(&upright).unwrap().shape,
            MeleeShape::Upright {
                radius: 1.0,
                length: 3.0
            }
        );
        // Kind 0, an unknown kind, a negative length, no melee: none.
        for kind in [0, 9] {
            let none = prefab(vec![field(0, Value::Varint(zigzag(kind)))], "");
            assert_eq!(melee_volume(&none), None, "kind {kind}");
        }
        let bad = prefab(vec![field(1, float(-1.0))], "");
        assert_eq!(melee_volume(&bad), None);
        assert_eq!(melee_volume(b"not a prefab"), None);
    }
}
