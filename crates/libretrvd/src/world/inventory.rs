//! The client's inventory requests, read into libretrv-world's ([`InventoryRequest`]):
//! each event's parameters and the container its field 4 names
//! (docs/research/gear-inventory.md section 3, the parameter layouts FACT from the client's
//! senders).
//!
//! | Event | Field 4 | Parameters | Request |
//! |---|---|---|---|
//! | `SwapItemsWithinInventory` | none (the player) | (i64 owner, int container index, int from, int to, int count) | [`InventoryRequest::Swap`] |
//! | `GiveTo` | the source container's index | (i64 target entity, int slot, int count, int target container index, int requester, int target slot or −1) | [`InventoryRequest::Give`] |
//! | `TakeFrom` | the target container's index | (i64 source entity, int slot, int count, int source container index, int requester, int target slot or −1) | [`InventoryRequest::Give`] |
//! | `TrashItem` | the container's index | (int slot, int count) | [`InventoryRequest::Trash`] |
//! | `ReorderAndCleanUp` | the container's index | (int first, int end, list of (int slot, i64 entity)) | [`InventoryRequest::Sort`] |
//! | `GiveTo` into the Escrow | the source container's index, or 8 (the player inventory) with a global slot | (i64 own entity, int slot, int count, int 113, int 30, int −1) (FACT, `FUN_1402a01d0`) | [`Asked::Escrow`], [`EscrowMove::In`] |
//! | `GiveTo` or `TakeFrom` out of the Escrow | `GiveTo`'s 113, or `TakeFrom` naming 113 as its source | as above | [`Asked::Escrow`], [`EscrowMove::Out`] |
//! | `SetQuickSlot` | 47, the quick slots | (int mode, int index, int global slot) | [`InventoryRequest::QuickSlot`] |
//! | `SetUIShownSlots` | 8, the player inventory | (int 0, int 55 or −1, int container index) | none: the official server never answered it (OBSERVED, section 3.7) |
//! | `Expand` | 8 | (int) | none: bag expansions are not served, every bag being at its largest |
//!
//! trvd serves the moves between the player's own containers, and `GiveTo` and `TakeFrom` naming
//! a community chest's entity and its ServiceInventory (index 1041, [`Asked::Chest`]; OBSERVED on
//! the rig, `GiveTo (chest, slot, count, 1041, 845, target)`), or a club chest's service and its
//! 0x1A6 (index 211, the same form, INFERRED), and Clubits given into a club's vault (index 407,
//! [`Asked::Donate`], the same form, INFERRED); a request naming
//! any other entity (another player's) is not read. A move of the player's own into or out of its
//! Escrow (index 113) is a trade's offer ([`Asked::Escrow`]): only a
//! trade may fill or empty it, and the stack out goes to its category's container whatever
//! container the request names (ours). The list of pairs of `ReorderAndCleanUp`
//! counts its pairs (FACT, net-events.md), so the codec reads half of it as the list and the rest
//! as the parameters after it; the reader joins them again.

use libretrv_world::chests::ChestMove;
use libretrv_world::inventory::{ContainerKind, QuickSlotMode, resolve_global};
use libretrv_world::{EntityId, InventoryRequest};

use super::net_event::Param;

/// `SwapItemsWithinInventory`.
pub(crate) const SWAP_ITEMS_WITHIN_INVENTORY: &str = "SwapItemsWithinInventory";
/// `GiveTo`.
pub(crate) const GIVE_TO: &str = "GiveTo";
/// `TakeFrom`.
pub(crate) const TAKE_FROM: &str = "TakeFrom";
/// `TrashItem`.
pub(crate) const TRASH_ITEM: &str = "TrashItem";
/// `ReorderAndCleanUp`.
pub(crate) const REORDER_AND_CLEAN_UP: &str = "ReorderAndCleanUp";
/// `SetQuickSlot`.
pub(crate) const SET_QUICK_SLOT: &str = "SetQuickSlot";
/// `SetUIShownSlots`.
pub(crate) const SET_UI_SHOWN_SLOTS: &str = "SetUIShownSlots";
/// `Expand`.
pub(crate) const EXPAND: &str = "Expand";

