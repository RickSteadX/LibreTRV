//! Whether a world may rest: a world with no player, nothing moving and nothing queued thinks
//! no more until something it holds comes due ([`crate::Registry::rest`]). Each tick step either
//! needs a player, a moving entity or a queued item, or runs on a clock this module reads.
//!
//! A world that has rested long enough may stop ([`crate::Registry::stop_idle`]) when it can come
//! back as it is: what it holds in memory alone goes into a [`Keepsake`], which its next load in
//! the same run of trvd takes back; the rest is the store's or the seed's.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use libretrv_store::AccountId;

use super::{Instance, Vitals};
use crate::dungeon_runs::RunProp;
use crate::geom::BlockPos;
use crate::locks::Vault;

/// When a world, or a thread's worlds, must think next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// Something moves, waits in a queue or has a player: at every tick.
    Busy,
    /// Nothing moves: at this instant, or, for `None`, not before something is sent to it.
    Until(Option<Instant>),
}

impl Rest {
    /// A rest until `due`, whichever comes first of `due` and this one's; busy stays busy.
    #[must_use]
    pub fn until(self, due: Option<Instant>) -> Self {
        match (self, due) {
            (Self::Busy, _) => Self::Busy,
            (Self::Until(Some(at)), Some(due)) => Self::Until(Some(at.min(due))),
            (Self::Until(at), due) => Self::Until(at.or(due)),
        }
    }

    /// Both: busy when either is, else until the earlier instant.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        match other {
            Self::Busy => Self::Busy,
            Self::Until(due) => self.until(due),
        }
    }
}

/// What a stopped world held in memory alone, given back at its next load (module docs): the
/// fog each account has seen, the dungeons found and cleared and their ended quests, the rewards nobody took
/// yet, the traps' clock and the cells they changed, the fished pools and the dice. A cleared
/// dungeon's completion portals and the teleporters stood are entities, not kept: the completion
/// portals stand again at the load, from the dungeons cleared ([`Instance::come_back`]), the
/// teleporters as a player comes near.
#[derive(Debug)]
pub(crate) struct Keepsake {
    explored: BTreeMap<AccountId, crate::explored::Explored>,
    cleared: BTreeSet<[i32; 3]>,
    found: Vec<(
        crate::zones::Hex,
        std::sync::Arc<crate::dungeons::PlacedDungeon>,
    )>,
    ended: BTreeSet<[i32; 3]>,
    rewards: Vec<Reward>,
    epoch: Option<Instant>,
    transient: crate::traps::Transient,
    pools: BTreeMap<BlockPos, crate::fishing::PoolLeft>,
    dice: crate::combat::Dice,
    turf: crate::grow::Turf,
}

/// A reward nobody took yet ([`crate::dungeon_runs::Prop::is_reward`]), kept across a stop: what
/// it is and where it stood, a chest's hits left and a vault's lock with its members.
#[derive(Debug)]
struct Reward {
    prop: RunProp,
    at: [f32; 3],
    vitals: Option<Vitals>,
    vault: Option<Vault>,
}

impl Instance {
    /// Whether the world can stop and come back as it is (module docs): it rests, no cornerstone
    /// stands in it (their saves and hosts follow their owners), no flowed liquid lies in it (its
    /// cells are not stored) and no resident rests past `now`.
    pub(crate) fn stops_whole(&self, now: Instant) -> bool {
        self.settled()
            && self.plots.standing().next().is_none()
            && self.flow.layer.len() == 0
            && !self.spawner.resting_past(now)
    }

    /// What it holds in memory alone, taken out ([`Keepsake`]); its rewards copied, as entities
    /// that still stand.
    pub(crate) fn keepsake(&mut self) -> Keepsake {
        let rewards = self.rewards();
        let runs = &mut self.runs;
        Keepsake {
            explored: std::mem::take(&mut self.explored),
            cleared: std::mem::take(&mut runs.cleared),
            found: std::mem::take(&mut runs.found),
            ended: std::mem::take(&mut runs.ended),
            rewards,
            epoch: runs.epoch.take(),
            transient: std::mem::take(&mut self.transient),
            pools: std::mem::take(&mut self.sim.pools),
            dice: std::mem::take(&mut self.sim.dice),
            turf: self.turf.clone(),
        }
    }

    /// A stopped world loaded again: `kept` given back ([`Instance::restore`]), the quest portals
    /// of its cleared dungeons standing again where and as their clears stood them
    /// (`Instance::stand_cleared_portals`), and its rewards nobody took where they stood, with
    /// new ids. The world is empty, so nobody is told.
    pub(crate) fn come_back(&mut self, mut kept: Keepsake) {
        let rewards = std::mem::take(&mut kept.rewards);
        self.restore(kept);
        self.stand_cleared_portals();
        for reward in rewards {
            let id = self.sim.ids.next();
            self.spawn_prop(id, reward.prop, reward.at);
            self.sim.ents.vitals.extend(reward.vitals.map(|v| (id, v)));
            self.runs
                .vaults
                .extend(reward.vault.map(|vault| (id, vault)));
        }
    }

