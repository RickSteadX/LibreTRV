//! A skeleton, an animation and the pose of the one under the other at a time.

use super::curve::{Channel, Curve};
use super::{GrannyError, GrannyFile, Kind, Object, Transform};

/// How many bones a skeleton may have (the install's largest has under 200).
pub const MAX_BONES: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Its parent's index, `None` for a root.
    pub parent: Option<usize>,
    /// Its rest transform, relative to its parent.
    pub rest: Transform,
}

/// A skeleton: bones, each after its parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub name: String,
    pub bones: Vec<Bone>,
}

/// One bone's animation.
#[derive(Debug, Clone, PartialEq)]
pub struct TransformTrack {
    /// The bone it animates.
    pub name: String,
    pub orientation: Curve,
    pub position: Curve,
    pub scale_shear: Curve,
}

/// A timed text event of an animation (`hit_begin`, `hit_end`, `interruptible`...).
#[derive(Debug, Clone, PartialEq)]
pub struct TextEvent {
    /// The text track's name (`char:root_JNT|Hit`).
    pub track: String,
    /// Seconds from the animation's start.
    pub time: f32,
    /// The event.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub name: String,
    /// Its length in seconds.
    pub duration: f32,
    pub tracks: Vec<TransformTrack>,
    /// Its text events, in time order.
    pub events: Vec<TextEvent>,
}

fn first<'a>(root: &Object<'a>, name: &'static str) -> Result<Object<'a>, GrannyError> {
    root.expect(name, Kind::ArrayOfReferences)?
        .as_array()?
        .into_iter()
        .next()
        .ok_or(GrannyError::Missing(name))
}

impl Skeleton {
    /// The first skeleton of `file`.
    pub fn read(file: &GrannyFile) -> Result<Self, GrannyError> {
        let skeleton = first(&file.root_object(), "Skeletons")?;
        let name = skeleton.string("Name")?.to_owned();
        let items = skeleton
            .expect("Bones", Kind::ReferenceToArray)?
            .as_array()?;
        if items.len() > MAX_BONES {
            return Err(GrannyError::Limit("bones in a skeleton"));
        }
        let mut bones = Vec::with_capacity(items.len());
        for (i, bone) in items.iter().enumerate() {
            let parent = bone.int("ParentIndex")?;
            let parent = match usize::try_from(parent) {
                Ok(p) if p < i => Some(p),
                Err(_) if parent == -1 => None,
                _ => return Err(GrannyError::Type("a bone's parent is not an earlier bone")),
            };
            let rest = bone.expect("Transform", Kind::Transform)?.as_transform()?;
            bones.push(Bone {
                name: bone.string("Name")?.to_owned(),
                parent,
                rest: rest.checked()?,
            });
        }
        Ok(Self { name, bones })
    }

    /// The index of the bone named `name`.
    #[must_use]
    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// The model-space transform of every bone under `animation` at time `t` (rest pose for
    /// `None`), each as a column-major 4x4 matrix.
    #[must_use]
    pub fn pose(&self, animation: Option<&Animation>, t: f32) -> Vec<Matrix> {
        let all: Vec<usize> = (0..self.bones.len()).collect();
        let mut pose = Vec::new();
        self.motion(animation, &all).pose(t, &mut pose);
        pose
    }

    /// The bones `indices` and their ancestors under `animation` (at rest for `None`), to pose at
    /// many times.
    #[must_use]
    pub fn motion<'a>(&self, animation: Option<&'a Animation>, indices: &[usize]) -> Motion<'a> {
        let mut kept = vec![false; self.bones.len()];
        for &index in indices {
            let mut bone = Some(index).filter(|&i| i < kept.len());
            while let Some(i) = bone.filter(|&i| !kept[i]) {
                kept[i] = true;
                bone = self.bones[i].parent;
            }
        }
        let tracks = animation.map_or(&[][..], |animation| &animation.tracks);
        let mut moved = vec![usize::MAX; kept.len()];
        let mut bones = Vec::new();
        for (i, bone) in self.bones.iter().enumerate().filter(|&(i, _)| kept[i]) {
            moved[i] = bones.len();
            let local = match tracks.iter().find(|track| track.name == bone.name) {
                Some(track) if track.moves() => Local::Moving(track),
                Some(track) => Local::Still(track.matrix(0.0)),
                None => {
                    let rest = &bone.rest;
                    let rest = Matrix::compose(rest.position, rest.orientation, rest.scale_shear);
                    Local::Still(rest)
                }
            };
            bones.push((bone.parent.map(|parent| moved[parent]), local));
        }
        let at = |&index: &usize| moved.get(index).copied().unwrap_or(usize::MAX);
        Motion {
            bones,
            at: indices.iter().map(at).collect(),
        }
    }
}

/// Some bones of a skeleton under an animation ([`Skeleton::motion`]).
#[derive(Debug)]
pub struct Motion<'a> {
    /// Each bone kept, after its parent: that parent's index here and its transform under it.
    bones: Vec<(Option<usize>, Local<'a>)>,
    /// Where each bone asked for is in `bones`; past them for one the skeleton lacks.
    pub at: Vec<usize>,
}