/// The player inventory's registry index, by which a request names an item with a global slot
/// (FACT, `FUN_1408d5060`; `SetUIShownSlots`' field 4).
const PLAYER_INVENTORY: i64 = 8;

/// The events this module reads.
pub(crate) const INVENTORY_EVENTS: [&str; 8] = [
    SWAP_ITEMS_WITHIN_INVENTORY,
    GIVE_TO,
    TAKE_FROM,
    TRASH_ITEM,
    REORDER_AND_CLEAN_UP,
    SET_QUICK_SLOT,
    SET_UI_SHOWN_SLOTS,
    EXPAND,
];

/// What an inventory event asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// A request for the world host.
    Request(InventoryRequest),
    /// An event the official server did not answer (`SetUIShownSlots`).
    Nothing,
    /// A bag expansion (`Expand`), which trvd does not serve.
    Expansion,
    /// A move into or out of the community chest shown as `chest` (`GiveTo` or `TakeFrom`
    /// naming its entity and its ServiceInventory, index 1041).
    Chest {
        /// The chest's entity.
        chest: EntityId,
        /// The move.
        request: ChestMove,
    },
    /// Clubits given into the club's vault shown as `vault` (`GiveTo` naming its entity and the
    /// vault's index, 407): the source container, its slot and how many.
    Donate {
        /// The vault's entity.
        vault: EntityId,
        /// Where from, and how many.
        from: (ContainerKind, usize, u32),
    },
    /// An offer's change: a move into or out of the player's own Escrow (index 113) in a trade
    /// at a trading post (`GiveTo` or `TakeFrom` naming it).
    Escrow {
        /// The move.
        request: EscrowMove,
    },
}

/// A move into or out of the player's Escrow ([`Asked::Escrow`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EscrowMove {
    /// `count` of the stack in local slot `at` of `from` offered.
    In {
        /// The container.
        from: ContainerKind,
        /// The slot in it.
        at: usize,
        /// How many.
        count: u32,
    },
    /// `count` of the Escrow's slot `at` taken back, into its category's container.
    Out {
        /// The Escrow's slot.
        at: usize,
        /// How many.
        count: u32,
    },
}

/// Why an inventory event was not read; no value of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Unread {
    /// Its parameters or field 4 are not in the event's layout.
    #[error("parameters in another layout")]
    Layout,
    /// It names an entity other than the player's own.
    #[error("another entity's inventory")]
    OtherEntity,
    /// It names a container index that is none of the player's.
    #[error("no container of the player's")]
    Container,
}

/// The container and local slot a request names an item of the player's by: a container index
/// with its local slot, or the player inventory's (8) with a global slot (the client's form is
/// unread, so both are taken; an Escrow offer's and a listing's alike).
#[must_use]
pub(crate) fn item_place(index: i64, slot: i64) -> Option<(ContainerKind, usize)> {
    match index {
        PLAYER_INVENTORY => resolve_global(slot),
        index => Some((
            ContainerKind::from_index(u32::try_from(index).ok()?)?,
            usize::try_from(slot).ok()?,
        )),
    }
}

/// The container index of a club's vault, `ClubVault` (FACT, the component index of 0x32E).
const CLUB_VAULT_INDEX: i64 = 407;

/// Whether a move's container index names a chest's storage: a community chest's
/// ServiceInventory (1041) or a club chest's (211).
fn chest_index(index: i64) -> bool {
    [ContainerKind::Service, ContainerKind::ClubService]
        .into_iter()
        .any(|kind| index == i64::from(kind.index()))
}

