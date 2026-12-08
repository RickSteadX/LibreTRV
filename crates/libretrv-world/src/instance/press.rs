//! The blocks a player presses (`InteractWithBlock` at their cell): each kind's handler rewrites
//! the cell's data word, on the client that pressed and on the authority alike (FACT 457, the
//! handlers of the block type table at 0x1413CFF30, slot 14 after the can-interact slot 12; the
//! client sends the press from `FUN_1408cf860`).
//!
//! | Kind | Block | Press | Source |
//! |---:|---|---|---|
//! | 90 | Music Note | the value (bits 0-23) becomes the next pitch of [`NEXT_PITCH`] at `min(value, 71)`; bits 24-26 set to 1 when they are not | FACT `FUN_14055e9a0`, `FUN_14055f230`, the table at 0x1413501F4 |
//! | 91 | Instrument | the value becomes `(value + 1) % 19` | FACT `FUN_14055e8e0` |
//! | 92 | Numbers | the value becomes `(value + 1) % 10` | FACT `FUN_14055f890` |
//! | 94 | LED | bits 16-17 swap 0 and 1, 2 and 3 | FACT `FUN_14055cc00` |
//! | 121 | Monorail track | a switch piece's value becomes the next of its ring of data/building_blocks.yaml | FACT `FUN_140581ba0` |
//!
//! The new word is the cell's own from then on ([`Instance::write_word`]), told to every player
//! present (INFERRED: `InteractWithBlock` was never captured, so the official answer is unseen;
//! ours that the others see it). A press where its player may not build is refused as a liquid
//! source's is: its cell as shown goes to that player again (ours). The LEDs are placed objects
//! (all 75 kind-94 items of the 475 install place themselves on an anchor cell): their anchor
//! cell keeps the press while the world is loaded, as does a generated cell, the server's change
//! (`crate::traps::Transient`); both are back to their own after a restart (ours). The sound a
//! press plays is the client's own.

use libretrv_content::kiwi::Cell;
use tracing::debug;

use crate::events::{BlockChange, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::guard::{self, EditCause};
use crate::instance::Instance;
use crate::worldgen::MATERIAL_BITS;

/// The Music Note block's kind.
pub const MUSIC_NOTE: u16 = 90;
/// The Instrument block's kind.
pub const INSTRUMENT: u16 = 91;
/// The Numbers block's kind.
pub const NUMBERS: u16 = 92;
/// The LED block's kind.
pub const LED: u16 = 94;

/// The Music Note's next pitch by its value, 0 to 71: the first int of each of the 72 entries of
/// 0x20 bytes at 0x1413501F4 (FACT, static data of the 457 exe; INFERRED the same in 475).
pub const NEXT_PITCH: [u32; 72] = [
    1, 12, 3, 14, 16, 6, 17, 8, 19, 21, 11, 22, 13, 24, 15, 26, 28, 18, 29, 20, 31, 33, 23, 34, 25,
    36, 27, 38, 40, 30, 41, 32, 62, 64, 35, 65, 37, 67, 39, 69, 71, 42, 60, 44, 62, 64, 47, 65, 49,
    67, 51, 69, 71, 54, 5, 56, 7, 9, 59, 10, 61, 53, 63, 55, 57, 66, 58, 68, 0, 70, 2, 4,
];

/// The data word a press makes of a cell of `kind` holding `data` (module docs); `None` for a
/// kind no press changes.
#[must_use]
pub fn pressed(kind: u16, data: u32) -> Option<u32> {
    let value = data & MATERIAL_BITS;
    let with_value = |value: u32| (data & !MATERIAL_BITS) | value;
    match kind {
        MUSIC_NOTE => {
            let pitch = NEXT_PITCH[value.min(71) as usize];
            let word = with_value(pitch);
            // Bits 24-26 at 1 (FACT `FUN_14055f230(cell, 1)`).
            Some((word & !0x0700_0000) | 0x0100_0000)
        }
        INSTRUMENT => Some(with_value((value + 1) % 19)),
        NUMBERS => Some(with_value((value + 1) % 10)),
        LED => Some(data ^ 0x0001_0000),
        _ => crate::building_blocks::switched(kind, data),
    }
}

impl Instance {
    /// `session`'s player pressed the block at `pos` (module docs): its new word kept and told to
    /// every player present, or, where the player may not build there, its cell as shown sent to
    /// that player again. `None` where no block a press changes shows there, or the player is not
    /// here.
    pub(crate) fn press_block(
        &mut self,
        session: SessionId,
        pos: BlockPos,
    ) -> Option<Vec<Outgoing>> {
        let account = self.sim.players.get(&session)?.account;
        let cell = self.cell_at(pos, self.is_open())?;
        let word = pressed(cell.kind, cell.data)?;
        let world = self.world().id;
        let change = |instance: &Self| BlockChange {
            pos,
            block: instance.block_at(pos),
        };
        let allowed = guard::authorize_block(&self.rules(), account, pos, EditCause::Place);
        let Ok(permit) = allowed else {
            debug!(%world, kind = cell.kind, "a block pressed where its player may not build; sent again");
            let event = WorldEvent::BlocksChanged(vec![change(self)]);
            return Some(vec![Outgoing::new(session, event)]);
        };
        // An object's anchor and a generated cell keep it while the world is loaded; a placed
        // block, with the block.
        if let Some(anchor) = self.anchors.get_mut(&pos) {
            anchor.data = word;
        } else if !self.write_word(&permit, Some(word)) {
            self.transient.set(pos, Cell { data: word, ..cell });
        }
        debug!(%world, kind = cell.kind, "a block pressed");
        Some(self.to_all(&WorldEvent::BlocksChanged(vec![change(self)])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_press_rewrites_the_cell_as_the_clients_handler_does() {
        // The LED: bit 16 flips, nothing else moves.
        assert_eq!(pressed(LED, 0x0300_0000), Some(0x0301_0000));
        assert_eq!(pressed(LED, 0x0003_0005), Some(0x0002_0005));
        // Numbers and the Instrument count round, the tool's bits kept.
        assert_eq!(pressed(NUMBERS, 0x0100_0009), Some(0x0100_0000));
        assert_eq!(pressed(NUMBERS, 3), Some(4));
        assert_eq!(pressed(INSTRUMENT, 18), Some(0));
        assert_eq!(pressed(INSTRUMENT, 0x1800_0004), Some(0x1800_0005));
        // The Music Note: the next pitch, and bits 24-26 at 1.
        assert_eq!(pressed(MUSIC_NOTE, 0), Some(0x0100_0001));
        assert_eq!(pressed(MUSIC_NOTE, 0x0100_0001), Some(0x0100_000C));
        assert_eq!(pressed(MUSIC_NOTE, 0x0600_0068), Some(0x0100_0000 | 4));
        // Other kinds: no press.
        assert_eq!(pressed(1, 0), None);
        assert_eq!(pressed(150, 0), None);
    }
}