    /// The rewards standing that nobody took yet, as a stop keeps them.
    fn rewards(&self) -> Vec<Reward> {
        let ents = &self.sim.ents;
        let props = self.props_by_run().into_iter();
        let unopened = props.filter(|&(id, _)| self.unopened(id));
        let kept = unopened.filter_map(|(id, prop)| {
            Some(Reward {
                prop,
                at: ents.place.get(&id)?.at,
                vitals: ents.vitals.get(&id).copied(),
                vault: self.runs.vaults.get(&id).cloned(),
            })
        });
        kept.collect()
    }

    /// `kept` given back, as it was taken ([`Instance::keepsake`]); its entities still stand.
    pub(crate) fn restore(&mut self, kept: Keepsake) {
        self.explored = kept.explored;
        self.runs.cleared = kept.cleared;
        self.runs.found = kept.found;
        self.runs.ended = kept.ended;
        self.runs.epoch = kept.epoch;
        self.transient = kept.transient;
        self.sim.pools = kept.pools;
        self.sim.dice = kept.dice;
        self.turf = kept.turf;
    }

    /// Lets go of its adventure ground's caches, made again the same when read again
    /// (`ColumnTerrain::shed`): what a resting world may give back ([`crate::Registry::shed`]).
    pub(crate) fn shed(&self) {
        if self.adventure_ground().is_some()
            && let Some(terrain) = self.column_terrain()
        {
            terrain.shed();
        }
    }

    /// Whether the world may rest, and until when: busy while it holds a player, a mob, an
    /// ability entity, an effect, a worn block, a flowing cell, loot, an awake dungeon or an
    /// awake resident, or anything queued for the tick; else until its next cornerstone reply
    /// ([`crate::cornerstone`]). The gardens' sweeps go by the registry's wall clock
    /// ([`crate::Registry::rest`]).
    pub(crate) fn rest(&self) -> Rest {
        if !self.settled() {
            return Rest::Busy;
        }
        // A delve's delayed step wakes it (`crate::delves::later`).
        let later = self
            .delve
            .as_ref()
            .and_then(|delve| delve.later().next_at());
        let timing = self.content.data.tuning().cornerstones;
        let replies = self
            .plots
            .placed()
            .filter_map(|placed| placed.next(&timing));
        Rest::Until(replies.map(|(at, _)| at).min()).until(later)
    }

    /// Whether an edit, a killed resident or a cornerstone waits to be written.
    pub(crate) fn unsaved(&self) -> bool {
        self.edits.dirty_cells() > 0
            || !self.spawner.unsaved().is_empty()
            || self.plots.placed().any(|placed| placed.is_unsaved())
            || self.club_garden.unsaved
    }

    /// The standing cornerstones' gardens' next growths, Unix ms (`PlacedCornerstone::tend`).
    pub(crate) fn garden_dues(&self) -> impl Iterator<Item = i64> + '_ {
        let dues = self.plots.placed().map(|placed| placed.garden_due());
        let dues = dues.chain(self.club_garden_due());
        dues.filter(|&due| due != i64::MAX)
    }

    /// Whether nothing in the world moves or waits for the tick (module docs).
    fn settled(&self) -> bool {
        let (sim, ents, runs) = (&self.sim, &self.sim.ents, &self.runs);
        let nobody = sim.players.is_empty();
        let still = ents.brain.is_empty()
            && ents.spawned.is_empty()
            && ents.ally.is_empty()
            && ents.minion.is_empty()
            && ents.projectile.is_empty()
            && ents.blast.is_empty()
            && ents.fall.is_empty()
            && ents.lifetime.is_empty()
            && ents.removal.is_empty()
            && sim.effects.is_empty()
            && sim.fuel.is_empty()
            && sim.wear.is_empty()
            && sim.pickups.is_empty()
            && self.flow.is_settled()
            && self.reverts.is_empty()
            && self.loot.is_empty();
        let queued = sim.broken.is_empty()
            && sim.struck_totems.is_empty()
            && sim.device_hits.is_empty()
            && sim.player_deaths.is_empty()
            && sim
                .delve_mods
                .as_ref()
                .is_none_or(|mods| mods.summons.is_empty())
            && sim.converting.is_empty()
            && sim.wearing.is_empty()
            && sim.zone_born.is_empty()
            && sim.leaving.is_empty()
            && sim.health_due.is_empty()
            && sim.broken_pinatas.is_empty()
            && sim.thrown_pinatas.is_empty()
            && sim.mob_deaths.is_empty()
            && sim.soaks.is_empty()
            && sim.lures.is_empty()
            && sim.nets.is_empty()
            && sim.catches.is_empty();
        let asleep = runs.runs.is_empty()
            && runs.activations.is_empty()
            && runs.fallen.is_empty()
            && runs.broken.is_empty()
            && runs.vanishing.is_empty()
            && runs.opened.is_empty()
            && runs.standing.is_empty()
            && runs.wave_loot.is_empty()
            && runs.raising.is_empty()
            && runs.vaults.values().all(|vault| !vault.opening())
            && self.spawner.awake.is_empty()
            && self.world_health.is_empty();
        nobody && still && queued && asleep
    }
}
