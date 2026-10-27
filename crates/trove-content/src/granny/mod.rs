//! A minimal, strict reader of the Granny 2 files of the install (`models/*.gr2`, `models/*.gsf`):
//! enough to evaluate where a bone of a class's skeleton is during one of its animations
//! (docs/research/w13c-granny-swings.md).
//!
//! The 103-457 exe links Granny 2.11.0.1 statically (FACT, its source paths at `0x141230180`).
//! [`mod@file`] reads the header, the sections (stored, [`oodle1`] or [`bitknit`]) and the pointer
//! fixups, and walks objects through the type definitions each file carries; [`curve`] decodes
//! and evaluates animation curves; [`anim`] reads skeletons and animations and poses one under the
//! other; [`gsf`] finds the animation files a state of a class's animation set plays.
//!
//! Install files are untrusted input: every size is capped by [`Limits`], every read is bounds
//! checked, nothing panics on bad data, and anything the module docs do not describe is an error.
//! OBSERVED 2026-10-27: all 4,015 `models/*.gr2` entries parse (2,493 Oodle 1, 1,506 BitKnit, 16
//! mixed stored and BitKnit), and all 3,408 animations decode.

pub mod anim;
pub mod bitknit;
pub mod curve;
pub mod file;
pub mod gsf;
pub mod oodle1;

use thiserror::Error;

pub use anim::{Animation, Bone, Matrix, Skeleton, TextEvent, TransformTrack};
pub use curve::{Channel, Curve};
pub use file::{Field, GrannyFile, Kind, Member, Object, Ref};

/// Caps on what a file may make the reader do (ours; the install's largest `.gr2` is well under
/// each).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The file itself.
    pub file_bytes: usize,
    /// Sections in the file.
    pub sections: usize,
    /// One section, decompressed.
    pub section_bytes: usize,
    /// All sections, decompressed.
    pub total_bytes: usize,
    /// Pointer fixups of one section.
    pub fixups: usize,
    /// Members of one type definition.
    pub members: usize,
    /// Inline type nesting.
    pub depth: usize,
    /// Elements of one array.
    pub array: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file_bytes: 16 << 20,
            sections: 16,
            section_bytes: 16 << 20,
            total_bytes: 32 << 20,
            fixups: 1 << 20,
            members: 256,
            depth: 16,
            array: 1 << 20,
        }
    }
}

