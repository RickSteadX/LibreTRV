//! The Escrow's own moves: what a player offers in a trade waits in
//! its Escrow ([`ContainerKind::Escrow`]), a stored container, so an offer survives a crash with
//! no table of its own and goes back to its owner's bag at the next join or post use, as the
//! client's own session start empties it (FACT `FUN_1406d05e0`).
//!
//! The Escrow is kept compact, its stacks from slot 0 with no gap: [`Inventory::into_escrow`]
//! merges onto a stack of the same item or appends after the last stack, and
//! [`Inventory::out_of_escrow`] takes a stack and closes the gap (ours; a valid container state
//! whether the client reads a fixed 16 or a growing list).

use libretrv_content::tables::ItemCatalog;

use super::{ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, Touched};
use crate::events::EntityIds;
use crate::loot::ItemStack;

const ESCROW: ContainerKind = ContainerKind::Escrow;

impl Inventory {
    /// Moves `count` of the item in slot `at` of `from` into the Escrow: onto its first stack of
    /// the same item that stacks and has room (that stack keeps its entity), else as a clone under
    /// a new id from `ids` after its last stack. The quick slots that named the slot clear when it
    /// empties. Whether the item may trade is the caller's ([`crate::trade::tradable`]).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoAccess`],
    /// [`InventoryRefusal::NoItem`], [`InventoryRefusal::BadCount`] for a count of 0 or above the
    /// stack, [`InventoryRefusal::CannotHold`] from a container that takes no plain move (the
    /// Escrow itself, the class gear, the gems) or for a collected item's copy, and
    /// [`InventoryRefusal::NoRoom`] when the Escrow's slots are all taken.
    pub fn into_escrow(
        &mut self,
        from: ContainerKind,
        at: usize,
        count: u32,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let held = self.open(from)?.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        if !from.takes_plain_moves() || self.collected(from, at) {
            return Err(InventoryRefusal::CannotHold);
        }
        let item = held.item.clone();
        let stackable = items.get(&item.prefab).is_some_and(|def| def.stackable);
        let escrow = self
            .containers
            .get(&ESCROW)
            .ok_or(InventoryRefusal::NoContainer)?;
        let last = escrow.after_last();
        let onto = (0..last).find(|&slot| {
            escrow
                .can_place(slot, &item.prefab, &item.data, stackable, count)
                .is_ok()
                && escrow.get(slot).is_some()
        });
        let target = match onto {
            Some(slot) => slot,
            None if escrow.valid(last) => last,
            None => return Err(InventoryRefusal::NoRoom),
        };
        let mut touched = Touched::of(self);
        if let Some(source) = self.containers.get_mut(&from) {
            source.remove(at, count);
        }
        touched.slot(from, at);
        if let Some(escrow) = self.containers.get_mut(&ESCROW) {
            escrow.add_at(target, item.clone_as(ids.next()), count);
        }
        touched.slot(ESCROW, target);
        let mut update = touched.finish(self);
        update.merge(self.clear_quick_slots(from, at));
        Ok(update)
    }

    /// Moves `count` of the Escrow's slot `at` back into the container its category names, as
    /// [`Inventory::add`] puts it (its data and decay statuses kept, `now` in Unix milliseconds),
    /// all of it or nothing; a slot it empties closes up.
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoItem`],
    /// [`InventoryRefusal::BadCount`], and what [`Inventory::add`] refuses
    /// ([`InventoryRefusal::NoRoom`], [`InventoryRefusal::UnknownItem`]).
    pub fn out_of_escrow(
        &mut self,
        at: usize,
        count: u32,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let escrow = self
            .containers
            .get(&ESCROW)
            .ok_or(InventoryRefusal::NoContainer)?;
        let held = escrow.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let stack = ItemStack {
            prefab: held.item.prefab.clone(),
            count,
            data: held.item.data.clone(),
            decay: held.item.decay.clone(),
        };
        let last = escrow.after_last();
        // The add first: it refuses before anything changed.
        let mut update = self.add(&stack, items, ids, now)?;
        let mut touched = Touched::of(self);
        if let Some(escrow) = self.containers.get_mut(&ESCROW) {
            escrow.remove(at, count);
            if escrow.get(at).is_none() {
                escrow.close_gap(at);
                for slot in at..last {
                    touched.slot(ESCROW, slot);
                }
            }
        }
        touched.slot(ESCROW, at);
        update.merge(touched.finish(self));
        Ok(update)
    }

    /// Takes `count` of the Escrow's slot `at` away for good: a done trade's offer, which the
    /// partner receives.
    ///
    /// # Errors
    ///
    /// As [`Inventory::take`].
    pub(crate) fn take_offer(
        &mut self,
        at: usize,
        count: u32,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        self.take_any(ESCROW, at, count)
    }

    /// Empties the Escrow into the containers the stacks' categories name
    /// ([`Inventory::out_of_escrow`]): what a join and a trade's end do. A stack
    /// that does not fit stays. Returns the change and how many stacks stayed.
    pub fn pour_escrow(
        &mut self,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
    ) -> (InventoryUpdate, usize) {
        let mut update = InventoryUpdate::default();
        let mut stayed = 0;
        let mut at = 0;
        while let Some(count) = self.container(ESCROW).and_then(|escrow| {
            (at < escrow.after_last()).then(|| escrow.get(at).map(|slot| slot.count))
        }) {
            let Some(count) = count else {
                at += 1;
                continue;
            };
            match self.out_of_escrow(at, count, items, ids, now) {
                // The gap closed, so the next stack is now at `at`.
                Ok(poured) => update.merge(poured),
                Err(_) => {
                    stayed += 1;
                    at += 1;
                }
            }
        }
        (update, stayed)
    }
}
