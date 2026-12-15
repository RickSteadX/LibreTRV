//! Items that decay: the rules of an item's prefab, 0x3B0 ([`DecayRule`]), and the status each
//! keeps on a stack, which the server sweeps at the join, on the tick and at the leave (FACT
//! the exe's clocks).
//!
//! | Kind | Its clock, in the rule's unit | Fires |
//! |---|---|---|
//! | Offline 0 | the elapsed and the wall seconds since the stamp | at the join and on the tick |
//! | Online 1 | the same, the stamp moved to the join and the elapsed banked at the leave | on the tick |
//! | LastLogin 2 | the seconds from the stamp the leave wrote to the join | at the join |
//! | DailyReset 4, WeeklyReset 5 | the elapsed and the 11:00 UTC or Monday 11:00 UTC resets crossed since the stamp | at the join and on the tick |
//! | Equipped 3 | as Online while the stack sits in the class inventory, banked when an equip moves it out and stamped anew when one moves it in ([`Inventory::follow_equipped`]); held still elsewhere | on the tick |
//!
//! The Equipped clock is the Angler's Grill foods' (FACT: every `item/food` prefab's one rule, 60 s
//! to 82,800 s a unit); that it runs only while the food is equipped and its player online is
//! INFERRED from the kind's name. Event 6 never fires (ours). A stack's first due rule takes its
//! quantity, the rest a new entity whose period of that rule begins again (ours; "Decay will
//! periodically destroy {0} from this stack", FACT). A new item joining a stack keeps the
//! stack's statuses ([`Item::same_as`] does not compare them). A stamp of 0 begins at the next
//! join or leave, as the client's own refresh begins it (FACT `FUN_1406e9a20`).

use libretrv_content::tables::{DecayRule, ItemCatalog, ItemDef};
use serde::{Deserialize, Serialize};

use super::{ContainerKind, Inventory, InventoryUpdate, Item, Slot, Touched};
use crate::events::EntityIds;

/// The kinds, `KDecayableType` (FACT, the exe's table `0x1413588b0`).
const OFFLINE: i64 = 0;
const ONLINE: i64 = 1;
const LAST_LOGIN: i64 = 2;
const EQUIPPED: i64 = 3;
const DAILY_RESET: i64 = 4;
const WEEKLY_RESET: i64 = 5;
const EVENT: i64 = 6;

const DAY_MS: i64 = 86_400_000;

/// One rule's status on a stack, `ItemDecayStatus` (FACT, `FUN_1406ea510`), which the client's
/// tooltip counts the time left from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecayStatus {
    /// Field 0: what its clock ran before the stamp, in its rule's unit.
    pub elapsed: f32,
    /// Field 1: when it was last brought up to date, Unix milliseconds; 0 not yet.
    pub stamp: i64,
    /// Field 2: its rule's kind.
    pub kind: i64,
}

/// When a sweep runs ([`Inventory::decay`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// The player's join, before its inventory is shown.
    Join,
    /// The host's tick.
    Tick,
    /// The player's leave, before its inventory is written.
    Leave,
}

/// The statuses an item of `def` begins with at `now`, Unix milliseconds: one per rule.
pub(super) fn fresh(def: &ItemDef, now: i64) -> Vec<DecayStatus> {
    let begun = |rule: &DecayRule| DecayStatus {
        elapsed: 0.0,
        stamp: now.max(0),
        kind: rule.kind,
    };
    def.decay.iter().map(begun).collect()
}

/// How far `status` of `rule` ran by `now`, in the rule's unit, its stack `worn` or not (in the
/// class inventory); `None` for a kind that never fires, or an Equipped one not worn.
fn run(rule: &DecayRule, status: &DecayStatus, now: i64, worn: bool) -> Option<f64> {
    let stamp = if status.stamp > 0 { status.stamp } else { now };
    let (elapsed, seconds) = (f64::from(status.elapsed), (now - stamp) as f64 / 1000.0);
    let resets = |reset, period| {
        let next = |at| crate::crafting::next_reset(reset, at).unwrap_or(at);
        ((next(now) - next(stamp)) / period) as f64
    };
    match rule.kind {
        OFFLINE | ONLINE => Some(elapsed + seconds),
        EQUIPPED => worn.then_some(elapsed + seconds),
        LAST_LOGIN => Some(seconds),
        DAILY_RESET => Some(elapsed + resets(1, DAY_MS)),
        WEEKLY_RESET => Some(elapsed + resets(2, 7 * DAY_MS)),
        _ => None,
    }
}

