//! Block, chunk and player coordinates.
//!
//! Block positions are `i32` triples, the type trove-store's [`Aabb`] uses for protected areas, and
//! any `i32` triple is a valid position. Everything derived from positions is computed so that no
//! input can overflow or panic: chunk coordinates use Euclidean division by a positive size, box
//! corners go through `i64` and report `None` when they leave the `i32` range, and distances go
//! through `f64`.
//!
//! Conventions (INFERRED, see [`crate::provisional`]): Y is up, one position unit is one block edge,
//! and arrays of blocks are linearised with X fastest, then Z, then Y.

use std::fmt;

use trove_store::Aabb;

/// A block position in world block coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockPos {
    /// East-west axis.
    pub x: i32,
    /// Vertical axis (up).
    pub y: i32,
    /// North-south axis.
    pub z: i32,
}

impl BlockPos {
    /// A position from its coordinates.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// A position from wider coordinates, if each fits in `i32`.
    pub fn from_i64(x: i64, y: i64, z: i64) -> Option<Self> {
        Some(Self {
            x: i32::try_from(x).ok()?,
            y: i32::try_from(y).ok()?,
            z: i32::try_from(z).ok()?,
        })
    }

    /// The coordinates as `[x, y, z]`.
    pub const fn to_array(self) -> [i32; 3] {
        [self.x, self.y, self.z]
    }

    /// The coordinates widened to `i64`.
    pub fn to_i64(self) -> [i64; 3] {
        [i64::from(self.x), i64::from(self.y), i64::from(self.z)]
    }

    /// This position moved by `(dx, dy, dz)`, if the result is still a valid position.
    pub fn offset(self, dx: i64, dy: i64, dz: i64) -> Option<Self> {
        let [x, y, z] = self.to_i64();
        Self::from_i64(x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?)
    }

    /// Whether the position lies inside `aabb` (bounds included).
    pub fn is_in(self, aabb: &Aabb) -> bool {
        aabb.contains(self.x, self.y, self.z)
    }
}

impl From<[i32; 3]> for BlockPos {
    fn from([x, y, z]: [i32; 3]) -> Self {
        Self { x, y, z }
    }
}

impl From<BlockPos> for [i32; 3] {
    fn from(pos: BlockPos) -> Self {
        pos.to_array()
    }
}

impl fmt::Display for BlockPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{},{})", self.x, self.y, self.z)
    }
}

/// A chunk position: block positions divided by the chunk size, rounded towards negative infinity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChunkPos {
    /// Chunk x.
    pub x: i32,
    /// Chunk y.
    pub y: i32,
    /// Chunk z.
    pub z: i32,
}

impl ChunkPos {
    /// A chunk position from its coordinates.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }
}

impl fmt::Display for ChunkPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{},{},{}]", self.x, self.y, self.z)
    }
}

/// Largest chunk edge [`ChunkGeometry::new`] accepts, so a chunk never holds more than 2^24
/// blocks.
pub const MAX_CHUNK_EDGE: u32 = 256;

/// Returned by [`ChunkGeometry::new`] for a size outside `1..=MAX_CHUNK_EDGE` on some axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("chunk size {size:?} is outside 1..={MAX_CHUNK_EDGE} on at least one axis")]
pub struct InvalidChunkGeometry {
    /// The requested size.
    pub size: [u32; 3],
}

/// The size of a chunk in blocks, per axis. Trove's real chunk geometry is unknown until S7b, so
/// it is a parameter ([`crate::provisional::DEFAULT_CHUNK_EDGE`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChunkGeometry {
    size: [u32; 3],
}

/// The cells persisted edits are grouped in (one `chunk_edits` row per cell). A format choice of
/// this crate, independent of the streaming chunk geometry; see [`crate::voxels`].
pub(crate) const STORAGE_CELL: ChunkGeometry = ChunkGeometry { size: [32, 32, 32] };