/// Reads the inventory event `name` of the player of entity `own`, with field 4 `component` and
/// the parameters `params` (module docs).
///
/// # Errors
///
/// [`Unread`] when the event is not in its layout or names something trvd does not serve.
pub(crate) fn read(
    name: &str,
    component: Option<u32>,
    params: &[Param],
    own: u64,
) -> Result<Asked, Unread> {
    let int = |at: usize| params.get(at).and_then(Param::as_i64).ok_or(Unread::Layout);
    let slot = |at: usize| usize::try_from(int(at)?).map_err(|_| Unread::Layout);
    let count = |at: usize| u32::try_from(int(at)?).map_err(|_| Unread::Layout);
    let entity = |at: usize| {
        let entity = int(at)?;
        if u64::try_from(entity) == Ok(own) {
            Ok(())
        } else {
            Err(Unread::OtherEntity)
        }
    };
    let container = |index: i64| {
        u32::try_from(index)
            .ok()
            .and_then(ContainerKind::from_index)
            .ok_or(Unread::Container)
    };
    let field_4 = || container(i64::from(component.ok_or(Unread::Layout)?));
    let target = |at: usize| match int(at)? {
        -1 => Ok(None),
        slot => usize::try_from(slot).map(Some).map_err(|_| Unread::Layout),
    };
    let source = |index: i64, at: usize| item_place(index, int(at)?).ok_or(Unread::Container);
    let escrow = i64::from(ContainerKind::Escrow.index());
    let named_4 = component.map(i64::from);
    let request = match name {
        SWAP_ITEMS_WITHIN_INVENTORY => {
            entity(0)?;
            InventoryRequest::Swap {
                container: container(int(1)?)?,
                from: slot(2)?,
                to: slot(3)?,
                count: count(4)?,
            }
        }
        // Into a club's vault: its service and the vault's index (`club_fixtures`).
        GIVE_TO if int(3)? == CLUB_VAULT_INDEX && entity(0).is_err() => {
            return Ok(Asked::Donate {
                vault: EntityId(u64::try_from(int(0)?).map_err(|_| Unread::Layout)?),
                from: (field_4()?, slot(1)?, count(2)?),
            });
        }
        // Into a community chest or a club's: the chest's service and its ServiceInventory
        // (libretrv_world::chests).
        GIVE_TO if chest_index(int(3)?) && entity(0).is_err() => {
            return Ok(Asked::Chest {
                chest: EntityId(u64::try_from(int(0)?).map_err(|_| Unread::Layout)?),
                request: ChestMove::Deposit {
                    from: field_4()?,
                    at: slot(1)?,
                    count: count(2)?,
                    target: target(5)?,
                },
            });
        }
        // Out of one.
        TAKE_FROM if chest_index(int(3)?) && entity(0).is_err() => {
            return Ok(Asked::Chest {
                chest: EntityId(u64::try_from(int(0)?).map_err(|_| Unread::Layout)?),
                request: ChestMove::Withdraw {
                    at: slot(1)?,
                    count: count(2)?,
                    to: field_4()?,
                    target: target(5)?,
                },
            });
        }
        // The player's own Escrow: a trade's offer, in (GiveTo with 113 as its target) or
        // out (GiveTo from 113, or TakeFrom naming 113 as its source).
        GIVE_TO | TAKE_FROM
            if entity(0).is_ok() && (int(3)? == escrow || named_4 == Some(escrow)) =>
        {
            let (into, from) = match name {
                GIVE_TO => (int(3)?, named_4.ok_or(Unread::Layout)?),
                _ => (named_4.ok_or(Unread::Layout)?, int(3)?),
            };
            let request = match (into == escrow, from == escrow) {
                (true, false) => {
                    let (from, at) = source(from, 1)?;
                    EscrowMove::In {
                        from,
                        at,
                        count: count(2)?,
                    }
                }
                (false, true) => EscrowMove::Out {
                    at: slot(1)?,
                    count: count(2)?,
                },
                _ => return Err(Unread::Layout),
            };
            return Ok(Asked::Escrow { request });
        }
        GIVE_TO => {
            entity(0)?;
            InventoryRequest::Give {
                from: field_4()?,
                at: slot(1)?,
                count: count(2)?,
                to: container(int(3)?)?,
                target: target(5)?,
            }
        }
        TAKE_FROM => {
            entity(0)?;
            InventoryRequest::Give {
                from: container(int(3)?)?,
                at: slot(1)?,
                count: count(2)?,
                to: field_4()?,
                target: target(5)?,
            }
        }
        TRASH_ITEM => InventoryRequest::Trash {
            container: field_4()?,
            at: slot(0)?,
            count: count(1)?,
        },
        REORDER_AND_CLEAN_UP => InventoryRequest::Sort {
            container: field_4()?,
            first: slot(0)?,
            end: slot(1)?,
            order: order(params)?,
        },
        SET_QUICK_SLOT => InventoryRequest::QuickSlot {
            mode: QuickSlotMode::from_number(int(0)?).ok_or(Unread::Layout)?,
            index: slot(1)?,
            global: int(2)?,
        },
        SET_UI_SHOWN_SLOTS => return Ok(Asked::Nothing),
        EXPAND => return Ok(Asked::Expansion),
        _ => return Err(Unread::Layout),
    };
    Ok(Asked::Request(request))
}

