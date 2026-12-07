//! What a five-star dungeon's run pays its players (U38, data/rewards.yaml `five_star`): each
//! completion its biome's completion claim, and each boss wave completed its biome's claim of that wave, to
//! the Claims window (FACT the claims, `prefabs/claim/dungeon`: the Sundered Uplands' completion
//! claim "Awarded an unlimited number of times each day", a Sundercharge Crystal claim at each
//! prime wave from 2 to 113). The biome is the one the player stands in when the run notes it
//! ([`libretrv_world::Act::FiveStarCleared`], [`libretrv_world::Act::FiveStarWave`]); a biome
//! without a row pays nothing (the Geode's bronze, silver and gold claims: their rule is UNKNOWN).

use libretrv_store::Store;
use libretrv_world::SessionId;
use tracing::debug;

use super::WorldHost;
use crate::world::content::{Claiming, RewardsData};

/// A five-star run's moment that pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FiveStarPaid {
    /// The run was completed.
    Cleared,
    /// Its wave of this number (from 1) was completed: a boss wave's pays.
    Wave(u32),
}

impl WorldHost {
    /// Pays `session`'s player the claim of `paid` in the biome it stands in (module docs).
    pub(super) fn pay_five_star(
        &mut self,
        store: &mut Store,
        session: SessionId,
        paid: FiveStarPaid,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(biome) = self.registry.biome_of(session) else {
            return;
        };
        let Some(row) = RewardsData::builtin().five_star.get(&biome) else {
            return;
        };
        let wave = match paid {
            FiveStarPaid::Cleared => None,
            FiveStarPaid::Wave(wave) => Some(wave),
        };
        let Some(claim) = row.claim(wave) else {
            return;
        };
        let keys = [claim.to_owned()];
        match self.give_claim(store, account, &keys, Claiming::Items, &[]) {
            Ok(gave) => self.tell_gave(account, gave),
            Err(reason) => debug!(?reason, claim = %claim, "no five-star claim given"),
        }
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::Install;
    use libretrv_content::tables::Claims;
    use libretrv_world::worlds::Biome;

    use crate::world::content::RewardsData;

    /// The Uplands pay their completion claim and a claim at each prime boss wave from 2 to 113;
    /// with the install `TRV_INSTALL` names, each is one of its claims.
    #[test]
    fn the_uplands_pay_a_completion_and_each_prime_boss_wave() {
        let row = &RewardsData::builtin().five_star[&Biome::Giantlands];
        assert_eq!(row.claim(None), Some("giantlands_5star_default"));
        assert_eq!(row.claim(Some(2)), Some("giantlands_5star_p01"));
        assert_eq!(row.claim(Some(4)), None);
        assert_eq!(row.claim(Some(113)), Some("giantlands_5star_p30"));
        let prime = |n: u32| n > 1 && (2..n).all(|d| !n.is_multiple_of(d));
        let primes: Vec<u32> = (1..=113).filter(|&n| prime(n)).collect();
        assert_eq!(row.boss_waves.keys().copied().collect::<Vec<_>>(), primes);
        let root = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from);
        let Some(root) = root.filter(|root| root.join("manifest.txt").is_file()) else {
            eprintln!("no TRV install: the claims' keys unchecked");
            return;
        };
        let install = Install::open(root).expect("the install opens");
        let claims = Claims::load(&install).expect("the claims");
        let keys = std::iter::once(&row.cleared).chain(row.boss_waves.values());
        for key in keys {
            assert!(claims.get(key).is_some(), "{key}");
        }
    }
}
