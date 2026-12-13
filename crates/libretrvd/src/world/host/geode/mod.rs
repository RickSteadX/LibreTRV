//! The Geode caves on trvd's side (plan §1.1): every route from the shared files to its owner.
//!
//! Each route goes to a stub in its owner's file, which answers [`Route::NotHandled`] until the
//! owner fills it, so today's path runs:
//!
//! | from | call | owner |
//! |---|---|---|
//! | `actions.rs` `SetMode` in a cave | [`explorer::set_mode`] | G2a |
//! | `game.rs` the recall | [`exits::recall_target`] | G1 |
//! | `actions.rs` `BeginOrQueueInteraction`, `EndOrQueueInteraction` of `abilities/discovery/*` and `item/crafting/geode/*` in a cave | [`tools::begin`], [`tools::end`]: omni G5, module tools G10a, Thumper and throws G10b | G0 |
//! | `actions.rs` `BeginJumpWithId`, `EndJumpWithId` in a cave | [`ncharge::jump_begin`], [`ncharge::jump_end`] | G2c |
//! | `WorldHost::build` `ConfirmBlockDestruction` in a cave | [`gather::confirm`] | G5 |
//! | `game.rs` item RPCs on 437 in a cave (the omni's pulses and its `ConfirmBlockDestruction (list[vec3])`) | [`gather::omni_rpc`], then [`care::omni_on_critter`] | G5, G7b |
//! | `game.rs` item RPCs on 318 and 57 in a cave | [`module_tools::claw_rpc`], [`throws::fire`] | G10a, G10b |
//! | `game.rs` `SelectModuleForSlot` (430) | [`loadout::select`] | G8a |
//! | `game.rs` `UnlockNextSlot` on 430, on 435 or 454 | [`loadout::unlock_next_slot`], [`timed_loot::unlock_next_slot`] | G8a, G9b |
//! | `game.rs` `SetSlot`, `ApplyInfluencer`, `ConsumeTimeReductionItem`, `GenerateLoot` | [`timed_loot`] | G9b |
//! | `game.rs` `UpgradeItem` of four parameters | [`upgrades::module_upgrade`] | G9a |
//! | `game.rs` `ResetUpgradeSlot` | [`upgrades::reset_slot`] | G9a |
//! | `content/built.rs` the own entity | [`explorer::dress`] of `libretrv_world::geode::explorer::own_parts` | G2a |
//! | `Actions::landed` in a cave | [`Ask::Landed`] to `Registry::geode_landed` | G2c |
//! | the factory's cave line | [`world::setup`] | G1 (G0's chain) |

pub(crate) mod behaviours;
pub(crate) mod care;
pub(crate) mod companion;
pub(crate) mod creatures;
pub(crate) mod drain;
pub(crate) mod entry;
pub(crate) mod exits;
pub(crate) mod explorer;
pub(crate) mod gather;
pub(crate) mod hazards;
pub(crate) mod loadout;
pub(crate) mod module_tools;
pub(crate) mod ncharge;
pub(crate) mod throws;
pub(crate) mod tools;
pub(crate) mod travel;
pub(crate) mod world;

pub(crate) use super::{timed_loot, upgrades};

use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::SessionId;
use tracing::debug;

use super::WorldHost;
use crate::world::net_event::Param;

/// The omni tool's component, index 437 (wire 0x36A; FACT exe.md §7.2, §9).
pub(crate) const OMNI_COMPONENT: u32 = 437;
/// The Climbing Claw's, index 318 (wire 0x27C; FACT exe.md §7.2).
pub(crate) const CLAW_COMPONENT: u32 = 318;
/// The Thumper's and the thrown consumables', index 57 (wire 0x72; FACT exe.md §7.2).
pub(crate) const THROW_COMPONENT: u32 = 57;
/// The suit's module slots, index 430 (wire 0x35C; FACT exe.md §9).
pub(crate) const LOADOUT_COMPONENT: u32 = 430;
/// The Egg Incubator, index 435 (wire 0x366; FACT companions-eggs.md §7).
pub(crate) const INCUBATOR_COMPONENT: u32 = 435;
/// The Reliquary Revealer's slots, index 454 (wire 0x38C; FACT exe.md §8).
pub(crate) const REVEALER_COMPONENT: u32 = 454;

/// `SelectModuleForSlot (int global slot, int slot type)` (OBSERVED gap-2-11 §3).
pub(crate) const SELECT_MODULE_FOR_SLOT: &str = "SelectModuleForSlot";
/// `UnlockNextSlot (int global slot)` (FACT companions-eggs.md §7, gap-2-11 §4).
pub(crate) const UNLOCK_NEXT_SLOT: &str = "UnlockNextSlot";
/// The timed loot's own events (FACT companions-eggs.md §7).
pub(crate) const SET_SLOT: &str = "SetSlot";
pub(crate) const APPLY_INFLUENCER: &str = "ApplyInfluencer";
pub(crate) const CONSUME_TIME_REDUCTION_ITEM: &str = "ConsumeTimeReductionItem";
pub(crate) const GENERATE_LOOT: &str = "GenerateLoot";

