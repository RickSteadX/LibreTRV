//! Welcome Back: data/welcome_back.yaml, Cranny's crates' pools, and what trvd's world host asks
//! of a world for a returning player: the lapse effect put on it ([`crate::Registry::put_on_player`])
//! and its companion ([`crate::Registry::set_companion`], a follower told to its player alone,
//! `crate::allies`). The rule of who is lapsed and the thread's reset are the host's
//! (libretrvd's `welcome_back`, `golden_thread`).

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Instant;

use libretrv_content::Install;
use libretrv_content::tables::{Param, Requirement, interaction_requirements};
use serde::Deserialize;

use crate::effects::Via;
use crate::events::{Outgoing, SessionId};

const WELCOME_BACK_YAML: &str = include_str!("../../../data/welcome_back.yaml");

/// A day in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// What data/welcome_back.yaml holds (its comments say what each is).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WelcomeBack {
    /// The file's sources.
    pub src: String,
    /// The days away after which a join is a return.
    pub away_days: u32,
    /// The effect a returning player is put on.
    pub lapse_effect: String,
    /// The companion.
    pub companion: Companion,
    /// Cranny's crates by item path.
    pub crates: BTreeMap<String, Crate>,
}

/// The companion NPC of the thread.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Companion {
    /// Its NPC prefab, whose interaction requirement is its gate.
    pub npc: String,
    /// Whether it stands only in a hub.
    pub hub_only: bool,
}

/// A crate of one unowned collectable.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Crate {
    /// The effect whose 0x1DE `hascollection` lists the crate's collectables.
    pub pool: String,
}

impl WelcomeBack {
    /// The built-in file.
    ///
    /// # Panics
    ///
    /// When data/welcome_back.yaml does not read, which its test catches.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static DATA: LazyLock<WelcomeBack> = LazyLock::new(|| {
            serde_norway::from_str(WELCOME_BACK_YAML).expect("data/welcome_back.yaml")
        });
        &DATA
    }

    /// Whether a join at `now` after the last at `seen` (Unix ms) is a return.
    #[must_use]
    pub fn lapsed(&self, seen: Option<i64>, now: i64) -> bool {
        seen.is_some_and(|seen| now.saturating_sub(seen) >= i64::from(self.away_days) * DAY_MS)
    }

    /// The prefabs the world loads for it: the lapse effect, the companion and the crates' pools.
    pub fn prefabs(&self) -> impl Iterator<Item = String> + '_ {
        let pools = self.crates.values().map(|of| of.pool.clone());
        [self.lapse_effect.clone(), self.companion.npc.clone()]
            .into_iter()
            .chain(pools)
    }
}

/// Each crate's collectables, `KCollectionType` and key, by the crate's item path: the
/// `hascollection` lists of its pool effect's interaction requirement (module docs); a crate whose
/// pool the install lacks lists none.
///
/// # Errors
///
/// [`libretrv_content::Error`] when a pool is there but cannot be read.
pub fn crate_pools(
    install: &Install,
    data: &WelcomeBack,
) -> Result<BTreeMap<String, Vec<(i64, String)>>, libretrv_content::Error> {
    fn listed(node: &Requirement, out: &mut Vec<(i64, String)>) {
        if node.kind == "hascollection"
            && let Some(Param::Collectables(all)) = node.param(0)
        {
            out.extend(all.iter().map(|one| (one.kind, one.key.clone())));
        }
        for child in &node.children {
            listed(child, out);
        }
    }
    let mut pools = BTreeMap::new();
    for (item, of) in &data.crates {
        let mut pool = Vec::new();
        for node in interaction_requirements(install, &of.pool)? {
            listed(&node, &mut pool);
        }
        pool.sort();
        pool.dedup();
        pools.insert(item.clone(), pool);
    }
    Ok(pools)
}

impl crate::Registry {
    /// Puts the effect `path` on `session`'s player at `now`, as its own applier, with what it
    /// spawns: what the players are told. Nothing for a player in no world.
    pub fn put_on_player(&mut self, session: SessionId, path: &str, now: Instant) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(holder) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        instance.apply_effect((holder, holder, None), path, Via::Applier, now)
    }

    /// The NPC prefab of `session`'s player's companion, if one stands.
    #[must_use]
    pub fn companion_of(&self, session: SessionId) -> Option<String> {
        let player = self.player(session)?;
        player.companion.as_ref().map(|(_, npc)| npc.clone())
    }

    /// `session`'s player's companion becomes one of `npc` (`None`: none) at `now`: the old one
    /// goes, the new one comes beside it, told to its player alone. Nothing when it is already so
    /// or the player is in no world.
    pub fn set_companion(
        &mut self,
        session: SessionId,
        npc: Option<&str>,
        now: Instant,
    ) -> Vec<Outgoing> {
        if self.companion_of(session).as_deref() == npc {
            return Vec::new();
        }
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let events = instance.sim.set_companion(session, npc, now);
        events
            .iter()
            .flat_map(|event| instance.to_all(event))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_reads_and_a_return_is_thirty_days_away() {
        let data = WelcomeBack::builtin();
        assert_eq!(data.away_days, 30);
        let now = 1_800_000_000_000;
        assert!(data.lapsed(Some(now - 30 * DAY_MS), now));
        assert!(!data.lapsed(Some(now - 29 * DAY_MS), now));
        assert!(!data.lapsed(None, now));
        assert!(
            data.prefabs()
                .any(|path| path == "effects/welcome_back_lapsedplayer")
        );
    }
}
