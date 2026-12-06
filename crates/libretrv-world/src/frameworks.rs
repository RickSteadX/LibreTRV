//! Frameworks: an item whose 0x324 names a blueprint (`frameworks/FW_*.blueprint`,
//! `libretrv_content::tables::ItemDef::framework`) builds it where its player places it
//! (FACT 457: the framework tool `FUN_1401330b0` sends `SetPlacement (vec3 cell, int rotation)`;
//! WIKI: frameworks build themselves). trvd builds the whole blueprint at once, its blocks only
//! (ours: the official build takes time, `$BlueprintPlaceableFail_Scheduled` one at a time, which no
//! capture shows). The cells come from trvd's stamp plan (`crate::world::stamp` there).
//!
//! A framework is refused whole when a cell of it lies where its player may not place a block
//! (the edit's own rules), on a placed object, or past the world's bounds. Its blocks take the
//! place of those they meet, as the items' descriptions say they destroy what they intersect
//! (FACT, the install's texts), but for a garden plant, which stays (ours). The item goes from the
//! build bag only when a block was placed.

use std::collections::BTreeMap;

use crate::block::Block;
use crate::error::WorldError;
use crate::events::{BlockChange, Outgoing, SessionId};
use crate::geom::BlockPos;
use crate::guard::{self, EditCause};
use crate::instance::Instance;

impl Instance {
    /// `session`'s player builds a framework whose blocks are `cells` (module docs): every player
    /// present is told the blocks placed. What they are told, and the cells that changed.
    ///
    /// # Errors
    ///
    /// [`WorldError::EditRejected`] at the first cell refused, nothing placed;
    /// [`WorldError::UnknownSession`] for a player not here.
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
            let planted =
                lot.is_some_and(|lot| lot.upkeep_view(pos, &self.content().blocks).is_some());
            if was != block && !block.is_air() && !planted {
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
}