/// A bone's transform relative to its parent.
#[derive(Debug)]
enum Local<'a> {
    Still(Matrix),
    Moving(&'a TransformTrack),
}

impl Motion<'_> {
    /// The model-space transform of every bone kept at time `t`, into `pose`; [`Motion::at`] has
    /// the places of those asked for.
    pub fn pose(&self, t: f32, pose: &mut Vec<Matrix>) {
        pose.clear();
        for (parent, local) in &self.bones {
            let local = match local {
                Local::Still(local) => *local,
                Local::Moving(track) => track.matrix(t),
            };
            pose.push(match parent.and_then(|parent| pose.get(parent)) {
                Some(parent) => parent.mul(&local),
                None => local,
            });
        }
    }
}

impl Transform {
    /// The transform with the parts its flags leave out set to identity; an error when a value
    /// is not finite.
    fn checked(mut self) -> Result<Self, GrannyError> {
        if self.flags & 1 == 0 {
            self.position = [0.0; 3];
        }
        if self.flags & 2 == 0 {
            self.orientation = [0.0, 0.0, 0.0, 1.0];
        }
        if self.flags & 4 == 0 {
            self.scale_shear = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        let all = self
            .position
            .iter()
            .chain(&self.orientation)
            .chain(self.scale_shear.iter().flatten());
        if all.clone().all(|v| v.is_finite()) {
            Ok(self)
        } else {
            Err(GrannyError::Type("a transform value is not finite"))
        }
    }
}

impl TransformTrack {
    /// Whether its matrix depends on the time.
    fn moves(&self) -> bool {
        let curves = [&self.orientation, &self.position, &self.scale_shear];
        (curves.iter()).any(|curve| matches!(curve, Curve::Spline { .. }))
    }

    /// The bone's local matrix at `t`.
    #[must_use]
    pub fn matrix(&self, t: f32) -> Matrix {
        let p = self.position.sample(t, Channel::Position);
        let q = self.orientation.sample(t, Channel::Orientation);
        let s = self.scale_shear.sample(t, Channel::ScaleShear);
        Matrix::compose(
            [p[0], p[1], p[2]],
            [q[0], q[1], q[2], q[3]],
            std::array::from_fn(|r| [s[r * 3], s[r * 3 + 1], s[r * 3 + 2]]),
        )
    }
}

impl Animation {
    /// The first animation of `file`, with its first track group's tracks and events.
    pub fn read(file: &GrannyFile) -> Result<Self, GrannyError> {
        let animation = first(&file.root_object(), "Animations")?;
        let name = animation.string("Name")?.to_owned();
        let duration = animation.real("Duration")?;
        if !duration.is_finite() || duration < 0.0 {
            return Err(GrannyError::Type("animation duration out of range"));
        }
        let group = first(&animation, "TrackGroups")?;
        let mut tracks = Vec::new();
        for track in group
            .expect("TransformTracks", Kind::ReferenceToArray)?
            .as_array()?
        {
            let curve = |name: &'static str, channel| -> Result<Curve, GrannyError> {
                let data = track
                    .expect(name, Kind::Inline)?
                    .as_inline()?
                    .expect("CurveData", Kind::VariantReference)?
                    .as_variant()?;
                Curve::read(data, channel)
            };
            tracks.push(TransformTrack {
                name: track.string("Name")?.to_owned(),
                orientation: curve("OrientationCurve", Channel::Orientation)?,
                position: curve("PositionCurve", Channel::Position)?,
                scale_shear: curve("ScaleShearCurve", Channel::ScaleShear)?,
            });
        }
        let mut events = Vec::new();
        for text_track in group
            .expect("TextTracks", Kind::ReferenceToArray)?
            .as_array()?
        {
            let track = text_track.string("Name")?;
            for entry in text_track
                .expect("Entries", Kind::ReferenceToArray)?
                .as_array()?
            {
                let time = entry.real("TimeStamp")?;
                if !time.is_finite() {
                    return Err(GrannyError::Type("event time not finite"));
                }
                events.push(TextEvent {
                    track: track.to_owned(),
                    time,
                    text: entry.string("Text")?.to_owned(),
                });
            }
        }
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(Self {
            name,
            duration,
            tracks,
            events,
        })
    }
}

/// A 4x4 affine matrix, column major: `m[c][r]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix(pub [[f32; 4]; 4]);

impl Matrix {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// `position * rotation(orientation) * scale_shear` (the scale-shear's rows as stored).
    #[must_use]
    pub fn compose(position: [f32; 3], orientation: [f32; 4], scale_shear: [[f32; 3]; 3]) -> Self {
        let r = rotation(orientation);
        let mut m = Self::IDENTITY;
        for (c, column) in m.0.iter_mut().take(3).enumerate() {
            for (row, value) in column.iter_mut().take(3).enumerate() {
                *value = (0..3).map(|k| r[row][k] * scale_shear[k][c]).sum();
            }
        }
        m.0[3] = [position[0], position[1], position[2], 1.0];
        m
    }

