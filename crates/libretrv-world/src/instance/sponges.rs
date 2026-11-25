//! A thrown sponge's pick-up (gardening design D16). Its impact holds a 0x1A0 ([`Sponge`]); at
//! its first tick the entity asks the world to take each cell within f0 that holds one of its
//! liquids. Where the thrower may edit and the cell is not protected ([`PROTECTED_CELL_BIT`]),
//! the cell becomes air in one block change (which wakes the flow there) and the thrower gets one
//! block of the liquid's item per cell into its build bag, with no cube: the palette's item of
//! the liquid's kind at value 0 (`placeable/block/gameplay/water` for 19, FACT the install). Its
//! shell stops on a liquid's top (0xAE f21), so it takes the top.
//!
//! WIKI: a sponge yields "only in an area the player is allowed to edit"; the protected bit, the
//! radius and one block per cell are INFERRED (U18). On dry ground, or where the thrower may not
//! edit, it is used up for nothing (the wiki's sponge returning from a restricted zone is not
//! built: its 0x4E's use is UNKNOWN).

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{MeleeShape, Sponge};

use super::Instance;
use crate::ability_entities::cells::shape_cells;
use crate::block::Block;
use crate::columns::PROTECTED_CELL_BIT;
use crate::events::{BlockChange, Outgoing, SessionId};
use crate::guard::{self, EditCause};
use crate::loot::ItemStack;

/// A sponge's ask: its thrower, where it stands and its 0x1A0.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Soak {
    pub(crate) thrower: SessionId,
    pub(crate) at: [f32; 3],
    pub(crate) sponge: Sponge,
}

impl Instance {
    /// Takes up the sponges' asks since the last tick: the block change for every player present,
    /// and the blocks each thrower gets.
    pub(crate) fn soak(&mut self) -> (Vec<Outgoing>, Vec<(SessionId, Vec<ItemStack>)>) {
        let (mut changes, mut given) = (Vec::new(), Vec::new());
        for soak in std::mem::take(&mut self.sim.soaks) {
            let Ok(editor) = self.account_of(soak.thrower) else {
                continue;
            };
            let mut items = Vec::new();
            let sphere = MeleeShape::Sphere {
                radius: soak.sponge.radius,
            };
            for pos in shape_cells(sphere, soak.at, 0.0) {
                let Some(Cell { kind, data, .. }) = self.cell_at(pos, self.is_open()) else {
                    continue;
                };
                let Some(liquid) = soak.sponge.liquid_of(i64::from(kind)) else {
                    continue;
                };
                let cause = EditCause::Place;
                let permit = guard::authorize_block(&self.rules(), editor, pos, cause);
                let Some(permit) = permit.ok().filter(|_| data & PROTECTED_CELL_BIT == 0) else {
                    continue;
                };
                // Generated water is no block, so the world's own cell is written rather than
                // edited (`Instance::edit`), or its change to air would be lost. A flowed cell over
                // it leaves the flow's layer with it.
                let base = self.blocks().base_cell(pos, self.is_open());
                let own =
                    base.is_some_and(|base| soak.sponge.liquid_of(i64::from(base.kind)).is_some());
                let flowed = self.take_flowed(pos);
                if (own && self.write_block(&permit, Block::Air)) || flowed {
                    changes.push(BlockChange {
                        pos,
                        block: self.block_at(pos),
                    });
                    let blocks = &self.content.blocks;
                    let id = blocks.palette_block(liquid, 0, 0);
                    let item = id.and_then(|id| blocks.get(id));
                    items.extend(item.map(|item| ItemStack::new(item.key.path.clone(), 1)));
                }
            }
            if !items.is_empty() {
                given.push((soak.thrower, items));
            }
        }
        (self.tell_changes(changes, None), given)
    }
}
