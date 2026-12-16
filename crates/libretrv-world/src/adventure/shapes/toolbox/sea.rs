//! The sea of a family that fills its own, the adventure2 worlds' (the Everdark's, the Drowned
//! World's): its liquid to the family's sea level over every natural column under it (OBSERVED,
//! the Everdark: the land's ponds hold the sea's water at its level). Such a shape does not flood
//! through the adventure seas ([`super::super::Shape::floods`] false).

use super::super::LiquidKind;

/// A family's own sea: its top and its liquid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sea {
    pub(crate) level: i32,
    pub(crate) kind: LiquidKind,
}

impl Sea {
    /// The family's water to `level`.
    pub(crate) fn water(level: i32) -> Self {
        Self {
            level,
            kind: LiquidKind::Water,
        }
    }

    /// The liquid over ground whose top is `height`: the sea's, to its level, where the ground
    /// lies under it.
    pub(crate) fn over(self, height: i32) -> Option<(i32, LiquidKind)> {
        (height < self.level).then_some((self.level, self.kind))
    }
}