/// Whether the decay of a stack of `def` with `statuses` runs at `now` (Unix milliseconds): one of
/// its rules' clocks ran above 0. A running decay keeps the stack out of trades and the market
/// ([`crate::trade::transferable`]). FACT the client's test (`FUN_1406e98f0`, trading design F2):
/// a status whose field 0 is above 0. INFERRED: the client's refresh (`FUN_1406e9a20`) raises
/// field 0 as the clock runs, so a clock that ran by now counts though only Online clocks bank
/// field 0 here. Without a wall clock (`now` 0) only a banked field 0 counts.
pub fn decay_runs(def: &ItemDef, statuses: &[DecayStatus], now: i64) -> bool {
    def.decay.iter().zip(statuses).any(|(rule, status)| {
        let ran = (now > 0).then(|| run(rule, status, now, false)).flatten();
        status.elapsed > 0.0 || ran.is_some_and(|ran| ran > 0.0)
    })
}

/// At a join or a leave: an Online clock, and an Equipped one worn, banks what it ran by `now`,
/// `ran`; a LastLogin rule's stamp, an Equipped one's not worn, and one not yet set, move to
/// `now`.
fn settle(rule: &DecayRule, status: &mut DecayStatus, ran: Option<f64>, now: i64) {
    match rule.kind {
        ONLINE => (status.elapsed, status.stamp) = (ran.unwrap_or(0.0) as f32, now),
        EQUIPPED => match ran {
            Some(ran) => (status.elapsed, status.stamp) = (ran as f32, now),
            None => status.stamp = now,
        },
        LAST_LOGIN => (status.elapsed, status.stamp) = (0.0, now),
        _ if status.stamp == 0 => status.stamp = now,
        _ => {}
    }
}

impl Inventory {
    /// The Equipped clocks of the stack at `at` before an equip moves it at `now` (Unix ms):
    /// banked when it leaves the class inventory (`entering` false), stamped anew when it enters
    /// it; nothing for an empty slot or one without such a clock.
    pub(crate) fn follow_equipped(&mut self, at: (ContainerKind, usize), now: i64, entering: bool) {
        let Some(item) = (self.containers.get_mut(&at.0)).and_then(|c| c.item_mut(at.1)) else {
            return;
        };
        for status in item
            .decay
            .iter_mut()
            .filter(|status| status.kind == EQUIPPED)
        {
            if !entering && status.stamp > 0 {
                status.elapsed += ((now - status.stamp).max(0) as f64 / 1000.0) as f32;
            }
            status.stamp = now;
        }
    }

    /// Brings its decaying stacks up to `now`, Unix milliseconds, as the sweep `sweep` does:
    /// at the join a stack without its prefab's statuses (`items`) gets them, the
    /// Online stamps move to now and the LastLogin rules fire; at the leave the Online clocks bank;
    /// a stack's first due rule takes its quantity, the rest under a new id from `ids`. A slot
    /// emptied so leaves the quick slots, as every slot an item leaves. Nothing without a wall clock (`now` 0), nor in the
    /// Deleted list, nor on the tick for an inventory of no stack with statuses.
    pub fn decay(
        &mut self,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
        sweep: Sweep,
    ) -> InventoryUpdate {
        let still = |(kind, _, slot): (ContainerKind, usize, &Slot)| {
            kind == ContainerKind::Deleted || slot.item.decay.is_empty()
        };
        if now <= 0 || (sweep == Sweep::Tick && self.items().all(still)) {
            return InventoryUpdate::default();
        }
        let mut touched = Touched::of(self);
        for (&kind, container) in self.containers.iter_mut() {
            if kind == ContainerKind::Deleted {
                continue;
            }
            for at in 0..container.len() {
                let Some(slot) = container.get(at) else {
                    continue;
                };
                if slot.item.decay.is_empty() && sweep != Sweep::Join {
                    continue;
                }
                let Some(def) = items.get(&slot.item.prefab) else {
                    continue;
                };
                let mut statuses = slot.item.decay.clone();
                if statuses.len() != def.decay.len() {
                    statuses = fresh(def, now);
                }
                let mut fired = None;
                let worn = kind == ContainerKind::Class;
                for (rule, status) in def.decay.iter().zip(&mut statuses) {
                    if sweep == Sweep::Join && [ONLINE, EQUIPPED].contains(&rule.kind) {
                        status.stamp = now;
                    }
                    let ran = run(rule, status, now, worn);
                    let fires = match sweep {
                        Sweep::Join => true,
                        Sweep::Tick => rule.kind != LAST_LOGIN,
                        Sweep::Leave => false,
                    };
                    let due = ran.is_some_and(|ran| ran >= f64::from(rule.duration));
                    if fires && due && fired.is_none() {
                        fired = Some(rule.quantity);
                        (status.elapsed, status.stamp) = (0.0, now);
                    } else if sweep != Sweep::Tick {
                        settle(rule, status, ran, now);
                    }
                }
                let count = slot.count;
                match fired.map(|quantity| u32::try_from(quantity).unwrap_or(count)) {
                    Some(taken) if taken >= count => {
                        container.remove(at, count);
                    }
                    Some(taken) => {
                        let item = Item {
                            decay: statuses,
                            ..slot.item.clone_as(ids.next())
                        };
                        let rest = count - taken;
                        container.put(at, Some(Slot { item, count: rest }));
                    }
                    None if statuses != slot.item.decay => {
                        if let Some(item) = container.item_mut(at) {
                            item.decay = statuses;
                        }
                        touched.patched.insert((kind, at));
                    }
                    None => continue,
                }
                touched.slot(kind, at);
            }
        }
        touched.finish(self)
    }