/// The pairs of `ReorderAndCleanUp`'s list, its third parameter: the list's entries and the
/// parameters after it, joined (module docs), each pair a slot and an entity id.
fn order(params: &[Param]) -> Result<Vec<(usize, EntityId)>, Unread> {
    let Some(Param::List(entries)) = params.get(2) else {
        return Err(Unread::Layout);
    };
    let flat: Vec<&Param> = entries.iter().chain(&params[3..]).collect();
    if !flat.len().is_multiple_of(2) {
        return Err(Unread::Layout);
    }
    flat.chunks(2)
        .map(|pair| {
            let slot = pair[0].as_i64().and_then(|slot| usize::try_from(slot).ok());
            let id = pair[1].as_i64().and_then(|id| u64::try_from(id).ok());
            match (slot, id) {
                (Some(slot), Some(id)) => Ok((slot, EntityId(id))),
                _ => Err(Unread::Layout),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_world::chests::ChestMove;

    const OWN: u64 = 41;

    fn ints(values: &[i64]) -> Vec<Param> {
        values.iter().map(|value| Param::Int(*value)).collect()
    }

    #[test]
    fn each_event_reads_into_its_request() {
        let mut swap = vec![Param::Int64(41)];
        swap.extend(ints(&[203, 0, 4, 2]));
        assert_eq!(
            read(SWAP_ITEMS_WITHIN_INVENTORY, None, &swap, OWN),
            Ok(Asked::Request(InventoryRequest::Swap {
                container: ContainerKind::Adventure,
                from: 0,
                to: 4,
                count: 2,
            }))
        );
        // Into the first personal chest, wherever it goes; and back to slot 7 of the bag.
        let mut give = vec![Param::Int64(41)];
        give.extend(ints(&[3, 10, 121, 777, -1]));
        assert_eq!(
            read(GIVE_TO, Some(203), &give, OWN),
            Ok(Asked::Request(InventoryRequest::Give {
                from: ContainerKind::Adventure,
                at: 3,
                count: 10,
                to: ContainerKind::PersonalChest1,
                target: None,
            }))
        );
        let mut take = vec![Param::Int64(41)];
        take.extend(ints(&[0, 10, 121, 777, 7]));
        assert_eq!(
            read(TAKE_FROM, Some(203), &take, OWN),
            Ok(Asked::Request(InventoryRequest::Give {
                from: ContainerKind::PersonalChest1,
                at: 0,
                count: 10,
                to: ContainerKind::Adventure,
                target: Some(7),
            }))
        );
        assert_eq!(
            read(TRASH_ITEM, Some(201), &ints(&[5, 1]), OWN),
            Ok(Asked::Request(InventoryRequest::Trash {
                container: ContainerKind::Build,
                at: 5,
                count: 1,
            }))
        );
        assert_eq!(
            read(SET_QUICK_SLOT, Some(47), &ints(&[1, 2, 201]), OWN),
            Ok(Asked::Request(InventoryRequest::QuickSlot {
                mode: QuickSlotMode::Build,
                index: 2,
                global: 201,
            }))
        );
        assert_eq!(
            read(SET_UI_SHOWN_SLOTS, Some(8), &ints(&[0, 55, 203]), OWN),
            Ok(Asked::Nothing)
        );
        assert_eq!(
            read(EXPAND, Some(8), &ints(&[1]), OWN),
            Ok(Asked::Expansion)
        );
        // A trade's offer: into the Escrow from the currency bag's slot 2, or from the player
        // inventory's global slot 1002; and out of it.
        let mut offer = vec![Param::Int64(41)];
        offer.extend(ints(&[2, 500, 113, 30, -1]));
        let into = Ok(Asked::Escrow {
            request: EscrowMove::In {
                from: ContainerKind::Currency,
                at: 2,
                count: 500,
            },
        });
        assert_eq!(read(GIVE_TO, Some(144), &offer, OWN), into);
        offer[1] = Param::Int(1002);
        assert_eq!(read(GIVE_TO, Some(8), &offer, OWN), into);
        let mut back = vec![Param::Int64(41)];
        back.extend(ints(&[0, 1, 113, 30, -1]));
        let out = Ok(Asked::Escrow {
            request: EscrowMove::Out { at: 0, count: 1 },
        });
        assert_eq!(read(TAKE_FROM, Some(203), &back, OWN), out);
        back[3] = Param::Int(203);
        assert_eq!(read(GIVE_TO, Some(113), &back, OWN), out);
    }

    #[test]
    fn a_sort_joins_its_list_of_pairs() {
        // Three pairs: the codec reads three entries as the list, the other three after it.
        let params = vec![
            Param::Int(0),
            Param::Int(150),
            Param::List(vec![Param::Int(0), Param::Int64(900), Param::Int(1)]),
            Param::Int64(901),
            Param::Int(2),
            Param::Int64(902),
        ];
        assert_eq!(
            read(REORDER_AND_CLEAN_UP, Some(203), &params, OWN),
            Ok(Asked::Request(InventoryRequest::Sort {
                container: ContainerKind::Adventure,
                first: 0,
                end: 150,
                order: vec![(0, EntityId(900)), (1, EntityId(901)), (2, EntityId(902)),],
            }))
        );
        let odd = vec![
            Param::Int(0),
            Param::Int(150),
            Param::List(vec![Param::Int(0)]),
        ];
        assert_eq!(
            read(REORDER_AND_CLEAN_UP, Some(203), &odd, OWN),
            Err(Unread::Layout)
        );
    }

    #[test]
    fn give_to_and_take_from_a_chests_entity_are_chest_moves() {
        // GiveTo (chest 700, slot 4, 3 of it, the ServiceInventory 1041, the window 845, anywhere)
        // from the bag, as the client sent it on the rig.
        let mut give = vec![Param::Int64(700)];
        give.extend(ints(&[4, 3, 1041, 845, -1]));
        assert_eq!(
            read(GIVE_TO, Some(203), &give, OWN),
            Ok(Asked::Chest {
                chest: EntityId(700),
                request: ChestMove::Deposit {
                    from: ContainerKind::Adventure,
                    at: 4,
                    count: 3,
                    target: None,
                },
            })
        );
        // TakeFrom (chest 700, its slot 2, 1, 1041, the window 845, the bag's slot 9) into the bag.
        let mut take = vec![Param::Int64(700)];
        take.extend(ints(&[2, 1, 1041, 845, 9]));
        assert_eq!(
            read(TAKE_FROM, Some(203), &take, OWN),
            Ok(Asked::Chest {
                chest: EntityId(700),
                request: ChestMove::Withdraw {
                    at: 2,
                    count: 1,
                    to: ContainerKind::Adventure,
                    target: Some(9),
                },
            })
        );
        // Another entity's other container is still not read.
        let mut other = vec![Param::Int64(700)];
        other.extend(ints(&[4, 3, 203, 0, -1]));
        assert_eq!(
            read(GIVE_TO, Some(203), &other, OWN),
            Err(Unread::OtherEntity)
        );
    }

    #[test]
    fn what_trvd_does_not_serve_is_not_read() {
        let mut other = vec![Param::Int64(42)];
        other.extend(ints(&[203, 0, 4, 2]));
        assert_eq!(
            read(SWAP_ITEMS_WITHIN_INVENTORY, None, &other, OWN),
            Err(Unread::OtherEntity)
        );
        let mut nowhere = vec![Param::Int64(41)];
        nowhere.extend(ints(&[9_999, 0, 4, 2]));
        assert_eq!(
            read(SWAP_ITEMS_WITHIN_INVENTORY, None, &nowhere, OWN),
            Err(Unread::Container)
        );
        assert_eq!(
            read(TRASH_ITEM, None, &ints(&[5, 1]), OWN),
            Err(Unread::Layout)
        );
        assert_eq!(
            read(TRASH_ITEM, Some(203), &ints(&[-5, 1]), OWN),
            Err(Unread::Layout)
        );
        assert_eq!(
            read(SET_QUICK_SLOT, Some(47), &ints(&[9, 0, 1]), OWN),
            Err(Unread::Layout)
        );
    }
}
