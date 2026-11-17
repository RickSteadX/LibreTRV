//! The shaped hit (0x2FE; Shadow Titans step DN2): at its add, which only the server makes (FACT
//! `FUN_140668e50`: its caster of role 0 or 1), each entity its finder picks about its caster takes
//! its hit once (FACT `FUN_140668ac0`), pushed away from the caster (FACT: no direction), then its
//! f16, then its f20 once on its caster's chain's root (INFERRED, as a bullet's). A mob's lands as its
//! swing does, in the direct form, rolling nothing (INFERRED: `FUN_140765e60` through its 0x6A);
//! one of damage type −1 lands nothing but its f16 and f20, and one the landing refuses, or a
//! classless caster's type 4, nothing at all (ours, as a blast's).
//! The engine runs only those whose block part wears nothing (f31 0). Held for a tick (base f4 0).

use std::time::Instant;

use tracing::debug;
use trove_content::tables::ShapedHit;

use super::{Application, Ask, Refresh, Via};
use crate::ability_entities::{NEVER_APPLIED, finder};
use crate::combat::HitForm;
use crate::events::EntityId;
use crate::instance::{Hit, Rolls, Sim};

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
        let Some(caster) = self.effects.get(id).map(|effect| effect.caster) else {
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
                let Some(landing) = self.land(target, &blow, now, Rolls::Never) else {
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
    }
}