/// What a route's owner did with a call it was offered.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Route<T> {
    /// The owner served it, with what it answers.
    Handled(T),
    /// Not the owner's: today's path runs.
    NotHandled,
}

/// A cave's call the actions layer hands the world host ([`WorldHost::geode_ask`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The player landed after being in the air (`Actions::landed`).
    Landed,
    /// The player's jump began or ended: its thrust's (G2c, [`ncharge::jump_begin`]).
    Jump {
        /// Whether `BeginJumpWithId`, not `EndJumpWithId`.
        began: bool,
    },
}

/// A client event a geode owner may take (`game.rs`, [`WorldHost::geode_call`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    /// The event's name, or an item RPC's (`ReceiveItemRPCFromClient`'s second parameter).
    pub(crate) name: String,
    /// The component it came on: the event's field 4, or the item RPC's.
    pub(crate) component: Option<u32>,
    /// An item RPC's item, `None` for an event.
    pub(crate) item: Option<i64>,
    /// Its values: the event's parameters, or the item RPC's payload.
    pub(crate) params: Vec<Param>,
    /// Whether the player stands in a cave's world.
    pub(crate) in_cave: bool,
}

impl WorldHost {
    /// `session`'s `ask` from the actions layer.
    pub(crate) fn geode_ask(&mut self, session: SessionId, ask: Ask) {
        let now = Instant::now();
        let events = match ask {
            Ask::Landed => self.registry.geode_landed(session, now),
            Ask::Jump { began } => Ok(libretrv_world::geode::ncharge::thrust(
                &mut self.registry,
                session,
                began,
                now,
            )),
        };
        match events {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => debug!(session = %session, %error, "a cave's ask for no world"),
        }
    }

    /// `session`'s `call`, to its owner by name and component (module docs): whether one
    /// served it.
    pub(crate) fn geode_call(
        &mut self,
        store: &mut Store,
        session: SessionId,
        call: &Call,
    ) -> Route<()> {
        let now = Instant::now();
        let name = call.name.as_str();
        match (call.item.is_some(), call.component) {
            (true, Some(OMNI_COMPONENT)) if call.in_cave => {
                match gather::omni_rpc(self, store, session, call, now) {
                    Route::NotHandled => care::omni_on_critter(self, store, session, call, now),
                    handled => handled,
                }
            }
            (true, Some(CLAW_COMPONENT)) if call.in_cave => {
                module_tools::claw_rpc(self, store, session, call, now)
            }
            (true, Some(THROW_COMPONENT)) if call.in_cave => {
                throws::fire(self, store, session, call, now)
            }
            (true, _) => Route::NotHandled,
            (false, component) => match name {
                SELECT_MODULE_FOR_SLOT => loadout::select(self, store, session, call, now),
                UNLOCK_NEXT_SLOT if component == Some(LOADOUT_COMPONENT) => {
                    loadout::unlock_next_slot(self, store, session, call, now)
                }
                UNLOCK_NEXT_SLOT
                    if matches!(component, Some(INCUBATOR_COMPONENT | REVEALER_COMPONENT)) =>
                {
                    timed_loot::unlock_next_slot(self, store, session, call, now)
                }
                SET_SLOT => timed_loot::set_slot(self, store, session, call, now),
                APPLY_INFLUENCER => timed_loot::apply_influencer(self, store, session, call, now),
                CONSUME_TIME_REDUCTION_ITEM => {
                    timed_loot::consume_time_reduction(self, store, session, call, now)
                }
                GENERATE_LOOT => timed_loot::generate_loot(self, store, session, call, now),
                crate::world::net_event::RESET_UPGRADE_SLOT => {
                    upgrades::reset_slot(self, store, session, now)
                }
                _ => Route::NotHandled,
            },
        }
    }
}

/// Whether `name` is an event [`WorldHost::geode_call`] routes outside an item RPC.
pub(crate) fn routes_event(name: &str) -> bool {
    [
        SELECT_MODULE_FOR_SLOT,
        UNLOCK_NEXT_SLOT,
        SET_SLOT,
        APPLY_INFLUENCER,
        CONSUME_TIME_REDUCTION_ITEM,
        GENERATE_LOOT,
        crate::world::net_event::RESET_UPGRADE_SLOT,
    ]
    .contains(&name)
}

/// Whether an item RPC on `component` goes to a cave's owner ([`WorldHost::geode_call`]).
pub(crate) fn routes_rpc(component: u32) -> bool {
    [OMNI_COMPONENT, CLAW_COMPONENT, THROW_COMPONENT].contains(&component)
}
