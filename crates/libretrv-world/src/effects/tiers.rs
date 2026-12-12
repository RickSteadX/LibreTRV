//! The tier managers (0x37E; FACT exe.md §3.2, `FUN_1407ca680`, `FUN_1407cb120`;
//! [`libretrv_content::tables::TierManager`]): each lists effects by the tier of its holder's own
//! 0x37C f0, a player's its explorer's ([`crate::geode::drain`]). At its activation it walks from
//! no tier (−1) to its holder's, and at each change of that tier ([`Sim::set_tier`]) every manager
//! the holder holds walks from the old to the new, in id order (the battery's lower manager before
//! its upper, as its 0x5C lists them). A tier going on applies its effects as fuel tiers apply
//! theirs (`kinds`; ours for 0x37E: cast by the holder from the manager), so that the holder's
//! intercepts may block them; one coming off ends what it put on, told; the manager's end ends all
//! of it. The walk of an activation waits for the end of the periodic kinds' tick (`periodic`), so
//! that the managers one list puts on take consecutive ids (OBSERVED plan G2b: the battery's two in
//! 0x102, consecutive, lower first).

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{EffectDetail, TIER_MANAGER_COMPONENT};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

/// The tier a manager walks from at its activation (FACT exe.md §3.2: the listener's −1).
pub(crate) const NO_TIER: i64 = -1;

impl Sim {
    /// `holder`'s tier went from `old` to `new` at `now` (module docs): each manager it holds
    /// walks, those added since the last walk first from no tier. What their effects tell.
    pub(crate) fn set_tier(
        &mut self,
        holder: EntityId,
        (old, new): (i64, i64),
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = self.walk_added(now);
        let managers: Vec<EntityId> = (self.effects.on(holder))
            .filter(|held| held.component == TIER_MANAGER_COMPONENT)
            .map(|held| held.id)
            .collect();
        for id in managers {
            self.walk(id, (old, new), now, &mut events);
        }
        events
    }

    /// The walks of the managers added since the last, each from no tier to its holder's (module
    /// docs): what their effects tell.
    pub(super) fn walk_added(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for id in std::mem::take(&mut self.effects.managers_added) {
            let Some(holder) = self.effects.get(id).map(|manager| manager.holder) else {
                continue;
            };
            let player = self.player_of(holder).map(|(_, player)| player);
            let tier = player.and_then(crate::geode::drain::held_tier);
            self.walk(id, (NO_TIER, tier.unwrap_or(NO_TIER)), now, &mut events);
        }
        events
    }

    /// The walk of the manager `id` from tier `old` to `new` (module docs).
    fn walk(&mut self, id: EntityId, change: (i64, i64), now: Instant, events: &mut Vec<Outgoing>) {
        let content = Arc::clone(&self.content);
        let Some(held) = self.effects.get(id) else {
            return;
        };
        let found = content.prefabs.get(&held.prefab);
        let Some(EffectDetail::TierManager(manager)) =
            found.and_then(|found| Some(&found.effect.as_ref()?.detail))
        else {
            return;
        };
        for (index, effects) in manager.tiers.iter().enumerate() {
            let tier = i64::try_from(index).unwrap_or(i64::MAX);
            if manager.takes_off(tier, change) {
                self.take_off_tier(id, index, events);
            } else if manager.puts_on(tier, change) {
                self.put_on_tier(id, index, effects, now, events);
            }
        }
    }
}