    /// Takes away every stack, out of the Deleted list, that `expired` names by its prefab, or
    /// whose prefab's Event rule (kind 6) names an event id `expired` holds as ended: the
    /// schedule's `expireitem` lists and the ended events (ours; module docs of trvd's
    /// calendar). A slot emptied so leaves the quick slots.
    pub fn expire(&mut self, items: &ItemCatalog, expired: &Expired) -> InventoryUpdate {
        if expired.is_empty() {
            return InventoryUpdate::default();
        }
        let gone = |prefab: &str| {
            let ended = |rule: &DecayRule| {
                let event = rule.event.as_deref().filter(|_| rule.kind == EVENT);
                event.is_some_and(|event| expired.events.contains(event))
            };
            expired.prefabs.contains(prefab)
                || items
                    .get(prefab)
                    .is_some_and(|def| def.decay.iter().any(ended))
        };
        let mut touched = Touched::of(self);
        for (&kind, container) in self.containers.iter_mut() {
            if kind == ContainerKind::Deleted {
                continue;
            }
            for at in 0..container.len() {
                let Some(slot) = container.get(at).filter(|slot| gone(&slot.item.prefab)) else {
                    continue;
                };
                let count = slot.count;
                container.remove(at, count);
                touched.slot(kind, at);
            }
        }
        touched.finish(self)
    }
}

/// What the event item cleanup takes away ([`Inventory::expire`]): prefabs by name, and the
/// stacks whose Event rule names an ended event id. Lower-case ids and prefabs, as the files
/// hold them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expired {
    /// The prefabs taken away whole (the schedule's `expireitem` lists).
    pub prefabs: std::collections::BTreeSet<String>,
    /// The event ids that ended (the schedule's past events, none of them on).
    pub events: std::collections::BTreeSet<String>,
}

impl Expired {
    /// Whether it takes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prefabs.is_empty() && self.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::ItemCatalog;

    use super::*;
    use crate::loot::ItemStack;

    const FOOD: &str = "item/food/baked_fish";

    /// An Angler's Grill food (one Equipped rule of 60 s, FACT the `item/food` prefabs' form): its
    /// clock runs while it sits in the class inventory and holds still in the bag; an equip banks
    /// what it ran as it leaves and stamps it anew as it comes back, so 30 s worn, an hour in the
    /// bag and 31 s worn again use it up, and the bag's stack is still whole.
    #[test]
    fn an_equipped_food_decays_only_while_worn() {
        let rule = DecayRule {
            kind: EQUIPPED,
            duration: 60.0,
            quantity: 1,
            event: None,
        };
        let def = ItemDef {
            category: "Items".into(),
            stackable: true,
            components: vec![0x00, 0x62, 0x68],
            decay: vec![rule],
            ..ItemDef::new(FOOD)
        };
        let items = ItemCatalog::from_items(vec![def]);
        let (ids, t0) = (EntityIds::new(1), 1_800_000_000_000_i64);
        let mut inventory = Inventory::new();
        inventory
            .add(&ItemStack::new(FOOD, 3), &items, &ids, t0)
            .unwrap();
        let bag = (ContainerKind::Adventure, 0);
        let worn = (ContainerKind::Class, 0);
        let count = |inventory: &Inventory, (kind, at): (ContainerKind, usize)| {
            (inventory.container(kind)?.get(at)).map(|slot| slot.count)
        };
        let swap = |inventory: &mut Inventory, from, to, now| {
            inventory.follow_equipped(from, now, from.0 != ContainerKind::Class);
            inventory.move_across(from, to, 1, &ids).unwrap();
        };
        swap(&mut inventory, bag, worn, t0);
        let s = 1_000;
        inventory.decay(&items, &ids, t0 + 30 * s, Sweep::Tick);
        swap(
            &mut inventory,
            worn,
            (ContainerKind::Adventure, 1),
            t0 + 30 * s,
        );
        inventory.decay(&items, &ids, t0 + 3_630 * s, Sweep::Tick);
        assert_eq!(count(&inventory, (ContainerKind::Adventure, 1)), Some(1));
        swap(
            &mut inventory,
            (ContainerKind::Adventure, 1),
            worn,
            t0 + 3_630 * s,
        );
        inventory.decay(&items, &ids, t0 + 3_659 * s, Sweep::Tick);
        assert_eq!(count(&inventory, worn), Some(1));
        inventory.decay(&items, &ids, t0 + 3_661 * s, Sweep::Tick);
        assert_eq!(count(&inventory, worn), None);
        assert_eq!(count(&inventory, bag), Some(2));
    }
}