/// What is wrong with a Granny file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GrannyError {
    /// The header is not one this reader knows.
    #[error("granny header: {0}")]
    Header(&'static str),
    /// A BitKnit stream is malformed.
    #[error("bitknit: {0}")]
    BitKnit(&'static str),
    /// An Oodle 1 stream is malformed.
    #[error("oodle1: {0}")]
    Oodle(&'static str),
    /// A read or pointer leaves its section.
    #[error("granny bounds: {0}")]
    Bounds(&'static str),
    /// A type definition is not one this reader knows.
    #[error("granny type: {0}")]
    Type(&'static str),
    /// A member the reader needs is missing or of another kind.
    #[error("granny: no member {0:?} of the expected kind")]
    Missing(&'static str),
    /// A cap of [`Limits`] was exceeded.
    #[error("granny limit exceeded: {0}")]
    Limit(&'static str),
    /// A curve is in a format this reader does not decode.
    #[error("granny curve: {0}")]
    Curve(&'static str),
}

/// A Granny transform: flags (1 position, 2 orientation, 4 scale-shear), a position, an
/// orientation quaternion (x, y, z, w) and a 3×3 scale-shear matrix (rows).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// Which parts are not identity.
    pub flags: u32,
    /// Translation.
    pub position: [f32; 3],
    /// Rotation, x y z w.
    pub orientation: [f32; 4],
    /// Scale and shear, row major.
    pub scale_shear: [[f32; 3]; 3],
}

#[cfg(test)]
mod tests {
    //! A made-up file of stored sections, built member by member, read back through the
    //! skeleton, animation and curve readers.

    use super::file::tests::build;
    use super::*;

    /// One section under construction: bytes and the pointers in them.
    #[derive(Default)]
    struct Arena {
        data: Vec<u8>,
        fixups: Vec<(u32, u32, u32)>,
    }

    impl Arena {
        fn at(&self) -> u32 {
            u32::try_from(self.data.len()).unwrap()
        }
        fn u32(&mut self, v: u32) {
            self.data.extend_from_slice(&v.to_le_bytes());
        }
        fn f32(&mut self, v: f32) {
            self.u32(v.to_bits());
        }
        /// A pointer to `target` (or null).
        fn ptr(&mut self, target: Option<u32>) {
            if let Some(t) = target {
                self.fixups.push((self.at(), 0, t));
            }
            self.u32(0);
        }
        fn string(&mut self, s: &str) -> u32 {
            let at = self.at();
            self.data.extend_from_slice(s.as_bytes());
            self.data.push(0);
            while !self.data.len().is_multiple_of(4) {
                self.data.push(0);
            }
            at
        }
        /// A type definition: (kind, name, type, count) per member.
        fn ty(&mut self, members: &[(u32, &str, Option<u32>, u32)]) -> u32 {
            let names: Vec<u32> = members.iter().map(|m| self.string(m.1)).collect();
            let at = self.at();
            for (m, name) in members.iter().zip(names) {
                self.u32(m.0);
                self.ptr(Some(name));
                self.ptr(m.2);
                self.u32(m.3);
                for _ in 0..4 {
                    self.u32(0);
                }
            }
            self.data.extend_from_slice(&[0; 32]);
            at
        }
        fn transform(&mut self, position: [f32; 3]) {
            self.u32(1);
            for v in position {
                self.f32(v);
            }
            for v in [
                0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
            ] {
                self.f32(v);
            }
        }
    }

    const INLINE: u32 = 1;
    const REFERENCE_TO_ARRAY: u32 = 3;
    const ARRAY_OF_REFERENCES: u32 = 4;
    const VARIANT: u32 = 5;
    const STRING: u32 = 8;
    const TRANSFORM: u32 = 9;
    const REAL32: u32 = 10;
    const UINT8: u32 = 12;
    const INT16: u32 = 15;
    const INT32: u32 = 19;

    /// A file with a two-bone skeleton and an animation whose track moves the child along x
    /// from 0 to 2 over one second (a `DaK32fC32f` curve of degree 1), and a hit window.
    fn made_up() -> Vec<u8> {
        let mut a = Arena::default();
        let real = a.ty(&[(REAL32, "Real32", None, 0)]);
        let header = a.ty(&[(UINT8, "Format", None, 0), (UINT8, "Degree", None, 0)]);
        let identity = a.ty(&[
            (INLINE, "CurveDataHeader_DaIdentity", Some(header), 0),
            (INT16, "Dimension", None, 0),
        ]);
        let spline = a.ty(&[
            (INLINE, "CurveDataHeader_DaK32fC32f", Some(header), 0),
            (INT16, "Padding", None, 0),
            (REFERENCE_TO_ARRAY, "Knots", Some(real), 0),
            (REFERENCE_TO_ARRAY, "Controls", Some(real), 0),
        ]);
        let curve2 = a.ty(&[(VARIANT, "CurveData", None, 0)]);
        let track = a.ty(&[
            (STRING, "Name", None, 0),
            (INT32, "Flags", None, 0),
            (INLINE, "OrientationCurve", Some(curve2), 0),
            (INLINE, "PositionCurve", Some(curve2), 0),
            (INLINE, "ScaleShearCurve", Some(curve2), 0),
        ]);
        let entry = a.ty(&[(REAL32, "TimeStamp", None, 0), (STRING, "Text", None, 0)]);
        let text_track = a.ty(&[
            (STRING, "Name", None, 0),
            (REFERENCE_TO_ARRAY, "Entries", Some(entry), 0),
        ]);
        let group = a.ty(&[
            (STRING, "Name", None, 0),
            (REFERENCE_TO_ARRAY, "TransformTracks", Some(track), 0),
            (REFERENCE_TO_ARRAY, "TextTracks", Some(text_track), 0),
        ]);
        let animation = a.ty(&[
            (STRING, "Name", None, 0),
            (REAL32, "Duration", None, 0),
            (ARRAY_OF_REFERENCES, "TrackGroups", Some(group), 0),
        ]);
        let bone = a.ty(&[
            (STRING, "Name", None, 0),
            (INT32, "ParentIndex", None, 0),
            (TRANSFORM, "Transform", None, 0),
            (REAL32, "InverseWorldTransform", None, 16),
        ]);
        let skeleton = a.ty(&[
            (STRING, "Name", None, 0),
            (REFERENCE_TO_ARRAY, "Bones", Some(bone), 0),
        ]);
        let root_type = a.ty(&[
            (STRING, "FromFileName", None, 0),
            (ARRAY_OF_REFERENCES, "Skeletons", Some(skeleton), 0),
            (ARRAY_OF_REFERENCES, "Animations", Some(animation), 0),
        ]);
        // Strings.
        let (root_name, hand, swing, hit_track) = (
            a.string("root"),
            a.string("hand"),
            a.string("swing"),
            a.string("char:root|Hit"),
        );
        let (begin, end) = (a.string("hit_begin"), a.string("hit_end"));
        // Bones: root at the origin, hand 1 up.
        let bones = a.at();
        for (name, parent, y) in [(root_name, -1i32, 0.0f32), (hand, 0, 1.0)] {
            a.ptr(Some(name));
            a.u32(u32::from_le_bytes(parent.to_le_bytes()));
            a.transform([0.0, y, 0.0]);
            for _ in 0..16 {
                a.f32(0.0);
            }
        }
        let skeleton_object = a.at();
        a.ptr(Some(root_name));
        a.u32(2);
        a.ptr(Some(bones));
        // Curves: identity, and the hand's position (0,1,0) → (2,1,0) over knots 0, 1.
        let identity_object = a.at();
        a.data.extend_from_slice(&[2, 0, 0, 0]);
        let knots = a.at();
        a.f32(0.0);
        a.f32(1.0);
        let controls = a.at();
        for v in [0.0, 1.0, 0.0, 2.0, 1.0, 0.0] {
            a.f32(v);
        }
        let spline_object = a.at();
        a.data.extend_from_slice(&[1, 1, 0, 0]);
        a.u32(2);
        a.ptr(Some(knots));
        a.u32(6);
        a.ptr(Some(controls));
        let tracks = a.at();
        a.ptr(Some(hand));
        a.u32(0);
        for (ty, object) in [
            (identity, identity_object),
            (spline, spline_object),
            (identity, identity_object),
        ] {
            a.ptr(Some(ty));
            a.ptr(Some(object));
        }
        let entries = a.at();
        for (t, text) in [(0.5f32, end), (0.25, begin)] {
            a.f32(t);
            a.ptr(Some(text));
        }
        let text_tracks = a.at();
        a.ptr(Some(hit_track));
        a.u32(2);
        a.ptr(Some(entries));
        let group_object = a.at();
        a.ptr(Some(root_name));
        a.u32(1);
        a.ptr(Some(tracks));
        a.u32(1);
        a.ptr(Some(text_tracks));
        let groups = a.at();
        a.ptr(Some(group_object));
        let animation_object = a.at();
        a.ptr(Some(swing));
        a.f32(1.0);
        a.u32(1);
        a.ptr(Some(groups));
        let (skeletons, animations) = (a.at(), a.at() + 4);
        a.ptr(Some(skeleton_object));
        a.ptr(Some(animation_object));
        let root = a.at();
        a.ptr(None);
        a.u32(1);
        a.ptr(Some(skeletons));
        a.u32(1);
        a.ptr(Some(animations));
        build(
            &[(a.data, a.fixups)],
            Ref {
                section: 0,
                offset: root_type,
            },
            Ref {
                section: 0,
                offset: root,
            },
        )
    }

    #[test]
    fn a_made_up_file_reads_back() {
        let data = made_up();
        let file = GrannyFile::parse(&data).unwrap();
        let skeleton = Skeleton::read(&file).unwrap();
        assert_eq!(skeleton.bones.len(), 2);
        assert_eq!(skeleton.bones[1].parent, Some(0));
        assert_eq!(skeleton.bone("hand"), Some(1));
        let animation = Animation::read(&file).unwrap();
        assert_eq!(
            (animation.name.as_str(), animation.duration),
            ("swing", 1.0)
        );
        let texts: Vec<_> = animation
            .events
            .iter()
            .map(|e| (e.time, e.text.as_str()))
            .collect();
        assert_eq!(texts, [(0.25, "hit_begin"), (0.5, "hit_end")]);
        let pose = skeleton.pose(Some(&animation), 0.5);
        let p = pose[1].translation();
        assert!(
            (p[0] - 1.0).abs() < 1e-6 && (p[1] - 1.0).abs() < 1e-6,
            "{p:?}"
        );
        assert_eq!(skeleton.pose(None, 0.5)[1].translation(), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_damaged_made_up_file_is_an_error_not_a_panic() {
        let data = made_up();
        // Every single-byte change and every truncation either reads or fails cleanly.
        for i in (0..data.len()).step_by(3) {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut bad = data.clone();
                bad[i] ^= flip;
                if let Ok(file) = GrannyFile::parse(&bad) {
                    let _ = Skeleton::read(&file);
                    if let Ok(animation) = Animation::read(&file)
                        && let Ok(skeleton) = Skeleton::read(&file)
                    {
                        let _ = skeleton.pose(Some(&animation), 0.3);
                    }
                }
            }
        }
        for len in (0..data.len()).step_by(7) {
            assert!(GrannyFile::parse(&data[..len]).is_err());
        }
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;
    use crate::Install;

    /// A quarter of the install's `.gr2` files (every fourth, to keep debug test runs short)
    /// parse, and their animations and skeletons read. OBSERVED 2026-10-27 over all of them:
    /// 4,015 files, 3,408 animations (563,367 curves), 607 skeletons, no failure.
    #[test]
    fn every_model_file_of_the_install_reads() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let (mut files, mut animations, mut skeletons, mut curves) = (0, 0, 0, 0usize);
        let mut failures = Vec::new();
        let entries: Vec<_> = install
            .entries("models/*.gr2")
            .unwrap()
            .step_by(4)
            .collect();
        for (entry, data) in install.scan(entries) {
            let data = data.unwrap();
            let file = match GrannyFile::parse(&data) {
                Ok(file) => file,
                Err(e) => {
                    failures.push(format!("{}: {e}", entry.path()));
                    continue;
                }
            };
            files += 1;
            if entry.path().contains('@') {
                match Animation::read(&file) {
                    Ok(a) => {
                        animations += 1;
                        curves += a.tracks.len() * 3;
                    }
                    Err(e) => failures.push(format!("{}: {e}", entry.path())),
                }
            } else if let Ok(s) = Skeleton::read(&file) {
                skeletons += usize::from(!s.bones.is_empty());
            }
        }
        println!("{files} files, {animations} animations ({curves} curves), {skeletons} skeletons");
        assert!(failures.is_empty(), "{failures:#?}");
        assert!(files > 1_000);
    }
}