impl ChunkGeometry {
    /// A geometry of `size` blocks per axis, each in `1..=MAX_CHUNK_EDGE`.
    pub fn new(size: [u32; 3]) -> Result<Self, InvalidChunkGeometry> {
        if size
            .iter()
            .all(|&edge| (1..=MAX_CHUNK_EDGE).contains(&edge))
        {
            Ok(Self { size })
        } else {
            Err(InvalidChunkGeometry { size })
        }
    }

    /// A cubic geometry of `edge` blocks per axis.
    pub fn cubic(edge: u32) -> Result<Self, InvalidChunkGeometry> {
        Self::new([edge; 3])
    }

    /// Blocks per axis.
    pub fn size(&self) -> [u32; 3] {
        self.size
    }

    /// Blocks per chunk (at most 2^24).
    pub fn volume(&self) -> u32 {
        self.size.iter().product()
    }

    /// The chunk holding `pos`.
    pub fn chunk_of(&self, pos: BlockPos) -> ChunkPos {
        self.locate(pos).0
    }

    /// The chunk holding `pos` and the position's index inside it (X fastest, then Z, then Y).
    pub fn locate(&self, pos: BlockPos) -> (ChunkPos, u32) {
        let mut chunk = [0i32; 3];
        let mut local = [0u32; 3];
        for (axis, coord) in pos.to_array().into_iter().enumerate() {
            // The sizes are at most 256, so they fit i32, and Euclidean division by a positive
            // divisor cannot overflow; the remainder is in 0..size.
            let edge = self.size[axis] as i32;
            chunk[axis] = coord.div_euclid(edge);
            local[axis] = coord.rem_euclid(edge).unsigned_abs();
        }
        let [x, y, z] = chunk;
        (ChunkPos { x, y, z }, linear_index(local, self.size))
    }

    /// The block position of index `index` in `chunk`, or `None` when the index is outside the
    /// chunk or the position outside the `i32` range (possible only at the edges of that range).
    pub fn position(&self, chunk: ChunkPos, index: u32) -> Option<BlockPos> {
        let local = local_of_index(index, self.size)?;
        let origin = [chunk.x, chunk.y, chunk.z];
        let mut coords = [0i64; 3];
        for axis in 0..3 {
            coords[axis] =
                i64::from(origin[axis]) * i64::from(self.size[axis]) + i64::from(local[axis]);
        }
        BlockPos::from_i64(coords[0], coords[1], coords[2])
    }
}

impl Default for ChunkGeometry {
    fn default() -> Self {
        let edge = crate::provisional::DEFAULT_CHUNK_EDGE;
        Self {
            size: [edge, edge, edge],
        }
    }
}

