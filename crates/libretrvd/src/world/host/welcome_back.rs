//! Welcome Back for a returning player (data/welcome_back.yaml, `libretrv_world::welcome_back`).

use std::sync::Arc;
use std::time::Instant;

use libretrv_store::{AccountId, Store, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::welcome_back::WelcomeBack;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::WorldHost;

/// The profile extra that notes an account's last world join.
pub(super) const SEEN_KEY: &str = "welcome_back";

/// What [`SEEN_KEY`] holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Seen {
    /// The last world join, Unix ms; 0 for none.
    seen: i64,
    /// Whether a return was noted that no loaded client has been welcomed for yet.
    #[serde(default)]
    due: bool,
}

impl WorldHost {
    /// Notes `account`'s world join now: whether a return is due. One whose join
    /// cannot be noted is no return.
    pub(super) fn welcome_seen(&mut self, store: &mut Store, account: AccountId) -> bool {
        let now = self.registry.wall_ms(Instant::now());
        let stored = self.stored_extra::<Seen>(store, account, SEEN_KEY);
        let seen = Some(stored.seen).filter(|&ms| ms > 0);
        let due = stored.due || WelcomeBack::builtin().lapsed(seen, now);
        if let Err(error) = self.store_extra(store, account, SEEN_KEY, &Seen { seen: now, due }) {
            warn!(%error, account = %account, "a join not noted for Welcome Back");
            return false;
        }
        due
    }

    /// `session`'s client has loaded its world: a returning player is put on the lapse effect, its
    /// return no longer due, and its companion brought in line.
    pub(super) fn welcome_loaded(&mut self, store: &mut Store, session: SessionId) {
        let now = Instant::now();
        let member = self.members.get_mut(&session);
        let due = member
            .and_then(|member| std::mem::take(&mut member.welcome_due).then_some(member.account));
        if let Some(account) = due {
            let data = WelcomeBack::builtin();
            info!(session = %session, effect = %data.lapse_effect, "a returning player welcomed back");
            let put = self
                .registry
                .put_on_player(session, &data.lapse_effect, now);
            self.route(put, None);
            let seen = self.stored_extra::<Seen>(store, account, SEEN_KEY).seen;
            let done = Seen { seen, due: false };
            if let Err(error) = self.store_extra(store, account, SEEN_KEY, &done) {
                warn!(%error, account = %account, "a welcome not noted; due again at the next join");
            }
        }
        self.keep_companion(session, now);
    }

    /// `session`'s companion stands while its player is where it stands and passes its gate, and
    /// goes otherwise, at `now`.
    pub(super) fn keep_companion(&mut self, session: SessionId, now: Instant) {
        let companion = &WelcomeBack::builtin().companion;
        let wanted = self.companion_wanted(session);
        let npc = wanted.then_some(companion.npc.as_str());
        let set = self.registry.set_companion(session, npc, now);
        if !set.is_empty() {
            self.route(set, None);
        }
    }

    /// Whether `session`'s player has its companion: the NPC's gate decided as the
    /// visibility of gated prefabs is, the companion the player's own.
    fn companion_wanted(&self, session: SessionId) -> bool {
        let companion = &WelcomeBack::builtin().companion;
        let world = self.registry.world_of(session);
        let instance = world.and_then(|world| self.registry.instance(world));
        let in_hub = instance.is_some_and(|instance| instance.kind() == WorldKind::Hub);
        if companion.hub_only && !in_hub {
            return false;
        }
        let asked = [(companion.npc.as_str(), Some(true))];
        self.decide_gates(session, &asked).pop().flatten() == Some(true)
    }

    /// `session`'s player's use of `item`: `None` when it is not one of Cranny's crates, else
    /// whether it was opened ([`WorldHost::open_crate`]); a crate whose collectables the player
    /// all owns stays.
    pub(super) fn welcome_crate(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
    ) -> Option<bool> {
        let prefab = self.usable_prefab(session, item)?;
        let content = Arc::clone(self.registry.content());
        let pool = content.welcome_crates.get(&prefab)?;
        Some(self.open_crate(store, session, item, pool))
    }
}
