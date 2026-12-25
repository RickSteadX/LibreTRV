//! Frameworks: an item whose 0x324 names a blueprint (`frameworks/FW_*.blueprint`,
//! `libretrv_content::tables::ItemDef::framework`) builds it where its player places it. In build
//! 457 the framework tool `FUN_1401330b0` sends `SetPlacement (vec3 cell, int rotation)`. The
//! wiki says frameworks build themselves. trvd builds the whole blueprint at once, its blocks
//! only. The official build takes time, `$BlueprintPlaceableFail_Scheduled` one at a time, which
//! no capture shows.

use std::collections::BTreeMap;

use crate::block::Block;
use crate::block_kinds;
use crate::columns::PROTECTED_CELL_BIT;
use crate::dungeon_reach::BLOCK_TOOL_POWER;
use crate::error::WorldError;
use crate::events::{BlockChange, Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::guard::{self, EditCause};
use crate::instance::Instance;

impl Instance {
    /// `session`'s player builds a framework whose blocks are `cells`: every player
    /// present is told the blocks placed. What they are told, and the cells that changed. One
    /// that meets a block of the world its player could not mine ([`Instance::unminable`]) is
    /// refused whole.
    pub(crate) fn build_framework(
        &mut self,
        session: SessionId,
        cells: &[BlockChange],
    ) -> Result<(Vec<Outgoing>, Vec<BlockPos>), WorldError> {
        let editor = self.account_of(session)?;
        let wanted: BTreeMap<BlockPos, Block> =
            cells.iter().map(|cell| (cell.pos, cell.block)).collect();
        let rules = self.rules();
        let mut permits = Vec::with_capacity(wanted.len());
        for (pos, block) in wanted {
            let refused = |reason| Err(self.object_rejection(pos, reason));
            let permit = match guard::authorize_block(&rules, editor, pos, EditCause::Place) {
                Ok(permit) => permit,
                Err(reason) => return refused(reason),
            };
            if self.object_at(pos).is_some() {
                return refused(crate::RejectReason::Occupied);
            }
            let was = self.block_at(pos);
            let lot = (self.plots.at(pos)).and_then(|plot| plot.cornerstone.as_ref());
            let planted = lot
                .is_some_and(|lot| lot.upkeep_view(pos, &self.content().blocks).is_some())
                || self.club_upkeep_view(pos).is_some();
            if was != block && !block.is_air() && !planted {
                if self.unminable(pos) {
                    return refused(crate::RejectReason::Unbreakable);
                }
                permits.push((permit, block, was));
            }
        }
        let (mut changes, mut were) = (Vec::with_capacity(permits.len()), Vec::new());
        for (permit, block, was) in permits {
            if self.write_block(&permit, block) {
                let pos = permit.pos();
                changes.push(BlockChange {
                    pos,
                    block: self.block_at(pos),
                });
                were.push(was);
            }
        }
        let placed = changes.iter().map(|change| change.pos).collect();
        Ok((self.tell_replaced(changes, &were, None), placed))
    }

    /// Whether the generated terrain holds a block at `pos` that the block tool may not take: a
    /// dungeon's barricade or hard wall, bedrock or a protected cell. A liquid is harder than the
    /// tool too, but blocks are placed into it.
    fn unminable(&self, pos: BlockPos) -> bool {
        let shown = (self.is_generated(pos))
            .then(|| self.cell_at(pos, self.is_open()))
            .flatten();
        shown.is_some_and(|cell| {
            let hardness = block_kinds::hardness(cell.kind, block_kinds::variant(cell.data));
            let hard = hardness > BLOCK_TOOL_POWER && !block_kinds::liquid(cell.kind);
            cell.is_solid() && (hard || cell.data & PROTECTED_CELL_BIT != 0)
        })
    }
}