/// Index of `local` in a box of `size` blocks, X fastest, then Z, then Y. Callers keep every size
/// at most 1024, so the result is below 2^30.
pub(crate) fn linear_index(local: [u32; 3], size: [u32; 3]) -> u32 {
    let [x, y, z] = local.map(u64::from);
    let [sx, _, sz] = size.map(u64::from);
    let index = x + z * sx + y * sx * sz;
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Inverse of [`linear_index`]: the local position of `index`, if it lies inside the box.
pub(crate) fn local_of_index(index: u32, size: [u32; 3]) -> Option<[u32; 3]> {
    let [sx, sy, sz] = size;
    if sx == 0 || sy == 0 || sz == 0 {
        return None;
    }
    let plane = u64::from(sx) * u64::from(sz);
    let index = u64::from(index);
    let y = index / plane;
    if y >= u64::from(sy) {
        return None;
    }
    let rest = index % plane;
    let z = rest / u64::from(sx);
    let x = rest % u64::from(sx);
    Some([
        u32::try_from(x).ok()?,
        u32::try_from(y).ok()?,
        u32::try_from(z).ok()?,
    ])
}

/// Number of blocks in a box of `size`, as `u64`.
pub(crate) fn volume_of(size: [u32; 3]) -> u64 {
    size.iter().map(|&edge| u64::from(edge)).product()
}

/// The box whose minimum corner is `min` and which spans `size` blocks per axis, if every corner
/// fits in `i32` and every size is at least 1.
pub(crate) fn box_at(min: [i64; 3], size: [u32; 3]) -> Option<Aabb> {
    let mut lo = [0i32; 3];
    let mut hi = [0i32; 3];
    for axis in 0..3 {
        let last = min[axis]
            .checked_add(i64::from(size[axis]))?
            .checked_sub(1)?;
        lo[axis] = i32::try_from(min[axis]).ok()?;
        hi[axis] = i32::try_from(last).ok()?;
    }
    Aabb::new(lo, hi).ok()
}

/// Whether `inner` lies entirely inside `outer`.
pub(crate) fn box_within(inner: &Aabb, outer: &Aabb) -> bool {
    let (imin, imax, omin, omax) = (inner.min(), inner.max(), outer.min(), outer.max());
    (0..3).all(|axis| omin[axis] <= imin[axis] && imax[axis] <= omax[axis])
}

/// Size of `aabb` per axis, if it fits `u32` (always true for boxes built by [`box_at`]).
pub(crate) fn box_size(aabb: &Aabb) -> Option<[u32; 3]> {
    let (min, max) = (aabb.min(), aabb.max());
    let mut size = [0u32; 3];
    for axis in 0..3 {
        let span = i64::from(max[axis]) - i64::from(min[axis]) + 1;
        size[axis] = u32::try_from(span).ok()?;
    }
    Some(size)
}

/// A player position, in blocks (see the module notes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    /// East-west.
    pub x: f32,
    /// Height.
    pub y: f32,
    /// North-south.
    pub z: f32,
}

impl Position {
    /// A position from its coordinates.
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// The coordinates as `[x, y, z]`.
    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    /// Whether every coordinate is finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    /// The block containing this position, or `None` for a non-finite position or one outside the
    /// `i32` block range.
    pub fn block(self) -> Option<BlockPos> {
        fn axis(value: f32) -> Option<i32> {
            let floor = f64::from(value).floor();
            if floor.is_finite() && floor >= f64::from(i32::MIN) && floor <= f64::from(i32::MAX) {
                // In range and integral, so the conversion is exact.
                Some(floor as i32)
            } else {
                None
            }
        }
        Some(BlockPos::new(axis(self.x)?, axis(self.y)?, axis(self.z)?))
    }

    /// Squared Euclidean distance, computed in `f64` (finite for any two finite positions).
    pub fn distance_squared(self, other: Position) -> f64 {
        let d = |a: f32, b: f32| f64::from(a) - f64::from(b);
        let (dx, dy, dz) = (d(self.x, other.x), d(self.y, other.y), d(self.z, other.z));
        dx * dx + dy * dy + dz * dz
    }

    /// The centre of block `pos`: where a cube of its loot appears (OBSERVED, gear-inventory.md
    /// section 5.5; FACT for the client's own cube of a broken block, `FUN_14076aff0`).
    pub fn centre_of(pos: BlockPos) -> Self {
        let at = |coord: i32| (f64::from(coord) + 0.5) as f32;
        Self::new(at(pos.x), at(pos.y), at(pos.z))
    }

    /// The centre of the top face of block `pos`: where a player standing on it is.
    pub fn standing_on(pos: BlockPos) -> Self {
        // f64 keeps the half-block offset exact before the (lossy for huge values) cast to f32.
        let at = |coord: i32, offset: f64| (f64::from(coord) + offset) as f32;
        Self::new(at(pos.x, 0.5), at(pos.y, 1.0), at(pos.z, 0.5))
    }

    /// Whether the position lies inside `aabb` grown by `margin` blocks on every side.
    pub(crate) fn is_near(self, aabb: &Aabb, margin: f32) -> bool {
        let (min, max) = (aabb.min(), aabb.max());
        let margin = f64::from(margin);
        [self.x, self.y, self.z]
            .into_iter()
            .enumerate()
            .all(|(axis, coord)| {
                let coord = f64::from(coord);
                coord >= f64::from(min[axis]) - margin
                    && coord <= f64::from(max[axis]) + 1.0 + margin
            })
    }
}

