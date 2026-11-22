//! The shaped hit (0x2FE; Shadow Titans step DN2): at its add, which only the server makes (FACT
//! `FUN_140668e50`: its caster of role 0 or 1), each entity its finder picks about its caster takes
//! its hit once (FACT `FUN_140668ac0`), pushed away from the caster (FACT: no direction), then its
//! f16, then its f20 once on its caster's chain's root (INFERRED, as a bullet's). A mob's lands as its
//! swing does, in the direct form, rolling nothing (INFERRED: `FUN_140765e60` through its 0x6A), a
//! player's rolls as its blasts and bullets do, which land through that call too (FACT; the
//! Revenant's step RV2); one of damage type −1 lands nothing but its f16 and f20, and one the
//! landing refuses, or a classless caster's type 4, nothing at all (ours, as a blast's).
//! Then its block part wears each cell its shape meets about its caster's feet plus its offset,
//! turned with it, that its filter takes, once, by f0's f31 at f0's power (FACT `FUN_1406688c0`),
//! with its stat 14 on a player's chain and by its f31 alone on a mob's, as a mob's blast wears
//! (ours), and none when a summon's ([`crate::entities::Entities::summons`]): queued for the
//! tick, which knows the blocks (`Sim::tick_wearing`). Held for a tick (base f4 0).

use std::time::Instant;

use tracing::debug;
use trove_content::tables::{BlockAttack, BlockPart, ShapedHit};

use super::{Application, Ask, Refresh, Via};
use crate::ability_entities::{NEVER_APPLIED, finder};
use crate::combat::HitForm;
use crate::events::EntityId;
use crate::instance::{Hit, Rolls, Sim};

/// A shaped hit's block part its add queued for the tick (`Sim::tick_wearing`): its caster,
/// where it stood and faced, the part and its hit on a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wearing {
    pub(crate) caster: EntityId,
    pub(crate) at: [f32; 3],
    pub(crate) yaw: f32,
    pub(crate) part: BlockPart,
    pub(crate) attack: BlockAttack,
}

impl Sim {
    /// The hits of the shaped hit `id`, `shaped`, at `now`, `depth` deep in its apply (module
    /// docs): their events and their f16's steps into `out`.
    pub(super) fn shaped_hit(
        &mut self,
        id: EntityId,
        shaped: &ShapedHit,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) {
        let Some((caster, holder)) = self.effects.get(id).map(|e| (e.caster, e.holder)) else {
            return;
        };
        let Some(dealer) = self.dealer_of(caster, None, now) else {
            return;
        };
        // A type-4 hit of a classless caster lands nothing at all, nor its f16 (as a blast's).
        let Some(dealt) = dealer.resolves(&shaped.hit.hit) else {
            debug!(caster = %caster, "a shaped hit's type-4 hit without a class; nothing lands");
            return;
        };
        let blow = Hit {
            dealer,
            damage: shaped.hit.hit,
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        let (mut kills, mut second) = (0u32, None);
        for target in finder::find(self, caster, &shaped.finder, now) {
            let owner = self.second_holder(&shaped.hit, target, caster);
            if dealt.damage_type != NEVER_APPLIED {
                let rolls = if dealer.session.is_some() {
                    Rolls::Own
                } else {
                    Rolls::Never
                };
                let Some(landing) = self.land(target, &blow, now, rolls) else {
                    continue;
                };
                out.events.extend(landing.events);
                kills = kills.saturating_add(landing.kills);
            }
            if !shaped.hit.on_hit.is_empty() {
                let ask = Ask {
                    holder: target,
                    caster,
                    source: None,
                    refresh: Refresh::Caster,
                    parent: None,
                };
                self.apply_step(ask, &shaped.hit.on_hit, Via::Hit, now, depth, out);
            }
            second = second.or(owner);
        }
        if let Some(owner) = second {
            let ask = Ask {
                holder: owner,
                caster: owner,
                source: None,
                refresh: Refresh::Caster,
                parent: None,
            };
            self.apply_step(ask, &shaped.hit.second_effect, Via::Hit, now, depth, out);
        }
        if let Some(session) = dealer.session {
            out.events.extend(self.kill_experience(session, kills));
        }
        let attack = (shaped.hit.hit.block_attack()).filter(|attack| attack.damage > 0);
        let summon = self.ents.summons(caster, holder);
        if let (Some(part), Some(attack), Some(at)) = (shaped.blocks, attack, dealer.at)
            && !summon
        {
            let yaw = self.yaw(caster).unwrap_or(0.0);
            (self.wearing).push(Wearing {
                caster,
                at,
                yaw,
                part,
                attack,
            });
        }
    }
}