    /// `self * other`.
    #[must_use]
    pub fn mul(&self, other: &Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, v) in col.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.0[k][r] * other.0[c][k]).sum();
            }
        }
        Self(out)
    }

    #[must_use]
    pub fn translation(&self) -> [f32; 3] {
        [self.0[3][0], self.0[3][1], self.0[3][2]]
    }

    /// Its rotation as a unit quaternion (x, y, z, w), the scale taken out of each axis.
    #[must_use]
    pub fn rotation(&self) -> [f32; 4] {
        let axis = |c: usize| {
            let v = [self.0[c][0], self.0[c][1], self.0[c][2]];
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if len > 0.0 { v.map(|x| x / len) } else { v }
        };
        let (x, y, z) = (axis(0), axis(1), axis(2));
        // m[r][c] of the rotation: columns are the axes.
        let m = |r: usize, c: usize| [x, y, z][c][r];
        let trace = m(0, 0) + m(1, 1) + m(2, 2);
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            [
                (m(2, 1) - m(1, 2)) / s,
                (m(0, 2) - m(2, 0)) / s,
                (m(1, 0) - m(0, 1)) / s,
                0.25 * s,
            ]
        } else if m(0, 0) > m(1, 1) && m(0, 0) > m(2, 2) {
            let s = (1.0 + m(0, 0) - m(1, 1) - m(2, 2)).sqrt() * 2.0;
            [
                0.25 * s,
                (m(0, 1) + m(1, 0)) / s,
                (m(0, 2) + m(2, 0)) / s,
                (m(2, 1) - m(1, 2)) / s,
            ]
        } else if m(1, 1) > m(2, 2) {
            let s = (1.0 + m(1, 1) - m(0, 0) - m(2, 2)).sqrt() * 2.0;
            [
                (m(0, 1) + m(1, 0)) / s,
                0.25 * s,
                (m(1, 2) + m(2, 1)) / s,
                (m(0, 2) - m(2, 0)) / s,
            ]
        } else {
            let s = (1.0 + m(2, 2) - m(0, 0) - m(1, 1)).sqrt() * 2.0;
            [
                (m(0, 2) + m(2, 0)) / s,
                (m(1, 2) + m(2, 1)) / s,
                0.25 * s,
                (m(1, 0) - m(0, 1)) / s,
            ]
        };
        let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        if len > 0.0 && len.is_finite() {
            let q = q.map(|v| v / len);
            // w >= 0, one sign for one rotation.
            if q[3] < 0.0 { q.map(|v| -v) } else { q }
        } else {
            [0.0, 0.0, 0.0, 1.0]
        }
    }

    /// The image of the point `p`.
    #[must_use]
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| {
            self.0[0][r] * p[0] + self.0[1][r] * p[1] + self.0[2][r] * p[2] + self.0[3][r]
        })
    }
}

/// The rotation matrix `r[row][col]` of a quaternion, normalised first.
fn rotation(q: [f32; 4]) -> [[f32; 3]; 3] {
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    let [x, y, z, w] = if len > 0.0 {
        q.map(|v| v / len)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    };
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY_SS: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[test]
    fn a_chain_composes_parent_first() {
        // Root turned 90 degrees about y (x -> -z), child 1 along x: the child lands at z = -1.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let root = Matrix::compose([0.0, 1.0, 0.0], [0.0, s, 0.0, s], IDENTITY_SS);
        let child = Matrix::compose([1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], IDENTITY_SS);
        let world = root.mul(&child);
        let p = world.translation();
        assert!((p[0]).abs() < 1e-6 && (p[1] - 1.0).abs() < 1e-6 && (p[2] + 1.0).abs() < 1e-6);
        let q = world.rotation();
        assert!((q[1] - s).abs() < 1e-5 && (q[3] - s).abs() < 1e-5);
        // A scale on the root reaches the child's place but not the rotation read back.
        let scaled = Matrix::compose(
            [0.0; 3],
            [0.0, 0.0, 0.0, 1.0],
            [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
        );
        let world = scaled.mul(&child);
        assert!((world.translation()[0] - 2.0).abs() < 1e-6);
        assert_eq!(world.rotation(), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(world.apply([0.0, 0.0, 1.0]), [2.0, 0.0, 2.0]);
    }

    #[test]
    fn rotations_round_trip() {
        for q in [
            [0.0, 0.0, 0.0, 1.0],
            [0.5, 0.5, 0.5, 0.5],
            [0.0, 0.0, 1.0, 0.0],
            [0.6, 0.0, 0.0, 0.8],
        ] {
            let back = Matrix::compose([0.0; 3], q, IDENTITY_SS).rotation();
            let dot: f32 = q.iter().zip(&back).map(|(a, b)| a * b).sum();
            assert!((dot.abs() - 1.0).abs() < 1e-5, "{q:?} {back:?}");
        }
    }
}