/// A player's facing: yaw and pitch in radians (INFERRED, see [`crate::provisional`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rotation {
    /// Rotation about the vertical axis.
    pub yaw: f32,
    /// Rotation above or below the horizon.
    pub pitch: f32,
}

impl Rotation {
    /// A rotation from yaw and pitch.
    pub const fn new(yaw: f32, pitch: f32) -> Self {
        Self { yaw, pitch }
    }

    /// Whether both angles are finite.
    pub fn is_finite(self) -> bool {
        self.yaw.is_finite() && self.pitch.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_rounds_towards_negative_infinity() {
        let geometry = ChunkGeometry::cubic(16).unwrap();
        assert_eq!(
            geometry.locate(BlockPos::new(0, 0, 0)),
            (ChunkPos::new(0, 0, 0), 0)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(15, 0, 0)),
            (ChunkPos::new(0, 0, 0), 15)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(16, 0, 0)),
            (ChunkPos::new(1, 0, 0), 0)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(-1, 0, 0)),
            (ChunkPos::new(-1, 0, 0), 15)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(0, 0, 1)),
            (ChunkPos::new(0, 0, 0), 16)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(0, 1, 0)),
            (ChunkPos::new(0, 0, 0), 256)
        );
        assert_eq!(
            geometry.locate(BlockPos::new(-17, -1, -16)),
            (ChunkPos::new(-2, -1, -1), 15 + 15 * 16 * 16)
        );
    }

    #[test]
    fn position_inverts_locate_including_extremes() {
        for size in [[16, 16, 16], [10, 7, 3], [1, 1, 1], [256, 256, 256]] {
            let geometry = ChunkGeometry::new(size).unwrap();
            for pos in [
                BlockPos::new(0, 0, 0),
                BlockPos::new(-1, -1, -1),
                BlockPos::new(i32::MIN, i32::MIN, i32::MIN),
                BlockPos::new(i32::MAX, i32::MAX, i32::MAX),
                BlockPos::new(i32::MIN, 5, i32::MAX),
                BlockPos::new(123_456, -98_765, 42),
            ] {
                let (chunk, index) = geometry.locate(pos);
                assert!(index < geometry.volume());
                assert_eq!(geometry.position(chunk, index), Some(pos), "{size:?} {pos}");
            }
        }
    }

    #[test]
    fn position_reports_out_of_range_instead_of_overflowing() {
        let geometry = ChunkGeometry::cubic(10).unwrap();
        // The chunk holding i32::MAX runs past it when the size does not divide 2^31.
        let (chunk, _) = geometry.locate(BlockPos::new(i32::MAX, 0, 0));
        assert_eq!(geometry.position(chunk, 9), None);
        assert_eq!(
            geometry.position(ChunkPos::new(i32::MAX, i32::MAX, i32::MAX), 0),
            None
        );
        assert_eq!(
            geometry.position(ChunkPos::new(0, 0, 0), geometry.volume()),
            None
        );
    }

    #[test]
    fn geometry_rejects_zero_and_oversized_edges() {
        assert!(ChunkGeometry::new([0, 16, 16]).is_err());
        assert!(ChunkGeometry::new([16, MAX_CHUNK_EDGE + 1, 16]).is_err());
        assert!(ChunkGeometry::new([1, MAX_CHUNK_EDGE, 3]).is_ok());
        assert_eq!(ChunkGeometry::default().size(), [16, 16, 16]);
    }

    #[test]
    fn linear_index_round_trips() {
        let size = [5, 3, 4];
        let mut seen = 0;
        for y in 0..3 {
            for z in 0..4 {
                for x in 0..5 {
                    let index = linear_index([x, y, z], size);
                    assert_eq!(index, seen, "X fastest, then Z, then Y");
                    assert_eq!(local_of_index(index, size), Some([x, y, z]));
                    seen += 1;
                }
            }
        }
        assert_eq!(local_of_index(seen, size), None);
        assert_eq!(local_of_index(0, [0, 1, 1]), None);
    }

    #[test]
    fn box_at_checks_the_i32_range() {
        let aabb = box_at([-2, 0, 5], [4, 1, 2]).unwrap();
        assert_eq!((aabb.min(), aabb.max()), ([-2, 0, 5], [1, 0, 6]));
        assert_eq!(box_size(&aabb), Some([4, 1, 2]));
        assert!(box_at([i64::from(i32::MAX), 0, 0], [2, 1, 1]).is_none());
        assert!(box_at([i64::from(i32::MIN) - 1, 0, 0], [2, 1, 1]).is_none());
        assert!(box_at([0, 0, 0], [0, 1, 1]).is_none());
        assert!(box_at([i64::MAX, 0, 0], [5, 1, 1]).is_none());
        let full = Aabb::new([i32::MIN; 3], [i32::MAX; 3]).unwrap();
        assert_eq!(box_size(&full), None);
        assert!(box_within(&aabb, &full));
        assert!(!box_within(&full, &aabb));
    }

    #[test]
    fn offset_and_from_i64_never_overflow() {
        let max = BlockPos::new(i32::MAX, i32::MAX, i32::MAX);
        assert_eq!(max.offset(1, 0, 0), None);
        assert_eq!(max.offset(i64::MAX, 0, 0), None);
        assert_eq!(
            max.offset(-1, 0, 0),
            Some(BlockPos::new(i32::MAX - 1, i32::MAX, i32::MAX))
        );
        assert_eq!(BlockPos::new(0, 0, 0).offset(i64::MIN, 0, 0), None);
        assert_eq!(BlockPos::from_i64(i64::from(i32::MIN) - 1, 0, 0), None);
    }

    #[test]
    fn position_block_floors_and_rejects_extremes() {
        assert_eq!(
            Position::new(0.5, 1.0, -0.5).block(),
            Some(BlockPos::new(0, 1, -1))
        );
        assert_eq!(
            Position::new(-1e-7, 0.0, 0.0).block(),
            Some(BlockPos::new(-1, 0, 0))
        );
        assert_eq!(Position::new(f32::NAN, 0.0, 0.0).block(), None);
        assert_eq!(Position::new(f32::INFINITY, 0.0, 0.0).block(), None);
        assert_eq!(Position::new(f32::MAX, 0.0, 0.0).block(), None);
        assert_eq!(Position::new(-3e9, 0.0, 0.0).block(), None);
        assert_eq!(
            Position::new(-2_147_483_648.0, 0.0, 0.0).block(),
            Some(BlockPos::new(i32::MIN, 0, 0))
        );
        let far = Position::new(f32::MAX, f32::MAX, f32::MAX);
        let near = Position::new(-f32::MAX, -f32::MAX, -f32::MAX);
        assert!(far.distance_squared(near).is_finite());
    }

    #[test]
    fn standing_on_is_the_top_face_centre() {
        assert_eq!(
            Position::standing_on(BlockPos::new(0, 31, -1)),
            Position::new(0.5, 32.0, -0.5)
        );
        let extreme = Position::standing_on(BlockPos::new(i32::MAX, i32::MIN, i32::MAX));
        assert!(extreme.is_finite());
    }

    #[test]
    fn is_near_allows_the_margin_only() {
        let bounds = Aabb::new([0, 0, 0], [9, 9, 9]).unwrap();
        assert!(Position::new(0.0, 0.0, 0.0).is_near(&bounds, 0.0));
        assert!(Position::new(10.0, 10.0, 10.0).is_near(&bounds, 0.0));
        assert!(!Position::new(10.5, 0.0, 0.0).is_near(&bounds, 0.0));
        assert!(Position::new(10.5, -2.0, 0.0).is_near(&bounds, 2.0));
        assert!(!Position::new(0.0, -2.5, 0.0).is_near(&bounds, 2.0));
    }
}
